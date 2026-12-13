//! Minimal ZIP reader and writer (stored and deflate entries only).
//!
//! Used by the 3MF reader and by project files. ZIP64 end records and
//! entry sizes are read (lib3mf writes them even for small packages);
//! multi-disk archives and encrypted entries are rejected with
//! [`MeshError::Unsupported`].
//! Every size and offset is checked against the archive length before any
//! allocation, and inflated data is bounded by the declared size and checked
//! against the stored CRC-32.

use crate::error::{MeshError, Result};

const FORMAT: &str = "ZIP";
const SIG_LOCAL: u32 = 0x0403_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_ZIP64_LOCATOR: u32 = 0x0706_4b50;
const SIG_ZIP64_EOCD: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_LEN: usize = 20;
const ZIP64_EOCD_LEN: usize = 56;
/// The extra field holding an entry's 64-bit sizes and offset.
const ZIP64_EXTRA: u16 = 0x0001;
const EOCD_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;
/// Deflate cannot expand data by more than ~1032:1.
const MAX_DEFLATE_RATIO: u64 = 1032;

/// One member of a ZIP archive, as described by the central directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    /// Member path as stored (forward slashes, no leading slash normally).
    pub name: String,
    /// 0 = stored, 8 = deflate; anything else is unsupported on read.
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub size: u64,
    pub encrypted: bool,
    local_header_offset: u64,
}

impl ZipEntry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

/// A parsed ZIP archive borrowing the archive bytes.
#[derive(Debug, Clone)]
pub struct ZipArchive<'a> {
    data: &'a [u8],
    entries: Vec<ZipEntry>,
}

fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    b.get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_le_bytes)
}

/// The central directory as the end records give it.
struct Directory {
    disk: u32,
    cd_disk: u32,
    count_disk: u64,
    count: u64,
    cd_size: u64,
    cd_offset: u64,
    /// Where the end records start: the directory ends before this.
    end: usize,
}

/// Read the ZIP64 end record its locator (just before the classic end
/// record at `eocd`) points to.
fn zip64_directory(data: &[u8], eocd: usize) -> Result<Directory> {
    let loc = eocd - ZIP64_LOCATOR_LEN;
    let total_disks = u32_at(data, loc + 16).unwrap_or(0);
    if u32_at(data, loc + 4).unwrap_or(0) != 0 || total_disks > 1 {
        return Err(MeshError::unsupported(FORMAT, "multi-disk archive"));
    }
    let at = u64_at(data, loc + 8).unwrap_or(u64::MAX);
    let at = usize::try_from(at)
        .ok()
        .filter(|&a| a.checked_add(ZIP64_EOCD_LEN).is_some_and(|e| e <= loc))
        .ok_or_else(|| MeshError::malformed(FORMAT, loc, "ZIP64 end record out of range"))?;
    if u32_at(data, at) != Some(SIG_ZIP64_EOCD) {
        return Err(MeshError::malformed(
            FORMAT,
            at,
            "bad ZIP64 end record signature",
        ));
    }
    let field = |o: usize| u64_at(data, at + o).unwrap_or(0);
    Ok(Directory {
        disk: u32_at(data, at + 16).unwrap_or(0),
        cd_disk: u32_at(data, at + 20).unwrap_or(0),
        count_disk: field(24),
        count: field(32),
        cd_size: field(40),
        cd_offset: field(48),
        end: at,
    })
}

/// Replace an entry's 32-bit fields marked 0xFFFFFFFF with the values of
/// its ZIP64 extra field, which holds them in this order: size,
/// compressed size, local header offset (only those marked).
fn zip64_fields(extra: &[u8], fields: [&mut u64; 3], at: usize) -> Result<()> {
    let mut p = 0;
    while p + 4 <= extra.len() {
        let id = u16_at(extra, p).unwrap_or(0);
        let len = u16_at(extra, p + 2).unwrap_or(0) as usize;
        let body = extra.get(p + 4..p + 4 + len).unwrap_or(&[]);
        if id == ZIP64_EXTRA {
            let mut q = 0;
            for f in fields {
                if *f == u64::from(u32::MAX) {
                    *f = u64_at(body, q).ok_or_else(|| {
                        MeshError::malformed(FORMAT, at, "ZIP64 extra field too short")
                    })?;
                    q += 8;
                }
            }
            return Ok(());
        }
        p += 4 + len;
    }
    Err(MeshError::malformed(
        FORMAT,
        at,
        "ZIP64 entry without its extra field",
    ))
}

fn truncated(what: &'static str, offset: usize, needed: usize, len: usize) -> MeshError {
    MeshError::Truncated {
        what,
        offset,
        needed,
        available: len.saturating_sub(offset),
    }
}

/// Does this look like a ZIP archive (local header or empty-archive EOCD)?
pub fn is_zip(data: &[u8]) -> bool {
    matches!(u32_at(data, 0), Some(SIG_LOCAL) | Some(SIG_EOCD))
}

impl<'a> ZipArchive<'a> {
    /// Parse the central directory.
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        if data.len() < EOCD_LEN {
            return Err(truncated(
                "ZIP end-of-central-directory record",
                0,
                EOCD_LEN,
                data.len(),
            ));
        }
        // The EOCD sits at the end, followed by a comment of at most 65535 bytes.
        let lowest = data.len().saturating_sub(EOCD_LEN + u16::MAX as usize);
        let mut eocd = None;
        let mut pos = data.len() - EOCD_LEN;
        loop {
            if u32_at(data, pos) == Some(SIG_EOCD) {
                let comment_len = u16_at(data, pos + 20).unwrap_or(0) as usize;
                if pos + EOCD_LEN + comment_len == data.len() {
                    eocd = Some(pos);
                    break;
                }
            }
            if pos == lowest {
                break;
            }
            pos -= 1;
        }
        let eocd = eocd.ok_or_else(|| {
            MeshError::malformed(FORMAT, data.len(), "no end-of-central-directory record")
        })?;
        let classic = Directory {
            disk: u32::from(u16_at(data, eocd + 4).unwrap_or(0)),
            cd_disk: u32::from(u16_at(data, eocd + 6).unwrap_or(0)),
            count_disk: u64::from(u16_at(data, eocd + 8).unwrap_or(0)),
            count: u64::from(u16_at(data, eocd + 10).unwrap_or(0)),
            cd_size: u64::from(u32_at(data, eocd + 12).unwrap_or(0)),
            cd_offset: u64::from(u32_at(data, eocd + 16).unwrap_or(0)),
            end: eocd,
        };
        let zip64 = eocd >= ZIP64_LOCATOR_LEN
            && u32_at(data, eocd - ZIP64_LOCATOR_LEN) == Some(SIG_ZIP64_LOCATOR);
        let dir = if zip64 {
            zip64_directory(data, eocd)?
        } else if classic.count == u64::from(u16::MAX)
            || classic.cd_size == u64::from(u32::MAX)
            || classic.cd_offset == u64::from(u32::MAX)
        {
            return Err(MeshError::malformed(
                FORMAT,
                eocd,
                "ZIP64 marker without a ZIP64 end record",
            ));
        } else {
            classic
        };
        if dir.disk != 0 || dir.cd_disk != 0 || dir.count_disk != dir.count {
            return Err(MeshError::unsupported(FORMAT, "multi-disk archive"));
        }
        let too_big = |what| MeshError::malformed(FORMAT, eocd, format!("{what} out of range"));
        let cd_offset = usize::try_from(dir.cd_offset).map_err(|_| too_big("directory offset"))?;
        let cd_size = usize::try_from(dir.cd_size).map_err(|_| too_big("directory size"))?;
        if cd_offset
            .checked_add(cd_size)
            .is_none_or(|end| end > dir.end)
        {
            return Err(MeshError::malformed(
                FORMAT,
                eocd,
                format!("central directory {cd_offset}+{cd_size} overlaps the end record"),
            ));
        }
        if dir.count > (cd_size / CENTRAL_LEN) as u64 {
            return Err(MeshError::TooLarge {
                what: "ZIP entry count",
                claimed: dir.count,
                limit: (cd_size / CENTRAL_LEN) as u64,
            });
        }
        let count = dir.count as usize;
        let mut entries = Vec::with_capacity(count);
        let mut p = cd_offset;
        let cd_end = cd_offset + cd_size;
        for _ in 0..count {
            if p + CENTRAL_LEN > cd_end {
                return Err(truncated("ZIP central directory", p, CENTRAL_LEN, cd_end));
            }
            if u32_at(data, p) != Some(SIG_CENTRAL) {
                return Err(MeshError::malformed(
                    FORMAT,
                    p,
                    "bad central directory signature",
                ));
            }
            let flags = u16_at(data, p + 8).unwrap_or(0);
            let method = u16_at(data, p + 10).unwrap_or(0);
            let crc32 = u32_at(data, p + 16).unwrap_or(0);
            let mut csize = u64::from(u32_at(data, p + 20).unwrap_or(0));
            let mut size = u64::from(u32_at(data, p + 24).unwrap_or(0));
            let name_len = u16_at(data, p + 28).unwrap_or(0) as usize;
            let extra_len = u16_at(data, p + 30).unwrap_or(0) as usize;
            let comment_len = u16_at(data, p + 32).unwrap_or(0) as usize;
            let mut local = u64::from(u32_at(data, p + 42).unwrap_or(0));
            let name_start = p + CENTRAL_LEN;
            let next = name_start + name_len + extra_len + comment_len;
            if next > cd_end {
                return Err(truncated(
                    "ZIP central directory entry",
                    p,
                    next - p,
                    cd_end,
                ));
            }
            let max = u64::from(u32::MAX);
            if csize == max || size == max || local == max {
                let extra = &data[name_start + name_len..name_start + name_len + extra_len];
                zip64_fields(extra, [&mut size, &mut csize, &mut local], p)?;
            }
            let name =
                String::from_utf8_lossy(&data[name_start..name_start + name_len]).into_owned();
            entries.push(ZipEntry {
                name,
                method,
                crc32,
                compressed_size: csize,
                size,
                // bit 0: traditional encryption; bit 6: strong encryption.
                encrypted: flags & 0x41 != 0,
                local_header_offset: local,
            });
            p = next;
        }
        Ok(Self { data, entries })
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    /// Find a member by exact name (a leading `/` is ignored).
    pub fn find(&self, name: &str) -> Option<&ZipEntry> {
        let name = name.trim_start_matches('/');
        self.entries
            .iter()
            .find(|e| e.name.trim_start_matches('/') == name)
    }

    /// Find a member by name, ignoring ASCII case (OPC part names are
    /// case-insensitive) and a leading `/`.
    pub fn find_ignore_case(&self, name: &str) -> Option<&ZipEntry> {
        let name = name.trim_start_matches('/');
        self.find(name).or_else(|| {
            self.entries
                .iter()
                .find(|e| e.name.trim_start_matches('/').eq_ignore_ascii_case(name))
        })
    }

    /// Read a member by name.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let entry = self.find(name).ok_or_else(|| MeshError::MissingEntry {
            name: name.to_string(),
        })?;
        self.read_entry(entry)
    }

    /// The raw (possibly compressed) bytes of an entry.
    fn raw_data(&self, e: &ZipEntry) -> Result<&'a [u8]> {
        let data = self.data;
        let off = usize::try_from(e.local_header_offset).unwrap_or(usize::MAX);
        if off
            .checked_add(LOCAL_LEN)
            .is_none_or(|end| end > data.len())
        {
            return Err(truncated("ZIP local header", off, LOCAL_LEN, data.len()));
        }
        if u32_at(data, off) != Some(SIG_LOCAL) {
            return Err(MeshError::malformed(
                FORMAT,
                off,
                format!("bad local header for {:?}", e.name),
            ));
        }
        let name_len = u16_at(data, off + 26).unwrap_or(0) as usize;
        let extra_len = u16_at(data, off + 28).unwrap_or(0) as usize;
        let start = off + LOCAL_LEN + name_len + extra_len;
        let len = usize::try_from(e.compressed_size).unwrap_or(usize::MAX);
        if start.checked_add(len).is_none_or(|end| end > data.len()) {
            return Err(truncated("ZIP member data", start, len, data.len()));
        }
        Ok(&data[start..start + len])
    }

    /// Read and (if needed) inflate an entry, verifying its size and CRC.
    pub fn read_entry(&self, e: &ZipEntry) -> Result<Vec<u8>> {
        if e.encrypted {
            return Err(MeshError::unsupported(
                FORMAT,
                format!("encrypted entry {:?}", e.name),
            ));
        }
        let raw = self.raw_data(e)?;
        let out = match e.method {
            0 => {
                if e.size != e.compressed_size {
                    return Err(MeshError::malformed(
                        FORMAT,
                        e.local_header_offset as usize,
                        format!("stored entry {:?} has differing sizes", e.name),
                    ));
                }
                raw.to_vec()
            }
            8 => {
                let limit = e
                    .compressed_size
                    .saturating_mul(MAX_DEFLATE_RATIO)
                    .saturating_add(64);
                if e.size > limit {
                    return Err(MeshError::TooLarge {
                        what: "ZIP entry size",
                        claimed: e.size,
                        limit,
                    });
                }
                miniz_oxide::inflate::decompress_to_vec_with_limit(raw, e.size as usize).map_err(
                    |err| {
                        MeshError::malformed(
                            FORMAT,
                            e.local_header_offset as usize,
                            format!("cannot inflate {:?}: {:?}", e.name, err.status),
                        )
                    },
                )?
            }
            m => {
                return Err(MeshError::unsupported(
                    FORMAT,
                    format!("compression method {m} in {:?}", e.name),
                ));
            }
        };
        if out.len() as u64 != e.size {
            return Err(MeshError::malformed(
                FORMAT,
                e.local_header_offset as usize,
                format!(
                    "{:?} inflated to {} bytes, expected {}",
                    e.name,
                    out.len(),
                    e.size
                ),
            ));
        }
        if crc32(&out) != e.crc32 {
            return Err(MeshError::malformed(
                FORMAT,
                e.local_header_offset as usize,
                format!("CRC mismatch in {:?}", e.name),
            ));
        }
        Ok(out)
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC-32 (IEEE, as used by ZIP and PNG).
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

/// Builds a ZIP archive in memory.
#[derive(Debug, Default)]
pub struct ZipWriter {
    out: Vec<u8>,
    central: Vec<u8>,
    count: usize,
}

impl ZipWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a member. With `compress`, the data is deflated unless that does
    /// not make it smaller. Timestamps are fixed (1980-01-01) so identical
    /// content gives identical archives.
    pub fn add(&mut self, name: &str, data: &[u8], compress: bool) -> Result<()> {
        self.add_with_level(name, data, compress.then_some(6))
    }

    /// [`ZipWriter::add`] with an explicit deflate level (1 = fastest,
    /// 10 = smallest; `None` stores). Large members compress several times
    /// faster at level 1–3 for a slightly larger archive.
    pub fn add_with_level(&mut self, name: &str, data: &[u8], level: Option<u8>) -> Result<()> {
        if name.len() > u16::MAX as usize {
            return Err(MeshError::unsupported(
                FORMAT,
                "member name longer than 65535 bytes",
            ));
        }
        if self.count >= u16::MAX as usize - 1 {
            return Err(MeshError::unsupported(
                FORMAT,
                "more than 65534 members (ZIP64)",
            ));
        }
        let crc = crc32(data);
        let deflated = level.map(|l| miniz_oxide::deflate::compress_to_vec(data, l.clamp(1, 10)));
        let (method, payload): (u16, &[u8]) = match &deflated {
            Some(d) if d.len() < data.len() => (8, d),
            _ => (0, data),
        };
        let offset = self.out.len();
        let too_big = |v: usize| u32::try_from(v).ok().filter(|&v| v != u32::MAX).is_none();
        if too_big(data.len())
            || too_big(payload.len())
            || too_big(offset + LOCAL_LEN + name.len() + payload.len())
        {
            return Err(MeshError::unsupported(
                FORMAT,
                "archive larger than 4 GiB (ZIP64)",
            ));
        }
        let flags: u16 = 1 << 11; // UTF-8 names
        let (time, date): (u16, u16) = (0, 0x21);
        let local = &mut self.out;
        local.extend_from_slice(&SIG_LOCAL.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&flags.to_le_bytes());
        local.extend_from_slice(&method.to_le_bytes());
        local.extend_from_slice(&time.to_le_bytes());
        local.extend_from_slice(&date.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(payload);

        let c = &mut self.central;
        c.extend_from_slice(&SIG_CENTRAL.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes()); // made by
        c.extend_from_slice(&20u16.to_le_bytes()); // needed
        c.extend_from_slice(&flags.to_le_bytes());
        c.extend_from_slice(&method.to_le_bytes());
        c.extend_from_slice(&time.to_le_bytes());
        c.extend_from_slice(&date.to_le_bytes());
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(&(name.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0u8; 8]); // extra len, comment len, disk, internal attrs
        c.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        c.extend_from_slice(&(offset as u32).to_le_bytes());
        c.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    /// Write the central directory and return the archive bytes.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let cd_offset = self.out.len();
        let cd_size = self.central.len();
        if u32::try_from(cd_offset + cd_size).is_err() {
            return Err(MeshError::unsupported(
                FORMAT,
                "archive larger than 4 GiB (ZIP64)",
            ));
        }
        self.out.extend_from_slice(&self.central);
        let o = &mut self.out;
        o.extend_from_slice(&SIG_EOCD.to_le_bytes());
        o.extend_from_slice(&[0u8; 4]); // disk numbers
        o.extend_from_slice(&(self.count as u16).to_le_bytes());
        o.extend_from_slice(&(self.count as u16).to_le_bytes());
        o.extend_from_slice(&(cd_size as u32).to_le_bytes());
        o.extend_from_slice(&(cd_offset as u32).to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn round_trip_stored_and_deflated() {
        let big = vec![7u8; 10_000];
        let mut w = ZipWriter::new();
        w.add("a.txt", b"hello", false).unwrap();
        w.add("dir/b.bin", &big, true).unwrap();
        w.add("empty", b"", true).unwrap();
        let z = w.finish().unwrap();
        assert!(is_zip(&z));
        let a = ZipArchive::parse(&z).unwrap();
        assert_eq!(a.entries().len(), 3);
        assert_eq!(a.find("dir/b.bin").unwrap().method, 8);
        assert_eq!(a.read("a.txt").unwrap(), b"hello");
        assert_eq!(a.read("/dir/b.bin").unwrap(), big);
        assert_eq!(a.read("empty").unwrap(), b"");
        assert!(a.find_ignore_case("DIR/B.BIN").is_some());
        assert!(matches!(
            a.read("nope"),
            Err(MeshError::MissingEntry { .. })
        ));
    }

    /// A ZIP64 archive as lib3mf writes it: the entry's sizes and offset
    /// in its ZIP64 extra field, and ZIP64 end records.
    #[test]
    fn reads_zip64_entries_and_end_records() {
        let body = b"zip64 body";
        let name = b"a.txt";
        let crc = crc32(body);
        let mut z = Vec::new();
        z.extend_from_slice(&SIG_LOCAL.to_le_bytes());
        z.extend_from_slice(&[45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc.to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        z.extend_from_slice(name);
        z.extend_from_slice(body);
        let cd = z.len();
        z.extend_from_slice(&SIG_CENTRAL.to_le_bytes());
        z.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&crc.to_le_bytes());
        z.extend_from_slice(&u32::MAX.to_le_bytes());
        z.extend_from_slice(&u32::MAX.to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&28u16.to_le_bytes());
        // Comment length, disk, internal and external attributes.
        z.extend_from_slice(&[0u8; 10]);
        z.extend_from_slice(&u32::MAX.to_le_bytes());
        z.extend_from_slice(name);
        z.extend_from_slice(&ZIP64_EXTRA.to_le_bytes());
        z.extend_from_slice(&24u16.to_le_bytes());
        for v in [body.len() as u64, body.len() as u64, 0] {
            z.extend_from_slice(&v.to_le_bytes());
        }
        let cd_size = (z.len() - cd) as u64;
        let rec = z.len() as u64;
        z.extend_from_slice(&SIG_ZIP64_EOCD.to_le_bytes());
        z.extend_from_slice(&44u64.to_le_bytes());
        z.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for v in [1u64, 1, cd_size, cd as u64] {
            z.extend_from_slice(&v.to_le_bytes());
        }
        z.extend_from_slice(&SIG_ZIP64_LOCATOR.to_le_bytes());
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(&rec.to_le_bytes());
        z.extend_from_slice(&1u32.to_le_bytes());
        z.extend_from_slice(&SIG_EOCD.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        z.extend_from_slice(&u32::MAX.to_le_bytes());
        z.extend_from_slice(&u32::MAX.to_le_bytes());
        z.extend_from_slice(&0u16.to_le_bytes());
        let a = ZipArchive::parse(&z).unwrap();
        assert_eq!(a.read("a.txt").unwrap(), body);
        // Cut anywhere: an error, never a panic.
        for len in 0..z.len() {
            let _ = ZipArchive::parse(&z[..len]).map(|a| a.read("a.txt"));
        }
    }

    #[test]
    fn rejects_corruption_and_unsupported() {
        let mut w = ZipWriter::new();
        w.add("x", &[1u8; 300], true).unwrap();
        let z = w.finish().unwrap();
        // Flip a byte of the deflated payload: CRC or inflate must fail.
        let mut bad = z.clone();
        bad[LOCAL_LEN + 1 + 1] ^= 0xFF;
        let a = ZipArchive::parse(&bad).unwrap();
        assert!(a.read("x").is_err());
        // Mark encrypted in the central directory.
        let mut enc = z.clone();
        let cd = u32_at(&z, z.len() - 6).unwrap() as usize;
        enc[cd + 8] |= 1;
        assert!(matches!(
            ZipArchive::parse(&enc).unwrap().read("x"),
            Err(MeshError::Unsupported { .. })
        ));
        // ZIP64 marker in the end record, but no ZIP64 record.
        let mut z64 = z.clone();
        let n = z64.len();
        z64[n - 6..n - 2].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            ZipArchive::parse(&z64),
            Err(MeshError::Malformed { .. })
        ));
        // Entry count larger than the directory can hold.
        let mut many = z.clone();
        many[n - 12..n - 10].copy_from_slice(&500u16.to_le_bytes());
        many[n - 14..n - 12].copy_from_slice(&500u16.to_le_bytes());
        assert!(matches!(
            ZipArchive::parse(&many),
            Err(MeshError::TooLarge { .. })
        ));
        // Truncations never panic.
        for len in 0..z.len() {
            let _ = ZipArchive::parse(&z[..len]).map(|a| a.read("x"));
        }
    }
}

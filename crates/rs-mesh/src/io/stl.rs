//! STL (binary and ASCII) reader, binary writer.

use std::io::Write;

use super::{BOM, ImportNote};
use crate::error::{MeshError, Result};
use crate::mesh::Mesh;
use crate::weld::Welder;

const HEADER: usize = 80;
const RECORD: usize = 50;

/// Encoding of an STL file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StlKind {
    Binary,
    Ascii,
}

/// Decide whether `data` is a binary or ASCII STL.
///
/// A binary file whose size matches `84 + 50·count` is binary even if its
/// header starts with `solid` (many exporters do that). Otherwise a file that
/// starts with `solid` (after a byte-order mark and white space) and
/// contains `facet` or `endsolid` near the start is ASCII; anything else of
/// at least 84 bytes is treated as binary.
pub fn detect_stl(data: &[u8]) -> Option<StlKind> {
    if data.len() >= HEADER + 4 {
        let count = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as u64;
        if (HEADER as u64 + 4 + RECORD as u64 * count) == data.len() as u64 {
            return Some(StlKind::Binary);
        }
    }
    let text = trim_ascii_start(data.strip_prefix(BOM).unwrap_or(data));
    if text.len() >= 5 && text[..5].eq_ignore_ascii_case(b"solid") {
        let probe = &text[..text.len().min(4096)];
        if !probe.contains(&0) && (contains(probe, b"facet") || contains(probe, b"endsolid")) {
            return Some(StlKind::Ascii);
        }
    }
    (data.len() >= HEADER + 4).then_some(StlKind::Binary)
}

fn trim_ascii_start(b: &[u8]) -> &[u8] {
    let n = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    &b[n..]
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Read an STL file (binary or ASCII) and weld it into an indexed mesh
/// (bit-exact, like [`Mesh::from_soup`]).
pub fn read_stl(data: &[u8]) -> Result<Mesh> {
    read_stl_noted(data, &mut Vec::new())
}

/// As [`read_stl`]; what was read past (broken triangles, a wrong
/// triangle count) is added to `notes`.
pub fn read_stl_noted(data: &[u8], notes: &mut Vec<ImportNote>) -> Result<Mesh> {
    match detect_stl(data) {
        Some(StlKind::Binary) => read_stl_binary_noted(data, notes),
        Some(StlKind::Ascii) => read_stl_ascii_noted(data, notes),
        None => Err(MeshError::UnknownFormat {
            detail: format!("{} bytes is neither binary nor ASCII STL", data.len()),
        }),
    }
}

/// Read a binary STL. Trailing bytes after the declared records are ignored.
pub fn read_stl_binary(data: &[u8]) -> Result<Mesh> {
    read_stl_binary_noted(data, &mut Vec::new())
}

/// As [`read_stl_binary`], with notes. Triangles with a corner that is not
/// a number are left out (an error only when none is left). A triangle
/// count of 0 (some streaming exporters) or larger than the file holds (a
/// cut-off download) reads the whole records the file holds, when they
/// look like STL records; otherwise that count is the error.
pub fn read_stl_binary_noted(data: &[u8], notes: &mut Vec<ImportNote>) -> Result<Mesh> {
    if data.len() < HEADER + 4 {
        return Err(MeshError::Truncated {
            what: "binary STL header",
            offset: 0,
            needed: HEADER + 4,
            available: data.len(),
        });
    }
    let claimed = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
    let fit = (data.len() - HEADER - 4) / RECORD;
    let records = &data[HEADER + 4..HEADER + 4 + claimed.min(fit) * RECORD];
    let mismatch = if claimed == 0 {
        Some(MeshError::Empty { format: "STL" })
    } else if claimed > fit {
        Some(MeshError::TooLarge {
            what: "binary STL triangle count",
            claimed: claimed as u64,
            limit: fit as u64,
        })
    } else {
        None
    };
    let records = match &mismatch {
        None => records,
        Some(e) => {
            let whole = &data[HEADER + 4..HEADER + 4 + fit * RECORD];
            if !looks_like_records(whole) {
                return Err(e.clone());
            }
            whole
        }
    };
    let count = records.len() / RECORD;
    let mut welder = Welder::with_capacity(count / 2 + 16);
    let mut triangles = Vec::with_capacity(count);
    let mut bad = 0;
    let mut first_bad = 0;
    let f = |b: &[u8], o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    for (i, rec) in records.as_chunks::<RECORD>().0.iter().enumerate() {
        let p = [12, 24, 36].map(|o| [f(rec, o), f(rec, o + 4), f(rec, o + 8)]);
        if !p.iter().flatten().all(|v| v.is_finite()) {
            if bad == 0 {
                first_bad = HEADER + 4 + i * RECORD;
            }
            bad += 1;
            continue;
        }
        triangles.push(p.map(|c| welder.index(c)));
    }
    if triangles.is_empty() && bad > 0 {
        return Err(MeshError::malformed(
            "STL",
            first_bad,
            "every triangle has a non-finite vertex coordinate",
        ));
    }
    let mesh = Mesh {
        positions: welder.into_positions(),
        triangles,
    };
    let point = |t: &[u32; 3]| t[0] == t[1] || t[1] == t[2] || t[0] == t[2];
    if let Some(e) = &mismatch
        && mesh.triangles.iter().all(point)
    {
        // Nothing but points: not a model that lost its count.
        return Err(e.clone());
    }
    if mesh.triangles.is_empty() {
        return Err(MeshError::Empty { format: "STL" });
    }
    if bad > 0 {
        notes.push(ImportNote::BadTrianglesSkipped { count: bad });
    }
    if mismatch.is_some() {
        notes.push(ImportNote::TriangleCountMismatch {
            claimed: claimed as u64,
            read: count as u64,
        });
    }
    Ok(mesh)
}

/// Whether binary records look like an STL's: nearly every stored normal
/// is a unit vector or zero, as exporters write them (arbitrary bytes
/// almost never are).
fn looks_like_records(records: &[u8]) -> bool {
    let recs = records.as_chunks::<RECORD>().0;
    if recs.is_empty() {
        return false;
    }
    let f = |b: &[u8], o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let plausible = recs
        .iter()
        .filter(|r| {
            let n = [f(&r[..], 0), f(&r[..], 4), f(&r[..], 8)];
            let len2: f32 = n.iter().map(|v| v * v).sum();
            len2 == 0.0 || (len2 - 1.0).abs() < 0.01
        })
        .count();
    plausible * 10 >= recs.len() * 9
}

/// Read an ASCII STL. Several `solid … endsolid` blocks are merged.
pub fn read_stl_ascii(data: &[u8]) -> Result<Mesh> {
    read_stl_ascii_noted(data, &mut Vec::new())
}

/// As [`read_stl_ascii`], with notes: facets with a corner that is not a
/// number (`nan`, `inf`) are left out.
pub fn read_stl_ascii_noted(data: &[u8], notes: &mut Vec<ImportNote>) -> Result<Mesh> {
    let mut welder = Welder::with_capacity(data.len() / 200 + 16);
    let mut triangles = Vec::new();
    let mut corners: Vec<[f32; 3]> = Vec::with_capacity(3);
    let mut in_facet = false;
    let mut bad = 0;
    let start = if data.starts_with(BOM) { BOM.len() } else { 0 };
    let mut tokens = Tokens { data, pos: start };
    while let Some((off, tok)) = tokens.next() {
        if tok.eq_ignore_ascii_case(b"solid") || tok.eq_ignore_ascii_case(b"endsolid") {
            tokens.skip_line(); // the solid name may contain anything
        } else if tok.eq_ignore_ascii_case(b"facet") {
            if in_facet {
                return Err(MeshError::malformed("ASCII STL", off, "facet inside facet"));
            }
            in_facet = true;
            corners.clear();
            tokens.skip_line(); // "normal nx ny nz" is ignored (winding is authoritative)
        } else if tok.eq_ignore_ascii_case(b"vertex") {
            if !in_facet {
                return Err(MeshError::malformed(
                    "ASCII STL",
                    off,
                    "vertex outside facet",
                ));
            }
            let mut p = [0f32; 3];
            for v in &mut p {
                let (o, t) = tokens.next().ok_or(MeshError::Truncated {
                    what: "ASCII STL vertex",
                    offset: off,
                    needed: 1,
                    available: 0,
                })?;
                *v = parse_number(t).ok_or_else(|| {
                    MeshError::malformed(
                        "ASCII STL",
                        o,
                        format!("bad number {:?}", String::from_utf8_lossy(t)),
                    )
                })?;
            }
            if corners.len() == 3 {
                return Err(MeshError::malformed(
                    "ASCII STL",
                    off,
                    "facet with more than 3 vertices",
                ));
            }
            corners.push(p);
        } else if tok.eq_ignore_ascii_case(b"endfacet") {
            if corners.len() != 3 {
                return Err(MeshError::malformed(
                    "ASCII STL",
                    off,
                    format!("facet with {} vertices", corners.len()),
                ));
            }
            if corners.iter().flatten().all(|v| v.is_finite()) {
                triangles.push([0, 1, 2].map(|k| welder.index(corners[k])));
            } else {
                bad += 1;
            }
            in_facet = false;
        } else if tok.eq_ignore_ascii_case(b"outer")
            || tok.eq_ignore_ascii_case(b"loop")
            || tok.eq_ignore_ascii_case(b"endloop")
        {
        } else {
            return Err(MeshError::malformed(
                "ASCII STL",
                off,
                format!(
                    "unexpected token {:?}",
                    String::from_utf8_lossy(&tok[..tok.len().min(32)])
                ),
            ));
        }
    }
    if in_facet {
        return Err(MeshError::Truncated {
            what: "ASCII STL facet",
            offset: data.len(),
            needed: 1,
            available: 0,
        });
    }
    if triangles.is_empty() {
        return Err(if bad > 0 {
            MeshError::malformed(
                "ASCII STL",
                0,
                "every facet has a non-finite vertex coordinate",
            )
        } else {
            MeshError::Empty { format: "STL" }
        });
    }
    if bad > 0 {
        notes.push(ImportNote::BadTrianglesSkipped { count: bad });
    }
    Ok(Mesh {
        positions: welder.into_positions(),
        triangles,
    })
}

/// A decimal number as [`parse_f32`] reads it, `nan` and infinities
/// included (rounded to `f32`, so a huge value becomes infinite).
fn parse_number(t: &[u8]) -> Option<f32> {
    let v: f64 = std::str::from_utf8(t).ok()?.parse().ok()?;
    Some(v as f32)
}

/// Parse a finite decimal number the way JavaScript's `parseFloat` + `Float32Array`
/// does (f64 first, then rounded to f32).
pub(crate) fn parse_f32(t: &[u8]) -> Option<f32> {
    let s = std::str::from_utf8(t).ok()?;
    let v: f64 = s.parse().ok()?;
    let f = v as f32;
    f.is_finite().then_some(f)
}

/// Whitespace tokenizer over bytes that reports offsets.
pub(crate) struct Tokens<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Tokens<'a> {
    pub(crate) fn next(&mut self) -> Option<(usize, &'a [u8])> {
        let d = self.data;
        while self.pos < d.len() && d[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        if self.pos >= d.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < d.len() && !d[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        Some((start, &d[start..self.pos]))
    }
    pub(crate) fn skip_line(&mut self) {
        while self.pos < self.data.len() && self.data[self.pos] != b'\n' {
            self.pos += 1;
        }
    }
}

/// Serialise as binary STL. Face normals are computed from the winding.
pub fn stl_binary_bytes(mesh: &Mesh) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(HEADER + 4 + RECORD * mesh.triangles.len());
    write_stl_binary(mesh, &mut out)?;
    Ok(out)
}

/// Write a binary STL to `w`.
pub fn write_stl_binary<W: Write>(mesh: &Mesh, w: &mut W) -> Result<()> {
    let count = u32::try_from(mesh.triangles.len()).map_err(|_| MeshError::TooLarge {
        what: "STL triangle count",
        claimed: mesh.triangles.len() as u64,
        limit: u32::MAX as u64,
    })?;
    let io = |e: std::io::Error| MeshError::Io {
        path: "<stl writer>".into(),
        detail: e.to_string(),
    };
    let mut header = [b' '; HEADER];
    let tag = b"binary STL written by OffGrid Slicer";
    header[..tag.len()].copy_from_slice(tag);
    let mut buf = Vec::with_capacity(HEADER + 4 + RECORD * 4096.min(mesh.triangles.len()));
    buf.extend_from_slice(&header);
    buf.extend_from_slice(&count.to_le_bytes());
    let n = mesh.positions.len();
    for (t, tri) in mesh.triangles.iter().enumerate() {
        if tri.iter().any(|&i| i as usize >= n) {
            return Err(MeshError::malformed(
                "mesh",
                t,
                "triangle index out of range",
            ));
        }
        let normal = mesh.face_normal(t).to_f32();
        for v in normal {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        for &i in tri {
            for v in mesh.positions[i as usize] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        buf.extend_from_slice(&[0, 0]);
        if buf.len() >= 1 << 20 {
            w.write_all(&buf).map_err(io)?;
            buf.clear();
        }
    }
    w.write_all(&buf).map_err(io)
}

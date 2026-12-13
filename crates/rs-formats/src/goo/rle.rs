//! GOO layer-image run-length codec (used by GOO V3).
//!
//! A layer image is a full-screen 8-bit greyscale raster, scanned as one
//! continuous run list in row-major order (rows top-down). The encoded layer is
//! `0x55`, a sequence of chunks, then a checksum byte equal to the bitwise NOT
//! of the low byte of the sum of all chunk bytes.
//!
//! Chunk header, bits 7–6 select the kind:
//! * `00` run of black (0x00), `11` run of white (0xFF), `01` run of a grey
//!   value: bits 5–4 = number `L` of extra length bytes (0–3), bits 3–0 = low
//!   4 bits of the run length; for grey runs the grey value byte comes next;
//!   then `L` bytes holding `length >> 4` big-endian. `L` is always minimal.
//! * `10` difference from the previous run's value: bits 3–0 = |Δ| (1–15),
//!   bit 5 set when Δ is negative, bit 4 set when a 1-byte run length (2–255)
//!   follows; otherwise the run is 1 pixel.
//!
//! A grey run is written as a difference chunk when it is at most 255 pixels
//! long and its value differs from the previous run's value by at most 15 as
//! plain integers (so 0 → 243 is a +243 step and gets a grey chunk, never a
//! −13 that only works if the reader wraps around 256). The first run never
//! uses a difference chunk. The "PRZ" variant never uses difference chunks.
//! The decoder still accepts wrapped differences written by other software.

/// First byte of every encoded layer.
pub const LAYER_MAGIC: u8 = 0x55;
/// Longest run one chunk can describe (28 bits).
pub const MAX_RUN: u32 = 0x0FFF_FFFF;

/// Options for the encoder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EncodeOptions {
    /// Phrozen PRZ variant: never emit difference chunks.
    pub no_diff_chunks: bool,
}

/// Result of encoding one layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedLayer {
    pub data: Vec<u8>,
    /// Pixels with a non-zero value (grey counts as lit).
    pub lit_pixels: u64,
}

/// Encode a full-screen raster (row-major, rows top-down).
pub fn encode(raster: &[u8], options: EncodeOptions) -> EncodedLayer {
    let mut out = Vec::with_capacity(64);
    out.push(LAYER_MAGIC);
    let mut lit = 0u64;
    let mut prev: Option<u8> = None;
    let mut i = 0usize;
    while i < raster.len() {
        let v = raster[i];
        let mut j = i + 1;
        while j < raster.len() && raster[j] == v {
            j += 1;
        }
        let n = (j - i) as u64;
        if v != 0 {
            lit += n;
        }
        write_run(&mut out, n, v, prev, options);
        prev = Some(v);
        i = j;
    }
    let sum = out[1..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    out.push(!sum);
    EncodedLayer {
        data: out,
        lit_pixels: lit,
    }
}

fn write_run(out: &mut Vec<u8>, mut n: u64, v: u8, prev: Option<u8>, options: EncodeOptions) {
    match v {
        0x00 | 0xFF => {
            let kind = if v == 0 { 0x00 } else { 0xC0 };
            while n > 0 {
                let k = n.min(u64::from(MAX_RUN)) as u32;
                write_length_chunk(out, kind, None, k);
                n -= u64::from(k);
            }
        }
        _ if options.no_diff_chunks => {
            while n > 0 {
                let k = n.min(u64::from(MAX_RUN)) as u32;
                write_length_chunk(out, 0x40, Some(v), k);
                n -= u64::from(k);
            }
        }
        _ => {
            // Plain integer step from the previous run's value; a step that
            // only fits after wrapping around 256 is not a difference.
            let diff = prev.map(|p| i16::from(v) - i16::from(p));
            let first = n.min(u64::from(MAX_RUN)) as u32;
            match diff {
                Some(d) if n <= 255 && d != 0 && (-15..=15).contains(&d) => {
                    write_diff_chunk(out, d, first)
                }
                _ => write_length_chunk(out, 0x40, Some(v), first),
            }
            // Remainders only exist for runs longer than 2^28 − 1 pixels; the
            // value is then unchanged (Δ = 0) so they are grey chunks.
            let mut rest = n - u64::from(first);
            while rest > 0 {
                let k = rest.min(u64::from(MAX_RUN)) as u32;
                write_length_chunk(out, 0x40, Some(v), k);
                rest -= u64::from(k);
            }
        }
    }
}

fn write_length_chunk(out: &mut Vec<u8>, kind: u8, grey: Option<u8>, n: u32) {
    debug_assert!((1..=MAX_RUN).contains(&n));
    let extra: usize = match n {
        0..=0xF => 0,
        0x10..=0xFFF => 1,
        0x1000..=0xF_FFFF => 2,
        _ => 3,
    };
    // Header, grey value, then the extra length bytes big-endian: built in
    // one word and copied whole, the unused tail cut off again.
    let mut chunk = [0u8; 8];
    chunk[0] = kind | ((extra as u8) << 4) | (n & 0xF) as u8;
    let mut k = 1;
    if let Some(g) = grey {
        chunk[1] = g;
        k = 2;
    }
    let high = (n >> 4).to_be_bytes();
    chunk[k..k + 3].copy_from_slice(&high[1..]);
    chunk.copy_within(k + 3 - extra..k + 3, k);
    let len = out.len();
    out.extend_from_slice(&chunk);
    out.truncate(len + k + extra);
}

fn write_diff_chunk(out: &mut Vec<u8>, d: i16, n: u32) {
    debug_assert!((1..=255).contains(&n));
    debug_assert!(d != 0 && (-15..=15).contains(&d));
    let mut header = 0x80 | d.unsigned_abs() as u8;
    if d < 0 {
        header |= 0x20;
    }
    if n >= 2 {
        out.push(header | 0x10);
        out.push(n as u8);
    } else {
        out.push(header);
    }
}

/// Error from decoding a layer image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    Empty,
    BadMagic(u8),
    BadChecksum {
        stored: u8,
        computed: u8,
    },
    /// A chunk runs past the end of the data.
    TruncatedChunk {
        at: usize,
    },
    /// A difference chunk with no previous run, or with Δ = 0.
    BadDiffChunk {
        at: usize,
    },
    /// The runs do not cover exactly the expected number of pixels.
    PixelCount {
        expected: u64,
        found: u64,
    },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "empty layer data"),
            Self::BadMagic(b) => write!(f, "layer data starts with {b:#04x}, expected 0x55"),
            Self::BadChecksum { stored, computed } => {
                write!(f, "checksum {stored:#04x}, computed {computed:#04x}")
            }
            Self::TruncatedChunk { at } => write!(f, "chunk at byte {at} runs past the end"),
            Self::BadDiffChunk { at } => write!(f, "invalid difference chunk at byte {at}"),
            Self::PixelCount { expected, found } => {
                write!(f, "runs cover {found} pixels, expected {expected}")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// One decoded run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub value: u8,
    pub length: u32,
}

/// Check framing and checksum, then decode into runs (without expanding).
pub fn decode_runs(data: &[u8]) -> Result<Vec<Run>, DecodeError> {
    let (&magic, rest) = data.split_first().ok_or(DecodeError::Empty)?;
    if magic != LAYER_MAGIC {
        return Err(DecodeError::BadMagic(magic));
    }
    let (&stored, body) = rest
        .split_last()
        .ok_or(DecodeError::TruncatedChunk { at: 1 })?;
    let computed = !body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if stored != computed {
        return Err(DecodeError::BadChecksum { stored, computed });
    }
    let mut runs = Vec::new();
    let mut prev: Option<u8> = None;
    let mut i = 0usize;
    let need = |i: usize, n: usize| {
        if i + n <= body.len() {
            Ok(())
        } else {
            Err(DecodeError::TruncatedChunk { at: i + 1 })
        }
    };
    while i < body.len() {
        let at = i;
        let h = body[i];
        i += 1;
        let (value, length) = match h >> 6 {
            0b10 => {
                let mag = h & 0x0F;
                let p = prev.ok_or(DecodeError::BadDiffChunk { at: at + 1 })?;
                if mag == 0 {
                    return Err(DecodeError::BadDiffChunk { at: at + 1 });
                }
                let value = if h & 0x20 != 0 {
                    p.wrapping_sub(mag)
                } else {
                    p.wrapping_add(mag)
                };
                let length = if h & 0x10 != 0 {
                    need(i, 1)?;
                    i += 1;
                    u32::from(body[i - 1])
                } else {
                    1
                };
                (value, length)
            }
            kind => {
                let value = match kind {
                    0b00 => 0x00,
                    0b11 => 0xFF,
                    _ => {
                        need(i, 1)?;
                        i += 1;
                        body[i - 1]
                    }
                };
                let extra = usize::from((h >> 4) & 0x3);
                need(i, extra)?;
                let mut high = 0u32;
                for &b in &body[i..i + extra] {
                    high = (high << 8) | u32::from(b);
                }
                i += extra;
                (value, (high << 4) | u32::from(h & 0xF))
            }
        };
        runs.push(Run { value, length });
        prev = Some(value);
    }
    Ok(runs)
}

/// Decode a layer into a raster of `pixel_count` bytes.
pub fn decode(data: &[u8], pixel_count: usize) -> Result<Vec<u8>, DecodeError> {
    let runs = decode_runs(data)?;
    let total: u64 = runs.iter().map(|r| u64::from(r.length)).sum();
    if total != pixel_count as u64 {
        return Err(DecodeError::PixelCount {
            expected: pixel_count as u64,
            found: total,
        });
    }
    let mut raster = Vec::with_capacity(pixel_count);
    for r in runs {
        raster.resize(raster.len() + r.length as usize, r.value);
    }
    Ok(raster)
}

/// Re-encode from runs without expanding to a raster (fast round-trip check).
/// Adjacent runs of the same value are merged first, as the encoder would see them.
pub fn encode_runs(runs: &[Run], options: EncodeOptions) -> EncodedLayer {
    encode_pairs(
        runs.iter().map(|r| (r.value, u64::from(r.length))),
        runs.len(),
        options,
    )
}

/// [`encode_runs`] from `(value, length)` pairs of any length (about
/// `count` of them), with nothing in between.
pub fn encode_pairs(
    runs: impl IntoIterator<Item = (u8, u64)>,
    count: usize,
    options: EncodeOptions,
) -> EncodedLayer {
    // Most runs take one or two bytes.
    let mut out = Vec::with_capacity(2 * count + 2);
    out.push(LAYER_MAGIC);
    let mut lit = 0u64;
    let mut prev: Option<u8> = None;
    // Empty runs say nothing; skipped first so they cannot keep apart two
    // runs of one value.
    let mut iter = runs.into_iter().filter(|r| r.1 > 0).peekable();
    while let Some((value, mut n)) = iter.next() {
        while let Some(next) = iter.peek() {
            if next.0 != value {
                break;
            }
            n += next.1;
            iter.next();
        }
        if value != 0 {
            lit += n;
        }
        write_run(&mut out, n, value, prev, options);
        prev = Some(value);
    }
    let sum = out[1..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    out.push(!sum);
    EncodedLayer {
        data: out,
        lit_pixels: lit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 11520;
    const H: usize = 5120;

    #[test]
    fn empty_runs_do_not_split_runs_of_one_value() {
        let run = |value, length| Run { value, length };
        let split = encode_runs(
            &[run(255, 10), run(0, 0), run(255, 5), run(0, 20)],
            EncodeOptions::default(),
        );
        let whole = encode_runs(&[run(255, 15), run(0, 20)], EncodeOptions::default());
        assert_eq!(split.data, whole.data);
        assert_eq!(split.lit_pixels, 15);
    }

    #[test]
    fn empty_saturn_4_ultra_layer() {
        // An all-black 11520×5120 layer encodes as `55 30 38 40 00 57`.
        let enc = encode(&vec![0u8; W * H], EncodeOptions::default());
        assert_eq!(enc.data, [0x55, 0x30, 0x38, 0x40, 0x00, 0x57]);
        assert_eq!(enc.lit_pixels, 0);
        assert_eq!(decode(&enc.data, W * H).unwrap().len(), W * H);
    }

    #[test]
    fn length_bytes_are_minimal_and_big_endian() {
        let mut r = vec![0xFFu8; 0x12345];
        r.extend(std::iter::repeat_n(0u8, 15));
        let enc = encode(&r, EncodeOptions::default());
        // 0x12345: L=2, low nibble 5, high = 0x1234 → C0|20|5, 12, 34; then 15 black: 0F.
        assert_eq!(&enc.data[1..enc.data.len() - 1], &[0xE5, 0x12, 0x34, 0x0F]);
    }

    #[test]
    fn grey_and_diff_chunks() {
        // black×3, grey 100×20 (first grey after black: |Δ|=100 → grey chunk),
        // grey 110×1 (Δ=+10 → diff, 1 px), grey 105×300 (Δ=−5 but >255 px → grey chunk),
        // grey 95×2 (Δ=−10 → diff with length byte).
        let mut r = vec![0u8; 3];
        r.extend(std::iter::repeat_n(100u8, 20));
        r.push(110);
        r.extend(std::iter::repeat_n(105u8, 300));
        r.extend(std::iter::repeat_n(95u8, 2));
        let enc = encode(&r, EncodeOptions::default());
        let body = &enc.data[1..enc.data.len() - 1];
        assert_eq!(
            body,
            &[0x03, 0x54, 100, 0x01, 0x8A, 0x5C, 105, 0x12, 0xBA, 0x02]
        );
        assert_eq!(enc.lit_pixels, 323);
        assert_eq!(decode(&enc.data, r.len()).unwrap(), r);
    }

    #[test]
    fn diff_chunks_never_wrap_around_256() {
        // 250 → 5 and 5 → 250 are far apart as integers: grey chunks, not ±11.
        let r = [250u8, 5u8, 250u8];
        let enc = encode(&r, EncodeOptions::default());
        assert_eq!(
            &enc.data[1..enc.data.len() - 1],
            &[0x41, 250, 0x41, 5, 0x41, 250]
        );
        assert_eq!(decode(&enc.data, 3).unwrap(), r);
        // Black → 243 (the edge of an anti-aliased part) is a +243 step.
        let r = [0u8, 0, 243, 255, 250];
        let enc = encode(&r, EncodeOptions::default());
        assert_eq!(
            &enc.data[1..enc.data.len() - 1],
            &[0x02, 0x41, 243, 0xC1, 0xA5]
        );
        assert_eq!(decode(&enc.data, r.len()).unwrap(), r);
    }

    #[test]
    fn every_diff_chunk_is_a_plain_step() {
        // Every pair of different values, one pixel each: when the second
        // run is written as a one-byte difference chunk, the step it holds
        // must take the first value to the second without wrapping.
        for a in 0..=255u8 {
            for b in (0..=255u8).filter(|&b| b != a) {
                let enc = encode(&[a, b], EncodeOptions::default());
                let body = &enc.data[1..enc.data.len() - 1];
                let first_len = if a == 0 || a == 255 { 1 } else { 2 };
                if body.len() == first_len + 1 && body[first_len] >> 6 == 0b10 {
                    let h = body[first_len];
                    let mag = i16::from(h & 0x0F);
                    let d = if h & 0x20 != 0 { -mag } else { mag };
                    assert_eq!(i16::from(a) + d, i16::from(b), "{a} → {b} written as {d}");
                } else {
                    assert!((i16::from(b) - i16::from(a)).abs() > 15 || b == 0 || b == 255);
                }
                assert_eq!(decode(&enc.data, 2).unwrap(), [a, b]);
            }
        }
    }

    #[test]
    fn decoder_still_reads_wrapped_diffs() {
        // Files written elsewhere may wrap: 250 then Δ +11 means 5.
        let body = [0x41u8, 250, 0x8B];
        let sum = body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        let mut data = vec![LAYER_MAGIC];
        data.extend_from_slice(&body);
        data.push(!sum);
        assert_eq!(decode(&data, 2).unwrap(), [250, 5]);
    }

    #[test]
    fn prz_never_uses_diff_chunks() {
        let r = [100u8, 101u8];
        let enc = encode(
            &r,
            EncodeOptions {
                no_diff_chunks: true,
            },
        );
        assert_eq!(&enc.data[1..enc.data.len() - 1], &[0x41, 100, 0x41, 101]);
    }

    #[test]
    fn gradient_round_trip_both_variants() {
        let mut r = Vec::new();
        for v in 0..=255u8 {
            r.extend(std::iter::repeat_n(v, 1 + (v as usize % 7)));
        }
        r.extend(std::iter::repeat_n(0xFFu8, 5000));
        for no_diff_chunks in [false, true] {
            let enc = encode(&r, EncodeOptions { no_diff_chunks });
            assert_eq!(decode(&enc.data, r.len()).unwrap(), r);
            let again = encode_runs(
                &decode_runs(&enc.data).unwrap(),
                EncodeOptions { no_diff_chunks },
            );
            assert_eq!(again, enc);
        }
    }

    #[test]
    fn rejects_corruption() {
        let mut enc = encode(&[0u8, 0xFF, 7], EncodeOptions::default()).data;
        let last = enc.len() - 1;
        enc[last] ^= 1;
        assert!(matches!(
            decode(&enc, 3),
            Err(DecodeError::BadChecksum { .. })
        ));
        assert_eq!(decode(&[0x54, 0xFF], 0), Err(DecodeError::BadMagic(0x54)));
        let ok = encode(&[0u8; 10], EncodeOptions::default()).data;
        assert_eq!(
            decode(&ok, 11),
            Err(DecodeError::PixelCount {
                expected: 11,
                found: 10
            })
        );
    }
}

//! Minimal PNG writer: 8-bit grey or RGB, one IDAT, zlib from miniz_oxide.

use miniz_oxide::deflate::compress_to_vec_zlib;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for p in parts {
        for &b in *p {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
}

/// `channels` 1 (grey) or 3 (RGB); `pixels` row by row, top first.
/// `level` is the zlib level (1 fast … 9 small).
fn encode(width: u32, height: u32, channels: u8, pixels: &[u8], level: u8) -> Vec<u8> {
    let row = width as usize * usize::from(channels);
    assert_eq!(pixels.len(), row * height as usize, "pixel count");
    // Each row starts with filter type 0 (none): resin layers are mostly
    // long runs, which deflate handles well unfiltered.
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for r in pixels.chunks_exact(row.max(1)).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(r);
    }
    png_file(width, height, channels, &compress_to_vec_zlib(&raw, level))
}

/// The PNG file around its compressed rows.
fn png_file(width: u32, height: u32, channels: u8, idat: &[u8]) -> Vec<u8> {
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    let colour = if channels == 1 { 0 } else { 2 };
    ihdr.extend_from_slice(&[8, colour, 0, 0, 0]);
    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn encode_grey(width: u32, height: u32, pixels: &[u8], level: u8) -> Vec<u8> {
    encode(width, height, 1, pixels, level)
}

/// An 8-bit grey PNG from runs of equal pixels, row by row. Each row is
/// compressed as it is made, so the image is never laid out in memory.
pub fn encode_grey_runs(
    width: u32,
    height: u32,
    runs: &[crate::goo::rle::Run],
    level: u8,
) -> Vec<u8> {
    use miniz_oxide::deflate::core::{
        CompressorOxide, TDEFLFlush, TDEFLStatus, compress, create_comp_flags_from_zip_params,
    };
    let w = width as usize;
    let mut deflate = CompressorOxide::new(create_comp_flags_from_zip_params(level.into(), 1, 0));
    let mut idat = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut feed = |mut input: &[u8], flush: TDEFLFlush| loop {
        let (status, used, wrote) = compress(&mut deflate, input, &mut buf, flush);
        idat.extend_from_slice(&buf[..wrote]);
        input = &input[used..];
        match status {
            TDEFLStatus::Done => break,
            TDEFLStatus::Okay if input.is_empty() && flush == TDEFLFlush::None => break,
            TDEFLStatus::Okay => {}
            _ => unreachable!("deflate refused its input"),
        }
    };
    // Each row starts with its filter type (0, none), then its pixels.
    let mut row = vec![0u8; w + 1];
    let mut runs = runs.iter().filter(|r| r.length > 0);
    let mut run = runs.next().copied();
    let mut left = run.map_or(0, |r| r.length as usize);
    for _ in 0..height {
        let mut x = 0;
        while x < w {
            let Some(r) = run else { break };
            let k = left.min(w - x);
            row[1 + x..1 + x + k].fill(r.value);
            (x, left) = (x + k, left - k);
            if left == 0 {
                run = runs.next().copied();
                left = run.map_or(0, |r| r.length as usize);
            }
        }
        row[1 + x..].fill(0);
        feed(&row, TDEFLFlush::None);
    }
    feed(&[], TDEFLFlush::Finish);
    png_file(width, height, 1, &idat)
}

pub fn encode_rgb(width: u32, height: u32, pixels: &[u8], level: u8) -> Vec<u8> {
    encode(width, height, 3, pixels, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiny_grey_image_is_a_valid_png() {
        let px = [0u8, 255, 128, 64, 0, 0];
        let png = encode_grey(3, 2, &px, 6);
        assert_eq!(&png[..8], &SIGNATURE);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 3);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 2);
        // The IDAT holds the rows, each after a filter byte.
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let len = u32::from_be_bytes(png[at - 4..at].try_into().unwrap()) as usize;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png[at + 4..at + 4 + len]).unwrap();
        assert_eq!(raw, [0, 0, 255, 128, 0, 64, 0, 0]);
        assert!(png.ends_with(&crc32(&[b"IEND"]).to_be_bytes()));
        // From runs, one reaching over a row end, the same file.
        let runs = [(0, 1), (255, 1), (128, 2), (0, 2)]
            .map(|(value, length)| crate::goo::rle::Run { value, length });
        let png = encode_grey_runs(3, 2, &runs, 6);
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let len = u32::from_be_bytes(png[at - 4..at].try_into().unwrap()) as usize;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png[at + 4..at + 4 + len]).unwrap();
        assert_eq!(raw, [0, 0, 255, 128, 0, 128, 0, 0]);
        assert_eq!(&png[12..16], b"IHDR");
        // The well-known CRC of "IEND".
        assert_eq!(crc32(&[b"IEND"]), 0xAE42_6082);
    }
}

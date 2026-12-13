//! Decoder front: the platform decoder plus the pixel helpers it shares.

use crate::error::{Error, Result};

/// A decoded picture, 8-bit RGBA, rows top to bottom, no padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Output size for a `coded` stream limited to `max_width`: keeps the
/// aspect ratio, rounds to even sizes, never upscales.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn scaled_size(coded: (u32, u32), max_width: Option<u32>) -> (u32, u32) {
    let (w, h) = coded;
    match max_width {
        Some(max) if max > 0 && max < w && h > 0 => {
            let even = |v: u64| (u32::try_from(v).unwrap_or(u32::MAX) & !1).max(2);
            let max = u64::from(max);
            (
                even(max),
                even((u64::from(h) * max + u64::from(w) / 2) / u64::from(w)),
            )
        }
        _ => coded,
    }
}

/// Copy `h` rows of `w` BGRA pixels (rows `stride` bytes apart) into a new
/// tightly packed RGBA image, setting alpha opaque.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn bgra_to_rgba(src: &[u8], w: usize, h: usize, stride: usize) -> DecodedImage {
    let row_bytes = w * 4;
    if row_bytes == 0 || h == 0 || stride == 0 {
        return DecodedImage {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
    }
    let mut rgba = vec![0u8; row_bytes * h];
    for (dst, row) in rgba.chunks_exact_mut(row_bytes).zip(src.chunks(stride)) {
        let (dst, _) = dst.as_chunks_mut::<4>();
        let (src, _) = row[..row_bytes].as_chunks::<4>();
        for (d, s) in dst.iter_mut().zip(src) {
            *d = [s[2], s[1], s[0], 0xff];
        }
    }
    DecodedImage {
        width: u32::try_from(w).unwrap_or(0),
        height: u32::try_from(h).unwrap_or(0),
        rgba,
    }
}

#[cfg(target_os = "macos")]
pub use crate::vt::Decoder;

/// Stand-in on systems without a hardware decoder binding.
#[cfg(not(target_os = "macos"))]
pub struct Decoder;

#[cfg(not(target_os = "macos"))]
impl Decoder {
    pub fn new(_sps: &[u8], _pps: &[u8], _max_width: Option<u32>) -> Result<Self> {
        Err(Error::Unsupported("H.264 decoding (macOS only)"))
    }
    pub fn coded_size(&self) -> (u32, u32) {
        (0, 0)
    }
    pub fn hardware(&self) -> Option<bool> {
        None
    }
    pub fn decode(&mut self, _avcc: &[u8]) -> Result<Option<DecodedImage>> {
        Err(Error::Unsupported("H.264 decoding (macOS only)"))
    }
}

/// Fail early (before turning a camera on) where decoding is unavailable.
pub fn supported() -> Result<()> {
    if cfg!(target_os = "macos") {
        Ok(())
    } else {
        Err(Error::Unsupported("live camera view (macOS only)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_channels_and_drops_row_padding() {
        // 2x2 BGRA with 4 bytes of padding per row.
        let src = [
            1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, //
            7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9,
        ];
        let img = bgra_to_rgba(&src, 2, 2, 12);
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(
            img.rgba,
            [3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
    }

    #[test]
    fn scaling_keeps_aspect_and_never_upscales() {
        assert_eq!(scaled_size((1920, 1080), Some(640)), (640, 360));
        assert_eq!(scaled_size((1280, 720), Some(853)), (852, 480));
        assert_eq!(scaled_size((640, 480), Some(1280)), (640, 480));
        assert_eq!(scaled_size((640, 480), None), (640, 480));
        assert_eq!(scaled_size((640, 480), Some(0)), (640, 480));
    }
}

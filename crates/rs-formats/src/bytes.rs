//! Small helpers for fixed-layout binary records.

use crate::error::{FormatError, Result};

/// Big-endian reader over a byte slice that reports absolute offsets in errors.
pub struct BeReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BeReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(FormatError::Truncated {
                offset: self.pos,
                needed: n,
                available: self.remaining(),
            });
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("length checked"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_be_bytes(self.array()?))
    }

    /// Consume an exact marker.
    pub fn expect(&mut self, marker: &[u8], what: &'static str) -> Result<()> {
        let offset = self.pos;
        let found = self.take(marker.len())?;
        if found != marker {
            return Err(FormatError::BadMarker {
                offset,
                what,
                found: found.to_vec(),
            });
        }
        Ok(())
    }
}

/// Big-endian writer into a growing buffer.
#[derive(Default)]
pub struct BeWriter {
    pub buf: Vec<u8>,
}

impl BeWriter {
    pub fn with_capacity(n: usize) -> Self {
        Self {
            buf: Vec::with_capacity(n),
        }
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_be_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_be_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_be_bytes());
    }
}

/// A fixed-size text field stored exactly as found in the file (so files
/// round-trip byte for byte), with a lossy text view.
#[derive(Clone, PartialEq, Eq)]
pub struct FixedStr<const N: usize>(pub [u8; N]);

impl<const N: usize> FixedStr<N> {
    /// Encode `text`: cut to 32 UTF-16 code
    /// units (or `N`), write as UTF-8 cut to the field at a character, and
    /// zero-fill the rest.
    pub fn from_text(text: &str) -> Self {
        let mut units = 0usize;
        let mut cut = String::new();
        for ch in text.chars() {
            units += ch.len_utf16();
            if units > N {
                break;
            }
            cut.push(ch);
        }
        // Characters beyond one byte can make the text longer in UTF-8
        // than the field: drop whole characters, never part of one.
        while cut.len() > N {
            cut.pop();
        }
        let mut out = [0u8; N];
        out[..cut.len()].copy_from_slice(cut.as_bytes());
        Self(out)
    }

    /// Text up to the first NUL (invalid UTF-8 replaced).
    pub fn text(&self) -> String {
        let end = self.0.iter().position(|&b| b == 0).unwrap_or(N);
        String::from_utf8_lossy(&self.0[..end]).into_owned()
    }
}

impl<const N: usize> std::fmt::Debug for FixedStr<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_str_truncates_and_zero_fills() {
        let s = FixedStr::<8>::from_text("OffGrid Slicer");
        assert_eq!(&s.0, b"OffGrid ");
        let s = FixedStr::<8>::from_text("V3");
        assert_eq!(&s.0, b"V3\0\0\0\0\0\0");
        assert_eq!(s.text(), "V3");
    }

    #[test]
    fn fixed_str_keeps_whole_characters() {
        // 31 ASCII letters and a 3-byte crown: 34 bytes for a 32-byte field.
        let name = format!("{}♕", "a".repeat(31));
        let s = FixedStr::<32>::from_text(&name);
        assert_eq!(s.text(), "a".repeat(31));
        assert_eq!(s.0[31], 0);
    }

    #[test]
    fn reader_reports_truncation_offset() {
        let mut r = BeReader::new(&[1, 2, 3]);
        assert_eq!(r.u16().unwrap(), 0x0102);
        assert_eq!(
            r.u32(),
            Err(FormatError::Truncated {
                offset: 2,
                needed: 4,
                available: 1
            })
        );
    }
}

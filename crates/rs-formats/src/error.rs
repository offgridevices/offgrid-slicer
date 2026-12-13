use std::fmt;

/// Errors from reading or writing printer files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The input ended before a field could be read.
    Truncated {
        offset: usize,
        needed: usize,
        available: usize,
    },
    /// A fixed marker (magic, separator, footer) has an unexpected value.
    BadMarker {
        offset: usize,
        what: &'static str,
        found: Vec<u8>,
    },
    /// A field holds a value this implementation cannot accept.
    BadValue {
        offset: usize,
        what: &'static str,
        detail: String,
    },
    /// A layer image failed to decode.
    Layer { layer: usize, detail: String },
    /// Extra bytes after the end of the file structure.
    TrailingBytes { offset: usize, count: usize },
    /// An I/O error while writing.
    Io(String),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated {
                offset,
                needed,
                available,
            } => {
                write!(
                    f,
                    "file ends early at byte {offset}: needed {needed} bytes, {available} left"
                )
            }
            Self::BadMarker {
                offset,
                what,
                found,
            } => write!(f, "unexpected {what} at byte {offset}: {found:02x?}"),
            Self::BadValue {
                offset,
                what,
                detail,
            } => write!(f, "invalid {what} at byte {offset}: {detail}"),
            Self::Layer { layer, detail } => write!(f, "layer {layer}: {detail}"),
            Self::TrailingBytes { offset, count } => write!(
                f,
                "{count} unexpected bytes after the footer at byte {offset}"
            ),
            Self::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for FormatError {}

impl From<std::io::Error> for FormatError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, FormatError>;

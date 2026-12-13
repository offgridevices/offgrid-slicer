//! Errors from reading, writing and repairing meshes.

use std::fmt;

/// Errors from model import/export. Readers never panic on malformed input;
/// they return one of these instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshError {
    /// Reading or writing a file failed.
    Io { path: String, detail: String },
    /// The file extension and contents match no supported format.
    UnknownFormat { detail: String },
    /// The input ended before a structure could be read.
    Truncated {
        what: &'static str,
        offset: usize,
        needed: usize,
        available: usize,
    },
    /// A structure in the file is invalid.
    Malformed {
        format: &'static str,
        offset: usize,
        detail: String,
    },
    /// A count or size field claims more data than the file can hold
    /// (checked before allocating).
    TooLarge {
        what: &'static str,
        claimed: u64,
        limit: u64,
    },
    /// The file uses a feature this reader deliberately does not support
    /// (for example ZIP64 or encrypted ZIP entries).
    Unsupported {
        format: &'static str,
        detail: String,
    },
    /// A ZIP member was looked up by name and is not present.
    MissingEntry { name: String },
    /// The file parsed but holds no triangles.
    Empty { format: &'static str },
}

impl MeshError {
    pub(crate) fn malformed(
        format: &'static str,
        offset: usize,
        detail: impl Into<String>,
    ) -> Self {
        Self::Malformed {
            format,
            offset,
            detail: detail.into(),
        }
    }
    pub(crate) fn unsupported(format: &'static str, detail: impl Into<String>) -> Self {
        Self::Unsupported {
            format,
            detail: detail.into(),
        }
    }
    pub(crate) fn io(path: &std::path::Path, e: &std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        }
    }
}

impl MeshError {
    /// The full technical account (offsets, counts, the reader's detail),
    /// for logs and agents; [`fmt::Display`] gives a short plain one.
    pub fn technical(&self) -> String {
        match self {
            Self::Io { path, detail } => format!("cannot access {path}: {detail}"),
            Self::UnknownFormat { detail } => format!("unrecognized model format: {detail}"),
            Self::Truncated {
                what,
                offset,
                needed,
                available,
            } => format!(
                "{what} ends early at byte {offset}: needed {needed} bytes, {available} left"
            ),
            Self::Malformed {
                format,
                offset,
                detail,
            } => format!("invalid {format} data at byte {offset}: {detail}"),
            Self::TooLarge {
                what,
                claimed,
                limit,
            } => format!("{what} claims {claimed}, but at most {limit} fit in the file"),
            Self::Unsupported { format, detail } => {
                format!("unsupported {format} feature: {detail}")
            }
            Self::MissingEntry { name } => format!("archive has no member named {name:?}"),
            Self::Empty { format } => format!("{format} file contains no triangles"),
        }
    }
}

/// A short account in plain words of what is wrong with the file (see
/// [`MeshError::technical`] for the detail).
impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { detail, .. } => write!(f, "the file could not be read ({detail})"),
            Self::UnknownFormat { .. } => write!(f, "it is not a 3D model file this app can read"),
            Self::Truncated { .. } | Self::TooLarge { .. } => {
                write!(f, "the file is cut off or damaged")
            }
            Self::Malformed { format, .. } => write!(f, "the {format} file is damaged"),
            Self::Unsupported { format, detail } => {
                write!(
                    f,
                    "it uses a {format} feature this app cannot read: {detail}"
                )
            }
            Self::MissingEntry { name } => write!(f, "{name} is missing from the file"),
            Self::Empty { .. } => write!(f, "the file holds no 3D shape"),
        }
    }
}

impl std::error::Error for MeshError {}

pub type Result<T> = std::result::Result<T, MeshError>;

//! Errors from scene and project handling.

use std::fmt;

use rs_mesh::MeshError;

#[derive(Debug, Clone, PartialEq)]
pub enum SceneError {
    /// File system access failed.
    Io { path: String, detail: String },
    /// A mesh could not be read or written.
    Mesh(MeshError),
    /// The container (project ZIP) is invalid.
    Container {
        format: &'static str,
        detail: String,
    },
    /// JSON is invalid or does not have the expected shape.
    Json { detail: String },
    /// A project or scene file uses an unsupported version or feature.
    Unsupported { detail: String },
    /// A referenced object id does not exist.
    NoSuchObject(u64),
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, detail } => write!(f, "cannot access {path}: {detail}"),
            Self::Mesh(e) => write!(f, "{e}"),
            Self::Container { format, detail } => write!(f, "invalid {format} container: {detail}"),
            Self::Json { detail } => write!(f, "invalid scene JSON: {detail}"),
            Self::Unsupported { detail } => write!(f, "unsupported: {detail}"),
            Self::NoSuchObject(id) => write!(f, "no object with id {id}"),
        }
    }
}

impl std::error::Error for SceneError {}

impl From<MeshError> for SceneError {
    fn from(e: MeshError) -> Self {
        Self::Mesh(e)
    }
}

impl SceneError {
    pub(crate) fn io(path: &std::path::Path, e: &std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        }
    }
}

//! Model import/export: STL, OBJ, 3MF, glTF, and ZIP archives of any of
//! these.

pub mod gltf;
pub mod obj;
pub mod stl;
pub mod threemf;
mod xml;

use std::path::Path;

use crate::error::{MeshError, Result};
use crate::math::Mat4;
use crate::mesh::Mesh;

/// Extensions of the model files people pick to import.
pub const IMPORT_EXTENSIONS: &[&str] = &["stl", "obj", "3mf", "glb", "gltf", "zip"];

/// One object read from a model file. `transform` places `mesh` in the
/// file's world space (identity except for 3MF build items).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedObject {
    pub name: String,
    pub mesh: Mesh,
    pub transform: Mat4,
}

/// Supported model formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat {
    Stl,
    Obj,
    ThreeMf,
    /// glTF 2.0, binary (`.glb`) or text (`.gltf`).
    Gltf,
    /// A ZIP archive of model files (not a 3MF).
    Zip,
}

impl ModelFormat {
    /// Its name, as people know the format (the same in every language).
    pub fn short_name(self) -> &'static str {
        match self {
            Self::Stl => "STL",
            Self::Obj => "OBJ",
            Self::ThreeMf => "3MF",
            Self::Gltf => "glTF",
            Self::Zip => "ZIP",
        }
    }

    /// From a file extension (case-insensitive, without the dot).
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "stl" => Some(Self::Stl),
            "obj" => Some(Self::Obj),
            "3mf" => Some(Self::ThreeMf),
            "glb" | "gltf" => Some(Self::Gltf),
            "zip" => Some(Self::Zip),
            _ => None,
        }
    }
}

/// Something not quite right in a file that its reader read past, for
/// the person importing it to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportNote {
    /// Triangles with a corner that is not a number (NaN or infinite)
    /// were left out.
    BadTrianglesSkipped { count: usize },
    /// A binary STL's triangle count did not match the file: the whole
    /// triangles the file holds were read (fewer than claimed: the file is
    /// cut off).
    TriangleCountMismatch { claimed: u64, read: u64 },
    /// A 3MF's unit is not one of the spec's; read as millimeters.
    UnknownUnit { unit: String },
    /// Support objects in a 3MF were left out.
    SupportsSkipped { count: usize },
    /// The extension names a format the contents are not: read by its
    /// contents.
    ReadByContents {
        extension: String,
        format: ModelFormat,
    },
}

impl std::fmt::Display for ImportNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadTrianglesSkipped { count } => {
                write!(f, "{count} broken triangle(s) were left out")
            }
            Self::TriangleCountMismatch { claimed, read } if read < claimed => write!(
                f,
                "the file is incomplete: {read} of {claimed} triangles were read"
            ),
            Self::TriangleCountMismatch { read, .. } => write!(
                f,
                "the file gives a wrong triangle count; its {read} triangles were read"
            ),
            Self::UnknownUnit { unit } => {
                write!(f, "unknown unit {unit:?}, read as millimeters")
            }
            Self::SupportsSkipped { count } => {
                write!(f, "{count} support object(s) in the file were left out")
            }
            Self::ReadByContents { extension, format } => write!(
                f,
                "it is named .{extension} but holds {}; read as {}",
                format.short_name(),
                format.short_name()
            ),
        }
    }
}

/// A model file as read: its format (as read, which may differ from its
/// extension), its objects and anything its reader noted.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFile {
    pub format: ModelFormat,
    pub objects: Vec<LoadedObject>,
    pub notes: Vec<ImportNote>,
}

/// Guess the format from the contents. ZIP → 3MF when it holds a 3MF
/// model part, else an archive of models; STL is recognized by size
/// formula or `solid … facet`; text with `v`/`f` records → OBJ. Any other
/// file of at least 84 bytes is guessed to be a binary STL.
pub fn sniff_format(data: &[u8]) -> Option<ModelFormat> {
    sniff_format_sure(data).or((data.len() >= 84).then_some(ModelFormat::Stl))
}

/// The format when the contents show it (no guess for unknown data).
fn sniff_format_sure(data: &[u8]) -> Option<ModelFormat> {
    if crate::zip::is_zip(data) {
        let threemf = crate::zip::ZipArchive::parse(data).is_ok_and(|z| {
            z.entries()
                .iter()
                .any(|e| e.name.to_ascii_lowercase().ends_with(".model"))
        });
        return Some(if threemf {
            ModelFormat::ThreeMf
        } else {
            ModelFormat::Zip
        });
    }
    if gltf::is_glb(data) {
        return Some(ModelFormat::Gltf);
    }
    if data.len() >= 84 {
        let n = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as u64;
        if 84 + 50 * n == data.len() as u64 {
            return Some(ModelFormat::Stl);
        }
    }
    if let Some(stl::StlKind::Ascii) = stl::detect_stl(data) {
        return Some(ModelFormat::Stl);
    }
    let head = &data[..data.len().min(64 * 1024)];
    let head = head.strip_prefix(BOM).unwrap_or(head);
    let text = head.iter().all(|&b| b != 0);
    let has = |kw: &[u8]| {
        head.split(|&b| b == b'\n' || b == b'\r')
            .any(|l| l.trim_ascii_start().starts_with(kw))
    };
    (text && has(b"v ") && has(b"f ")).then_some(ModelFormat::Obj)
}

/// The UTF-8 byte-order mark some Windows tools put before text.
pub(crate) const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Read a model from memory. The extension hint wins when given and known;
/// otherwise the contents are sniffed. `name` names single-object results.
pub fn load_model_bytes(
    data: &[u8],
    ext_hint: Option<&str>,
    name: &str,
) -> Result<Vec<LoadedObject>> {
    read_model_bytes(data, ext_hint, name).map(|f| f.objects)
}

/// As [`load_model_bytes`], with the format read and the reader's notes.
pub fn read_model_bytes(data: &[u8], ext_hint: Option<&str>, name: &str) -> Result<ModelFile> {
    read_model_bytes_in(data, ext_hint, name, None)
}

/// As [`read_model_bytes`]; `dir` is the file's folder, for a `.gltf`
/// whose buffers are files beside it. A file the extension's reader
/// refuses is read by its contents when they show another format (an OBJ
/// saved as `.stl`, say), with a note.
fn read_model_bytes_in(
    data: &[u8],
    ext_hint: Option<&str>,
    name: &str,
    dir: Option<&Path>,
) -> Result<ModelFile> {
    let by_ext = ext_hint.and_then(ModelFormat::from_extension);
    let Some(format) = by_ext.or_else(|| sniff_format(data)) else {
        return Err(MeshError::UnknownFormat {
            detail: format!("{name}: no known extension and unrecognized contents"),
        });
    };
    let mut notes = Vec::new();
    match read_as(format, data, name, dir, &mut notes) {
        Ok(objects) => Ok(ModelFile {
            format,
            objects,
            notes,
        }),
        Err(e) => {
            let Some(other) = by_ext.and(sniff_format_sure(data)).filter(|f| *f != format) else {
                return Err(e);
            };
            let mut notes = vec![ImportNote::ReadByContents {
                extension: ext_hint.unwrap_or_default().to_ascii_lowercase(),
                format: other,
            }];
            let objects = read_as(other, data, name, dir, &mut notes).map_err(|_| e)?;
            Ok(ModelFile {
                format: other,
                objects,
                notes,
            })
        }
    }
}

fn read_as(
    format: ModelFormat,
    data: &[u8],
    name: &str,
    dir: Option<&Path>,
    notes: &mut Vec<ImportNote>,
) -> Result<Vec<LoadedObject>> {
    let single = |mesh: Mesh| {
        vec![LoadedObject {
            name: name.to_string(),
            mesh,
            transform: Mat4::IDENTITY,
        }]
    };
    match format {
        ModelFormat::Stl => stl::read_stl_noted(data, notes).map(single),
        ModelFormat::Obj => obj::read_obj(data, name),
        ModelFormat::ThreeMf => threemf::read_3mf_noted(data, notes),
        ModelFormat::Gltf => gltf::read_gltf(data, dir, name),
        ModelFormat::Zip => read_zip(data, notes),
    }
}

/// Every model file in a ZIP archive (archives inside it are skipped), each
/// named after its file. Fails only when none could be read.
fn read_zip(data: &[u8], notes: &mut Vec<ImportNote>) -> Result<Vec<LoadedObject>> {
    let zip = crate::zip::ZipArchive::parse(data)?;
    let mut out = Vec::new();
    let mut failed = Vec::new();
    for e in zip.entries().iter().filter(|e| !e.is_dir()) {
        let path = Path::new(&e.name);
        let Some(ext) = path.extension().and_then(|x| x.to_str()) else {
            continue;
        };
        if matches!(
            ModelFormat::from_extension(ext),
            None | Some(ModelFormat::Zip)
        ) {
            continue;
        }
        // macOS's resource-fork copies are not models.
        if e.name.starts_with("__MACOSX/") {
            continue;
        }
        let stem = path
            .file_stem()
            .map_or_else(|| "model".into(), |s| s.to_string_lossy().into_owned());
        match zip
            .read_entry(e)
            .and_then(|bytes| read_model_bytes(&bytes, Some(ext), &stem))
        {
            Ok(file) => {
                out.extend(file.objects);
                notes.extend(file.notes);
            }
            Err(err) => failed.push(format!("{}: {}", e.name, err.technical())),
        }
    }
    if out.is_empty() {
        return Err(MeshError::UnknownFormat {
            detail: if failed.is_empty() {
                "the archive holds no model files".into()
            } else {
                failed.join("; ")
            },
        });
    }
    Ok(out)
}

/// Read a model file, dispatching by extension and falling back to content
/// sniffing for unknown extensions.
pub fn load_model(path: impl AsRef<Path>) -> Result<Vec<LoadedObject>> {
    read_model(path).map(|f| f.objects)
}

/// As [`load_model`], with the format read and the reader's notes.
pub fn read_model(path: impl AsRef<Path>) -> Result<ModelFile> {
    let path = path.as_ref();
    let data = std::fs::read(path).map_err(|e| MeshError::io(path, &e))?;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "model".into());
    let ext = path.extension().and_then(|e| e.to_str());
    read_model_bytes_in(&data, ext, &name, path.parent())
}

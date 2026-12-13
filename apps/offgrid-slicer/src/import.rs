//! Model files onto the plate: what each file gives, and what went wrong,
//! in plain words.
//!
//! An OBJ is one model (one object for the file). The parts of a 3MF or
//! glTF keep where the file puts them (each placed by its build item's
//! matrix). Other files (an STL, a ZIP of separate files) give models that
//! are placed one by one. Import, Reload and lite projects all read files
//! through [`read_file`], so a model is found again as it was imported.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rs_mesh::{ImportNote, Mat4, Mesh, MeshError, ModelFormat};

use crate::i18n::{tr, trf};

/// A model read from a file, ready to go on the plate.
pub struct Imported {
    /// Its name in the file (the plate may number it).
    pub name: String,
    /// Which of the file's models of that name it is, from 0 (a file may
    /// hold several of one name).
    pub nth: usize,
    pub mesh: Mesh,
}

/// What one file gives.
pub struct ImportedFile {
    pub path: PathBuf,
    pub models: Vec<Imported>,
    /// The models are the parts of one assembly: they keep the layout the
    /// file gives them.
    pub assembled: bool,
    pub notes: Vec<ImportNote>,
}

/// Files read in the background: those read, in order, and those that
/// could not be.
#[derive(Default)]
pub struct Batch {
    pub files: Vec<ImportedFile>,
    pub failed: Vec<(PathBuf, MeshError)>,
    /// Cancel was pressed: nothing of it goes on the plate.
    pub cancelled: bool,
}

/// Read every file of `paths`; one that fails does not stop the others.
pub fn read_files(
    paths: &[PathBuf],
    repair: Option<&rs_mesh::repair::RepairOptions>,
    ctl: &crate::jobs::JobCtl,
) -> Batch {
    let mut batch = Batch::default();
    for (i, path) in paths.iter().enumerate() {
        if ctl.cancel_flag().load(std::sync::atomic::Ordering::Relaxed) {
            batch.cancelled = true;
            break;
        }
        match read_file(path, repair) {
            Ok(f) => batch.files.push(f),
            Err(e) => batch.failed.push((path.clone(), e)),
        }
        ctl.set_progress((i + 1) as f64 / paths.len() as f64);
    }
    batch
}

/// What happened to each file imported lately, newest last, for agents
/// (`open_files` reports the files since it was called).
#[derive(Default)]
pub struct Outcomes {
    /// Files noted so far, ever: the number of the next one.
    pub count: u64,
    pub list: std::collections::VecDeque<Outcome>,
}

/// What happened to one file.
pub struct Outcome {
    /// Its number in [`Outcomes`].
    pub seq: u64,
    pub path: PathBuf,
    /// Why it could not be opened: in plain words, and in detail.
    pub failed: Option<(String, String)>,
    /// What its reader read past, in plain words.
    pub notes: Vec<String>,
}

/// Outcomes kept at most.
const KEEP: usize = 500;

impl Outcomes {
    pub fn read(&mut self, path: &Path, notes: Vec<String>) {
        self.push(path, None, notes);
    }

    pub fn failed(&mut self, path: &Path, text: &str, detail: &str) {
        self.push(path, Some((text.into(), detail.into())), Vec::new());
    }

    fn push(&mut self, path: &Path, failed: Option<(String, String)>, notes: Vec<String>) {
        self.list.push_back(Outcome {
            seq: self.count,
            path: path.to_path_buf(),
            failed,
            notes,
        });
        self.count += 1;
        while self.list.len() > KEEP {
            self.list.pop_front();
        }
    }

    /// The outcomes from number `from` on.
    pub fn since(&self, from: u64) -> impl Iterator<Item = &Outcome> {
        self.list.iter().filter(move |o| o.seq >= from)
    }
}

/// The models the file at `path` gives the plate, each placed as the file
/// places it and repaired with `repair`.
pub fn read_file(
    path: &Path,
    repair: Option<&rs_mesh::repair::RepairOptions>,
) -> Result<ImportedFile, MeshError> {
    let file = rs_mesh::read_model(path)?;
    let mut placed: Vec<(String, Mesh)> = file
        .objects
        .into_iter()
        .map(|o| {
            let mesh = if o.transform == Mat4::IDENTITY {
                o.mesh
            } else {
                o.mesh.transformed(&o.transform)
            };
            (o.name, mesh)
        })
        .collect();
    if file.format == ModelFormat::Obj && placed.len() > 1 {
        let mut whole = Mesh::default();
        for (_, m) in &placed {
            whole.append(m);
        }
        let name = path
            .file_stem()
            .map_or_else(|| "model".into(), |s| s.to_string_lossy().into_owned());
        placed = vec![(name, whole)];
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let models: Vec<Imported> = placed
        .into_iter()
        .map(|(name, mut mesh)| {
            if let Some(options) = repair {
                let (fixed, r) = rs_mesh::repair::repair(&mesh, options);
                if crate::model_ops::repair_changed(&r) {
                    mesh = fixed;
                }
            }
            let n = seen.entry(name.clone()).or_default();
            let nth = *n;
            *n += 1;
            Imported { name, nth, mesh }
        })
        .collect();
    Ok(ImportedFile {
        path: path.to_path_buf(),
        assembled: matches!(file.format, ModelFormat::ThreeMf | ModelFormat::Gltf)
            && models.len() > 1,
        models,
        notes: file.notes,
    })
}

/// The file's name, as people see it.
pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |f| f.to_string_lossy().into_owned(),
    )
}

/// What is wrong with a model file, in plain words in the language in use.
pub fn reason(e: &MeshError) -> String {
    match e {
        MeshError::Io { .. } => tr("the file could not be read").into(),
        MeshError::UnknownFormat { .. } => tr("it is not a 3D model file this app can read").into(),
        MeshError::Truncated { .. } | MeshError::TooLarge { .. } => {
            tr("the file is cut off or damaged").into()
        }
        MeshError::Malformed { format, .. } => trf("the {} file is damaged", &[format]),
        MeshError::Unsupported { format, detail } => trf(
            "it uses a {} feature this app cannot read ({})",
            &[format, detail],
        ),
        MeshError::MissingEntry { name } => trf("{} is missing from the file", &[name]),
        MeshError::Empty { .. } => tr("the file holds no 3D shape").into(),
    }
}

/// "part.stl could not be opened: …", in the language in use.
pub fn failure_text(path: &Path, e: &MeshError) -> String {
    trf(
        "{} could not be opened: {}",
        &[&file_name(path), &reason(e)],
    )
}

/// A reader's note, in plain words in the language in use.
pub fn note_text(n: &ImportNote) -> String {
    match n {
        ImportNote::BadTrianglesSkipped { count } => {
            trf("{} broken triangle(s) were left out", &[count])
        }
        ImportNote::TriangleCountMismatch { claimed, read } if read < claimed => trf(
            "the file is incomplete: {} of {} triangles were read",
            &[read, claimed],
        ),
        ImportNote::TriangleCountMismatch { read, .. } => trf(
            "the file gives a wrong triangle count; its {} triangles were read",
            &[read],
        ),
        ImportNote::UnknownUnit { unit } => {
            trf("unknown unit \"{}\", read as millimeters", &[unit])
        }
        ImportNote::SupportsSkipped { count } => {
            trf("{} support object(s) in the file were left out", &[count])
        }
        ImportNote::ReadByContents { extension, format } => trf(
            "it is named .{} but holds {}, and was read as {}",
            &[extension, &format.short_name(), &format.short_name()],
        ),
    }
}

/// Whether a note means the model may be missing pieces.
pub fn note_loses_shape(n: &ImportNote) -> bool {
    match n {
        ImportNote::BadTrianglesSkipped { .. } => true,
        ImportNote::TriangleCountMismatch { claimed, read } => read < claimed,
        _ => false,
    }
}

/// Why a project could not be opened, in plain words in the language in
/// use; the technical detail goes to the log (and so into the problem
/// report an AI assistant can read).
pub fn project_failure_text(path: &Path, e: &rs_scene::SceneError) -> String {
    use rs_scene::SceneError;
    let technical = match e {
        SceneError::Mesh(m) => m.technical(),
        other => other.to_string(),
    };
    log::warn!("could not open {}: {technical}", path.display());
    let why = match e {
        SceneError::Io { .. } => tr("the file could not be read").into(),
        SceneError::Mesh(m @ (MeshError::Io { .. } | MeshError::Unsupported { .. })) => reason(m),
        // Already written for people (a lite project's missing file).
        SceneError::Unsupported { detail } => detail.clone(),
        SceneError::Mesh(_)
        | SceneError::Container { .. }
        | SceneError::Json { .. }
        | SceneError::NoSuchObject(_) => tr("the project file is damaged or incomplete").into(),
    };
    trf("{} could not be opened: {}", &[&file_name(path), &why])
}

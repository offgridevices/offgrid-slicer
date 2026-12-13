//! The scene: objects on the build plate, supports, and printer/resin choice.
//!
//! Project files (`.rsproj`) are ZIP archives holding `scene.json` and one
//! binary STL per distinct mesh under `meshes/<md5>.stl`. Meshes are
//! re-welded bit-exactly on load (same topology; vertex numbering may
//! differ from the saved mesh if it was not produced by welding).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use rs_mesh::io::stl::{read_stl_binary, stl_binary_bytes};
use rs_mesh::zip::{ZipArchive, ZipWriter};
use rs_mesh::{Aabb, LoadedObject, Mat4, Mesh, load_model};
use serde::{Deserialize, Serialize};

use crate::error::SceneError;
use crate::hollow::{HollowBlocker, HollowRecipe};
use crate::shape::ShapeRecipe;
use crate::support::{FoundationSettings, ParametricSupport};
use rs_core::hash::{hex, md5};

/// Project format identifier and version written to `scene.json`.
pub const PROJECT_FORMAT: &str = "offgrid-slicer-project";
/// The identifier projects carried before the app was renamed (Resin
/// Slicer); they open as before.
pub const OLD_PROJECT_FORMAT: &str = "resin-slicer-project";
pub const PROJECT_VERSION: u32 = 1;

/// What an object is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    #[default]
    Model,
    /// Subtracted from models (drain hole / boolean cut).
    Hole,
    /// A support baked to a mesh.
    Support,
    Raft,
}

/// One object on the plate.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneObject {
    pub id: u64,
    pub name: String,
    pub kind: ObjectKind,
    /// Geometry in the object's own coordinates; shared between duplicates.
    pub mesh: Arc<Mesh>,
    /// Object → world (mm, plate centre = origin, Z up).
    pub transform: Mat4,
    /// Cavity surface of a hollowed model, in the same coordinates as `mesh`.
    pub hollow_inner: Option<Arc<Mesh>>,
    /// How the cavity was made (with `hollow_inner`).
    pub hollow_recipe: Option<HollowRecipe>,
    /// Regions the model's hollowing keeps solid.
    pub hollow_blockers: Vec<HollowBlocker>,
    /// The settings' interior effect (dimmed or hollowed inside while
    /// slicing) applies to it; off keeps it solid (per-model "2D
    /// hollowing").
    pub interior: bool,
    pub visible: bool,
    /// The user's note on the object (empty for none).
    pub note: String,
    /// How it was made, when it was made with Add shape or text.
    pub shape: Option<ShapeRecipe>,
}

impl SceneObject {
    /// Re-express the hollowing in new own coordinates, after the mesh was
    /// changed by `m` (own → new own) and the transform to match, so it
    /// stays where it was on the plate.
    pub fn rebase_hollow(&mut self, m: &Mat4) {
        self.hollow_inner = self
            .hollow_inner
            .as_ref()
            .map(|h| Arc::new(h.transformed(m)));
        let s = crate::hollow::mean_scale(m);
        for b in &mut self.hollow_blockers {
            let c = m.transform_point(rs_mesh::Vec3::new(b.center[0], b.center[1], b.center[2]));
            b.center = [c.x, c.y, c.z];
            b.size *= s;
        }
        if let (Some(r), Some(back)) = (&mut self.hollow_recipe, m.inverse_affine()) {
            r.transform = (Mat4(r.transform) * back).0;
        }
    }

    /// Bounds in world coordinates. Remembered per mesh and transform: the
    /// window asks several times a frame, and a big model has millions of
    /// vertices to go through.
    pub fn world_bounds(&self) -> Aabb {
        bounds_cache::get(&self.mesh, &self.transform)
    }
    /// The mesh with `transform` applied.
    pub fn world_mesh(&self) -> Mesh {
        self.mesh.transformed(&self.transform)
    }
}

/// World bounds already worked out, by mesh and transform. Meshes are
/// never changed once shared (no `Arc::make_mut`), and an entry's `Weak`
/// keeps its mesh's address from being reused, so a hit is always right.
mod bounds_cache {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, Weak};

    use rs_mesh::{Aabb, Mat4, Mesh};

    type Key = (usize, [u64; 16]);
    type Entries = HashMap<Key, (Weak<Mesh>, Aabb)>;
    static CACHE: Mutex<Option<Entries>> = Mutex::new(None);
    /// Entries kept before those of meshes no longer used are dropped.
    const KEEP: usize = 1024;

    pub fn get(mesh: &Arc<Mesh>, transform: &Mat4) -> Aabb {
        let mut bits = [0u64; 16];
        for (k, v) in transform.0.iter().flatten().enumerate() {
            bits[k] = v.to_bits();
        }
        let key = (Arc::as_ptr(mesh) as usize, bits);
        let mut cache = CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let map = cache.get_or_insert_with(HashMap::new);
        if let Some((weak, b)) = map.get(&key)
            && std::ptr::eq(weak.as_ptr(), Arc::as_ptr(mesh))
        {
            return *b;
        }
        let b = mesh.bounds_transformed(transform);
        if map.len() >= KEEP {
            map.retain(|_, (w, _)| w.strong_count() > 0);
            if map.len() >= KEEP {
                map.clear();
            }
        }
        map.insert(key, (Arc::downgrade(mesh), b));
        b
    }
}

/// A build-plate scene.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scene {
    /// The plate's name, if it was given one.
    pub name: Option<String>,
    /// Selected printer profile name.
    pub printer: Option<String>,
    /// Selected resin profile name.
    pub resin: Option<String>,
    pub objects: Vec<SceneObject>,
    /// Parametric supports (world coordinates).
    pub supports: Vec<ParametricSupport>,
    /// Objects that move with another (drain holes → their model), child
    /// id → parent id. A child's mesh is in its parent's own coordinates
    /// and its transform is the parent's.
    pub attached: BTreeMap<u64, u64>,
    /// Models with a raft of their own, unlike the plate's.
    pub rafts: BTreeMap<u64, FoundationSettings>,
    /// The raft settings the scene was laid out with, as kept in a project
    /// file (the app's raft settings are the live ones).
    pub raft: Option<FoundationSettings>,
    /// The support settings in use and the support preset they came from,
    /// as kept in a project file; the app writes and reads its contents.
    pub support_preset: Option<serde_json::Value>,
    /// Each model's placement as it was edited, as kept in a project file
    /// (the app's placements are the live ones): opened again, a model is
    /// placed exactly as it was, and its supports are built as they were.
    pub placements: BTreeMap<u64, Placed>,
    next_id: u64,
}

/// A model's placement as edited: its rotation (degrees, applied about
/// `center` of its own shape), scale, and where it stands (`pos`, the
/// rotated shape's centre in x and y and its bottom in z).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub center: [f64; 3],
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
}

impl Scene {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            ..Default::default()
        }
    }

    pub fn set_printer(&mut self, name: impl Into<String>) {
        self.printer = Some(name.into());
    }

    pub fn set_resin(&mut self, name: impl Into<String>) {
        self.resin = Some(name.into());
    }

    /// Add an object; returns its id.
    pub fn add_object(
        &mut self,
        name: &str,
        kind: ObjectKind,
        mesh: Arc<Mesh>,
        transform: Mat4,
    ) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.objects.push(SceneObject {
            id,
            name: name.to_string(),
            kind,
            mesh,
            transform,
            hollow_inner: None,
            hollow_recipe: None,
            hollow_blockers: Vec::new(),
            interior: true,
            visible: true,
            note: String::new(),
            shape: None,
        });
        id
    }

    /// Add objects returned by a model loader as models.
    pub fn add_loaded(&mut self, objects: Vec<LoadedObject>) -> Vec<u64> {
        objects
            .into_iter()
            .map(|o| self.add_object(&o.name, ObjectKind::Model, Arc::new(o.mesh), o.transform))
            .collect()
    }

    /// Load a model file (STL/OBJ/3MF/…) and add its objects.
    pub fn import_model(&mut self, path: impl AsRef<Path>) -> Result<Vec<u64>, SceneError> {
        Ok(self.add_loaded(load_model(path)?))
    }

    pub fn object(&self, id: u64) -> Option<&SceneObject> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn object_mut(&mut self, id: u64) -> Option<&mut SceneObject> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    pub fn remove_object(&mut self, id: u64) -> Option<SceneObject> {
        let i = self.objects.iter().position(|o| o.id == id)?;
        Some(self.objects.remove(i))
    }

    /// World bounds of all visible objects.
    pub fn bounds(&self) -> Aabb {
        self.objects
            .iter()
            .filter(|o| o.visible)
            .fold(Aabb::EMPTY, |b, o| b.union(o.world_bounds()))
    }

    /// Serialise as a project archive (this plate alone).
    pub fn to_project_bytes(&self) -> Result<Vec<u8>, SceneError> {
        plates_to_project_bytes(std::slice::from_ref(self))
    }

    /// Parse a project archive holding one plate. A project with more
    /// plates is refused rather than cut down: use [`plates_from_project_bytes`].
    pub fn from_project_bytes(data: &[u8]) -> Result<Self, SceneError> {
        let mut plates = plates_from_project_bytes(data)?;
        if plates.len() > 1 {
            return Err(SceneError::Unsupported {
                detail: format!(
                    "the project has {} plates; open it in the app",
                    plates.len()
                ),
            });
        }
        Ok(plates.remove(0))
    }

    /// The id the next added object gets.
    pub fn next_id(&self) -> u64 {
        self.next_id.max(1)
    }

    /// Make the next added object's id at least `id`, so objects of several
    /// plates never share one.
    pub fn reserve_ids_from(&mut self, id: u64) {
        self.next_id = self.next_id.max(id);
    }

    /// Save as a project file (this plate alone).
    pub fn save_project(&self, path: impl AsRef<Path>) -> Result<(), SceneError> {
        save_plates(std::slice::from_ref(self), path)
    }

    /// Load a one-plate project file.
    pub fn load_project(path: impl AsRef<Path>) -> Result<Self, SceneError> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|e| SceneError::io(path, &e))?;
        Self::from_project_bytes(&data)
    }
}

/// Project format version that may hold several plates. A one-plate
/// project is still written as version 1, which older builds read; a
/// project with more plates is version 2, which they refuse instead of
/// silently dropping the other plates.
pub const PLATES_VERSION: u32 = 2;

/// Project format version whose models may be in model files of their own
/// beside it ("lite" projects, [`LinkedMesh`]); older builds refuse it
/// instead of missing those models.
pub const LINKED_VERSION: u32 = 3;

/// A mesh a lite project leaves in the model file it was loaded from
/// instead of keeping a copy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkedMesh {
    /// The model file, as an absolute path when saved.
    pub path: String,
    /// The same file relative to the project's folder, when it is under
    /// it (for a folder moved or copied as a whole).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<String>,
    /// The model's name inside the file (a file may hold several).
    pub part: String,
    /// Which of the file's models named `part` it is, from 0 (a file may
    /// hold several of one name).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub nth: usize,
    /// MD5 of the mesh as binary STL when saved, to tell whether the file
    /// still holds it.
    pub md5: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl LinkedMesh {
    /// MD5 of `mesh` as [`LinkedMesh::md5`] records it.
    pub fn fingerprint(mesh: &Mesh) -> Result<String, SceneError> {
        Ok(hex(&md5(&stl_binary_bytes(mesh)?)))
    }
}

/// Serialise plates as one project archive: the first plate's printer and
/// resin, and every plate's objects and supports. Meshes shared between
/// objects (on any plate) are stored once.
pub fn plates_to_project_bytes(plates: &[Scene]) -> Result<Vec<u8>, SceneError> {
    plates_to_linked_project_bytes(plates, &|_| None)
}

/// As [`plates_to_project_bytes`], leaving each mesh `link` gives a model
/// file for in that file instead of in the project (a "lite" project).
pub fn plates_to_linked_project_bytes(
    plates: &[Scene],
    link: &dyn Fn(&Arc<Mesh>) -> Option<LinkedMesh>,
) -> Result<Vec<u8>, SceneError> {
    let Some(first) = plates.first() else {
        return Err(SceneError::Json {
            detail: "a project needs at least one plate".into(),
        });
    };
    let mut zip = ZipWriter::new();
    let mut written: Vec<(*const Mesh, String)> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut member = |m: &Arc<Mesh>, zip: &mut ZipWriter| -> Result<String, SceneError> {
        if let Some((_, n)) = written.iter().find(|(p, _)| *p == Arc::as_ptr(m)) {
            return Ok(n.clone());
        }
        let bytes = stl_binary_bytes(m)?;
        let name = format!("meshes/{}.stl", hex(&md5(&bytes)));
        if !names.contains(&name) {
            zip.add(&name, &bytes, true)?;
            names.push(name.clone());
        }
        written.push((Arc::as_ptr(m), name.clone()));
        Ok(name)
    };
    let mut any_linked = false;
    let mut objects_of = |scene: &Scene| -> Result<Vec<ProjectObject>, SceneError> {
        let mut objects = Vec::with_capacity(scene.objects.len());
        for o in &scene.objects {
            let linked = link(&o.mesh);
            any_linked |= linked.is_some();
            objects.push(ProjectObject {
                id: o.id,
                name: o.name.clone(),
                kind: o.kind,
                transform: o.transform.0,
                mesh: match linked {
                    Some(_) => String::new(),
                    None => member(&o.mesh, &mut zip)?,
                },
                linked,
                hollow_inner: o
                    .hollow_inner
                    .as_ref()
                    .map(|h| member(h, &mut zip))
                    .transpose()?,
                hollow_recipe: o.hollow_recipe,
                hollow_blockers: o.hollow_blockers.clone(),
                interior: o.interior,
                visible: o.visible,
                note: o.note.clone(),
                shape: o.shape.clone(),
            });
        }
        Ok(objects)
    };
    let objects = objects_of(first)?;
    let mut more = Vec::with_capacity(plates.len() - 1);
    for p in &plates[1..] {
        more.push(PlateFile {
            name: p.name.clone(),
            objects: objects_of(p)?,
            supports: p.supports.clone(),
            attached: p.attached.clone(),
            rafts: p.rafts.clone(),
            placements: p.placements.clone(),
        });
    }
    let file = ProjectFile {
        format: PROJECT_FORMAT.into(),
        version: if any_linked {
            LINKED_VERSION
        } else if more.is_empty() {
            PROJECT_VERSION
        } else {
            PLATES_VERSION
        },
        name: first.name.clone(),
        printer: first.printer.clone(),
        resin: first.resin.clone(),
        objects,
        supports: first.supports.clone(),
        attached: first.attached.clone(),
        rafts: first.rafts.clone(),
        raft: first.raft.clone(),
        support_preset: first.support_preset.clone(),
        placements: first.placements.clone(),
        plates: more,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|e| SceneError::Json {
        detail: e.to_string(),
    })?;
    zip.add("scene.json", &json, true)?;
    Ok(zip.finish()?)
}

/// Parse a project archive into its plates (at least one). Object ids are
/// unique across all plates, and every plate's next id is past all of them.
pub fn plates_from_project_bytes(data: &[u8]) -> Result<Vec<Scene>, SceneError> {
    plates_from_linked_project_bytes(data, &mut |l| {
        Err(SceneError::Unsupported {
            detail: format!(
                "the project keeps {} in its own file; open the project from its file",
                l.part
            ),
        })
    })
    .map(|p| p.plates)
}

/// A project's plates, and the objects whose mesh came from a model file.
#[derive(Debug)]
pub struct LinkedPlates {
    pub plates: Vec<Scene>,
    /// By object id, the file and part its mesh was read from.
    pub from_files: Vec<(u64, LinkedMesh)>,
}

/// As [`plates_from_project_bytes`], with `load` reading the meshes a lite
/// project leaves in model files (each file and part once); also the
/// objects whose mesh came from one, by id.
pub fn plates_from_linked_project_bytes(
    data: &[u8],
    load: &mut dyn FnMut(&LinkedMesh) -> Result<Mesh, SceneError>,
) -> Result<LinkedPlates, SceneError> {
    let zip = ZipArchive::parse(data)?;
    let json = zip.read("scene.json")?;
    let file: ProjectFile = serde_json::from_slice(&json).map_err(|e| SceneError::Json {
        detail: e.to_string(),
    })?;
    if file.format != PROJECT_FORMAT && file.format != OLD_PROJECT_FORMAT {
        return Err(SceneError::Unsupported {
            detail: format!("not an OffGrid Slicer project (format {:?})", file.format),
        });
    }
    if file.version > LINKED_VERSION {
        return Err(SceneError::Unsupported {
            detail: format!(
                "project version {} is newer than this build supports ({LINKED_VERSION})",
                file.version
            ),
        });
    }
    let mut linked_cache: Vec<(LinkedMesh, Arc<Mesh>)> = Vec::new();
    let mut linked = |l: &LinkedMesh| -> Result<Arc<Mesh>, SceneError> {
        if let Some((_, m)) = linked_cache
            .iter()
            .find(|(k, _)| k.path == l.path && k.part == l.part)
        {
            return Ok(m.clone());
        }
        let m = Arc::new(load(l)?);
        linked_cache.push((l.clone(), m.clone()));
        Ok(m)
    };
    let mut cache: Vec<(String, Arc<Mesh>)> = Vec::new();
    let mut mesh = |name: &str| -> Result<Arc<Mesh>, SceneError> {
        if let Some((_, m)) = cache.iter().find(|(n, _)| n == name) {
            return Ok(m.clone());
        }
        let m = Arc::new(read_stl_binary(&zip.read(name)?)?);
        cache.push((name.to_string(), m.clone()));
        Ok(m)
    };
    let mut seen = std::collections::HashSet::new();
    let mut from_files = Vec::new();
    let mut fill = |scene: &mut Scene, objects: Vec<ProjectObject>| -> Result<(), SceneError> {
        for o in objects {
            if o.id == 0 || !seen.insert(o.id) {
                return Err(SceneError::Json {
                    detail: format!("duplicate or zero object id {}", o.id),
                });
            }
            if o.transform.iter().flatten().any(|v| !v.is_finite()) {
                return Err(SceneError::Json {
                    detail: format!("object {} has a non-finite transform", o.id),
                });
            }
            scene.objects.push(SceneObject {
                id: o.id,
                name: o.name,
                kind: o.kind,
                mesh: match &o.linked {
                    Some(l) => {
                        from_files.push((o.id, l.clone()));
                        linked(l)?
                    }
                    None => mesh(&o.mesh)?,
                },
                transform: Mat4(o.transform),
                hollow_inner: o.hollow_inner.as_deref().map(&mut mesh).transpose()?,
                hollow_recipe: o.hollow_recipe,
                hollow_blockers: o.hollow_blockers,
                interior: o.interior,
                visible: o.visible,
                note: o.note,
                shape: o.shape,
            });
        }
        Ok(())
    };
    let new_plate = |name, supports, attached, rafts, placements| Scene {
        name,
        printer: file.printer.clone(),
        resin: file.resin.clone(),
        supports,
        attached,
        rafts,
        placements,
        ..Scene::new()
    };
    let mut first = new_plate(
        file.name,
        file.supports,
        file.attached,
        file.rafts,
        file.placements,
    );
    first.raft = file.raft;
    first.support_preset = file.support_preset;
    fill(&mut first, file.objects)?;
    let mut plates = vec![first];
    for p in file.plates {
        let mut scene = new_plate(p.name, p.supports, p.attached, p.rafts, p.placements);
        fill(&mut scene, p.objects)?;
        plates.push(scene);
    }
    // A placement of an object not on its plate places nothing.
    for p in &mut plates {
        let on: std::collections::HashSet<u64> = p.objects.iter().map(|o| o.id).collect();
        p.placements.retain(|id, _| on.contains(id));
    }
    // Links and rafts name objects of their own plate.
    for p in &plates {
        let has = |id: &u64| p.objects.iter().any(|o| o.id == *id);
        if let Some((c, parent)) = p
            .attached
            .iter()
            .find(|(c, parent)| !has(c) || !has(parent) || c == parent)
        {
            return Err(SceneError::Json {
                detail: format!("object {c} is attached to {parent}, which is not on its plate"),
            });
        }
        if let Some(id) = p.rafts.keys().find(|id| !has(id)) {
            return Err(SceneError::Json {
                detail: format!("a raft names object {id}, which is not on its plate"),
            });
        }
    }
    let next = plates
        .iter()
        .flat_map(|p| p.objects.iter().map(|o| o.id + 1))
        .max()
        .unwrap_or(1);
    for p in &mut plates {
        p.next_id = next;
    }
    Ok(LinkedPlates { plates, from_files })
}

/// Save plates as a project file. Writes a sibling temporary file first,
/// checks it, and renames it over the target, so a failed save leaves the
/// old file.
pub fn save_plates(plates: &[Scene], path: impl AsRef<Path>) -> Result<(), SceneError> {
    save_linked_plates(plates, path, &|_| None)
}

/// As [`save_plates`], leaving each mesh `link` gives a model file for in
/// that file (a lite project, [`plates_to_linked_project_bytes`]).
pub fn save_linked_plates(
    plates: &[Scene],
    path: impl AsRef<Path>,
    link: &dyn Fn(&Arc<Mesh>) -> Option<LinkedMesh>,
) -> Result<(), SceneError> {
    let path = path.as_ref();
    let bytes = plates_to_linked_project_bytes(plates, link)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".writing");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, &bytes).map_err(|e| SceneError::io(&tmp, &e))?;
    let check = std::fs::read(&tmp).map_err(|e| SceneError::io(&tmp, &e))?;
    if check != bytes {
        let _ = std::fs::remove_file(&tmp);
        return Err(SceneError::Io {
            path: tmp.display().to_string(),
            detail: "read-back mismatch".into(),
        });
    }
    std::fs::rename(&tmp, path).map_err(|e| SceneError::io(path, &e))
}

/// Load every plate of a project file.
pub fn load_plates(path: impl AsRef<Path>) -> Result<Vec<Scene>, SceneError> {
    let path = path.as_ref();
    let data = std::fs::read(path).map_err(|e| SceneError::io(path, &e))?;
    plates_from_project_bytes(&data)
}

#[derive(Serialize, Deserialize)]
struct ProjectFile {
    format: String,
    version: u32,
    /// The first plate's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    printer: Option<String>,
    #[serde(default)]
    resin: Option<String>,
    #[serde(default)]
    objects: Vec<ProjectObject>,
    #[serde(default)]
    supports: Vec<ParametricSupport>,
    /// Child object id → the object it moves with.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    attached: BTreeMap<u64, u64>,
    /// Models' own rafts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    rafts: BTreeMap<u64, FoundationSettings>,
    /// The raft settings in use when saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    raft: Option<FoundationSettings>,
    /// The support settings and preset in use when saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    support_preset: Option<serde_json::Value>,
    /// Models' placements as edited (older builds leave them out and
    /// place each model afresh).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    placements: BTreeMap<u64, Placed>,
    /// Plates after the first (format version 2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    plates: Vec<PlateFile>,
}

#[derive(Serialize, Deserialize)]
struct PlateFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    objects: Vec<ProjectObject>,
    #[serde(default)]
    supports: Vec<ParametricSupport>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    attached: BTreeMap<u64, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    rafts: BTreeMap<u64, FoundationSettings>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    placements: BTreeMap<u64, Placed>,
}

#[derive(Serialize, Deserialize)]
struct ProjectObject {
    id: u64,
    name: String,
    kind: ObjectKind,
    /// Row-major 4×4 (column-vector convention).
    transform: [[f64; 4]; 4],
    /// Archive member holding the mesh (empty when `linked`).
    mesh: String,
    /// The model file holding the mesh instead, in a lite project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    linked: Option<LinkedMesh>,
    #[serde(default)]
    hollow_inner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hollow_recipe: Option<HollowRecipe>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hollow_blockers: Vec<HollowBlocker>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    interior: bool,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shape: Option<ShapeRecipe>,
}

fn yes() -> bool {
    true
}

fn is_yes(v: &bool) -> bool {
    *v
}

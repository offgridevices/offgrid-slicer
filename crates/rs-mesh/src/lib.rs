//! Triangle meshes for slicing: an indexed (welded) mesh, 3-D math, file
//! import/export, optional repair and a BVH for ray casts and proximity
//! queries.

pub mod bake;
pub mod bvh;
pub mod cut;
pub mod error;
pub mod io;
pub mod math;
pub mod mesh;
pub mod parts;
pub mod repair;
pub mod section;
pub mod shapes;
pub mod simplify;
pub mod subtract;
mod triangulate;
mod weld;
pub mod zip;

pub use bake::{BakeOptions, NormalMap, bake_normal_map};
pub use bvh::{Bvh, ClosestPair, ClosestPoint, RayHit};
pub use cut::{CutError, CutKeep, CutResult, Plane, planar_cut};
pub use error::MeshError;
pub use io::{
    ImportNote, LoadedObject, ModelFile, ModelFormat, load_model, load_model_bytes, read_model,
    read_model_bytes,
};
pub use math::{Aabb, Mat4, Vec3};
pub use mesh::{Mesh, cuboid};
pub use parts::{sealed_cavity_faces, split_parts};
pub use repair::{MeshReport, RepairOptions, RepairReport, analyze};
pub use section::{SectionRegion, section_regions};
pub use simplify::{SimplifyOptions, simplify};
pub use subtract::{SubtractError, convex_planes, subtract_convex};
pub use triangulate::triangulate_loops;

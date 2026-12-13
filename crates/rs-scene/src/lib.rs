//! Scenes: objects with transforms and supports, and the project files.

pub mod error;
pub mod hollow;
pub mod placement;
pub mod scene;
pub mod shape;
pub mod support;

pub use error::SceneError;
pub use hollow::{BlockerShape, HollowBlocker, HollowRecipe, InfillRecipe};
pub use placement::{Placement, placement_matrix};
pub use scene::{
    LINKED_VERSION, LinkedMesh, LinkedPlates, ObjectKind, Placed, Scene, SceneObject, load_plates,
    plates_from_linked_project_bytes, plates_from_project_bytes, plates_to_linked_project_bytes,
    plates_to_project_bytes, save_linked_plates, save_plates,
};
pub use shape::{PictureRecipe, ShapeFont, ShapeKind, ShapeRecipe};
pub use support::{FoundationSettings, ParametricSupport, SupportKind, SupportSettings};

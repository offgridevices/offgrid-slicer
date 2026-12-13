//! A plate saved and opened again is the plate that was saved: models
//! placed as they were, and supports built exactly as before.

use std::sync::Arc;

use serde_json::json;

use crate::app::Screen;
use crate::ui_tests::Harness;

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-save-reload-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The heights the check before printing finds in mid-air.
fn mid_air(h: &mut Harness) -> Vec<f64> {
    h.app.screen = Screen::Preview;
    h.agent_ok("wait_until_idle", json!({}));
    let s = crate::panels::current_slice(&h.app).expect("sliced");
    s.islands_z.clone()
}

fn support_meshes(h: &mut Harness) -> Vec<Arc<rs_mesh::Mesh>> {
    crate::panels::support_meshes(&mut h.app)
}

/// A tee turned by hand (also about Z) and lifted, with automatic supports.
fn supported_tee(h: &mut Harness) -> u64 {
    let id = h.add_tee();
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "rotation": [20.0, 10.0, 40.0], "position": [0.0, 0.0, 5.0]}),
    );
    let ctx = h.ctx.clone();
    crate::supports::start_auto(&mut h.app, &ctx, &[id]);
    h.agent_ok("wait_until_idle", json!({}));
    assert!(!h.app.scene.supports.is_empty(), "no supports placed");
    id
}

fn opened(path: &std::path::Path) -> Harness {
    let mut o = Harness::new();
    o.agent_ok("open_files", json!({"paths": [path]}));
    o.agent_ok("wait_until_idle", json!({}));
    o
}

/// Supports are built with their facets turned by the model's rotation
/// about Z, and a model opened from a project used to start unturned (its
/// rotation baked into its shape): every support came back a little
/// different, and the check before printing found new specks in mid-air.
/// Now the project keeps each model's placement, and everything comes back
/// as it was saved.
#[test]
fn supports_come_back_exactly_after_save_and_open() {
    let dir = scratch("exact");
    let path = dir.join("p.rsproj");
    let mut h = Harness::new();
    let id = supported_tee(&mut h);
    let air = mid_air(&mut h);
    let built = support_meshes(&mut h);
    let placed = h.app.placements[&id];
    h.agent_ok("save_project", json!({"path": path}));

    let mut o = opened(&path);
    assert_eq!(o.app.scene.supports, h.app.scene.supports);
    let again = support_meshes(&mut o);
    assert_eq!(again.len(), built.len());
    for (k, (a, b)) in built.iter().zip(&again).enumerate() {
        assert_eq!(a.triangles, b.triangles, "support mesh {k}");
        assert_eq!(a.positions.len(), b.positions.len(), "support mesh {k}");
        for (p, q) in a.positions.iter().zip(&b.positions) {
            for i in 0..3 {
                assert!(
                    (f64::from(p[i]) - f64::from(q[i])).abs() <= 1e-6,
                    "support mesh {k}: {p:?} became {q:?}"
                );
            }
        }
    }
    assert_eq!(mid_air(&mut o), air, "the same spots in mid-air");
    assert_eq!(o.app.placements.get(&id), Some(&placed), "placed as saved");
    std::fs::remove_dir_all(&dir).ok();
}

/// A project saved before placements were kept (no `placements` in its
/// scene.json) opens as it always did, without a note: each model stands
/// where it stood, its turn baked into its shape, from a fresh placement,
/// so its supports are built with their facets unturned (frame 0°).
#[test]
fn a_project_without_placements_opens_as_before() {
    let dir = scratch("old");
    let path = dir.join("old.rsproj");
    let mut h = Harness::new();
    let id = supported_tee(&mut h);
    let mut plates = h.app.all_plates();
    assert!(
        plates[0].placements.contains_key(&id),
        "saved with placements"
    );
    for p in &mut plates {
        p.placements.clear();
    }
    rs_scene::save_plates(&plates, &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let zip = rs_mesh::zip::ZipArchive::parse(&bytes).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&zip.read("scene.json").unwrap()).unwrap();
    assert!(json.get("placements").is_none(), "the old format: {json}");

    let mut o = opened(&path);
    assert!(
        !o.app.message.as_ref().is_some_and(|m| m.1),
        "{:?}",
        o.app.message
    );
    let p = o.app.placements[&id];
    assert_eq!(p.rot, [0.0; 3], "the turn baked into the shape");
    // The same points (a shape read back from the file is numbered anew).
    let points = |h: &Harness| {
        let mut v = h.app.scene.object(id).unwrap().world_mesh().positions;
        v.sort_by(|a, b| {
            a.iter()
                .zip(b)
                .fold(std::cmp::Ordering::Equal, |o, (x, y)| {
                    o.then(x.total_cmp(y))
                })
        });
        v
    };
    let (a, b) = (points(&h), points(&o));
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        for i in 0..3 {
            assert!((p[i] - q[i]).abs() <= 1e-4, "{p:?} moved to {q:?}");
        }
    }
    assert_eq!(o.app.scene.supports, h.app.scene.supports);
    assert_eq!(
        crate::supports::build_options(&o.app, Some(id)).frame,
        rs_mesh::Mat4::IDENTITY,
        "facets unturned"
    );
    assert!(!support_meshes(&mut o).is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

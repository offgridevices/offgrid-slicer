//! The printer file does not depend on how many threads slice it, and stays
//! the bytes it was when this test was written: speed work must not change
//! what goes to the printer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rs_core::{AntiAliasing, ImageEffects, fixtures};
use rs_engine::{Control, FileInfo, ObjectKind, SliceObject, SliceSettings};
use rs_mesh::{Mat4, Mesh, Vec3, cuboid, shapes};

fn object(mesh: Mesh, at: Mat4, kind: ObjectKind) -> SliceObject {
    SliceObject {
        mesh: Arc::new(mesh.transformed(&at)),
        kind,
    }
}

fn at(x: f64, y: f64, z: f64) -> Mat4 {
    Mat4::translation(Vec3::new(x, y, z))
}

/// A tilted torus and a sphere with a hole object inside, a box kept solid,
/// and a forest of supports under and well away from the models.
fn plate() -> Vec<SliceObject> {
    let tilt = Mat4::rotation(Vec3::new(1.0, 0.3, 0.0).normalized(), 0.6);
    let mut objects = vec![
        object(
            shapes::torus(5.0, 1.5, 40),
            at(-12.0, 4.0, 5.5) * tilt,
            ObjectKind::Model,
        ),
        object(
            shapes::sphere(4.0, 36),
            at(8.0, -3.0, 4.2),
            ObjectKind::Model,
        ),
        object(
            cuboid(Vec3::new(-1.0, -1.0, 1.0), Vec3::new(1.5, 1.0, 6.0)),
            at(8.0, -3.0, 0.0),
            ObjectKind::Hole,
        ),
        object(
            cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(3.3, 2.1, 3.0)),
            at(20.0, 10.0, 0.4) * Mat4::rotation(Vec3::new(0.0, 0.0, 1.0), 0.3),
            ObjectKind::SolidModel,
        ),
    ];
    for i in 0..48 {
        let (x, y) = ((i % 8) as f64 * 4.3 - 16.0, (i / 8) as f64 * 3.7 - 9.0);
        objects.push(object(
            shapes::frustum(0.5, 0.25, 4.0 + (i % 5) as f64, 10, 0.1 * i as f64),
            at(x, y, 0.0),
            ObjectKind::Support,
        ));
    }
    objects
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn file(objects: &[SliceObject], settings: &SliceSettings, threads: usize) -> Vec<u8> {
    let printer = rs_core::PrinterProfile::elegoo_saturn_4_ultra();
    let resin = fixtures::abs_like_v3_black_50um();
    let cancel = AtomicBool::new(false);
    let (done, calls) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let progress = |d: usize, total: usize| {
        done.fetch_max(d, Ordering::Relaxed);
        calls.fetch_add(1, Ordering::Relaxed);
        assert!(d <= total);
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    let out = pool
        .install(|| {
            rs_engine::slice(
                &printer,
                &resin,
                objects,
                settings,
                &Control {
                    cancel: &cancel,
                    progress: &progress,
                },
            )
        })
        .unwrap();
    assert_eq!(done.load(Ordering::Relaxed), out.layers.len());
    assert!(calls.load(Ordering::Relaxed) > 1);
    let info = FileInfo {
        software_name: "OffGrid Slicer".into(),
        software_version: "test".into(),
        created_iso: "2026-12-11T00:00:00.000Z".into(),
        small_preview: None,
        big_preview: None,
    };
    rs_engine::goo_v3_bytes(&printer, &resin, &out, &info).0
}

#[test]
fn the_file_is_the_same_at_1_3_and_8_threads_and_unchanged() {
    let objects = plate();
    let settings = |effects: ImageEffects| SliceSettings {
        effects,
        ..SliceSettings::default()
    };
    let cases = [
        // Hard supports: anti-aliasing works only near the models.
        settings(ImageEffects {
            anti_aliasing: AntiAliasing::X4,
            ..ImageEffects::default()
        }),
        // Every effect, supports included.
        settings(ImageEffects {
            anti_aliasing: AntiAliasing::X8,
            blur_px: 2,
            grey_offset_pct: 20,
            effects_on_supports: true,
            ..ImageEffects::default()
        }),
        settings(ImageEffects::default()),
    ];
    let mut got = Vec::new();
    for settings in &cases {
        let one = file(&objects, settings, 1);
        for threads in [3, 8] {
            assert!(
                file(&objects, settings, threads) == one,
                "{threads} threads differ"
            );
        }
        got.push(format!("{:016x}", fnv(&one)));
    }
    assert_eq!(
        got,
        // The first changed when difference chunks were kept to plain
        // steps within ±15 (the printer misreads others).
        ["b19aff6162319e23", "21a51a69a85179c0", "489b6572916f428a"]
    );
}

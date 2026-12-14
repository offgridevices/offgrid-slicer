//! Slicing the plate in the background and keeping what the preview and the
//! export need.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use eframe::egui;
use rs_core::time::PrintTimeBreakdown;
use rs_core::{ImageEffects, PrinterProfile, ResinProfile};
use rs_engine::{Control, FileInfo, SliceObject, SliceSettings};
use rs_mesh::Mesh;
use rs_scene::{ObjectKind, Scene};

use crate::jobs::{Job, JobCtl};
use crate::layer_image::Crop;

/// One sliced layer as the app keeps it.
pub struct LayerInfo {
    pub top_z_mm: f64,
    pub clean: bool,
}

pub struct Sliced {
    /// Scene version this was sliced from.
    pub version: u64,
    pub layers: Vec<LayerInfo>,
    /// Where each layer's encoded image (GOO V3 RLE) lies in `goo`.
    pub layer_at: Vec<std::ops::Range<usize>>,
    pub screen_width: u32,
    /// Where the layer pictures' pixels lie on the plate.
    pub grid: rs_raster::PixelGrid,
    /// Everything lit on any layer: the area of a layer picture.
    pub crop: Option<Crop>,
    pub goo: Arc<Vec<u8>>,
    pub print_time_s: u32,
    /// Time from the per-layer values the printer executes.
    pub printer_time: PrintTimeBreakdown,
    /// Resin cost in `currency` (0 without a price in the profile).
    pub resin_cost: f64,
    pub currency: String,
    /// The printer peels by tilting (its tilt time is not in `printer_time`).
    pub tilt_release: bool,
    pub volume_mm3: f64,
    pub elapsed_s: f64,
    pub open_contour_layers: usize,
    /// Heights (mm) where a region of the print starts with nothing under
    /// it, models and supports together: each would print in mid-air.
    pub islands_z: Vec<f64>,
    /// The printed pixels of a layer for the 3-D view, by layer.
    pub pixel_mesh: Option<LayerPixels>,
    /// The pixels of the layer now shown, being made away from the
    /// window (a big layer takes longer than a frame).
    pub pixel_job: Option<Job<Option<LayerPixels>>>,
}

/// A layer's number and the mesh of its lit pixels.
pub type LayerPixels = (usize, Arc<Mesh>);

pub type SliceJobOutput = Result<Sliced, String>;

/// What slicing needs, copied out of the scene so the UI stays free.
pub struct SliceInput {
    pub version: u64,
    pub printer: PrinterProfile,
    pub resin: ResinProfile,
    pub settings: SliceSettings,
    pub objects: Vec<SliceObject>,
}

/// Engine settings for the app's image settings, built the way `rs slice`
/// builds them from `--aa`, `--blur`, `--grey-offset` and
/// `--effects-on-supports` (everything else at the engine defaults). XY and
/// shrink compensation travel in the resin profile, as with `rs slice`.
pub fn slice_settings(effects: &ImageEffects) -> SliceSettings {
    SliceSettings {
        effects: *effects,
        ..SliceSettings::default()
    }
}

impl SliceInput {
    /// World meshes of every visible object; a hollowed model carries its
    /// inside-out cavity so the cavity stays dark. `extra_supports` are
    /// generated support and raft meshes in world coordinates.
    pub fn from_scene(
        version: u64,
        scene: &Scene,
        extra_supports: &[Arc<Mesh>],
        printer: &PrinterProfile,
        resin: &ResinProfile,
        settings: SliceSettings,
    ) -> Self {
        let mut objects = Vec::new();
        for o in scene.objects.iter().filter(|o| o.visible) {
            let mut mesh = o.world_mesh();
            if let Some(inner) = &o.hollow_inner {
                mesh.append(&inner.transformed(&o.transform));
            }
            let kind = match o.kind {
                ObjectKind::Model if o.interior => rs_engine::ObjectKind::Model,
                ObjectKind::Model => rs_engine::ObjectKind::SolidModel,
                ObjectKind::Hole => rs_engine::ObjectKind::Hole,
                ObjectKind::Support | ObjectKind::Raft => rs_engine::ObjectKind::Support,
            };
            objects.push(SliceObject {
                mesh: Arc::new(mesh),
                kind,
            });
        }
        for s in extra_supports {
            objects.push(SliceObject {
                mesh: s.clone(),
                kind: rs_engine::ObjectKind::Support,
            });
        }
        Self {
            version,
            printer: printer.clone(),
            resin: resin.clone(),
            settings,
            objects,
        }
    }
}

/// Heights of regions that start in mid-air: the models, supports and
/// rafts as printed, checked layer by layer at the resin's layer height.
/// None once `stop` says so.
pub(crate) fn unsupported_islands(
    objects: &[SliceObject],
    resin: &ResinProfile,
    stop: &(dyn Fn() -> bool + Sync),
) -> Vec<f64> {
    let mut all = Mesh::default();
    for o in objects
        .iter()
        .filter(|o| o.kind != rs_engine::ObjectKind::Hole)
    {
        all.append(&o.mesh);
    }
    if all.triangles.is_empty() {
        return Vec::new();
    }
    let bvh = rs_mesh::Bvh::build(&all);
    if stop() {
        return Vec::new();
    }
    let opts = rs_supports::IslandOptions {
        layer_mm: (resin.normal.layer_height_um / 1000.0).max(0.01),
        ..Default::default()
    };
    rs_supports::find_islands_until(&all, &bvh, &opts, stop)
        .into_iter()
        .map(|i| i.layer_z)
        .collect()
}

pub fn spawn(ctx: &egui::Context, input: SliceInput) -> Job<SliceJobOutput> {
    Job::spawn("Slicing", ctx, move |ctl| run(&input, ctl))
}

fn run(input: &SliceInput, ctl: &JobCtl) -> SliceJobOutput {
    if !input.objects.iter().any(|o| o.kind.is_model()) {
        return Err(crate::i18n::tr("Nothing to slice: add a model first").to_string());
    }
    // Checked like `rs slice` checks its profiles, so a value being edited
    // never reaches the printer file.
    let fix = |what: &str, e: rs_core::ProfileError| {
        crate::i18n::trf("Fix the {} in Print settings: {}", &[&what, &e]).replace('\n', " ")
    };
    input.printer.validate().map_err(|e| fix("printer", e))?;
    input
        .resin
        .validate()
        .map_err(|e| fix("resin profile", e))?;
    let t0 = Instant::now();
    let progress =
        |done: usize, total: usize| ctl.set_progress(done as f64 / total.max(1) as f64 * 0.95);
    // The island check and the file's preview pictures need only the
    // models, so they run alongside the layers (the island check stops too
    // when slicing is cancelled): little is left once the layers are done.
    let cancel = ctl.cancel_flag();
    let (out, islands_z, previews) = std::thread::scope(|s| {
        let islands = s.spawn(|| {
            unsupported_islands(&input.objects, &input.resin, &|| {
                cancel.load(Ordering::Relaxed)
            })
        });
        let previews = s.spawn(|| rs_engine::preview::goo_previews(&input.objects, &input.printer));
        let out = rs_engine::slice(
            &input.printer,
            &input.resin,
            &input.objects,
            &input.settings,
            &Control {
                cancel,
                progress: &progress,
            },
        );
        (out, islands.join(), previews.join())
    });
    let islands_z = islands_z.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    let (small, big) = previews.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    let out = out.map_err(|e| e.to_string())?;
    if ctl.cancel_flag().load(Ordering::Relaxed) {
        return Err(crate::i18n::tr("Slicing was cancelled").to_string());
    }
    let info = FileInfo {
        software_name: "OffGrid Slicer".into(),
        software_version: env!("CARGO_PKG_VERSION").into(),
        created_iso: rs_engine::now_iso_utc(),
        small_preview: Some(small),
        big_preview: Some(big),
    };
    let (goo, layer_at) = rs_engine::goo_v3_bytes(&input.printer, &input.resin, &out, &info);
    ctl.set_progress(1.0);
    let crop = Crop::around(
        out.layers.iter().filter_map(|l| l.bounds),
        input.printer.resolution_x,
        input.printer.resolution_y,
        40,
    );
    let open_contour_layers = out.unhealthy_layers().count();
    let layers = out
        .layers
        .iter()
        .map(|l| LayerInfo {
            top_z_mm: l.planned.top_z_mm,
            clean: l.health.is_clean(),
        })
        .collect();
    Ok(Sliced {
        version: input.version,
        layers,
        layer_at,
        screen_width: input.printer.resolution_x,
        grid: out.grid,
        crop,
        goo: Arc::new(goo),
        print_time_s: out.print_time_s,
        printer_time: out.printer_time,
        resin_cost: out.resin_cost,
        currency: input.resin.currency.clone(),
        tilt_release: input.printer.tilt_release,
        volume_mm3: out.volume_mm3,
        elapsed_s: t0.elapsed().as_secs_f64(),
        open_contour_layers,
        islands_z,
        pixel_mesh: None,
        pixel_job: None,
    })
}

impl Sliced {
    /// Layer `index`'s encoded image (GOO V3 RLE), read from the file.
    pub fn encoded(&self, index: usize) -> Option<&[u8]> {
        self.goo.get(self.layer_at.get(index)?.clone())
    }

    /// Resin cost row for the export panel (when the profile has a price).
    pub fn result_rows(&self, ui: &mut egui::Ui) {
        if self.resin_cost > 0.0 {
            crate::theme::row(
                ui,
                "Resin cost",
                &format!("{:.2} {}", self.resin_cost, self.currency),
            );
        }
    }

    /// What the printer will spend its time on, per the file (constant
    /// speeds), for the print time's hover note.
    pub fn time_breakdown(&self) -> String {
        let t = self.printer_time;
        crate::i18n::trf(
            "Exposure {} · waits {} · moves {}{}",
            &[
                &crate::theme::duration(t.exposure_s),
                &crate::theme::duration(t.waits_s),
                &crate::theme::duration(t.moves_s),
                &if self.tilt_release {
                    " · plus vat tilt between layers"
                } else {
                    ""
                },
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::{Mat4, Vec3};

    #[test]
    fn slices_a_cube_from_a_scene() {
        let mut scene = Scene::new();
        let cube = Arc::new(rs_mesh::cuboid(
            Vec3::new(-5.0, -5.0, 0.0),
            Vec3::new(5.0, 5.0, 2.0),
        ));
        scene.add_object("cube", ObjectKind::Model, cube, Mat4::IDENTITY);
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        let input =
            SliceInput::from_scene(7, &scene, &[], &printer, &resin, SliceSettings::default());
        let ctx = egui::Context::default();
        let mut job = spawn(&ctx, input);
        let mut out = None;
        for _ in 0..5000 {
            if let Some(r) = job.poll() {
                out = Some(r);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let s = out.expect("finished").expect("sliced");
        assert_eq!(s.version, 7);
        assert_eq!(s.layers.len(), 40);
        assert_eq!(s.open_contour_layers, 0);
        assert!((s.volume_mm3 - 200.0).abs() < 3.0, "{}", s.volume_mm3);
        assert!(s.goo.len() > 1000);
        assert!(s.crop.is_some());
    }

    /// A slice left behind (another slice started, the plate closed) stops
    /// within about a second instead of using the computer to the end, and
    /// dropping it does not wait for it.
    #[test]
    fn a_dropped_slice_stops_soon() {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        let mut scene = Scene::new();
        // Nearly the whole screen, 4000 layers: many seconds of work.
        let block = Arc::new(rs_mesh::cuboid(
            Vec3::new(-100.0, -55.0, 0.0),
            Vec3::new(100.0, 55.0, 200.0),
        ));
        scene.add_object("block", ObjectKind::Model, block, Mat4::IDENTITY);
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        let input =
            SliceInput::from_scene(1, &scene, &[], &printer, &resin, SliceSettings::default());
        let ctx = egui::Context::default();
        // When the work ended, and whether it said it was cancelled.
        let ended: Arc<Mutex<Option<(Instant, bool)>>> = Arc::default();
        let seen = ended.clone();
        let job = Job::spawn("Slicing", &ctx, move |ctl| {
            let r = run(&input, ctl);
            let cancelled = r.as_ref().is_err_and(|e| e.contains("cancelled"));
            *seen.lock().unwrap() = Some((Instant::now(), cancelled));
            r.map(|_| ())
        });
        let t = Instant::now();
        while job.progress() < 0.02 {
            assert!(
                t.elapsed() < Duration::from_secs(60),
                "slicing never started"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let dropped = Instant::now();
        drop(job);
        assert!(
            dropped.elapsed() < Duration::from_millis(50),
            "dropping waited for the work"
        );
        let deadline = dropped + Duration::from_secs(10);
        let (at, cancelled) = loop {
            if let Some(e) = *ended.lock().unwrap() {
                break e;
            }
            assert!(Instant::now() < deadline, "the dropped slice kept running");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(cancelled, "the slice ran to its end instead of stopping");
        let took = at.saturating_duration_since(dropped);
        assert!(took < Duration::from_secs(1), "stopped after {took:?}");
    }

    fn wait(mut job: Job<SliceJobOutput>) -> SliceJobOutput {
        for _ in 0..10_000 {
            if let Some(r) = job.poll() {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("no result");
    }

    /// The app slices exactly as `rs slice` does for the same values:
    /// image settings via `slice_settings`, XY and shrink compensation via
    /// the resin profile (`rs slice --aa 4 --blur 2 --grey-offset 20
    /// --effects-on-supports --xy-comp -0.02 --xy-comp-bottom -0.1
    /// --shrink 101,101,100.5`).
    #[test]
    fn settings_map_like_the_cli() {
        let effects = ImageEffects {
            anti_aliasing: rs_core::AntiAliasing::X4,
            hd_anti_aliasing: true,
            blur_px: 2,
            dilate_blur: false,
            grey_offset_pct: 20,
            effects_on_supports: true,
            ..ImageEffects::default()
        };
        // What the CLI's option parser builds.
        let mut cli = SliceSettings::default();
        cli.effects.anti_aliasing = rs_core::AntiAliasing::from_level(4).unwrap();
        cli.effects.hd_anti_aliasing = true;
        cli.effects.blur_px = 2;
        cli.effects.grey_offset_pct = 20;
        cli.effects.effects_on_supports = true;
        assert_eq!(slice_settings(&effects), cli);
        assert_eq!(
            slice_settings(&ImageEffects::default()),
            SliceSettings::default()
        );

        let mut resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        resin.normal.xy_compensation_mm = -0.02;
        resin.bottom.xy_compensation_mm = -0.1;
        (resin.shrink_x_pct, resin.shrink_y_pct, resin.shrink_z_pct) = (101.0, 101.0, 100.5);
        resin.validate().unwrap();
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let mut scene = Scene::new();
        let cube = Arc::new(rs_mesh::cuboid(
            Vec3::new(-3.0, -2.0, 0.0),
            Vec3::new(3.0, 2.5, 1.0),
        ));
        scene.add_object("cube", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
        let ctx = egui::Context::default();
        let input =
            SliceInput::from_scene(1, &scene, &[], &printer, &resin, slice_settings(&effects));
        let app = wait(spawn(&ctx, input)).expect("sliced");
        // The CLI path: the engine called directly.
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let objects = [SliceObject {
            mesh: cube,
            kind: rs_engine::ObjectKind::Model,
        }];
        let direct = rs_engine::slice(
            &printer,
            &resin,
            &objects,
            &cli,
            &Control {
                cancel: &cancel,
                progress: &|_, _| {},
            },
        )
        .unwrap();
        assert_eq!(direct.effects, effects);
        assert!(direct.layers.len() >= 20, "{}", direct.layers.len());
        assert_eq!(app.layers.len(), direct.layers.len());
        assert!(
            (0..app.layers.len())
                .zip(&direct.layers)
                .all(|(k, d)| app.encoded(k) == Some(&d.image[..]))
        );
        assert_eq!(app.printer_time, direct.printer_time);
        assert_eq!(app.volume_mm3, direct.volume_mm3);
    }

    #[test]
    fn invalid_profiles_are_refused() {
        let mut scene = Scene::new();
        let cube = Arc::new(rs_mesh::cuboid(
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(1.0, 1.0, 1.0),
        ));
        scene.add_object("cube", ObjectKind::Model, cube, Mat4::IDENTITY);
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let mut resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        resin.normal.lift_mm = 4.0;
        let ctx = egui::Context::default();
        let input =
            SliceInput::from_scene(1, &scene, &[], &printer, &resin, SliceSettings::default());
        let e = wait(spawn(&ctx, input)).err().expect("refused");
        assert!(e.contains("resin profile"), "{e}");
    }

    #[test]
    fn empty_plate_is_refused() {
        let scene = Scene::new();
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        let ctx = egui::Context::default();
        let input =
            SliceInput::from_scene(0, &scene, &[], &printer, &resin, SliceSettings::default());
        let ctl_job = spawn(&ctx, input);
        let mut job = ctl_job;
        for _ in 0..1000 {
            if let Some(r) = job.poll() {
                assert!(r.is_err());
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("no result");
    }
}

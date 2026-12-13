//! 3-D view: an offscreen wgpu renderer whose result is shown as an egui
//! image. Meshes are drawn flat-shaded (normals from screen-space
//! derivatives, so no per-vertex normals are stored), overhanging faces get a
//! tint, and everything above the clip height can be hidden for layer preview.
//! Optional view effects: shadows cast straight onto the plate, ambient
//! occlusion from the depth of the finished picture, and a vignette.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use rs_mesh::{Mat4, Mesh, Vec3};
use wgpu::util::DeviceExt;

const SAMPLES: u32 = 4;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Height the cast shadows are drawn at over the plate, mm: just enough to
/// win the depth test against the plate and its grid.
const SHADOW_LIFT_MM: f64 = 0.05;
/// Shadows fall along this direction (from a light above and a little to
/// the front-left, like the key light).
const SHADOW_DIR: [f64; 3] = [-0.22, 0.30, -1.0];
/// Inverse view-projection (64) + size and strengths (16) + eye (16).
const POST_UNIFORM_SIZE: u64 = 96;
/// Per-draw uniform block, padded to the dynamic-offset alignment.
const DRAW_STRIDE: u64 = 256;
const MAX_DRAWS: u64 = 4096;
/// view_proj (64) + eye (16) + params (16) + overhang (16) + range (16)
/// + build volume (32) + outside colour (16).
const CAMERA_UNIFORM_SIZE: u64 = 176;
/// model (64) + colour (16) + flags (16) + more flags (16).
const DRAW_UNIFORM_SIZE: u64 = 112;
/// How wide the build volume's exceeded edges are drawn, in pixels at the
/// camera's target.
const LIMIT_EDGE_PX: f64 = 3.0;
/// Stands for "no lower limit" in the clip range (f32 infinities are best
/// kept out of uniforms).
const NO_CLIP_FROM: f32 = -1.0e30;

const SHADER: &str = r#"
struct Camera {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: clip position (mm), y: overhang cos, z: overhang tint on (1/0),
    // w: clip axis (0 = X, 1 = Y, 2 = Z)
    params: vec4<f32>,
    // rgb: overhang tint colour, a: how strongly it is mixed in
    overhang: vec4<f32>,
    // x: everything before this along the clip axis is hidden too,
    // y: inverted (1/0): what lies between x and the clip position is hidden
    // instead
    range: vec4<f32>,
    // xyz: the build volume's low corner, w: what lies outside it is
    // marked (1/0)
    volume_min: vec4<f32>,
    // xyz: the build volume's high corner, w: how far past it (mm) still
    // counts as inside (a model standing on the plate touches it)
    volume_max: vec4<f32>,
    // rgb: the colour of what lies outside the build volume
    outside: vec4<f32>,
};
struct Draw {
    model: mat4x4<f32>,
    color: vec4<f32>,
    // x: unlit (1/0), y: ignores clip (1/0), z: overhangs tinted (1/0),
    // w: lies on the plate (1/0): lit as the plate, facing straight up
    flags: vec4<f32>,
    // x: printed (1/0): marked where it lies outside the build volume
    more: vec4<f32>,
};
@group(0) @binding(0) var<uniform> cam: Camera;
@group(1) @binding(0) var<uniform> draw: Draw;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs(@location(0) p: vec3<f32>) -> VOut {
    var o: VOut;
    let w = draw.model * vec4<f32>(p, 1.0);
    o.world = w.xyz;
    o.pos = cam.view_proj * w;
    return o;
}

@fragment
fn fs(v: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var along = v.world.z;
    if (cam.params.w < 0.5) {
        along = v.world.x;
    } else if (cam.params.w < 1.5) {
        along = v.world.y;
    }
    let inside = along <= cam.params.x && along >= cam.range.x;
    if (draw.flags.y < 0.5 && inside == (cam.range.y > 0.5)) {
        discard;
    }
    if (draw.flags.x > 0.5) {
        return draw.color;
    }
    // A shadow is a model flattened onto the plate: its slivers give no
    // usable normal, and it should light like the plate it lies on.
    var n = normalize(cross(dpdx(v.world), dpdy(v.world)));
    if (draw.flags.w > 0.5) {
        n = vec3<f32>(0.0, 0.0, 1.0);
    }
    let to_eye = normalize(cam.eye.xyz - v.world);
    if (dot(n, to_eye) < 0.0) {
        n = -n;
    }
    // Outward normal: front faces (counter-clockwise) face the camera.
    var outward = n;
    if (!front) {
        outward = -n;
    }
    let key = normalize(vec3<f32>(0.35, -0.55, 0.75));
    let fill = normalize(vec3<f32>(-0.6, 0.4, 0.2));
    let head = max(dot(n, to_eye), 0.0);
    let light = 0.30 + 0.45 * max(dot(n, key), 0.0) + 0.15 * max(dot(n, fill), 0.0) + 0.25 * head;
    var base = draw.color.rgb;
    if (cam.params.z > 0.5 && draw.flags.z > 0.5 && outward.z < -cam.params.y && front) {
        base = mix(base, cam.overhang.rgb, cam.overhang.a);
    }
    if (cam.volume_min.w > 0.5 && draw.more.x > 0.5) {
        // How far past the build volume this point lies, mm (not above
        // zero inside it). Worked out per pixel, so the mark follows the
        // model as it moves, turns or grows.
        let past = max(cam.volume_min.xyz - v.world, v.world - cam.volume_max.xyz);
        let beyond = max(max(past.x, past.y), past.z);
        // About a pixel and a half: the line where the limit is crossed.
        let edge = 1.5 * fwidth(beyond);
        if (beyond > cam.volume_max.w) {
            base = cam.outside.rgb;
            if (beyond < cam.volume_max.w + edge) {
                base = base * 0.6;
            }
        }
    }
    if (!front && draw.flags.w < 0.5) {
        // Inside of a cut or hollow: show it darker. (A flattened shadow
        // has faces both ways up; it is one even shade.)
        base = base * 0.55;
    }
    return vec4<f32>(base * light, draw.color.a);
}
"#;

/// Final pass over the finished picture: ambient occlusion from its depth
/// and a vignette. With both off it copies the picture unchanged.
const POST_SHADER: &str = r#"
struct Post {
    inv_view_proj: mat4x4<f32>,
    // xy: size in pixels, z: occlusion strength, w: vignette strength
    size: vec4<f32>,
    eye: vec4<f32>,
};
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var<uniform> post: Post;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle covering the screen.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

// World position under a pixel; w = 0 where nothing was drawn.
fn world_at(px: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(post.size.xy);
    let q = clamp(px, vec2<i32>(0, 0), size - vec2<i32>(1, 1));
    let d = textureLoad(depth, q, 0);
    if (d >= 1.0) {
        return vec4<f32>(0.0);
    }
    let uv = (vec2<f32>(q) + 0.5) / post.size.xy;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let w = post.inv_view_proj * ndc;
    return vec4<f32>(w.xyz / w.w, 1.0);
}

// The shorter of the steps to either neighbour: no normal across an edge.
fn step_to(p: vec3<f32>, a: vec4<f32>, b: vec4<f32>) -> vec3<f32> {
    let da = select(vec3<f32>(1e9), a.xyz - p, a.w > 0.0);
    let db = select(vec3<f32>(1e9), p - b.xyz, b.w > 0.0);
    return select(db, da, dot(da, da) < dot(db, db));
}

const SAMPLES: i32 = 12;
const RADIUS_PX: f32 = 14.0;

@fragment
fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(frag.xy);
    var c = textureLoad(picture, px, 0);
    if (post.size.z > 0.0) {
        let p = world_at(px);
        if (p.w > 0.0) {
            let dx = step_to(p.xyz, world_at(px + vec2<i32>(1, 0)), world_at(px - vec2<i32>(1, 0)));
            let dy = step_to(p.xyz, world_at(px + vec2<i32>(0, 1)), world_at(px - vec2<i32>(0, 1)));
            var n = normalize(cross(dx, dy));
            if (dot(n, post.eye.xyz - p.xyz) < 0.0) {
                n = -n;
            }
            // The sampling disc's radius in mm at this depth.
            let reach = max(sqrt(min(dot(dx, dx), dot(dy, dy))) * RADIUS_PX, 1e-3);
            // A different turn of the sample spiral per pixel.
            let turn = 6.2831853 * fract(52.9829189 * fract(0.06711056 * frag.x + 0.00583715 * frag.y));
            var occ = 0.0;
            for (var k = 0; k < SAMPLES; k++) {
                let a = f32(k) * 2.3999632 + turn;
                let r = RADIUS_PX * sqrt((f32(k) + 0.5) / f32(SAMPLES));
                let off = vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * r));
                let s = world_at(px + off);
                if (s.w <= 0.0) {
                    continue;
                }
                let v = s.xyz - p.xyz;
                let dist = length(v);
                let fall = 1.0 / (1.0 + (dist / reach) * (dist / reach));
                occ += max(dot(n, v) / (dist + 1e-4) - 0.1, 0.0) * fall;
            }
            let ao = clamp(1.0 - post.size.z * 1.6 * occ / f32(SAMPLES), 0.35, 1.0);
            c = vec4<f32>(c.rgb * ao, c.a);
        }
    }
    if (post.size.w > 0.0) {
        let d = length(frag.xy / post.size.xy - vec2<f32>(0.5)) * 1.41421;
        c = vec4<f32>(c.rgb * (1.0 - post.size.w * smoothstep(0.45, 1.05, d)), c.a);
    }
    return c;
}
"#;

/// General 4×4 inverse (Gauss-Jordan with pivoting), `None` if singular.
fn invert(m: &Mat4) -> Option<Mat4> {
    let mut a = m.0;
    let mut inv = Mat4::IDENTITY.0;
    for col in 0..4 {
        let pivot = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        inv.swap(col, pivot);
        let d = a[col][col];
        for k in 0..4 {
            a[col][k] /= d;
            inv[col][k] /= d;
        }
        for r in 0..4 {
            if r != col {
                let f = a[r][col];
                for k in 0..4 {
                    a[r][k] -= f * a[col][k];
                    inv[r][k] -= f * inv[col][k];
                }
            }
        }
    }
    Some(Mat4(inv))
}

/// Flattens a model onto the plate along `SHADOW_DIR`, just above it.
fn shadow_matrix() -> Mat4 {
    let [lx, ly, lz] = SHADOW_DIR;
    let (a, b) = (lx / lz, ly / lz);
    let h = SHADOW_LIFT_MM;
    Mat4([
        [1.0, 0.0, -a, a * h],
        [0.0, 1.0, -b, b * h],
        [0.0, 0.0, 0.0, h],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Column-major f32 matrix for WGSL.
fn mat_to_gpu(m: &Mat4) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = m.0[r][c] as f32;
        }
    }
    out
}

fn push_f32s(buf: &mut Vec<u8>, v: &[f32]) {
    for x in v {
        buf.extend_from_slice(&x.to_le_bytes());
    }
}

/// Orbit camera around a target, Z up.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub target: Vec3,
    /// Degrees around Z, 0 = looking along +Y.
    pub yaw: f64,
    /// Degrees above the horizon.
    pub pitch: f64,
    pub distance: f64,
    pub fov_deg: f64,
    /// Orthographic: no perspective; the view shows the same width at the
    /// target as the perspective view would.
    pub ortho: bool,
    /// Turned over, as on a resin printer: −Z is up on screen and `pitch`
    /// is measured from below, so the part hangs from the build plate.
    pub upside_down: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::new(0.0, 0.0, 20.0),
            yaw: -30.0,
            pitch: 28.0,
            distance: 330.0,
            fov_deg: 35.0,
            ortho: false,
            upside_down: false,
        }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        let (y, p) = (self.yaw.to_radians(), self.pitch.to_radians());
        let dir = Vec3::new(y.sin() * p.cos(), -y.cos() * p.cos(), p.sin() * self.up().z);
        self.target + dir * self.distance
    }

    /// The direction that is up on screen.
    pub fn up(&self) -> Vec3 {
        Vec3::new(0.0, 0.0, if self.upside_down { -1.0 } else { 1.0 })
    }

    fn view(&self) -> Mat4 {
        look_at(self.eye(), self.target, self.up())
    }

    fn proj(&self, aspect: f64) -> Mat4 {
        let far = self.distance * 10.0 + 1000.0;
        if self.ortho {
            // Depth reaches behind the eye too: nothing is "too close".
            return orthographic(self.half_height(), aspect, -far, far);
        }
        let near = (self.distance * 0.01).max(0.5);
        perspective(self.fov_deg.to_radians(), aspect, near, far)
    }

    /// Half the height the view shows at the target, mm.
    fn half_height(&self) -> f64 {
        self.distance * (self.fov_deg.to_radians() / 2.0).tan()
    }

    /// Where lighting looks from: the eye, or for the orthographic view a
    /// point far back along the view direction (the rays are parallel).
    pub fn light_eye(&self) -> Vec3 {
        if self.ortho {
            self.target + (self.eye() - self.target) * 1000.0
        } else {
            self.eye()
        }
    }

    pub fn view_proj(&self, aspect: f64) -> Mat4 {
        self.proj(aspect) * self.view()
    }

    /// Where `p` lands in normalised device coordinates (x right, y up,
    /// −1 to 1), or `None` behind the camera.
    pub fn project(&self, p: Vec3, aspect: f64) -> Option<[f64; 2]> {
        let m = self.view_proj(aspect);
        let c = [0, 1, 3].map(|r| m.0[r][0] * p.x + m.0[r][1] * p.y + m.0[r][2] * p.z + m.0[r][3]);
        (c[2] > 1e-9).then(|| [c[0] / c[2], c[1] / c[2]])
    }

    /// World-space ray through a point given in normalised device
    /// coordinates (x right, y up, both −1..1).
    pub fn ray(&self, ndc: [f64; 2], aspect: f64) -> (Vec3, Vec3) {
        let eye = self.eye();
        let fwd = (self.target - eye).normalized();
        let right = fwd.cross(self.up()).normalized();
        let up = right.cross(fwd);
        if self.ortho {
            let h = self.half_height();
            let back = self.distance * 10.0 + 1000.0;
            let at = self.target + right * (ndc[0] * h * aspect) + up * (ndc[1] * h);
            return (at - fwd * back, fwd);
        }
        let t = (self.fov_deg.to_radians() / 2.0).tan();
        let dir = (fwd + right * (ndc[0] * t * aspect) + up * (ndc[1] * t)).normalized();
        (eye, dir)
    }

    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * 0.35;
        self.pitch = (self.pitch + dy * 0.35).clamp(-89.0, 89.0);
    }

    pub fn pan(&mut self, dx: f64, dy: f64, viewport_height: f64) {
        let eye = self.eye();
        let fwd = (self.target - eye).normalized();
        let right = fwd.cross(self.up()).normalized();
        let up = right.cross(fwd);
        let scale = 2.0 * self.distance * (self.fov_deg.to_radians() / 2.0).tan()
            / viewport_height.max(1.0);
        self.target = self.target - right * (dx * scale) + up * (dy * scale);
    }

    pub fn zoom(&mut self, steps: f64) {
        self.distance = (self.distance * (-steps * 0.0015).exp()).clamp(5.0, 3000.0);
    }

    /// Zoom keeping what is under the pointer (at `ndc`) in place: the
    /// camera moves toward the point where the pointer's ray crosses the
    /// plane through the target.
    pub fn zoom_toward(&mut self, steps: f64, ndc: [f64; 2], aspect: f64) {
        let fwd = (self.target - self.eye()).normalized();
        let (o, d) = self.ray(ndc, aspect);
        let before = self.distance;
        self.zoom(steps);
        let along = d.dot(fwd);
        if along.abs() < 1e-9 {
            return;
        }
        let under = o + d * ((self.target - o).dot(fwd) / along);
        // Scaling the view about `under` keeps it where it was on screen.
        self.target = under + (self.target - under) * (self.distance / before);
    }

    pub fn set_view(&mut self, yaw: f64, pitch: f64) {
        self.yaw = yaw;
        self.pitch = pitch;
    }
}

fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let f = (target - eye).normalized();
    let s = f.cross(up).normalized();
    let u = s.cross(f);
    let mut m = Mat4::IDENTITY;
    m.0[0] = [s.x, s.y, s.z, -s.dot(eye)];
    m.0[1] = [u.x, u.y, u.z, -u.dot(eye)];
    m.0[2] = [-f.x, -f.y, -f.z, f.dot(eye)];
    m
}

/// Right-handed perspective with depth 0..1 (wgpu).
fn perspective(fovy: f64, aspect: f64, near: f64, far: f64) -> Mat4 {
    let f = 1.0 / (fovy / 2.0).tan();
    let mut m = Mat4::IDENTITY;
    m.0[0] = [f / aspect, 0.0, 0.0, 0.0];
    m.0[1] = [0.0, f, 0.0, 0.0];
    m.0[2] = [0.0, 0.0, far / (near - far), near * far / (near - far)];
    m.0[3] = [0.0, 0.0, -1.0, 0.0];
    m
}

/// Right-handed orthographic projection with depth 0..1 (wgpu), showing
/// ±`half_height` vertically; `near`/`far` are distances in front of the eye.
fn orthographic(half_height: f64, aspect: f64, near: f64, far: f64) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    m.0[0] = [1.0 / (half_height * aspect), 0.0, 0.0, 0.0];
    m.0[1] = [0.0, 1.0 / half_height, 0.0, 0.0];
    m.0[2] = [0.0, 0.0, 1.0 / (near - far), near / (near - far)];
    m.0[3] = [0.0, 0.0, 0.0, 1.0];
    m
}

/// One thing to draw this frame.
#[derive(Clone)]
pub struct DrawItem {
    pub mesh: Arc<Mesh>,
    pub transform: Mat4,
    pub color: [f32; 4],
    pub unlit: bool,
    pub ignore_clip: bool,
    /// Draw `mesh.positions` as line pieces (pairs of points), not triangles.
    pub lines: bool,
    /// Tint its overhanging faces when the frame asks for it (models only).
    pub tint_overhangs: bool,
    /// Throws a shadow on the plate when shadows are on (models, supports).
    pub casts_shadow: bool,
    /// Printed material (models, supports, rafts): coloured where it lies
    /// outside the build volume when the frame marks that.
    pub marks_outside: bool,
}

/// How the frame marks what lies outside the build volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutsideMark {
    /// Colour of what lies outside, and of the volume's exceeded edges.
    pub color: [f32; 4],
    /// The volume's sides something reaches past: −X, +X, −Y, +Y, bottom
    /// (below the plate) and top (taller than the printer).
    pub sides: [bool; 6],
}

/// The build volume's twelve edges as (from, to) corner signs, the sign
/// of 0 meaning z = 0 and of 1 the top: bottom four, top four, uprights.
const VOLUME_EDGES: [([i8; 3], [i8; 3]); 12] = [
    ([-1, -1, 0], [1, -1, 0]),
    ([-1, 1, 0], [1, 1, 0]),
    ([-1, -1, 0], [-1, 1, 0]),
    ([1, -1, 0], [1, 1, 0]),
    ([-1, -1, 1], [1, -1, 1]),
    ([-1, 1, 1], [1, 1, 1]),
    ([-1, -1, 1], [-1, 1, 1]),
    ([1, -1, 1], [1, 1, 1]),
    ([-1, -1, 0], [-1, -1, 1]),
    ([1, -1, 0], [1, -1, 1]),
    ([1, 1, 0], [1, 1, 1]),
    ([-1, 1, 0], [-1, 1, 1]),
];

/// The edges round each side of the build volume, in [`OutsideMark::sides`]
/// order.
const SIDE_EDGES: [[usize; 4]; 6] = [
    [2, 6, 8, 11],
    [3, 7, 9, 10],
    [0, 4, 8, 9],
    [1, 5, 10, 11],
    [0, 1, 2, 3],
    [4, 5, 6, 7],
];

/// Where the build volume's exceeded edges are drawn: each a thin bar
/// (a unit cube stretched along the edge), `thick` mm across.
fn limit_edges(plate: [f64; 3], sides: [bool; 6], thick: f64) -> Vec<Mat4> {
    let mut on = [false; 12];
    for (side, edges) in sides.iter().zip(SIDE_EDGES) {
        if *side {
            for e in edges {
                on[e] = true;
            }
        }
    }
    let half = [plate[0] / 2.0, plate[1] / 2.0];
    let corner = |c: [i8; 3]| {
        Vec3::new(
            f64::from(c[0]) * half[0],
            f64::from(c[1]) * half[1],
            f64::from(c[2]) * plate[2],
        )
    };
    VOLUME_EDGES
        .iter()
        .zip(on)
        .filter(|(_, on)| *on)
        .map(|((a, b), _)| {
            let (a, b) = (corner(*a), corner(*b));
            let d = b - a;
            let size = Vec3::new(d.x.abs() + thick, d.y.abs() + thick, d.z.abs() + thick);
            Mat4::translation((a + b) * 0.5) * Mat4::scale(size)
        })
        .collect()
}

/// One draw's settings, as the shader's `Draw` block takes them.
struct Slot {
    transform: Mat4,
    color: [f32; 4],
    unlit: bool,
    ignore_clip: bool,
    tint: bool,
    on_plate: bool,
    marks_outside: bool,
}

impl Slot {
    /// Lit, whole (not cut by the clip), untinted and unmarked.
    fn new(transform: Mat4, color: [f32; 4]) -> Self {
        Self {
            transform,
            color,
            unlit: false,
            ignore_clip: true,
            tint: false,
            on_plate: false,
            marks_outside: false,
        }
    }
}

/// Optional looks for the 3-D view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewEffects {
    /// Models and supports cast shadows straight down onto the plate.
    pub shadows: bool,
    /// Creases and contact with the plate darken (ambient occlusion).
    pub ambient_occlusion: bool,
    /// The view's corners darken.
    pub vignette: bool,
    /// Colour of a shadow on the plate.
    pub shadow_color: [f32; 4],
}

#[cfg(test)]
impl ViewEffects {
    /// None of the looks, for tests.
    pub const NONE: Self = Self {
        shadows: false,
        ambient_occlusion: false,
        vignette: false,
        shadow_color: [0.0, 0.0, 0.0, 1.0],
    };
}

/// View-wide settings for a frame.
pub struct FrameSettings {
    /// Everything past this position along `clip_axis` is hidden.
    pub clip_at: f64,
    /// And everything before this one (`f64::NEG_INFINITY` for nothing).
    pub clip_from: f64,
    /// 0 = X, 1 = Y, 2 = Z.
    pub clip_axis: usize,
    /// Hide what lies between `clip_from` and `clip_at` instead, showing
    /// the rest.
    pub clip_invert: bool,
    pub overhang_tint: bool,
    pub overhang_deg: f64,
    pub plate: [f64; 3],
    pub background: [f64; 3],
    /// rgb + mix strength.
    pub overhang_color: [f32; 4],
    pub plate_color: [f32; 4],
    pub grid_color: [f32; 4],
    pub effects: ViewEffects,
    /// Mark what reaches outside the build volume (the plate's box).
    pub outside: Option<OutsideMark>,
    /// Other build plates drawn beside this one (the project's other
    /// plates), each the same size as `plate`.
    pub other_plates: Vec<OtherPlate>,
}

/// A build plate drawn beside the one being worked on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OtherPlate {
    /// Where its middle is, mm, from the middle of the plate worked on.
    pub offset: [f64; 2],
    pub plate_color: [f32; 4],
    pub grid_color: [f32; 4],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    /// Keeps the source alive so the pointer key stays unique.
    _source: Arc<Mesh>,
}

struct Targets {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    resolve: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// The finished picture egui shows, after the effects pass.
    #[cfg_attr(not(test), allow(dead_code))]
    post_tex: wgpu::Texture,
    post: wgpu::TextureView,
    post_bg: wgpu::BindGroup,
}

pub struct Viewport {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Arc<egui::mutex::RwLock<egui_wgpu::Renderer>>,
    tri_pipeline: wgpu::RenderPipeline,
    see_through_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    post_pipeline: wgpu::RenderPipeline,
    post_layout: wgpu::BindGroupLayout,
    post_buf: wgpu::Buffer,
    camera_buf: wgpu::Buffer,
    camera_bg: wgpu::BindGroup,
    draw_buf: wgpu::Buffer,
    draw_bg: wgpu::BindGroup,
    meshes: HashMap<usize, GpuMesh>,
    plate: Option<(GpuMesh, GpuMesh, [f64; 3])>,
    /// A unit cube, stretched into each exceeded edge of the build volume.
    limit_edge: Option<GpuMesh>,
    targets: Option<Targets>,
    texture_id: Option<egui::TextureId>,
    pub camera: Camera,
    /// The GPU it draws on, for other views on it ([`Viewport::render_state`]).
    render_state: egui_wgpu::RenderState,
    /// Colour format the egui renderer draws in (whole-window test pictures).
    #[cfg(test)]
    ui_format: wgpu::TextureFormat,
}

impl Viewport {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = rs.device.clone();
        let queue = rs.queue.clone();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform_layout = |dynamic: bool, size: u64| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: dynamic,
                        min_binding_size: wgpu::BufferSize::new(size),
                    },
                    count: None,
                }],
            })
        };
        let camera_layout = uniform_layout(false, CAMERA_UNIFORM_SIZE);
        let draw_layout = uniform_layout(true, DRAW_UNIFORM_SIZE);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewport layout"),
            bind_group_layouts: &[Some(&camera_layout), Some(&draw_layout)],
            immediate_size: 0,
        });
        let pipeline = |topology: wgpu::PrimitiveTopology, label: &str, depth_write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let tri_pipeline = pipeline(wgpu::PrimitiveTopology::TriangleList, "triangles", true);
        // Translucent things are drawn last without hiding what is behind them.
        let see_through_pipeline =
            pipeline(wgpu::PrimitiveTopology::TriangleList, "see-through", false);
        let line_pipeline = pipeline(wgpu::PrimitiveTopology::LineList, "lines", true);
        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("view effects shader"),
            source: wgpu::ShaderSource::Wgsl(POST_SHADER.into()),
        });
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view effects"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: true,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(POST_UNIFORM_SIZE),
                    },
                    count: None,
                },
            ],
        });
        let post_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("view effects"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("view effects layout"),
                    bind_group_layouts: &[Some(&post_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let post_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view effects"),
            size: POST_UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: CAMERA_UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let draw_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draws"),
            size: DRAW_STRIDE * MAX_DRAWS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });
        let draw_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &draw_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &draw_buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(DRAW_UNIFORM_SIZE),
                }),
            }],
        });
        Self {
            device,
            queue,
            renderer: rs.renderer.clone(),
            tri_pipeline,
            see_through_pipeline,
            line_pipeline,
            post_pipeline,
            post_layout,
            post_buf,
            camera_buf,
            camera_bg,
            draw_buf,
            draw_bg,
            meshes: HashMap::new(),
            plate: None,
            limit_edge: None,
            targets: None,
            texture_id: None,
            camera: Camera::default(),
            render_state: rs.clone(),
            #[cfg(test)]
            ui_format: rs.target_format,
        }
    }

    /// The GPU and egui renderer this view draws with, to make another view
    /// on them (with its own picture and camera) with [`Viewport::new`].
    pub fn render_state(&self) -> &egui_wgpu::RenderState {
        &self.render_state
    }

    fn upload(&self, mesh: &Arc<Mesh>, indices: Option<Vec<u32>>) -> GpuMesh {
        let mut v = Vec::with_capacity(mesh.positions.len() * 12);
        for p in &mesh.positions {
            push_f32s(&mut v, p);
        }
        let idx: Vec<u32> =
            indices.unwrap_or_else(|| mesh.triangles.iter().flatten().copied().collect());
        let mut ib = Vec::with_capacity(idx.len() * 4);
        for i in &idx {
            ib.extend_from_slice(&i.to_le_bytes());
        }
        // wgpu needs non-empty buffers.
        if v.is_empty() {
            v.resize(12, 0);
        }
        if ib.is_empty() {
            ib.resize(4, 0);
        }
        GpuMesh {
            vertices: self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("vertices"),
                    contents: &v,
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            indices: self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("indices"),
                    contents: &ib,
                    usage: wgpu::BufferUsages::INDEX,
                }),
            index_count: idx.len() as u32,
            _source: mesh.clone(),
        }
    }

    /// Drop GPU copies of meshes that are no longer drawn.
    fn retain_meshes(&mut self, items: &[DrawItem]) {
        let live: std::collections::HashSet<usize> = items
            .iter()
            .map(|d| Arc::as_ptr(&d.mesh) as usize)
            .collect();
        self.meshes.retain(|k, _| live.contains(k));
    }

    fn ensure_plate(&mut self, size: [f64; 3]) {
        if matches!(&self.plate, Some((_, _, s)) if *s == size) {
            return;
        }
        let (hx, hy) = (size[0] / 2.0, size[1] / 2.0);
        let plate = Arc::new(rs_mesh::cuboid(
            Vec3::new(-hx, -hy, -0.6),
            Vec3::new(hx, hy, -0.05),
        ));
        // Grid every 10 mm plus the outline and the build-volume edges.
        let mut pos: Vec<[f32; 3]> = Vec::new();
        let mut idx: Vec<u32> = Vec::new();
        let mut line = |a: [f64; 3], b: [f64; 3]| {
            let n = pos.len() as u32;
            pos.push(a.map(|x| x as f32));
            pos.push(b.map(|x| x as f32));
            idx.extend([n, n + 1]);
        };
        let mut x = 0.0;
        while x <= hx {
            for s in [-1.0, 1.0] {
                line([s * x, -hy, 0.0], [s * x, hy, 0.0]);
            }
            x += 10.0;
        }
        let mut y = 0.0;
        while y <= hy {
            for s in [-1.0, 1.0] {
                line([-hx, s * y, 0.0], [hx, s * y, 0.0]);
            }
            y += 10.0;
        }
        let z = size[2];
        for (a, b) in [
            ([-hx, -hy], [hx, -hy]),
            ([hx, -hy], [hx, hy]),
            ([hx, hy], [-hx, hy]),
            ([-hx, hy], [-hx, -hy]),
        ] {
            line([a[0], a[1], z], [b[0], b[1], z]);
            line([a[0], a[1], 0.0], [a[0], a[1], z]);
        }
        let grid = Arc::new(Mesh {
            positions: pos,
            triangles: Vec::new(),
        });
        let plate_gpu = self.upload(&plate, None);
        let grid_gpu = self.upload(&grid, Some(idx));
        self.plate = Some((plate_gpu, grid_gpu, size));
    }

    fn ensure_targets(&mut self, size: [u32; 2]) -> egui::TextureId {
        if let (Some(t), Some(id)) = (&self.targets, self.texture_id)
            && t.size == size
        {
            return id;
        }
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let texture = |samples: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let tex = |samples: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            texture(samples, format, usage).create_view(&Default::default())
        };
        let msaa = tex(
            SAMPLES,
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let resolve = tex(
            1,
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = tex(
            SAMPLES,
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let post_tex = texture(
            1,
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let post = post_tex.create_view(&Default::default());
        let post_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view effects"),
            layout: &self.post_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&resolve),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.post_buf.as_entire_binding(),
                },
            ],
        });
        let mut renderer = self.renderer.write();
        let id = match self.texture_id {
            Some(id) => {
                renderer.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &post,
                    wgpu::FilterMode::Linear,
                    id,
                );
                id
            }
            None => renderer.register_native_texture(&self.device, &post, wgpu::FilterMode::Linear),
        };
        drop(renderer);
        self.texture_id = Some(id);
        self.targets = Some(Targets {
            size,
            msaa,
            resolve,
            depth,
            post_tex,
            post,
            post_bg,
        });
        id
    }

    /// Render the scene into the offscreen texture and return its egui id.
    pub fn render(
        &mut self,
        size_px: [u32; 2],
        items: &[DrawItem],
        fs: &FrameSettings,
    ) -> egui::TextureId {
        let size = [size_px[0].clamp(16, 8192), size_px[1].clamp(16, 8192)];
        let id = self.ensure_targets(size);
        self.ensure_plate(fs.plate);
        self.retain_meshes(items);
        for d in items {
            let key = Arc::as_ptr(&d.mesh) as usize;
            if !self.meshes.contains_key(&key) {
                let pairs = d
                    .lines
                    .then(|| (0..d.mesh.positions.len() as u32 & !1).collect());
                let g = self.upload(&d.mesh, pairs);
                self.meshes.insert(key, g);
            }
        }
        let aspect = f64::from(size[0]) / f64::from(size[1]);
        let mut cam = Vec::with_capacity(CAMERA_UNIFORM_SIZE as usize);
        push_f32s(&mut cam, &mat_to_gpu(&self.camera.view_proj(aspect)));
        let eye = self.camera.light_eye();
        push_f32s(&mut cam, &[eye.x as f32, eye.y as f32, eye.z as f32, 1.0]);
        push_f32s(
            &mut cam,
            &[
                fs.clip_at as f32,
                fs.overhang_deg.to_radians().cos() as f32,
                if fs.overhang_tint { 1.0 } else { 0.0 },
                fs.clip_axis.min(2) as f32,
            ],
        );
        push_f32s(&mut cam, &fs.overhang_color);
        let from = if fs.clip_from.is_finite() {
            fs.clip_from as f32
        } else {
            NO_CLIP_FROM
        };
        push_f32s(
            &mut cam,
            &[from, f32::from(u8::from(fs.clip_invert)), 0.0, 0.0],
        );
        let [px, py, pz] = fs.plate.map(|v| v as f32);
        let marked = f32::from(u8::from(fs.outside.is_some()));
        push_f32s(&mut cam, &[-px / 2.0, -py / 2.0, 0.0, marked]);
        push_f32s(
            &mut cam,
            &[px / 2.0, py / 2.0, pz, crate::edit::OUTSIDE_EPS_MM as f32],
        );
        push_f32s(&mut cam, &fs.outside.map_or([0.0; 4], |o| o.color));
        self.queue.write_buffer(&self.camera_buf, 0, &cam);

        // Draw list: plate, grid, then items (opaque first, translucent
        // last), their shadows and the build volume's exceeded edges.
        let plate_draw = |color: [f32; 4], unlit: bool| Slot {
            unlit,
            ..Slot::new(Mat4::IDENTITY, color)
        };
        let mut draws: Vec<Slot> = vec![
            plate_draw(fs.plate_color, false),
            plate_draw(fs.grid_color, true),
        ];
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&i| items[i].color[3] < 1.0);
        for &i in &order {
            let d = &items[i];
            draws.push(Slot {
                unlit: d.unlit,
                ignore_clip: d.ignore_clip,
                tint: d.tint_overhangs,
                marks_outside: d.marks_outside,
                ..Slot::new(d.transform, d.color)
            });
        }
        // Shadows from above only: seen from below the plate hides them.
        let shadows = fs.effects.shadows && eye.z >= 0.0;
        let first_shadow = draws.len();
        let casters: Vec<usize> = if shadows {
            order
                .iter()
                .copied()
                .filter(|&i| items[i].casts_shadow && !items[i].lines)
                .collect()
        } else {
            Vec::new()
        };
        let flatten = shadow_matrix();
        for &i in &casters {
            draws.push(Slot {
                on_plate: true,
                ..Slot::new(flatten * items[i].transform, fs.effects.shadow_color)
            });
        }
        let first_edge = draws.len();
        if let Some(mark) = fs.outside {
            // A few pixels wide where the camera looks.
            let mm_per_px = 2.0 * self.camera.half_height() / f64::from(size[1]);
            for m in limit_edges(fs.plate, mark.sides, LIMIT_EDGE_PX * mm_per_px) {
                draws.push(Slot {
                    unlit: true,
                    ..Slot::new(m, mark.color)
                });
            }
            if draws.len() > first_edge && self.limit_edge.is_none() {
                let cube = Arc::new(rs_mesh::cuboid(
                    Vec3::new(-0.5, -0.5, -0.5),
                    Vec3::new(0.5, 0.5, 0.5),
                ));
                self.limit_edge = Some(self.upload(&cube, None));
            }
        }
        // The other plates, each its plate and grid.
        let first_other = draws.len();
        for o in &fs.other_plates {
            let at = Mat4::translation(Vec3::new(o.offset[0], o.offset[1], 0.0));
            draws.push(Slot::new(at, o.plate_color));
            draws.push(Slot {
                unlit: true,
                ..Slot::new(at, o.grid_color)
            });
        }
        let draws = &draws[..draws.len().min(MAX_DRAWS as usize)];
        let mut ub = vec![0u8; draws.len() * DRAW_STRIDE as usize];
        let flag = |on: bool| f32::from(u8::from(on));
        for (k, d) in draws.iter().enumerate() {
            let mut b = Vec::with_capacity(DRAW_UNIFORM_SIZE as usize);
            push_f32s(&mut b, &mat_to_gpu(&d.transform));
            push_f32s(&mut b, &d.color);
            push_f32s(
                &mut b,
                &[
                    flag(d.unlit),
                    flag(d.ignore_clip),
                    flag(d.tint),
                    flag(d.on_plate),
                ],
            );
            push_f32s(&mut b, &[flag(d.marks_outside), 0.0, 0.0, 0.0]);
            let off = k * DRAW_STRIDE as usize;
            ub[off..off + b.len()].copy_from_slice(&b);
        }
        self.queue.write_buffer(&self.draw_buf, 0, &ub);

        let t = self.targets.as_ref().expect("targets created above");
        let bg = fs.background;
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("viewport"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.msaa,
                    depth_slice: None,
                    resolve_target: Some(&t.resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0],
                            g: bg[1],
                            b: bg[2],
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        // The effects pass reads it.
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.camera_bg, &[]);
            let (plate, grid, _) = self.plate.as_ref().expect("plate created above");
            let draw_mesh = |pass: &mut wgpu::RenderPass<'_>, k: usize, g: &GpuMesh| {
                pass.set_bind_group(1, &self.draw_bg, &[(k as u64 * DRAW_STRIDE) as u32]);
                pass.set_vertex_buffer(0, g.vertices.slice(..));
                pass.set_index_buffer(g.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..g.index_count, 0, 0..1);
            };
            // From below, the plate would hide the models' undersides:
            // only its grid is drawn then.
            if eye.z >= 0.0 {
                pass.set_pipeline(&self.tri_pipeline);
                draw_mesh(&mut pass, 0, plate);
            }
            pass.set_pipeline(&self.line_pipeline);
            draw_mesh(&mut pass, 1, grid);
            pass.set_pipeline(&self.tri_pipeline);
            for (k, &i) in casters.iter().enumerate() {
                let slot = first_shadow + k;
                if slot >= draws.len() {
                    break;
                }
                let key = Arc::as_ptr(&items[i].mesh) as usize;
                if let Some(g) = self.meshes.get(&key) {
                    draw_mesh(&mut pass, slot, g);
                }
            }
            for (slot, &i) in order
                .iter()
                .enumerate()
                .take(draws.len().min(first_shadow) - 2)
            {
                pass.set_pipeline(if items[i].lines {
                    &self.line_pipeline
                } else if items[i].color[3] < 1.0 {
                    &self.see_through_pipeline
                } else {
                    &self.tri_pipeline
                });
                let key = Arc::as_ptr(&items[i].mesh) as usize;
                if let Some(g) = self.meshes.get(&key) {
                    draw_mesh(&mut pass, slot + 2, g);
                }
            }
            if let Some(edge) = &self.limit_edge {
                pass.set_pipeline(&self.tri_pipeline);
                for slot in first_edge..first_other.min(draws.len()) {
                    draw_mesh(&mut pass, slot, edge);
                }
            }
            for slot in (first_other..draws.len()).step_by(2) {
                if eye.z >= 0.0 {
                    pass.set_pipeline(&self.tri_pipeline);
                    draw_mesh(&mut pass, slot, plate);
                }
                if slot + 1 < draws.len() {
                    pass.set_pipeline(&self.line_pipeline);
                    draw_mesh(&mut pass, slot + 1, grid);
                }
            }
        }
        let mut post = Vec::with_capacity(POST_UNIFORM_SIZE as usize);
        let inv = invert(&self.camera.view_proj(aspect)).unwrap_or(Mat4::IDENTITY);
        push_f32s(&mut post, &mat_to_gpu(&inv));
        push_f32s(
            &mut post,
            &[
                size[0] as f32,
                size[1] as f32,
                if fs.effects.ambient_occlusion {
                    1.0
                } else {
                    0.0
                },
                if fs.effects.vignette { 0.45 } else { 0.0 },
            ],
        );
        push_f32s(&mut post, &[eye.x as f32, eye.y as f32, eye.z as f32, 1.0]);
        self.queue.write_buffer(&self.post_buf, 0, &post);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view effects"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.post,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.post_pipeline);
            pass.set_bind_group(0, &t.post_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        id
    }
}

#[cfg(test)]
/// Run a future that needs no outside wake-ups (wgpu setup on native).
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

/// A viewport on a window-less GPU device, or `None` without a GPU.
#[cfg(test)]
pub(crate) fn headless_viewport() -> Option<Viewport> {
    let config = egui_wgpu::WgpuConfiguration::default();
    let instance = block_on(config.wgpu_setup.new_instance());
    let rs = block_on(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        egui_wgpu::RendererOptions::default(),
    ))
    .ok()?;
    Some(Viewport::new(&rs))
}

#[cfg(test)]
impl Viewport {
    /// The last rendered frame, RGBA rows (width a multiple of 64).
    pub(crate) fn read_pixels(&self) -> Vec<[u8; 4]> {
        let t = self.targets.as_ref().expect("rendered");
        self.read_texture(&t.post_tex, t.size)
    }

    /// RGBA rows of a texture with COPY_SRC (width a multiple of 64).
    fn read_texture(&self, texture: &wgpu::Texture, [w, h]: [u32; 2]) -> Vec<[u8; 4]> {
        assert_eq!(w % 64, 0, "rows must be 256-byte aligned");
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(w * h * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([enc.finish()]);
        buf.slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let data = buf.slice(..).get_mapped_range().expect("mapped").to_vec();
        let mut px = data.as_chunks::<4>().0.to_vec();
        if matches!(
            texture.format(),
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for p in &mut px {
                p.swap(0, 2);
            }
        }
        px
    }

    /// Hand egui's texture changes (fonts, images) to its renderer.
    pub(crate) fn apply_ui_textures(&self, delta: &egui::TexturesDelta) {
        let mut r = self.renderer.write();
        for (id, images) in &delta.set {
            for image in images {
                r.update_texture(&self.device, &self.queue, *id, image);
            }
        }
        for id in &delta.free {
            r.free_texture(id);
        }
    }

    /// Draw a whole egui frame (as the window would show it) and read it
    /// back as RGBA rows. `size` is in pixels, width a multiple of 64.
    pub(crate) fn paint_ui(
        &self,
        ctx: &egui::Context,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
        size: [u32; 2],
    ) -> Vec<[u8; 4]> {
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window picture"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.ui_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let prims = ctx.tessellate(shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point,
        };
        let mut enc = self.device.create_command_encoder(&Default::default());
        let mut r = self.renderer.write();
        let extra = r.update_buffers(&self.device, &self.queue, &mut enc, &prims, &screen);
        {
            let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window picture"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            r.render(&mut pass.forget_lifetime(), &prims, &screen);
        }
        drop(r);
        self.queue
            .submit(extra.into_iter().chain(std::iter::once(enc.finish())));
        self.read_texture(&target, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_maps_target_to_centre() {
        let cam = Camera::default();
        let m = cam.view_proj(1.5);
        let t = cam.target;
        let clip =
            [0, 1, 2, 3].map(|r| m.0[r][0] * t.x + m.0[r][1] * t.y + m.0[r][2] * t.z + m.0[r][3]);
        assert!((clip[0] / clip[3]).abs() < 1e-9 && (clip[1] / clip[3]).abs() < 1e-9);
        let depth = clip[2] / clip[3];
        assert!(depth > 0.0 && depth < 1.0, "{depth}");
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        for ortho in [false, true] {
            let mut cam = Camera {
                ortho,
                ..Camera::default()
            };
            let ndc = [0.5, -0.4];
            let (o, d) = cam.ray(ndc, 1.5);
            let fwd = (cam.target - cam.eye()).normalized();
            let under = o + d * ((cam.target - o).dot(fwd) / d.dot(fwd));
            for steps in [400.0, -900.0] {
                let distance = cam.distance;
                cam.zoom_toward(steps, ndc, 1.5);
                assert!(cam.distance != distance);
                let back = cam.project(under, 1.5).expect("in front");
                assert!(
                    (back[0] - ndc[0]).abs() < 1e-6 && (back[1] - ndc[1]).abs() < 1e-6,
                    "ortho {ortho}: {back:?}"
                );
            }
        }
    }

    #[test]
    fn rays_and_projection_agree_in_both_cameras() {
        for ortho in [false, true] {
            let cam = Camera {
                ortho,
                ..Camera::default()
            };
            let ndc = [0.4, -0.3];
            let (o, d) = cam.ray(ndc, 1.5);
            // Any point along the ray lands where the ray was cast from,
            // nearer than the target and farther.
            for t in [100.0, cam.distance, 600.0] {
                let back = cam.project(o + d * t, 1.5).expect("in front");
                assert!(
                    (back[0] - ndc[0]).abs() < 1e-6 && (back[1] - ndc[1]).abs() < 1e-6,
                    "ortho {ortho}, t {t}: {back:?}"
                );
            }
        }
        // Orthographic rays are parallel; the view is as wide at the target.
        let cam = Camera {
            ortho: true,
            ..Camera::default()
        };
        assert_eq!(cam.ray([0.9, 0.9], 1.0).1, cam.ray([-0.9, 0.0], 1.0).1);
        // Where the right-edge ray crosses the plane through the target.
        let edge = |c: &Camera| {
            let (o, d) = c.ray([1.0, 0.0], 1.0);
            let fwd = (c.target - c.eye()).normalized();
            let t = (c.target - o).dot(fwd) / d.dot(fwd);
            (o + d * t - c.target).length()
        };
        assert!((edge(&cam) - edge(&Camera::default())).abs() < 1e-6);
    }

    #[test]
    fn centre_ray_points_at_target() {
        let cam = Camera::default();
        let (o, d) = cam.ray([0.0, 0.0], 1.5);
        let to_target = (cam.target - o).normalized();
        assert!((d.dot(to_target) - 1.0).abs() < 1e-9);
    }

    fn settings(clip_at: f64) -> FrameSettings {
        FrameSettings {
            clip_at,
            clip_from: f64::NEG_INFINITY,
            clip_axis: 2,
            clip_invert: false,
            overhang_tint: false,
            overhang_deg: 45.0,
            plate: [100.0, 60.0, 200.0],
            background: [0.0, 0.0, 0.0],
            overhang_color: [1.0, 0.0, 0.0, 0.0],
            plate_color: [0.2, 0.2, 0.2, 1.0],
            grid_color: [0.3, 0.3, 0.3, 1.0],
            effects: ViewEffects::NONE,
            outside: None,
            other_plates: Vec::new(),
        }
    }

    fn item(mesh: &Arc<Mesh>, color: [f32; 4]) -> DrawItem {
        DrawItem {
            mesh: mesh.clone(),
            transform: Mat4::IDENTITY,
            color,
            unlit: true,
            ignore_clip: false,
            lines: false,
            tint_overhangs: false,
            casts_shadow: false,
            marks_outside: false,
        }
    }

    #[test]
    fn general_inverse_undoes_a_projection() {
        let cam = Camera::default();
        let m = cam.view_proj(1.5);
        let i = invert(&m).expect("invertible");
        let id = m * i;
        for (r, row) in id.0.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-9, "{r},{c}: {v}");
            }
        }
        assert!(invert(&Mat4([[0.0; 4]; 4])).is_none());
    }

    /// The view effects on the GPU: a block's shadow lands on the plate
    /// away from the light, occlusion darkens the plate where it meets the
    /// block but not open plate, and the vignette darkens only the corners.
    #[test]
    fn gpu_view_effects_shadow_occlusion_vignette() {
        let Some(mut vp) = headless_viewport() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        vp.camera = Camera {
            target: Vec3::new(0.0, 0.0, 0.0),
            yaw: 0.0,
            pitch: 60.0,
            distance: 160.0,
            fov_deg: 35.0,
            ortho: false,
            upside_down: false,
        };
        let block = Arc::new(rs_mesh::cuboid(
            Vec3::new(-10.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 20.0),
        ));
        let mut solid = item(&block, [0.9, 0.5, 0.3, 1.0]);
        solid.unlit = false;
        solid.casts_shadow = true;
        let (w, h) = (128u32, 128u32);
        let at = |vp: &Viewport, px: &[[u8; 4]], x: f64, y: f64| {
            let n = vp
                .camera
                .project(Vec3::new(x, y, 0.0), 1.0)
                .expect("in view");
            let col = ((n[0] + 1.0) / 2.0 * f64::from(w)) as u32;
            let row = ((1.0 - n[1]) / 2.0 * f64::from(h)) as u32;
            let c = px[(row * w + col) as usize];
            u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])
        };
        let frame = |vp: &mut Viewport, effects: ViewEffects| {
            let mut fs = settings(1e9);
            fs.plate_color = [0.6, 0.6, 0.6, 1.0];
            fs.background = [0.5, 0.5, 0.5];
            fs.effects = effects;
            vp.render([w, h], &[solid.clone()], &fs);
            vp.read_pixels()
        };
        let plain = frame(&mut vp, ViewEffects::NONE);

        // Shadow: the light comes from +X/-Y, so the plate beside the block
        // towards -X is dark and the same spot towards +X is not.
        let shadowed = frame(
            &mut vp,
            ViewEffects {
                shadows: true,
                shadow_color: [0.1, 0.1, 0.1, 1.0],
                ..ViewEffects::NONE
            },
        );
        let (dark, lit) = (
            at(&vp, &shadowed, -12.0, 4.0),
            at(&vp, &shadowed, 12.0, 4.0),
        );
        assert!(dark + 60 < lit, "shadow {dark} vs open plate {lit}");
        assert_eq!(lit, at(&vp, &plain, 12.0, 4.0));

        // Occlusion: darker right at the block's foot, open plate the same.
        let ao = frame(
            &mut vp,
            ViewEffects {
                ambient_occlusion: true,
                ..ViewEffects::NONE
            },
        );
        let (foot, foot_plain) = (at(&vp, &ao, 11.0, -2.0), at(&vp, &plain, 11.0, -2.0));
        assert!(
            foot + 30 < foot_plain,
            "foot {foot} vs without {foot_plain}"
        );
        let (open, open_plain) = (at(&vp, &ao, 40.0, -20.0), at(&vp, &plain, 40.0, -20.0));
        assert!(
            open.abs_diff(open_plain) <= 6,
            "open plate {open} vs {open_plain}"
        );

        // Vignette: corners darker, centre unchanged.
        let vig = frame(
            &mut vp,
            ViewEffects {
                vignette: true,
                ..ViewEffects::NONE
            },
        );
        let sum = |c: [u8; 4]| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]);
        assert!(
            sum(vig[0]) + 60 < sum(plain[0]),
            "corner {:?} vs {:?}",
            vig[0],
            plain[0]
        );
        let mid = (h / 2 * w + w / 2) as usize;
        assert_eq!(vig[mid], plain[mid]);
    }

    /// A raft's flat top shows as one surface from a low angle, as when
    /// turning the view near the plate: no part of it is drawn as the dark
    /// inside of the slab. (Its top was once filled with triangles that
    /// overlapped the wrong way round where the outline bends in; at the
    /// same depth as the right ones they showed through as dark streaks
    /// that flickered while the view turned.)
    #[test]
    fn gpu_raft_top_shows_no_inside_from_low_angle() {
        let Some(mut vp) = headless_viewport() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        // A U on the plate (a notch 16 mm wide, 20 deep): the raft's
        // outline bends in around the notch.
        let model = rs_mesh::shapes::extrude(
            &[vec![
                [-20.0, -15.0],
                [20.0, -15.0],
                [20.0, 15.0],
                [8.0, 15.0],
                [8.0, -5.0],
                [-8.0, -5.0],
                [-8.0, 15.0],
                [-20.0, 15.0],
            ]],
            10.0,
        );
        // Well inside the footprint, clear of what the 1 mm rim hides.
        let inside = |x: f64, y: f64| {
            x.abs() <= 16.0 && (-11.0..=11.0).contains(&y) && (x.abs() >= 12.0 || y <= -9.0)
        };
        // The outline follows the notch all the way in.
        let f = rs_scene::FoundationSettings {
            concavity: 1.0,
            ..rs_supports::RaftShape::Wall.defaults()
        };
        let raft = rs_supports::build_raft(&rs_supports::RaftInput {
            settings: &f,
            model: &model,
            frame: Mat4::IDENTITY,
            plate_size: [200.0, 120.0],
            feet: &[],
        })
        .expect("raft");
        let mut slab = item(&Arc::new(raft), [0.8, 0.8, 0.8, 1.0]);
        slab.unlit = false;
        let (w, h) = (512u32, 512u32);
        for yaw in [0.0, 15.0, 35.0] {
            vp.camera = Camera {
                target: Vec3::new(0.0, 0.0, f.size),
                yaw,
                pitch: 25.0,
                distance: 70.0,
                fov_deg: 35.0,
                ortho: false,
                upside_down: false,
            };
            vp.render([w, h], &[slab.clone()], &settings(1e9));
            let px = vp.read_pixels();
            let mut shades = Vec::new();
            for i in -16..=16 {
                for j in -11..=11 {
                    let (x, y) = (f64::from(i), f64::from(j));
                    if !inside(x, y) {
                        continue;
                    }
                    let n = vp
                        .camera
                        .project(Vec3::new(x, y, f.size), 1.0)
                        .expect("in view");
                    let col = ((n[0] + 1.0) / 2.0 * f64::from(w)) as u32;
                    let row = ((1.0 - n[1]) / 2.0 * f64::from(h)) as u32;
                    let c = px[(row * w + col) as usize];
                    shades.push((u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]), (i, j)));
                }
            }
            // Lit from one side, the top shades a little across; the
            // inside is drawn at 55 % (about 76 % once in sRGB).
            let (lo, hi) = (shades.iter().min().unwrap(), shades.iter().max().unwrap());
            assert!(
                lo.0 * 100 >= hi.0 * 88,
                "yaw {yaw}: the top at {:?} is {} against {} at {:?}",
                lo.1,
                lo.0,
                hi.0,
                hi.1
            );
        }
    }

    /// Renders on the GPU and reads the picture back: the section cut,
    /// see-through models (skeleton view, keep-solid balls) and depth.
    #[test]
    fn gpu_frame_shows_cut_and_see_through() {
        let Some(mut vp) = headless_viewport() else {
            eprintln!("no GPU adapter: skipped");
            return;
        };
        // Looking straight along +Y at a 20 mm block standing on the plate.
        vp.camera = Camera {
            target: Vec3::new(0.0, 0.0, 10.0),
            yaw: 0.0,
            pitch: 0.0,
            distance: 120.0,
            fov_deg: 35.0,
            ortho: false,
            upside_down: false,
        };
        let block = Arc::new(rs_mesh::cuboid(
            Vec3::new(-10.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 20.0),
        ));
        let ball = Arc::new(rs_mesh::cuboid(
            Vec3::new(-3.0, -3.0, 7.0),
            Vec3::new(3.0, 3.0, 13.0),
        ));
        let (w, h) = (128u32, 128u32);
        let centre = |px: &[[u8; 4]]| px[(h / 2 * w + w / 2) as usize];
        let at_z = |px: &[[u8; 4]], dz: i32| {
            // Rows above/below the centre (z 10): 128 px span ~75 mm here.
            px[((h as i32 / 2 - dz) as u32 * w + w / 2) as usize]
        };
        let red = [0.9, 0.1, 0.1, 1.0];
        let blue = [0.1, 0.1, 0.9, 1.0];

        // Opaque block hides the inner part.
        vp.render(
            [w, h],
            &[item(&block, red), item(&ball, blue)],
            &settings(1e9),
        );
        let px = vp.read_pixels();
        let c = centre(&px);
        assert!(c[0] > 200 && c[2] < 120, "opaque block: {c:?}");

        // See-through block shows the opaque part inside it.
        let ghost = [0.9, 0.1, 0.1, crate::ui_kit::tokens::color::SKELETON_ALPHA];
        vp.render(
            [w, h],
            &[item(&block, ghost), item(&ball, blue)],
            &settings(1e9),
        );
        let px = vp.read_pixels();
        let c = centre(&px);
        assert!(c[2] > 180 && c[2] > c[0] + 40, "see-through block: {c:?}");

        // Cut at z = 5: everything above is gone, below stays.
        vp.render([w, h], &[item(&block, red)], &settings(5.0));
        let px = vp.read_pixels();
        let c = centre(&px);
        assert!(c[0] < 90 && c[0] == c[2], "cut away: {c:?}");
        let low = at_z(&px, -12);
        assert!(low[0] > 200 && low[2] < 120, "below the cut: {low:?}");

        // A band from z 8 to 12: the middle stays, below it goes.
        let mut fs = settings(12.0);
        fs.clip_from = 8.0;
        vp.render([w, h], &[item(&block, red)], &fs);
        let px = vp.read_pixels();
        let c = centre(&px);
        assert!(c[0] > 200 && c[2] < 120, "in the band: {c:?}");
        let low = at_z(&px, -12);
        assert!(low[0] < 90 && low[0] == low[2], "below the band: {low:?}");

        // Inverted: the band goes and what is below it stays.
        fs.clip_invert = true;
        vp.render([w, h], &[item(&block, red)], &fs);
        let px = vp.read_pixels();
        let c = centre(&px);
        assert!(c[0] < 90 && c[0] == c[2], "band hidden: {c:?}");
        let low = at_z(&px, -12);
        assert!(low[0] > 200 && low[2] < 120, "outside the band: {low:?}");

        // Cut across X at 0: the right half (+X) goes, the left stays.
        let mut fs = settings(0.0);
        fs.clip_axis = 0;
        vp.render([w, h], &[item(&block, red)], &fs);
        let px = vp.read_pixels();
        let row = (h / 2 * w) as usize;
        let (left, right) = (
            px[row + (w / 2 - 8) as usize],
            px[row + (w / 2 + 8) as usize],
        );
        assert!(left[0] > 200 && left[2] < 120, "left of the cut: {left:?}");
        assert!(
            right[0] < 90 && right[0] == right[2],
            "right of the cut: {right:?}"
        );
    }
}

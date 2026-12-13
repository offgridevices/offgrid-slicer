//! glTF 2.0: `.glb` (binary) and `.gltf` (text, its buffers embedded as
//! `data:` URIs or in files beside it). Reading takes the triangle meshes
//! of the default scene, one object per node with a mesh, placed by the
//! node transforms. glTF is Y-up in metres; objects come in Z-up, and in
//! millimetres when the whole scene is small enough to be in metres (no
//! side over [`METRES_UP_TO`] units). Compressed meshes (Draco, meshopt)
//! and sparse accessors are refused.
//!
//! Writing makes a `.glb` with one node per object, in metres and Y-up as
//! the format asks, so other programs show it the right size and way up.

use std::path::Path;

use serde_json::{Value, json};

use super::LoadedObject;
use crate::error::{MeshError, Result};
use crate::math::{Mat4, Vec3};
use crate::mesh::Mesh;
use crate::weld::Welder;

const FORMAT: &str = "glTF";
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
/// A scene no larger than this (in file units) is taken to be in metres.
pub const METRES_UP_TO: f64 = 2.0;
/// Node nesting deeper than this is refused (a cycle, or a broken file).
const MAX_DEPTH: usize = 64;

fn malformed(detail: impl Into<String>) -> MeshError {
    MeshError::malformed(FORMAT, 0, detail)
}

/// The file is a `.glb`.
pub fn is_glb(data: &[u8]) -> bool {
    data.len() >= 12 && &data[..4] == b"glTF"
}

fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(MeshError::Truncated {
            what: "GLB header",
            offset: at,
            needed: 4,
            available: data.len().saturating_sub(at),
        })
}

/// The JSON and binary chunks of a `.glb`.
fn split_glb(data: &[u8]) -> Result<(&[u8], Option<&[u8]>)> {
    let version = u32_at(data, 4)?;
    if version != 2 {
        return Err(MeshError::unsupported(
            FORMAT,
            format!("GLB version {version}"),
        ));
    }
    let total = (u32_at(data, 8)? as usize).min(data.len());
    let (mut at, mut json, mut bin) = (12usize, None, None);
    while at + 8 <= total {
        let len = u32_at(data, at)? as usize;
        let kind = u32_at(data, at + 4)?;
        let body = data
            .get(at + 8..at + 8 + len)
            .ok_or_else(|| malformed("a GLB chunk runs past the end of the file"))?;
        match kind {
            CHUNK_JSON if json.is_none() => json = Some(body),
            CHUNK_BIN if bin.is_none() => bin = Some(body),
            _ => {}
        }
        at += 8 + len.div_ceil(4) * 4;
    }
    Ok((json.ok_or_else(|| malformed("no JSON chunk"))?, bin))
}

/// Standard base64 (whitespace ignored, padding optional).
fn base64(text: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return Err(malformed("a data URI is not base64")),
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// `%20` and the like in a relative file name.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn buffers(doc: &Value, bin: Option<&[u8]>, dir: Option<&Path>) -> Result<Vec<Vec<u8>>> {
    let list = doc["buffers"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(list.len());
    for (i, b) in list.iter().enumerate() {
        let bytes = match b["uri"].as_str() {
            None if i == 0 => bin
                .ok_or_else(|| malformed("buffer 0 has no data"))?
                .to_vec(),
            None => return Err(malformed(format!("buffer {i} has no data"))),
            Some(uri) if uri.starts_with("data:") => {
                let (_, data) = uri
                    .split_once(',')
                    .ok_or_else(|| malformed("a data URI has no data"))?;
                base64(data)?
            }
            Some(uri) if uri.contains("://") || uri.starts_with('/') => {
                return Err(MeshError::unsupported(
                    FORMAT,
                    format!("buffer {uri} is not a file beside the model"),
                ));
            }
            Some(uri) => {
                let dir = dir.ok_or_else(|| {
                    MeshError::unsupported(FORMAT, format!("buffer {uri} is a separate file"))
                })?;
                let path = dir.join(percent_decode(uri));
                std::fs::read(&path).map_err(|e| MeshError::io(&path, &e))?
            }
        };
        out.push(bytes);
    }
    Ok(out)
}

/// An accessor's values as numbers, `components` per element.
fn accessor(doc: &Value, bufs: &[Vec<u8>], index: usize) -> Result<(Vec<f64>, usize)> {
    let a = &doc["accessors"][index];
    if a.is_null() {
        return Err(malformed(format!("no accessor {index}")));
    }
    if !a["sparse"].is_null() {
        return Err(MeshError::unsupported(FORMAT, "sparse accessors"));
    }
    let count = a["count"].as_u64().unwrap_or(0) as usize;
    let components = match a["type"].as_str() {
        Some("SCALAR") => 1,
        Some("VEC2") => 2,
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        _ => return Err(malformed(format!("accessor {index} has an unknown type"))),
    };
    let kind = a["componentType"].as_u64().unwrap_or(0);
    let size = match kind {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => {
            return Err(malformed(format!(
                "accessor {index}: component type {kind}"
            )));
        }
    };
    let normalized = a["normalized"].as_bool().unwrap_or(false);
    let Some(view) = a["bufferView"].as_u64() else {
        // No data: all zeros.
        return Ok((vec![0.0; count * components], components));
    };
    let v = &doc["bufferViews"][view as usize];
    let buf = bufs
        .get(v["buffer"].as_u64().unwrap_or(u64::MAX) as usize)
        .ok_or_else(|| malformed(format!("buffer view {view} has no buffer")))?;
    let start = v["byteOffset"].as_u64().unwrap_or(0) as usize;
    let len = v["byteLength"].as_u64().unwrap_or(0) as usize;
    let data = buf
        .get(start..start.saturating_add(len))
        .ok_or_else(|| malformed(format!("buffer view {view} runs past its buffer")))?;
    let elem = size * components;
    let stride = v["byteStride"]
        .as_u64()
        .map_or(elem, |s| s as usize)
        .max(elem);
    let first = a["byteOffset"].as_u64().unwrap_or(0) as usize;
    if count > 0 {
        let need = first
            .checked_add(stride.saturating_mul(count - 1))
            .and_then(|n| n.checked_add(elem));
        if need.is_none_or(|n| n > data.len()) {
            return Err(malformed(format!("accessor {index} runs past its data")));
        }
    }
    let mut out = Vec::with_capacity(count * components);
    for i in 0..count {
        let at = first + i * stride;
        for c in 0..components {
            let p = at + c * size;
            let b = &data[p..p + size];
            let x = match kind {
                5126 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                5125 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
                5123 => {
                    let v = f64::from(u16::from_le_bytes([b[0], b[1]]));
                    if normalized { v / 65535.0 } else { v }
                }
                5122 => {
                    let v = f64::from(i16::from_le_bytes([b[0], b[1]]));
                    if normalized {
                        (v / 32767.0).max(-1.0)
                    } else {
                        v
                    }
                }
                5121 => {
                    let v = f64::from(b[0]);
                    if normalized { v / 255.0 } else { v }
                }
                _ => {
                    let v = f64::from(b[0] as i8);
                    if normalized { (v / 127.0).max(-1.0) } else { v }
                }
            };
            out.push(x);
        }
    }
    Ok((out, components))
}

/// The triangle primitives of mesh `index`, welded into one mesh.
fn mesh(doc: &Value, bufs: &[Vec<u8>], index: usize) -> Result<Mesh> {
    let prims = doc["meshes"][index]["primitives"]
        .as_array()
        .ok_or_else(|| malformed(format!("mesh {index} has no primitives")))?;
    let mut welder = Welder::with_capacity(1024);
    let mut triangles = Vec::new();
    for p in prims {
        let mode = p["mode"].as_u64().unwrap_or(4);
        if !matches!(mode, 4..=6) {
            continue; // points and lines
        }
        let Some(pos) = p["attributes"]["POSITION"].as_u64() else {
            continue;
        };
        let (xyz, n) = accessor(doc, bufs, pos as usize)?;
        if n != 3 {
            return Err(malformed("positions are not 3-D"));
        }
        let ids: Vec<u32> = xyz
            .as_chunks::<3>()
            .0
            .iter()
            .map(|v| welder.index([v[0] as f32, v[1] as f32, v[2] as f32]))
            .collect();
        let order: Vec<usize> = match p["indices"].as_u64() {
            Some(i) => accessor(doc, bufs, i as usize)?
                .0
                .into_iter()
                .map(|v| v as usize)
                .collect(),
            None => (0..ids.len()).collect(),
        };
        let at = |k: usize| -> Result<u32> {
            ids.get(order[k])
                .copied()
                .ok_or_else(|| malformed("an index points past the positions"))
        };
        match mode {
            4 => {
                for k in (0..order.len() / 3 * 3).step_by(3) {
                    triangles.push([at(k)?, at(k + 1)?, at(k + 2)?]);
                }
            }
            5 => {
                for k in 0..order.len().saturating_sub(2) {
                    let t = [at(k)?, at(k + 1)?, at(k + 2)?];
                    triangles.push(if k % 2 == 0 { t } else { [t[1], t[0], t[2]] });
                }
            }
            _ => {
                for k in 1..order.len().saturating_sub(1) {
                    triangles.push([at(0)?, at(k)?, at(k + 1)?]);
                }
            }
        }
    }
    Ok(Mesh::new(welder.into_positions(), triangles))
}

fn node_matrix(n: &Value) -> Mat4 {
    let nums = |v: &Value| -> Option<Vec<f64>> {
        v.as_array()?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<Vec<f64>>>()
    };
    if let Some(m) = nums(&n["matrix"]).filter(|m| m.len() == 16) {
        let mut e = [0.0; 16];
        e.copy_from_slice(&m);
        return Mat4::from_column_major(&e);
    }
    let t = nums(&n["translation"]).filter(|v| v.len() == 3);
    let r = nums(&n["rotation"]).filter(|v| v.len() == 4);
    let s = nums(&n["scale"]).filter(|v| v.len() == 3);
    let mut m = Mat4::IDENTITY;
    if let Some(t) = t {
        m = m * Mat4::translation(Vec3::new(t[0], t[1], t[2]));
    }
    if let Some(q) = r {
        let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
        let rot = Mat4([
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
                0.0,
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
                0.0,
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
                0.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        m = m * rot;
    }
    if let Some(s) = s {
        m = m * Mat4::scale(Vec3::new(s[0], s[1], s[2]));
    }
    m
}

/// glTF's Y-up turned to Z-up: (x, y, z) → (x, −z, y).
fn y_up_to_z_up() -> Mat4 {
    Mat4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Read a `.glb` or `.gltf`; `dir` is the folder of a `.gltf` (for buffers
/// in files beside it), `name` names objects without one.
pub fn read_gltf(data: &[u8], dir: Option<&Path>, name: &str) -> Result<Vec<LoadedObject>> {
    let (json, bin) = if is_glb(data) {
        split_glb(data)?
    } else {
        (data, None)
    };
    let doc: Value = serde_json::from_slice(json).map_err(|e| malformed(format!("JSON: {e}")))?;
    for ext in doc["extensionsRequired"].as_array().into_iter().flatten() {
        let ext = ext.as_str().unwrap_or("");
        if ext != "KHR_mesh_quantization" {
            return Err(MeshError::unsupported(
                FORMAT,
                format!("{ext} (save the model without compression)"),
            ));
        }
    }
    let bufs = buffers(&doc, bin, dir)?;
    let nodes = doc["nodes"].as_array().cloned().unwrap_or_default();
    // The default scene's nodes; without scenes, every node no other node
    // holds.
    let roots: Vec<usize> =
        match doc["scenes"][doc["scene"].as_u64().unwrap_or(0) as usize]["nodes"].as_array() {
            Some(list) => list
                .iter()
                .filter_map(|v| v.as_u64())
                .map(|v| v as usize)
                .collect(),
            None => {
                let held: std::collections::HashSet<u64> = nodes
                    .iter()
                    .flat_map(|n| n["children"].as_array().cloned().unwrap_or_default())
                    .filter_map(|c| c.as_u64())
                    .collect();
                (0..nodes.len())
                    .filter(|i| !held.contains(&(*i as u64)))
                    .collect()
            }
        };
    let mut meshes: std::collections::HashMap<usize, Mesh> = std::collections::HashMap::new();
    let mut found: Vec<(String, usize, Mat4)> = Vec::new();
    let mut stack: Vec<(usize, Mat4, usize)> =
        roots.into_iter().map(|r| (r, Mat4::IDENTITY, 0)).collect();
    while let Some((i, parent, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(malformed("nodes nest too deep (a cycle?)"));
        }
        let n = nodes
            .get(i)
            .ok_or_else(|| malformed(format!("no node {i}")))?;
        let world = parent * node_matrix(n);
        if let Some(m) = n["mesh"].as_u64() {
            let m = m as usize;
            if let std::collections::hash_map::Entry::Vacant(e) = meshes.entry(m) {
                e.insert(mesh(&doc, &bufs, m)?);
            }
            let label = n["name"]
                .as_str()
                .or(doc["meshes"][m]["name"].as_str())
                .unwrap_or(name)
                .to_string();
            found.push((label, m, world));
        }
        for c in n["children"].as_array().into_iter().flatten() {
            if let Some(c) = c.as_u64() {
                stack.push((c as usize, world, depth + 1));
            }
        }
    }
    // Units: the whole scene's size decides metres or millimetres.
    let mut bounds = crate::math::Aabb::EMPTY;
    for (_, m, t) in &found {
        if !meshes[m].triangles.is_empty() {
            bounds = bounds.union(meshes[m].bounds_transformed(t));
        }
    }
    let size = bounds.size();
    let largest = size.x.max(size.y).max(size.z);
    let units = if largest > 0.0 && largest <= METRES_UP_TO {
        1000.0
    } else {
        1.0
    };
    let fix = Mat4::scale(Vec3::new(units, units, units)) * y_up_to_z_up();
    // Found in reverse (a stack); give them back in file order.
    found.reverse();
    let out: Vec<LoadedObject> = found
        .into_iter()
        .filter(|(_, m, _)| !meshes[m].triangles.is_empty())
        .map(|(label, m, t)| LoadedObject {
            name: label,
            mesh: meshes[&m].clone(),
            transform: fix * t,
        })
        .collect();
    if out.is_empty() {
        return Err(MeshError::Empty { format: FORMAT });
    }
    Ok(out)
}

/// A `.glb` holding `objects` (millimetres, Z-up), in metres and Y-up.
pub fn glb_bytes(objects: &[(&str, &Mesh)]) -> Result<Vec<u8>> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut meshes, mut nodes) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (k, (name, mesh)) in objects.iter().enumerate() {
        // (x, y, z) mm Z-up → (x, z, −y) m Y-up.
        let pts: Vec<[f32; 3]> = mesh
            .positions
            .iter()
            .map(|p| [p[0] * 1e-3, p[2] * 1e-3, -p[1] * 1e-3])
            .collect();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &pts {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        if pts.is_empty() {
            (lo, hi) = ([0.0; 3], [0.0; 3]);
        }
        let start = bin.len();
        for p in &pts {
            for v in p {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
        views.push(json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start, "target": 34962}));
        let start = bin.len();
        for t in &mesh.triangles {
            for i in t {
                bin.extend_from_slice(&i.to_le_bytes());
            }
        }
        views.push(json!({"buffer": 0, "byteOffset": start, "byteLength": bin.len() - start, "target": 34963}));
        accessors.push(json!({
            "bufferView": 2 * k, "componentType": 5126, "count": pts.len(),
            "type": "VEC3", "min": lo, "max": hi,
        }));
        accessors.push(json!({
            "bufferView": 2 * k + 1, "componentType": 5125,
            "count": mesh.triangles.len() * 3, "type": "SCALAR",
        }));
        meshes.push(json!({"name": name, "primitives": [{
            "attributes": {"POSITION": 2 * k}, "indices": 2 * k + 1, "mode": 4,
        }]}));
        nodes.push(json!({"name": name, "mesh": k}));
    }
    let doc = json!({
        "asset": {"version": "2.0", "generator": "OffGrid Slicer"},
        "scene": 0,
        "scenes": [{"nodes": (0..objects.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = serde_json::to_vec(&doc).map_err(|e| malformed(e.to_string()))?;
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let total = u32::try_from(total).map_err(|_| MeshError::TooLarge {
        what: "GLB file",
        claimed: total as u64,
        limit: u64::from(u32::MAX),
    })?;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;

    fn placed(o: &LoadedObject) -> Mesh {
        o.mesh.transformed(&o.transform)
    }

    #[test]
    fn glb_round_trip_keeps_size_place_and_way_up() {
        let a = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 5.0));
        let b = cuboid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(31.0, 1.0, 40.0));
        let bytes = glb_bytes(&[("a", &a), ("b", &b)]).unwrap();
        assert!(is_glb(&bytes) && bytes.len().is_multiple_of(4));
        let objs = read_gltf(&bytes, None, "x").unwrap();
        assert_eq!(objs.len(), 2);
        assert_eq!((objs[0].name.as_str(), objs[1].name.as_str()), ("a", "b"));
        for (o, want) in objs.iter().zip([&a, &b]) {
            let (got, want) = (placed(o).bounds(), want.bounds());
            assert!((got.min - want.min).length() < 1e-3, "{got:?} vs {want:?}");
            assert!((got.max - want.max).length() < 1e-3, "{got:?} vs {want:?}");
            assert!(crate::analyze(&placed(o)).is_clean());
            assert!(placed(o).signed_volume() > 0.0);
        }
    }

    /// A hand-written `.gltf`: a triangle strip square in a data URI, a
    /// node turned and moved, in millimetres (too big to be metres).
    #[test]
    fn text_gltf_with_a_data_uri_strip_and_a_node_transform() {
        let pts: [[f32; 3]; 4] = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 0.0, -10.0],
            [10.0, 0.0, -10.0],
        ];
        let mut bytes = Vec::new();
        for p in pts {
            for v in p {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut b64 = String::new();
        for c in bytes.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..=c.len() {
                b64.push(B64[(n >> (18 - 6 * k)) as usize & 63] as char);
            }
        }
        let text = format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"name":"plate","translation":[5,0,0],"children":[1]}},{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"mode":5}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"}}],
            "bufferViews":[{{"buffer":0,"byteLength":48}}],
            "buffers":[{{"byteLength":48,"uri":"data:application/octet-stream;base64,{b64}"}}]}}"#
        );
        let objs = read_gltf(text.as_bytes(), None, "square").unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].name, "square", "the child node has no name");
        let m = placed(&objs[0]);
        assert_eq!(m.triangles.len(), 2);
        let b = m.bounds();
        // Y-up's −Z (away) became +Y; the parent's move came along.
        assert!((b.min - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4, "{b:?}");
        assert!(
            (b.max - Vec3::new(15.0, 10.0, 0.0)).length() < 1e-4,
            "{b:?}"
        );
    }

    #[test]
    fn broken_and_compressed_files_are_refused() {
        assert!(read_gltf(b"glTF\x02\0\0\0\x0c\0\0\0", None, "x").is_err());
        assert!(read_gltf(b"{not json", None, "x").is_err());
        let draco =
            br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
        assert!(matches!(
            read_gltf(draco, None, "x"),
            Err(MeshError::Unsupported { .. })
        ));
        // An accessor claiming more than its view holds.
        let short = br#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":100,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":12}],
            "buffers":[{"byteLength":12,"uri":"data:,AAAAAAAAAAAAAAAA"}]}"#;
        assert!(read_gltf(short, None, "x").is_err());
    }
}

//! Wavefront OBJ reader and writer (geometry only).

use std::io::Write;

use crate::error::{MeshError, Result};
use crate::io::LoadedObject;
use crate::math::Mat4;
use crate::mesh::Mesh;
use crate::weld::Welder;

const FORMAT: &str = "OBJ";

/// Read an OBJ file. `v` and `f` records are used (`f` accepts `v`, `v/vt`,
/// `v//vn` and `v/vt/vn` forms, negative relative indices, and n-gons which
/// are fan-triangulated); everything else is ignored. Each `o` record starts
/// a new object; faces before the first `o` go to an object named
/// `default_name`. Objects without faces are dropped. Vertices are welded
/// bit-exactly per object. Lines end with LF, CR LF or CR alone; a line
/// ending in `\` goes on in the next. Offsets in errors count in the
/// text with those joined.
pub fn read_obj(data: &[u8], default_name: &str) -> Result<Vec<LoadedObject>> {
    let data = data.strip_prefix(super::BOM).unwrap_or(data);
    let joined;
    let data = if data.contains(&b'\r') || data.windows(2).any(|w| w == b"\\\n") {
        joined = join_lines(data);
        &joined[..]
    } else {
        data
    };
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    let mut objects: Vec<(String, Welder, Vec<[u32; 3]>)> = Vec::new();
    let mut current_name = default_name.to_string();
    let mut current: Option<(Welder, Vec<[u32; 3]>)> = None;
    let mut poly: Vec<u32> = Vec::new();
    let mut offset = 0usize;
    for raw_line in data.split(|&b| b == b'\n') {
        let line_off = offset;
        offset += raw_line.len() + 1;
        let line = trim(raw_line);
        let line = match line.iter().position(|&b| b == b'#') {
            Some(i) => trim(&line[..i]),
            None => line,
        };
        let mut parts = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|p| !p.is_empty());
        let Some(kw) = parts.next() else { continue };
        match kw {
            b"v" => {
                let mut p = [0f32; 3];
                for v in &mut p {
                    let t = parts.next().ok_or_else(|| {
                        MeshError::malformed(
                            FORMAT,
                            line_off,
                            "vertex with fewer than 3 coordinates",
                        )
                    })?;
                    *v = super::stl::parse_f32(t).ok_or_else(|| {
                        MeshError::malformed(
                            FORMAT,
                            line_off,
                            format!("bad number {:?}", String::from_utf8_lossy(t)),
                        )
                    })?;
                }
                vertices.push(p);
            }
            b"o" => {
                if let Some((w, tris)) = current.take() {
                    objects.push((std::mem::take(&mut current_name), w, tris));
                }
                let rest = trim(&line[1..]);
                current_name = if rest.is_empty() {
                    default_name.to_string()
                } else {
                    String::from_utf8_lossy(rest).into_owned()
                };
            }
            b"f" => {
                poly.clear();
                let n = vertices.len() as i64;
                for t in parts {
                    let first = t.split(|&b| b == b'/').next().unwrap_or(t);
                    let idx: i64 = std::str::from_utf8(first)
                        .ok()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| {
                            MeshError::malformed(
                                FORMAT,
                                line_off,
                                format!("bad face index {:?}", String::from_utf8_lossy(t)),
                            )
                        })?;
                    let abs = if idx > 0 { idx - 1 } else { n + idx };
                    if idx == 0 || abs < 0 || abs >= n {
                        return Err(MeshError::malformed(
                            FORMAT,
                            line_off,
                            format!("face index {idx} out of range (have {n} vertices)"),
                        ));
                    }
                    let (w, _) =
                        current.get_or_insert_with(|| (Welder::with_capacity(1024), Vec::new()));
                    poly.push(w.index(vertices[abs as usize]));
                }
                if poly.len() < 3 {
                    return Err(MeshError::malformed(
                        FORMAT,
                        line_off,
                        "face with fewer than 3 vertices",
                    ));
                }
                let (_, tris) =
                    current.get_or_insert_with(|| (Welder::with_capacity(1024), Vec::new()));
                for i in 1..poly.len() - 1 {
                    tris.push([poly[0], poly[i], poly[i + 1]]);
                }
            }
            _ => {}
        }
    }
    if let Some((w, tris)) = current.take() {
        objects.push((current_name, w, tris));
    }
    let out: Vec<LoadedObject> = objects
        .into_iter()
        .filter(|(_, _, t)| !t.is_empty())
        .map(|(name, w, triangles)| LoadedObject {
            name,
            mesh: Mesh {
                positions: w.into_positions(),
                triangles,
            },
            transform: Mat4::IDENTITY,
        })
        .collect();
    if out.is_empty() {
        return Err(MeshError::Empty { format: FORMAT });
    }
    Ok(out)
}

/// `data` with every line end as LF and lines continued with `\` joined.
fn join_lines(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        i += 1;
        let end = match b {
            b'\r' => {
                if data.get(i) == Some(&b'\n') {
                    i += 1;
                }
                true
            }
            b'\n' => true,
            _ => false,
        };
        if !end {
            out.push(b);
        } else if out.last() == Some(&b'\\') {
            out.pop();
        } else {
            out.push(b'\n');
        }
    }
    out
}

fn trim(b: &[u8]) -> &[u8] {
    let s = b
        .iter()
        .position(|c| !c.is_ascii_whitespace())
        .unwrap_or(b.len());
    let e = b
        .iter()
        .rposition(|c| !c.is_ascii_whitespace())
        .map_or(s, |i| i + 1);
    &b[s..e.max(s)]
}

/// Serialise objects as one OBJ file; see [`write_obj`].
pub fn obj_bytes(objects: &[(&str, &Mesh)]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_obj(objects, &mut out)?;
    Ok(out)
}

/// Write `(name, mesh)` objects as OBJ: per object an `o` record, its `v`
/// records and its `f` records (1-based indices into the file's vertex
/// list). Coordinates use the shortest decimal that reads back to the same
/// `f32`, so [`read_obj`] returns the same triangles (as a triangle soup;
/// it renumbers vertices in order of first use). `#` and line breaks in
/// names become `_` (they would end the record). Rejects out-of-range
/// indices and non-finite coordinates.
pub fn write_obj<W: Write>(objects: &[(&str, &Mesh)], w: &mut W) -> Result<()> {
    let io = |e: std::io::Error| MeshError::Io {
        path: "<obj writer>".into(),
        detail: e.to_string(),
    };
    let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
    buf.extend_from_slice(b"# Written by OffGrid Slicer\n");
    let mut base = 1u64;
    for (name, mesh) in objects {
        let n = mesh.positions.len();
        if let Some(v) = mesh
            .positions
            .iter()
            .position(|p| p.iter().any(|c| !c.is_finite()))
        {
            return Err(MeshError::malformed(
                FORMAT,
                v,
                "non-finite vertex coordinate",
            ));
        }
        if let Some(t) = mesh
            .triangles
            .iter()
            .position(|t| t.iter().any(|&i| i as usize >= n))
        {
            return Err(MeshError::malformed(
                "mesh",
                t,
                "triangle index out of range",
            ));
        }
        let clean: String = name
            .chars()
            .map(|c| if c == '#' || c.is_control() { '_' } else { c })
            .collect();
        let clean = clean.trim();
        writeln!(buf, "o {}", if clean.is_empty() { "object" } else { clean }).map_err(io)?;
        for p in &mesh.positions {
            writeln!(buf, "v {} {} {}", p[0], p[1], p[2]).map_err(io)?;
            if buf.len() >= 1 << 20 {
                w.write_all(&buf).map_err(io)?;
                buf.clear();
            }
        }
        for t in &mesh.triangles {
            let [a, b, c] = t.map(|i| base + u64::from(i));
            writeln!(buf, "f {a} {b} {c}").map_err(io)?;
            if buf.len() >= 1 << 20 {
                w.write_all(&buf).map_err(io)?;
                buf.clear();
            }
        }
        base += n as u64;
    }
    w.write_all(&buf).map_err(io)
}

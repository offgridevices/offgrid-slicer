//! 3MF reader (core spec: meshes, components, build items; production
//! extension `p:path` references to other model parts are followed) and
//! writer (one mesh object per build item).

use std::collections::HashMap;

use super::ImportNote;
use super::xml::{Scanner, TagKind};
use crate::error::{MeshError, Result};
use crate::io::LoadedObject;
use crate::math::{Mat4, Vec3};
use crate::mesh::Mesh;
use crate::weld::Welder;
use crate::zip::{ZipArchive, ZipWriter};

const FORMAT: &str = "3MF";
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone)]
struct Component {
    object_id: u32,
    transform: Mat4,
    path: Option<String>,
}

#[derive(Debug, Default)]
struct ObjectDef {
    name: Option<String>,
    kind: Option<String>,
    mesh: Option<Mesh>,
    components: Vec<Component>,
}

#[derive(Debug, Default)]
struct ModelPart {
    unit_mm: f64,
    /// A unit the spec does not have, read as millimeters.
    unknown_unit: Option<String>,
    objects: HashMap<u32, ObjectDef>,
    build: Vec<Component>,
}

/// Parse a 3MF transform attribute: 12 numbers `m00 m01 m02 m10 … m32` of a
/// row-vector matrix (`p' = p · M`, translation in the last row), returned
/// as a column-vector [`Mat4`].
pub fn parse_3mf_transform(s: &str) -> Option<Mat4> {
    let mut v = [0f64; 12];
    let mut it = s.split_ascii_whitespace();
    for x in &mut v {
        *x = it.next()?.parse().ok()?;
        if !x.is_finite() {
            return None;
        }
    }
    if it.next().is_some() {
        return None;
    }
    Some(Mat4([
        [v[0], v[3], v[6], v[9]],
        [v[1], v[4], v[7], v[10]],
        [v[2], v[5], v[8], v[11]],
        [0.0, 0.0, 0.0, 1.0],
    ]))
}

/// Millimeters per unit, for the units of the 3MF core spec. Other units
/// are read as millimeters.
fn unit_scale(unit: &str) -> Option<f64> {
    Some(match unit {
        "micron" => 0.001,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        _ => return None,
    })
}

fn parse_model(xml: &str) -> Result<ModelPart> {
    let mut part = ModelPart {
        unit_mm: 1.0,
        ..Default::default()
    };
    let mut sc = Scanner::new(xml, FORMAT);
    let mut cur: Option<(u32, ObjectDef)> = None;
    let mut in_build = false;
    let mut verts: Vec<[f32; 3]> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let num = |t: &super::xml::Tag, a: &str| -> Result<f32> {
        t.attr_raw(a)
            .and_then(|s| super::stl::parse_f32(s.trim().as_bytes()))
            .ok_or_else(|| {
                MeshError::malformed(
                    FORMAT,
                    t.offset,
                    format!("<{}> has a missing or bad {a}", t.name),
                )
            })
    };
    let idx = |t: &super::xml::Tag, a: &str| -> Result<u32> {
        t.attr_raw(a)
            .and_then(|s| s.trim().parse().ok())
            .ok_or_else(|| {
                MeshError::malformed(
                    FORMAT,
                    t.offset,
                    format!("<{}> has a missing or bad {a}", t.name),
                )
            })
    };
    let comp = |t: &super::xml::Tag| -> Result<Component> {
        let transform = match t.attr("transform") {
            Some(s) => parse_3mf_transform(&s).ok_or_else(|| {
                MeshError::malformed(FORMAT, t.offset, format!("bad transform {s:?}"))
            })?,
            None => Mat4::IDENTITY,
        };
        Ok(Component {
            object_id: idx(t, "objectid")?,
            transform,
            path: t.attr("path"),
        })
    };
    while let Some(t) = sc.next_tag()? {
        match (t.name, t.kind) {
            ("model", TagKind::Start | TagKind::Empty) => {
                if let Some(u) = t.attr("unit") {
                    match unit_scale(&u) {
                        Some(scale) => part.unit_mm = scale,
                        None => part.unknown_unit = Some(u),
                    }
                }
            }
            ("object", TagKind::Start | TagKind::Empty) => {
                let def = ObjectDef {
                    name: t.attr("name"),
                    kind: t.attr("type"),
                    ..Default::default()
                };
                let id = idx(&t, "id")?;
                if t.kind == TagKind::Empty {
                    part.objects.insert(id, def);
                } else {
                    cur = Some((id, def));
                }
            }
            ("object", TagKind::End) => {
                if let Some((id, def)) = cur.take() {
                    part.objects.insert(id, def);
                }
            }
            ("mesh", TagKind::Start) => {
                verts.clear();
                tris.clear();
            }
            ("vertex", _) => {
                verts.push([num(&t, "x")?, num(&t, "y")?, num(&t, "z")?]);
            }
            ("triangle", _) => {
                let tri = [idx(&t, "v1")?, idx(&t, "v2")?, idx(&t, "v3")?];
                if tri.iter().any(|&i| i as usize >= verts.len()) {
                    return Err(MeshError::malformed(
                        FORMAT,
                        t.offset,
                        format!("triangle {tri:?} indexes past {} vertices", verts.len()),
                    ));
                }
                tris.push(tri);
            }
            ("mesh", TagKind::End) => {
                // Weld bit-identical vertices like every other importer.
                let mut w = Welder::with_capacity(verts.len());
                let remap: Vec<u32> = verts.iter().map(|&p| w.index(p)).collect();
                let triangles = tris.iter().map(|t| t.map(|i| remap[i as usize])).collect();
                if let Some((_, def)) = cur.as_mut() {
                    def.mesh = Some(Mesh {
                        positions: w.into_positions(),
                        triangles,
                    });
                }
            }
            ("component", _) => {
                let c = comp(&t)?;
                if let Some((_, def)) = cur.as_mut() {
                    def.components.push(c);
                }
            }
            ("build", TagKind::Start) => in_build = true,
            ("build", TagKind::End) => in_build = false,
            ("item", _) if in_build => part.build.push(comp(&t)?),
            _ => {}
        }
    }
    Ok(part)
}

/// Find the root model part from `_rels/.rels`.
fn root_model_path(zip: &ZipArchive) -> Result<String> {
    if let Some(rels) = zip.find_ignore_case("_rels/.rels") {
        let data = zip.read_entry(rels)?;
        let text = String::from_utf8_lossy(&data);
        let mut sc = Scanner::new(&text, FORMAT);
        while let Some(t) = sc.next_tag()? {
            if t.name == "Relationship"
                && t.attr("Type").is_some_and(|ty| ty.ends_with("/3dmodel"))
                && let Some(target) = t.attr("Target")
            {
                return Ok(target.trim_start_matches('/').to_string());
            }
        }
    }
    zip.entries()
        .iter()
        .find(|e| e.name.to_ascii_lowercase().ends_with(".model"))
        .map(|e| e.name.clone())
        .ok_or_else(|| MeshError::malformed(FORMAT, 0, "no 3D model part in the package"))
}

struct Resolver<'z, 'a> {
    zip: &'z ZipArchive<'a>,
    parts: HashMap<String, ModelPart>,
}

impl Resolver<'_, '_> {
    fn part(&mut self, path: &str) -> Result<&ModelPart> {
        let key = path.trim_start_matches('/').to_string();
        if !self.parts.contains_key(&key) {
            let entry = self
                .zip
                .find_ignore_case(&key)
                .ok_or_else(|| MeshError::MissingEntry { name: key.clone() })?;
            let data = self.zip.read_entry(entry)?;
            let text = std::str::from_utf8(&data).map_err(|e| {
                MeshError::malformed(FORMAT, e.valid_up_to(), format!("{key} is not UTF-8"))
            })?;
            let part = parse_model(text)?;
            self.parts.insert(key.clone(), part);
        }
        Ok(&self.parts[&key])
    }

    /// The object's geometry in its own space, with components baked in.
    fn mesh(&mut self, path: &str, id: u32, depth: usize) -> Result<Mesh> {
        if depth > MAX_DEPTH {
            return Err(MeshError::malformed(
                FORMAT,
                0,
                format!("component nesting deeper than {MAX_DEPTH} (cycle?)"),
            ));
        }
        let part = self.part(path)?;
        let def = part
            .objects
            .get(&id)
            .ok_or_else(|| MeshError::malformed(FORMAT, 0, format!("{path} has no object {id}")))?;
        let mut mesh = def.mesh.clone().unwrap_or_default();
        let comps = def.components.clone();
        for c in comps {
            let child_path = c.path.clone().unwrap_or_else(|| path.to_string());
            let child = self.mesh(&child_path, c.object_id, depth + 1)?;
            mesh.append(&child.transformed(&c.transform));
        }
        Ok(mesh)
    }
}

/// Read a 3MF package. Returns one object per build item, with the item's
/// transform (in millimeters); components are baked into the object's mesh.
/// Objects of type `other` are skipped, and so are supports: objects of
/// type `support` or `solidsupport`.
pub fn read_3mf(data: &[u8]) -> Result<Vec<LoadedObject>> {
    read_3mf_noted(data, &mut Vec::new())
}

/// As [`read_3mf`]; an unknown unit and skipped supports are noted.
pub fn read_3mf_noted(data: &[u8], notes: &mut Vec<ImportNote>) -> Result<Vec<LoadedObject>> {
    let zip = ZipArchive::parse(data)?;
    let root = root_model_path(&zip)?;
    let mut r = Resolver {
        zip: &zip,
        parts: HashMap::new(),
    };
    let (unit, build) = {
        let p = r.part(&root)?;
        if let Some(u) = &p.unknown_unit {
            notes.push(ImportNote::UnknownUnit { unit: u.clone() });
        }
        (p.unit_mm, p.build.clone())
    };
    let mut out = Vec::new();
    let mut supports = 0;
    for item in build {
        let path = item.path.clone().unwrap_or_else(|| root.clone());
        let (name, kind) = {
            let p = r.part(&path)?;
            let def = p.objects.get(&item.object_id).ok_or_else(|| {
                MeshError::malformed(
                    FORMAT,
                    0,
                    format!("build item references missing object {}", item.object_id),
                )
            })?;
            (def.name.clone(), def.kind.clone())
        };
        if kind.as_deref() == Some("other") {
            continue;
        }
        if matches!(kind.as_deref(), Some("support" | "solidsupport")) {
            supports += 1;
            continue;
        }
        let mut mesh = r.mesh(&path, item.object_id, 0)?;
        if mesh.is_empty() {
            continue;
        }
        let mut transform = item.transform;
        if unit != 1.0 {
            mesh.transform(&Mat4::scale(Vec3::new(unit, unit, unit)));
            for row in transform.0.iter_mut().take(3) {
                row[3] *= unit;
            }
        }
        out.push(LoadedObject {
            name: name.unwrap_or_else(|| format!("object {}", item.object_id)),
            mesh,
            transform,
        });
    }
    if out.is_empty() {
        return Err(MeshError::Empty { format: FORMAT });
    }
    if supports > 0 {
        notes.push(ImportNote::SupportsSkipped { count: supports });
    }
    Ok(out)
}

/// One object for [`threemf_bytes`]: a mesh placed in the build by
/// `transform` (affine; identity for none).
#[derive(Debug, Clone, Copy)]
pub struct ThreeMfObject<'a> {
    pub name: &'a str,
    pub mesh: &'a Mesh,
    pub transform: Mat4,
}

const MODEL_PATH: &str = "3D/3dmodel.model";

/// Format `transform` as a 3MF matrix attribute (inverse of
/// [`parse_3mf_transform`]); `None` for an identity or non-affine matrix.
fn format_3mf_transform(m: &Mat4) -> Option<String> {
    let r = &m.0;
    if r[3] != [0.0, 0.0, 0.0, 1.0] || *m == Mat4::IDENTITY {
        return None;
    }
    let v = [
        r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2], r[0][3],
        r[1][3], r[2][3],
    ];
    Some(
        v.iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn xml_escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

/// Serialise objects as a 3MF package (millimetres): `[Content_Types].xml`,
/// `_rels/.rels` and `3D/3dmodel.model` with one mesh object and one build
/// item per input object, deflated. Coordinates use the shortest decimal
/// that reads back to the same `f32`. Triangles with a repeated vertex are
/// left out (the 3MF core spec forbids them). Rejects out-of-range indices,
/// non-finite coordinates and non-affine transforms.
pub fn threemf_bytes(objects: &[ThreeMfObject<'_>]) -> Result<Vec<u8>> {
    use std::fmt::Write as _;
    let mut x = String::with_capacity(
        512 + objects
            .iter()
            .map(|o| o.mesh.positions.len() * 60 + o.mesh.triangles.len() * 50)
            .sum::<usize>(),
    );
    x.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" \
         xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
         <metadata name=\"Application\">OffGrid Slicer</metadata>\n<resources>\n",
    );
    let mut items = String::new();
    for (k, o) in objects.iter().enumerate() {
        let id = k + 1;
        let mesh = o.mesh;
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
        let r = &o.transform.0;
        if r[3] != [0.0, 0.0, 0.0, 1.0] || r.iter().flatten().any(|v| !v.is_finite()) {
            return Err(MeshError::unsupported(
                FORMAT,
                "non-affine or non-finite build transform",
            ));
        }
        let _ = write!(x, "<object id=\"{id}\" type=\"model\" name=\"");
        xml_escape(o.name, &mut x);
        x.push_str("\">\n<mesh>\n<vertices>\n");
        for p in &mesh.positions {
            let _ = writeln!(x, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]);
        }
        x.push_str("</vertices>\n<triangles>\n");
        for t in &mesh.triangles {
            if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                let _ = writeln!(
                    x,
                    "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                    t[0], t[1], t[2]
                );
            }
        }
        x.push_str("</triangles>\n</mesh>\n</object>\n");
        let _ = write!(items, "<item objectid=\"{id}\"");
        if let Some(tr) = format_3mf_transform(&o.transform) {
            let _ = write!(items, " transform=\"{tr}\"");
        }
        items.push_str("/>\n");
    }
    x.push_str("</resources>\n<build>\n");
    x.push_str(&items);
    x.push_str("</build>\n</model>\n");

    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
        <Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n\
        </Types>\n";
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
         <Relationship Target=\"/{MODEL_PATH}\" Id=\"rel0\" \
         Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n\
         </Relationships>\n"
    );
    let mut zip = ZipWriter::new();
    zip.add("[Content_Types].xml", content_types.as_bytes(), true)?;
    zip.add("_rels/.rels", rels.as_bytes(), true)?;
    // Level 3: ~3× faster than the default for ~7 % more bytes on meshes.
    zip.add_with_level(MODEL_PATH, x.as_bytes(), Some(3))?;
    zip.finish()
}

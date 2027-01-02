//! Splitting a mesh into separate parts.

use crate::bvh::Bvh;
use crate::math::{Aabb, Vec3};
use crate::mesh::Mesh;
use crate::repair::Dsu;

/// Ray directions for the nesting test: skewed so rays rarely meet edges
/// or vertices exactly; the per-shell result is a majority vote of three.
const RAY_DIRS: [Vec3; 3] = [
    Vec3::new(0.0137, 0.0291, 1.0),
    Vec3::new(1.0, 0.0193, 0.0371),
    Vec3::new(0.0241, 1.0, 0.0157),
];

/// Each triangle's shell (triangles sharing vertices), numbered by first
/// appearance (`u32::MAX` for a triangle with out-of-range indices), and
/// each shell's first triangle.
fn shells(mesh: &Mesh) -> (Vec<u32>, Vec<usize>) {
    let nv = mesh.positions.len();
    let valid = |t: &[u32; 3]| t.iter().all(|&i| (i as usize) < nv);
    let mut dsu = Dsu::new(nv);
    for t in mesh.triangles.iter().filter(|t| valid(t)) {
        dsu.union(t[0], t[1]);
        dsu.union(t[0], t[2]);
    }
    let mut shell_of_root = vec![u32::MAX; nv];
    let mut tri_shell = vec![u32::MAX; mesh.triangles.len()];
    let mut first_tri: Vec<usize> = Vec::new();
    for (f, t) in mesh.triangles.iter().enumerate() {
        if !valid(t) {
            continue;
        }
        let r = dsu.find(t[0]) as usize;
        if shell_of_root[r] == u32::MAX {
            shell_of_root[r] = first_tri.len() as u32;
            first_tri.push(f);
        }
        tri_shell[f] = shell_of_root[r];
    }
    (tri_shell, first_tri)
}

/// How much of a shell's area may face one way more than the other before
/// it counts as open, as a share: a closed shell's faces cancel out; tiny
/// cracks leave a trace.
const OPEN_SHARE: f64 = 0.01;

/// Which triangles of `mesh` line a sealed cavity: they belong to a closed
/// shell wound inward (negative volume) within another shell, as the inner
/// wall of a model hollowed without drain holes is. A cavity opened by a
/// hole joins the outer shell and is not one; nor is a loose sheet, such
/// as an outer face whose edges were never joined to the rest, whichever
/// way it faces.
pub fn sealed_cavity_faces(mesh: &Mesh) -> Vec<bool> {
    let (tri_shell, first_tri) = shells(mesh);
    let mut bounds = vec![Aabb::EMPTY; first_tri.len()];
    // Volume about a point of the shell's own: an open sheet's would
    // otherwise depend on where the model stands.
    let mut volume = vec![0.0f64; first_tri.len()];
    let mut facing = vec![Vec3::ZERO; first_tri.len()];
    let mut area = vec![0.0f64; first_tri.len()];
    for (f, &s) in tri_shell.iter().enumerate() {
        if s != u32::MAX {
            let s = s as usize;
            let [a, b, c] = mesh.triangle(f);
            for q in [a, b, c] {
                bounds[s].include(q);
            }
            let o = mesh.triangle(first_tri[s])[0];
            volume[s] += (a - o).dot((b - o).cross(c - o)) / 6.0;
            let n = (b - a).cross(c - a);
            facing[s] = facing[s] + n;
            area[s] += n.length();
        }
    }
    let within = |a: &Aabb, b: &Aabb| (0..3).all(|k| a.min[k] >= b.min[k] && a.max[k] <= b.max[k]);
    let sealed: Vec<bool> = (0..first_tri.len())
        .map(|s| {
            volume[s] < 0.0
                && facing[s].length() <= OPEN_SHARE * area[s]
                && (0..first_tri.len())
                    .any(|d| d != s && volume[d] > 0.0 && within(&bounds[s], &bounds[d]))
        })
        .collect();
    tri_shell
        .iter()
        .map(|&s| s != u32::MAX && sealed[s as usize])
        .collect()
}

/// Split `mesh` into parts: one mesh per connected shell (triangles sharing
/// vertices), except that shells nested inside a part's solid stay with
/// that part. Order follows each part's first triangle.
///
/// Nesting uses winding numbers: a shell is its own part when it has
/// positive volume and lies in empty space (winding number 0 with respect
/// to all other shells). Any other shell — an inside-out cavity wall from
/// hollowing, or a shell embedded in another's solid — joins the smallest
/// part whose solid contains it. A loose piece inside a cavity is in empty
/// space, so it becomes its own part. Triangles with out-of-range indices
/// are dropped; each part keeps only the vertices it uses.
pub fn split_parts(mesh: &Mesh) -> Vec<Mesh> {
    let (tri_shell, first_tri) = shells(mesh);
    let shells = first_tri.len();
    if shells <= 1 {
        return extract_all(mesh, &tri_shell, shells);
    }
    let mut volume = vec![0.0f64; shells];
    let mut probe = vec![None::<(Vec3, f64)>; shells];
    let mut bounds = vec![Aabb::EMPTY; shells];
    for (f, &s) in tri_shell.iter().enumerate() {
        if s == u32::MAX {
            continue;
        }
        let [a, b, c] = mesh.triangle(f);
        volume[s as usize] += a.dot(b.cross(c)) / 6.0;
        for q in [a, b, c] {
            bounds[s as usize].include(q);
        }
        // Probe from the centroid of the shell's largest triangle.
        let area = (b - a).cross(c - a).length();
        let p = &mut probe[s as usize];
        if p.is_none_or(|(_, best)| area > best) {
            *p = Some(((a + b + c) / 3.0, area));
        }
    }
    // Only shells whose box holds another shell's probe can contain it;
    // ray-cast against those alone (usually none: separate parts).
    let origin = |s: usize| probe[s].map_or(Vec3::ZERO, |(c, _)| c);
    let inside_box = |p: Vec3, b: &Aabb| (0..3).all(|k| p[k] >= b.min[k] && p[k] <= b.max[k]);
    let mut hosts = vec![false; shells];
    let mut probed = vec![false; shells];
    for (s, probed) in probed.iter_mut().enumerate() {
        let p = origin(s);
        for (d, b) in bounds.iter().enumerate() {
            if d != s && inside_box(p, b) {
                hosts[d] = true;
                *probed = true;
            }
        }
    }
    let host_tris: Vec<u32> = (0..mesh.triangles.len() as u32)
        .filter(|&f| {
            let s = tri_shell[f as usize];
            s != u32::MAX && hosts[s as usize]
        })
        .collect();
    let sub = Mesh::new(
        if host_tris.is_empty() {
            Vec::new()
        } else {
            mesh.positions.clone()
        },
        host_tris
            .iter()
            .map(|&f| mesh.triangles[f as usize])
            .collect(),
    );
    let bvh = Bvh::build(&sub);
    let mut hits = Vec::new();
    // Winding number of each shell's probe with respect to each other shell.
    let mut winding: Vec<Vec<(u32, i32)>> = Vec::with_capacity(shells);
    for (s, &probed) in probed.iter().enumerate() {
        if !probed {
            winding.push(Vec::new());
            continue;
        }
        let origin = origin(s);
        let mut votes: Vec<(u32, [i32; 3])> = Vec::new();
        for (r, dir) in RAY_DIRS.iter().enumerate() {
            bvh.ray_hits(origin, *dir, f64::INFINITY, &mut hits);
            for h in &hits {
                let d = tri_shell[host_tris[h.triangle as usize] as usize];
                if d as usize == s {
                    continue;
                }
                let w = if h.front_face { -1 } else { 1 };
                match votes.iter_mut().find(|(k, _)| *k == d) {
                    Some((_, v)) => v[r] += w,
                    None => {
                        let mut v = [0; 3];
                        v[r] = w;
                        votes.push((d, v));
                    }
                }
            }
        }
        winding.push(
            votes
                .into_iter()
                .map(|(d, v)| {
                    let w = if v[1] == v[2] { v[1] } else { v[0] };
                    (d, w)
                })
                .filter(|&(_, w)| w != 0)
                .collect(),
        );
    }
    let is_root: Vec<bool> = (0..shells)
        .map(|s| volume[s] > 0.0 && winding[s].iter().map(|&(_, w)| w).sum::<i32>() == 0)
        .collect();
    let mut part_of_shell = vec![u32::MAX; shells];
    let mut parts = 0u32;
    for s in 0..shells {
        if is_root[s] {
            part_of_shell[s] = parts;
            parts += 1;
        }
    }
    for s in 0..shells {
        if is_root[s] {
            continue;
        }
        let parent = winding[s]
            .iter()
            .filter(|&&(d, _)| is_root[d as usize])
            .min_by(|a, b| volume[a.0 as usize].total_cmp(&volume[b.0 as usize]))
            .map(|&(d, _)| d);
        part_of_shell[s] = match parent {
            Some(d) => part_of_shell[d as usize],
            None => {
                parts += 1;
                parts - 1
            }
        };
    }
    // Number parts by their first triangle.
    let mut order = vec![u32::MAX; parts as usize];
    let mut next = 0u32;
    let tri_part: Vec<u32> = tri_shell
        .iter()
        .map(|&s| {
            if s == u32::MAX {
                return u32::MAX;
            }
            let p = part_of_shell[s as usize] as usize;
            if order[p] == u32::MAX {
                order[p] = next;
                next += 1;
            }
            order[p]
        })
        .collect();
    extract_all(mesh, &tri_part, next as usize)
}

/// One mesh per label `0..count` (triangles labelled `u32::MAX` dropped),
/// each with only the vertices it uses, in their original order.
fn extract_all(mesh: &Mesh, labels: &[u32], count: usize) -> Vec<Mesh> {
    let mut parts: Vec<Mesh> = vec![Mesh::default(); count];
    for (t, &l) in mesh.triangles.iter().zip(labels) {
        if l != u32::MAX {
            parts[l as usize].triangles.push(*t);
        }
    }
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    for part in &mut parts {
        let mut used: Vec<u32> = part.triangles.iter().flatten().copied().collect();
        used.sort_unstable();
        used.dedup();
        for (k, &v) in used.iter().enumerate() {
            remap[v as usize] = k as u32;
        }
        part.positions = used.iter().map(|&v| mesh.positions[v as usize]).collect();
        for t in &mut part.triangles {
            *t = t.map(|i| remap[i as usize]);
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;

    fn inverted(mut m: Mesh) -> Mesh {
        for t in &mut m.triangles {
            t.swap(1, 2);
        }
        m
    }

    #[test]
    fn separate_shells_become_parts_and_cavities_stay() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        // Cavity in the first box, with a loose cube inside the cavity.
        m.append(&inverted(cuboid(
            Vec3::new(2.0, 2.0, 2.0),
            Vec3::new(8.0, 8.0, 8.0),
        )));
        m.append(&cuboid(Vec3::new(4.0, 4.0, 4.0), Vec3::new(5.0, 5.0, 5.0)));
        // A second box far away, with a solid shell embedded in it.
        m.append(&cuboid(
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::new(22.0, 2.0, 2.0),
        ));
        m.append(&cuboid(
            Vec3::new(20.5, 0.5, 0.5),
            Vec3::new(21.0, 1.0, 1.0),
        ));
        let parts = split_parts(&m);
        let vols: Vec<f64> = parts.iter().map(|p| p.signed_volume()).collect();
        assert_eq!(parts.len(), 3, "{vols:?}");
        assert!((vols[0] - (1000.0 - 216.0)).abs() < 1e-9, "{vols:?}");
        assert_eq!(parts[0].triangles.len(), 24);
        assert!((vols[1] - 1.0).abs() < 1e-9);
        assert!((vols[2] - (8.0 + 0.125)).abs() < 1e-9);
        assert!(
            parts
                .iter()
                .all(|p| p.positions.len() == p.triangles.len() * 8 / 12)
        );
    }

    #[test]
    fn only_closed_inner_walls_are_sealed_cavities() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let wall = inverted(cuboid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(8.0, 8.0, 8.0)));
        m.append(&wall);
        let sealed = sealed_cavity_faces(&m);
        assert!(sealed[..12].iter().all(|&s| !s));
        assert!(sealed[12..].iter().all(|&s| s));
        // A loose sheet under the model, its edges joined to nothing, is an
        // outer face, wherever the model stands.
        let sheet = |z: f64| {
            Mesh::new(
                vec![
                    [0.0, 0.0, z as f32],
                    [10.0, 0.0, z as f32],
                    [0.0, 10.0, z as f32],
                ],
                vec![[0, 2, 1]],
            )
        };
        for z in [-5.0, 5.0] {
            let mut m = cuboid(Vec3::new(0.0, 0.0, z), Vec3::new(10.0, 10.0, z + 10.0));
            m.append(&sheet(z));
            assert!(sealed_cavity_faces(&m).iter().all(|&s| !s), "{z}");
        }
        // Nor is an inside-out model on its own.
        assert!(sealed_cavity_faces(&wall).iter().all(|&s| !s));
    }

    #[test]
    fn single_and_empty() {
        let c = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(split_parts(&c), vec![c]);
        assert!(split_parts(&Mesh::default()).is_empty());
        // A lone inside-out shell is still a part.
        let p = split_parts(&inverted(cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0))));
        assert_eq!(p.len(), 1);
    }
}

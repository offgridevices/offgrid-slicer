//! Supports stacked on one another: two supports with the same tip and the
//! same base are one support printed twice. They look like one on screen,
//! so a click picks one of them and a delete leaves the others in place.

use std::collections::HashMap;

use rs_scene::ParametricSupport;

/// Tips and bases closer than this, mm, stand in the same place: well
/// under a pixel of the printers' screens, far over rounding.
pub const SAME_PLACE_MM: f64 = 0.05;

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>() < SAME_PLACE_MM * SAME_PLACE_MM
}

/// Whether `a` and `b` stand in the same place: tip on tip, base on base.
pub fn same_place(a: &ParametricSupport, b: &ParametricSupport) -> bool {
    a.base_on_model == b.base_on_model && near(a.tip, b.tip) && near(a.base, b.base)
}

/// Finds, among supports added one by one, those standing where one added
/// before stands ([`same_place`]).
#[derive(Debug, Default)]
pub struct Stack {
    cells: HashMap<[i64; 3], Vec<(usize, ParametricSupport)>>,
}

fn cell(p: [f64; 3]) -> [i64; 3] {
    p.map(|v| (v / SAME_PLACE_MM).floor() as i64)
}

impl Stack {
    /// The supports in `supports`, each under its index.
    pub fn of(supports: &[ParametricSupport]) -> Self {
        let mut s = Self::default();
        for (k, sup) in supports.iter().enumerate() {
            s.add(k, sup);
        }
        s
    }

    /// The index of a support already added that `s` stands on.
    pub fn under(&self, s: &ParametricSupport) -> Option<usize> {
        let [x, y, z] = cell(s.tip);
        (-1..=1)
            .flat_map(|dx| {
                (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| [x + dx, y + dy, z + dz]))
            })
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .find(|(_, o)| same_place(o, s))
            .map(|(k, _)| *k)
    }

    /// Add `s` under index `k`.
    pub fn add(&mut self, k: usize, s: &ParametricSupport) {
        self.cells
            .entry(cell(s.tip))
            .or_default()
            .push((k, s.clone()));
    }
}

/// For each support, the first one before it standing in the same place
/// (`None` for the first of each place).
pub fn stacked_on(supports: &[ParametricSupport]) -> Vec<Option<usize>> {
    let mut stack = Stack::default();
    supports
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let under = stack.under(s);
            if under.is_none() {
                stack.add(k, s);
            }
            under
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(tip: [f64; 3], base: [f64; 3]) -> ParametricSupport {
        ParametricSupport {
            tip,
            base,
            ..Default::default()
        }
    }

    #[test]
    fn copies_in_the_same_place_are_found_once_each() {
        let a = at([1.0, 2.0, 10.0], [1.0, 2.0, 0.0]);
        // Rounding apart, on a cell border.
        let b = at([1.0 + 0.01, 2.0, 10.0 - 0.02], [1.0, 2.0, 0.0]);
        // Same tip, another base: a different support.
        let c = at([1.0, 2.0, 10.0], [4.0, 2.0, 0.0]);
        let d = at([1.0, 2.0, 10.0], [1.0, 2.0, 0.0]);
        assert_eq!(
            stacked_on(&[a.clone(), b, c, d]),
            vec![None, Some(0), None, Some(0)]
        );
        let mut on_model = a.clone();
        on_model.base_on_model = true;
        assert_eq!(stacked_on(&[a, on_model]), vec![None, None]);
    }
}

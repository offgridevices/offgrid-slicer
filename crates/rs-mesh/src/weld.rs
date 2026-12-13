//! Bit-exact vertex welding (the single owner of the weld rule).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Fast hasher for packed vertex keys (not for untrusted string keys).
#[derive(Default)]
pub(crate) struct VertexKeyHasher(u64);

impl Hasher for VertexKeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_u128(&mut self, v: u128) {
        let mut h = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((v >> 64) as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        h ^= h >> 29;
        h = h.wrapping_mul(0x1656_67B1_9E37_79F9);
        h ^= h >> 32;
        self.0 = h;
    }
}

pub(crate) type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<VertexKeyHasher>>;

/// Corners with identical coordinates (−0.0 treated as 0.0) get one index,
/// assigned in order of first occurrence. Used by `Mesh::from_soup` and all
/// importers so every path welds exactly the same way.
pub(crate) struct Welder {
    map: FastMap<u128, u32>,
    positions: Vec<[f32; 3]>,
}

impl Welder {
    pub(crate) fn with_capacity(vertices: usize) -> Self {
        Self {
            map: HashMap::with_capacity_and_hasher(vertices, Default::default()),
            positions: Vec::with_capacity(vertices),
        }
    }

    pub(crate) fn key(p: [f32; 3]) -> u128 {
        let k = p.map(|v| if v == 0.0 { 0u32 } else { v.to_bits() });
        (u128::from(k[0]) << 64) | (u128::from(k[1]) << 32) | u128::from(k[2])
    }

    pub(crate) fn index(&mut self, p: [f32; 3]) -> u32 {
        let next = self.positions.len() as u32;
        let positions = &mut self.positions;
        *self.map.entry(Self::key(p)).or_insert_with(|| {
            positions.push(p);
            next
        })
    }

    pub(crate) fn into_positions(self) -> Vec<[f32; 3]> {
        self.positions
    }
}

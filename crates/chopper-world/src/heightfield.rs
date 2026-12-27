//! The island as heights in metres on a grid, and a terrain class per cell: on a 16 m grid (every other
//! texel: the war's and the C64 game's ground, `build`), or on the texels' own 8 m grid (what is drawn
//! and flown over, `build_fine`). The fine grid's even points are the coarse grid's points, bit for bit.
//!
//! World coordinates: `x` east and `z` south in metres from the map's north-west corner (texel `u`, `v`
//! times 8 m), `y` up from sea level. The sea surface is `y = 0`.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use crate::island::{Class, Island, MAP, TEXEL_M};
use crate::math::{Vec3, det};

/// The coarse grid (`Heightfield::build`): metres per cell (two texels).
pub const CELL_M: f32 = 16.0;
/// Its cells on a side.
pub const CELLS: usize = MAP / 2;
/// Its grid points on a side.
pub const GRID: usize = CELLS + 1;
/// The map's side in metres.
pub const SIZE_M: f32 = CELLS as f32 * CELL_M;

pub struct Heightfield {
    /// Metres per cell (16, or 8 for the fine grid), cells and grid points on a side.
    pub cell_m: f32,
    pub cells: usize,
    pub grid: usize,
    /// Ground height per grid point (`j * grid + i`), metres; negative under the sea.
    pub height: Vec<f32>,
    /// Class per cell (`j * cells + i`).
    pub class: Vec<Class>,
    /// Sunlit fraction per grid point, 0..1 (1 until `bake_sun`).
    pub sun: Vec<f32>,
    pub max_height: f32,
    /// The ground between the points is the 4 m detail's (`detail`; the fine grid only, unless
    /// `CHOPPER_DETAIL=0`): what `ground` and `surface` give, as the terrain draws it near the eye.
    pub detail: bool,
}

/// The generator's elevation in metres. Gentle up to the range (e 0.42 is about 110 m), steeper above;
/// down to the sea bed below 0.
pub fn metres(e: f32) -> f32 {
    let steep = (e - 0.45).max(0.0);
    if e < 0.0 { e * 500.0 } else { e * 260.0 + 500.0 * steep * steep }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn jitter(k: u32, seed: u32) -> f32 {
    let x = k.wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA77);
    let x = (x ^ x >> 15).wrapping_mul(0x2C1B_3C6D);
    (x >> 8) as f32 / (1u32 << 24) as f32
}

impl Heightfield {
    /// The coarse grid: 16 m cells. The war's ground and the C64 game's.
    pub fn build(island: &Island) -> Self {
        Self::build_at(island, 2)
    }

    /// The fine grid: a point at every texel, 8 m cells. Its even points are `build`'s.
    pub fn build_fine(island: &Island) -> Self {
        Self::build_at(island, 1)
    }

    /// A grid point every `step` texels (2 or 1).
    fn build_at(island: &Island, step: usize) -> Self {
        let (cells, cell_m) = (MAP / step, TEXEL_M * step as f32);
        let grid = cells + 1;
        // Heights: the elevation averaged over the 3x3 texels round each grid point, plus the mountains.
        let mut height: Vec<f32> = crate::par::map(grid * grid, |k| {
                let (i, j) = (k % grid, k / grid);
                let (u, v) = ((step * i) as isize, (step * j) as isize);
                let mut sum = 0.0;
                for dv in -1..=1 {
                    for du in -1..=1 {
                        let uu = (u + du).clamp(0, MAP as isize - 1) as usize;
                        let vv = (v + dv).clamp(0, MAP as isize - 1) as usize;
                        sum += island.elevation_at(uu, vv);
                    }
                }
                let x = i as f32 * cell_m;
                let z = j as f32 * cell_m;
                let base = metres(sum / 9.0);
                base + hills_at(x, z, base) + mountains_at(island, x, z)
            });
        flatten_pads(island, &mut height, step);

        // Class per cell: anything built in its 2x2 texels wins (roads are one cell wide), else the most
        // common.
        let class: Vec<Class> = crate::par::map(cells * cells, |k| {
                let (i, j) = (k % cells, k / cells);
                if step == 1 {
                    // A cell a texel: its own class.
                    return island.class_at(i, j);
                }
                let texels = [
                    island.class_at(2 * i, 2 * j),
                    island.class_at(2 * i + 1, 2 * j),
                    island.class_at(2 * i, 2 * j + 1),
                    island.class_at(2 * i + 1, 2 * j + 1),
                ];
                for built in [Class::PadMark, Class::Pad, Class::Road] {
                    if texels.contains(&built) {
                        return built;
                    }
                }
                *texels.iter().max_by_key(|c| texels.iter().filter(|d| d == c).count()).unwrap()
            });
        let max_height = height.iter().copied().fold(0.0, f32::max);
        Self { cell_m, cells, grid, height, class, sun: vec![1.0; grid * grid], max_height, detail: step == 1 && crate::detail::enabled() }
    }

    /// Height at grid point (i, j), clamped to the grid.
    pub fn at(&self, i: usize, j: usize) -> f32 {
        self.height[j.min(self.grid - 1) * self.grid + i.min(self.grid - 1)]
    }

    /// The drawn surface at grid point (i, j): the ground, or the sea surface over it.
    pub fn surface_at(&self, i: usize, j: usize) -> f32 {
        self.at(i, j).max(0.0)
    }

    pub fn sun_at(&self, i: usize, j: usize) -> f32 {
        self.sun[j.min(self.grid - 1) * self.grid + i.min(self.grid - 1)]
    }

    pub fn class_at(&self, i: usize, j: usize) -> Class {
        self.class[j.min(self.cells - 1) * self.cells + i.min(self.cells - 1)]
    }

    /// Ground height at (x, z) metres on the finest triangles the terrain draws (each cell split along its
    /// north-west to south-east diagonal): the 4 m detail's with `detail`. Outside the map: the sea bed
    /// at the edge.
    pub fn ground(&self, x: f32, z: f32) -> f32 {
        if !self.detail {
            return self.grid_ground(x, z);
        }
        let cells = 2 * self.cells;
        let gx = (x / crate::detail::CELL_M).clamp(0.0, cells as f32 - 1e-3);
        let gz = (z / crate::detail::CELL_M).clamp(0.0, cells as f32 - 1e-3);
        let (i, j) = (gx as usize, gz as usize);
        let (fx, fz) = (gx - i as f32, gz - j as f32);
        let h = |i, j| crate::detail::height(self, i, j);
        Self::on_triangles(fx, fz, h(i, j), h(i + 1, j), h(i, j + 1), h(i + 1, j + 1))
    }

    /// The ground on the grid's own triangles (no detail).
    pub fn grid_ground(&self, x: f32, z: f32) -> f32 {
        let gx = (x / self.cell_m).clamp(0.0, self.cells as f32 - 1e-3);
        let gz = (z / self.cell_m).clamp(0.0, self.cells as f32 - 1e-3);
        let (i, j) = (gx as usize, gz as usize);
        let (fx, fz) = (gx - i as f32, gz - j as f32);
        Self::on_triangles(fx, fz, self.at(i, j), self.at(i + 1, j), self.at(i, j + 1), self.at(i + 1, j + 1))
    }

    /// Within a cell (`fx`, `fz` 0..1 from its north-west corner, heights at its corners), on its two
    /// triangles.
    fn on_triangles(fx: f32, fz: f32, h00: f32, h10: f32, h01: f32, h11: f32) -> f32 {
        if fx >= fz {
            h00 + (h10 - h00) * fx + (h11 - h10) * fz
        } else {
            h00 + (h01 - h00) * fz + (h11 - h01) * fx
        }
    }

    /// The sunlit fraction at (x, z): 1 in the sun, 0 in a hill's shadow (the nearest grid point's).
    pub fn sunlit(&self, x: f32, z: f32) -> f32 {
        let i = (x / self.cell_m).round().clamp(0.0, self.cells as f32) as usize;
        let j = (z / self.cell_m).round().clamp(0.0, self.cells as f32) as usize;
        self.sun_at(i, j)
    }

    /// What a helicopter flies over: the ground, or the sea surface.
    pub fn surface(&self, x: f32, z: f32) -> f32 {
        self.ground(x, z).max(0.0)
    }

    /// The surface on the 4 m detail grid (`2 * cells + 1` points a side, `detail::CELL_M` apart), in
    /// steps of `1 / q` m from 0, for the simulation's ground (`chopper::ground::install_quantized`):
    /// 34 MB, where the f32 heights would be twice that.
    pub fn detail_grid(&self, q: f32) -> Vec<u16> {
        let n = 2 * self.cells + 1;
        crate::par::map(n * n, |k| (crate::detail::surface(self, k % n, k / n) * q).round().clamp(0.0, u16::MAX as f32) as u16)
    }

    /// Direct light before the softening pass. The packer and the desktop game
    /// trace the same rays over the same fine heightfield.
    fn direct_sun(&self, sun: Vec3) -> Vec<f32> {
        let horizontal = (sun.x * sun.x + sun.z * sun.z).sqrt();
        if horizontal < 1e-4 {
            return vec![1.0; self.grid * self.grid];
        }
        let (dx, dz) = (sun.x / horizontal, sun.z / horizontal);
        let rise = sun.y / horizontal * CELL_M;
        let top = self.max_height;
        let (grid, cell_m) = (self.grid, self.cell_m);
        // (The march steps 16 m on either grid.)
        crate::par::map(grid * grid, |k| {
            let (i, j) = (k % grid, k / grid);
            let (mut x, mut z) = (i as f32 * cell_m, j as f32 * cell_m);
            let mut y = self.surface_at(i, j) + 1.0;
            while y < top {
                x += dx * CELL_M;
                z += dz * CELL_M;
                y += rise;
                if !(0.0..SIZE_M).contains(&x) || !(0.0..SIZE_M).contains(&z) {
                    return 1.0;
                }
                if self.grid_ground(x, z).max(0.0) > y {
                    return 0.0;
                }
            }
            1.0
        })
    }

    /// Mean light in a 3x3 neighbourhood, clipped at the edge of the island.
    fn blur_sun(grid: usize, x: usize, z: usize, lit: impl Fn(usize) -> f32) -> f32 {
        let mut sum = 0.0;
        let mut n = 0.0;
        for j in z.saturating_sub(1)..=(z + 1).min(grid - 1) {
            for i in x.saturating_sub(1)..=(x + 1).min(grid - 1) {
                sum += lit(j * grid + i);
                n += 1.0;
            }
        }
        sum / n
    }

    /// Terrain self-shadow for a sun in direction `sun` (towards the sun, normalised).
    pub fn bake_sun(&mut self, sun: Vec3) {
        let hard = self.direct_sun(sun);
        let grid = self.grid;
        self.sun = crate::par::map(grid * grid, |k| Self::blur_sun(grid, k % grid, k / grid, |i| hard[i]));
    }

    /// One bit per grid point in row order, low bit first. Set means shadow.
    pub fn shadow_mask(&self, sun: Vec3) -> Vec<u8> {
        let hard = self.direct_sun(sun);
        let mut mask = vec![0; hard.len().div_ceil(8)];
        for (k, &light) in hard.iter().enumerate() {
            if light == 0.0 {
                mask[k / 8] |= 1 << (k % 8);
            }
        }
        mask
    }

    /// Reconstruct the same soft shadows from the cartridge's direct-light mask.
    /// Only the immediate neighbours of a shadow can have less than full light.
    pub fn apply_shadow_mask(&mut self, mask: &[u8]) {
        let grid = self.grid;
        assert_eq!(mask.len(), (grid * grid).div_ceil(8));
        self.sun.fill(1.0);
        let lit = |i: usize| if mask[i / 8] & (1 << (i % 8)) == 0 { 1.0 } else { 0.0 };
        for (byte, &packed) in mask.iter().enumerate() {
            let mut bits = packed;
            while bits != 0 {
                let k = byte * 8 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                if k >= grid * grid {
                    break;
                }
                let (x, z) = (k % grid, k / grid);
                for j in z.saturating_sub(1)..=(z + 1).min(grid - 1) {
                    for i in x.saturating_sub(1)..=(x + 1).min(grid - 1) {
                        let light = &mut self.sun[j * grid + i];
                        if *light == 1.0 {
                            *light = Self::blur_sun(grid, i, j, lit);
                        }
                    }
                }
            }
        }
    }
}

/// Value noise at (`x`, `z`) in cells of the lattice (0..1), smoothstepped: integer hashes, products
/// and sums only, so the same bits on every machine (the war's ground: `math::det`).
fn lattice(x: f32, z: f32, seed: u32) -> f32 {
    let (xi, zi) = (x.floor(), z.floor());
    let (fx, fz) = (x - xi, z - zi);
    let (sx, sz) = (fx * fx * (3.0 - 2.0 * fx), fz * fz * (3.0 - 2.0 * fz));
    let (a, b) = (xi as i32 as u32, zi as i32 as u32);
    let at = |da: u32, db: u32| jitter(a.wrapping_add(da).wrapping_mul(0x27d4_eb2f) ^ b.wrapping_add(db), seed);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sz
}

/// Rolling hills (decided with the user: the land was too flat), metres: swells about 350 m apart and
/// up to about 45 m (gentler ones did not show in flat shading and 5-bit colour), smaller ones on
/// them, faded out towards the shore (`base`, the ground without them, under 16 m; most of the lowland
/// is under 25 m) so the coastline stays where it was and no new ponds open (the dips go 12 m down at
/// most). Added to both grids at the same points, so the fine grid keeps the coarse grid's points;
/// pads are levelled after. The roads are routed over them (`layout::roads`).
pub(crate) fn hills_at(x: f32, z: f32, base: f32) -> f32 {
    let shore = smoothstep(1.0, 16.0, base);
    if shore == 0.0 {
        return 0.0;
    }
    let swell = lattice(x / 350.0, z / 350.0, 0x6011) - 0.35;
    let small = lattice(x / 130.0 + 17.0, z / 130.0 + 5.0, 0x6012) - 0.5;
    (swell * 60.0 + small * 18.0).max(-12.0) * shore
}

/// The C64 build's mountain cones as bumps in the ground: a jittered ring round a slightly offset peak,
/// slopes a little concave.
pub(crate) fn mountains_at(island: &Island, x: f32, z: f32) -> f32 {
    let mut sum = 0.0;
    for m in &island.mountains {
        let (cx, cz) = (m.u * TEXEL_M, m.v * TEXEL_M);
        let r = m.radius * TEXEL_M;
        let (ddx, ddz) = (x - cx, z - cz);
        if ddx.abs() > r || ddz.abs() > r {
            continue;
        }
        // (Platform-independent maths, so the war's ground is the same on every machine: `math::det`.)
        let angle = det::atan2(ddz, ddx);
        // Six lobes, as the C64 mesh had six ring points.
        let a = (angle / core::f32::consts::TAU * 6.0).rem_euclid(6.0);
        let k = a as u32;
        let t = a - k as f32;
        let lobe = |k: u32| 0.75 + 0.25 * jitter(k % 6, m.seed);
        let reach = r * (lobe(k) * (1.0 - t) + lobe(k + 1) * t);
        let d = det::length(ddx, ddz);
        if d < reach {
            // Slopes a little concave: (1 - d/reach) to the power 1.25 (t * t^1/4, square roots only).
            let t = 1.0 - d / reach;
            sum += m.height * TEXEL_M * 0.85 * t * t.sqrt().sqrt();
        }
    }
    sum
}

/// Level ground under each pad (at least 3 m above the sea), blending out over 48 m. On a grid with a
/// point every `step` texels: the pad's level is the coarse grid's point's on either, and the points of
/// the fine grid that the coarse has come out the same.
fn flatten_pads(island: &Island, height: &mut [f32], step: usize) {
    let (m, grid, cell_m) = (2 / step, MAP / step + 1, TEXEL_M * step as f32);
    for pad in &island.pads {
        let (cx, cz) = (pad.u as f32 * TEXEL_M, pad.v as f32 * TEXEL_M);
        let (ci, cj) = ((cx / CELL_M) as usize, (cz / CELL_M) as usize);
        let target = height[cj * m * grid + ci * m].max(3.0);
        let inner = (pad.half as f32 + 2.0) * TEXEL_M;
        let outer = inner + 48.0;
        let span = (outer / CELL_M) as usize + 1;
        for j in cj.saturating_sub(span) * m..((cj + span) * m + 1).min(grid) {
            for i in ci.saturating_sub(span) * m..((ci + span) * m + 1).min(grid) {
                let (x, z) = (i as f32 * cell_m, j as f32 * cell_m);
                // Square pads: Chebyshev distance.
                let d = (x - cx).abs().max((z - cz).abs());
                let w = 1.0 - smoothstep(inner, outer, d);
                let h = &mut height[j * grid + i];
                *h += (target - *h) * w;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island;

    #[test]
    fn packed_sun_matches_the_direct_bake() {
        let island = island::generate_war(island::WAR_SEED);
        let mut hf = Heightfield::build_fine(&island);
        let sun = crate::Look::default().sun;
        let mask = hf.shadow_mask(sun);
        assert_eq!(mask.len(), (hf.grid * hf.grid).div_ceil(8));
        assert!(mask.iter().any(|&b| b != 0));
        hf.bake_sun(sun);
        let expected = hf.sun.clone();
        hf.apply_shadow_mask(&mask);
        assert_eq!(hf.sun.iter().zip(expected).position(|(a, b)| a.to_bits() != b.to_bits()), None);
    }

    #[test]
    fn packed_sun_handles_edges_adjacent_shadows_and_partial_bytes() {
        let mut hf = Heightfield {
            cell_m: 8.0, cells: 2, grid: 3, height: vec![0.; 9], class: vec![],
            sun: vec![0.; 9], max_height: 0., detail: false,
        };
        hf.apply_shadow_mask(&[0b0000_0011, 0b0000_0001]);
        assert_eq!(hf.sun, [2./4., 4./6., 3./4., 4./6., 6./9., 4./6., 1., 5./6., 3./4.]);
        hf.apply_shadow_mask(&[0, 0]);
        assert_eq!(hf.sun, [1.; 9]);
    }

    #[test]
    fn heights_are_sane_and_pads_are_level() {
        let island = island::generate(1983);
        let hf = Heightfield::build(&island);
        assert!(hf.max_height > 300.0 && hf.max_height < 1200.0, "max {}", hf.max_height);
        assert!(hf.at(0, 0) < -10.0, "the corner is sea: {}", hf.at(0, 0));
        for pad in &island.pads {
            let (x, z) = (pad.u as f32 * TEXEL_M, pad.v as f32 * TEXEL_M);
            let h0 = hf.ground(x, z);
            assert!(h0 >= 3.0 - 1e-3, "pad above the sea");
            for (dx, dz) in [(-40.0, 0.0), (40.0, 0.0), (0.0, -40.0), (0.0, 40.0)] {
                assert!((hf.ground(x + dx, z + dz) - h0).abs() < 1.0, "pad is level");
            }
        }
    }

    /// The fine grid holds the coarse grid's points exactly (the war's ground stays as it was), and
    /// its pads are level too.
    #[test]
    fn the_fine_grid_keeps_the_coarse_points() {
        for island in [island::generate(1983), island::generate_war(1983)] {
            let (coarse, fine) = (Heightfield::build(&island), Heightfield::build_fine(&island));
            assert_eq!((fine.grid, fine.cells, fine.cell_m), (2 * CELLS + 1, 2 * CELLS, 8.0));
            for j in 0..GRID {
                for i in 0..GRID {
                    assert!(coarse.at(i, j).to_bits() == fine.at(2 * i, 2 * j).to_bits(), "({i}, {j})");
                }
            }
            for pad in &island.pads {
                let (x, z) = (pad.u as f32 * TEXEL_M, pad.v as f32 * TEXEL_M);
                let h0 = fine.ground(x, z);
                for (dx, dz) in [(-40.0, 8.0), (24.0, 0.0), (8.0, -40.0), (0.0, 24.0)] {
                    assert!((fine.ground(x + dx, z + dz) - h0).abs() < 1.0, "pad is level");
                }
            }
        }
    }

    #[test]
    fn ground_matches_grid_points_and_triangles() {
        let island = island::generate(1983);
        let hf = Heightfield::build(&island);
        let (i, j) = (500, 600);
        assert_eq!(hf.ground(i as f32 * CELL_M, j as f32 * CELL_M), hf.at(i, j));
        // On the cell's diagonal the two triangles agree.
        let mid = hf.ground((i as f32 + 0.5) * CELL_M, (j as f32 + 0.5) * CELL_M);
        let expected = (hf.at(i, j) + hf.at(i + 1, j + 1)) / 2.0;
        assert!((mid - expected).abs() < 1e-3);
    }
}

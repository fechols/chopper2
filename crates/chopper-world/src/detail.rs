//! The ground finer than the fine grid: a point every 4 m (half a texel), made from the 8 m grid where
//! it is needed and never stored for the whole map (the Pi has 2 GB; the terrain's every node at 4 m
//! would be 1.1 GB). Decided with the user: the ground close to the helicopter at 4 m.
//!
//! A 4 m point that is an 8 m point is that point's height exactly, so the fine grid's points (and
//! with them the coarse grid's, the war's) stay on the ground. Between them the height is a Catmull-Rom
//! curve through the 8 m points (slopes round off instead of creasing at every 8 m), plus a little noise
//! by what the ground is: most on rock, none on roads, pads and the sea's edge. All of it is a function
//! of the point alone, so the terrain's detail nodes (`Terrain::build_detail`), the ground under the
//! helicopter (`Heightfield::ground`) and the simulation's grid (`Heightfield::detail_grid`) agree.
//!
//! `CHOPPER_DETAIL=0` turns it off: the ground and the terrain are the 8 m grid's, as before.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::heightfield::Heightfield;
use crate::island::Class;

/// Metres between the points.
pub const CELL_M: f32 = 4.0;

/// Whether the ground has its 4 m detail (`CHOPPER_DETAIL=0`: no).
pub fn enabled() -> bool {
    #[cfg(feature = "std")]
    return !matches!(std::env::var("CHOPPER_DETAIL").as_deref(), Ok("0" | "off"));
    #[cfg(not(feature = "std"))]
    true
}

/// Catmull-Rom halfway between `b` and `c`.
fn half(a: f32, b: f32, c: f32, d: f32) -> f32 {
    (9.0 * (b + c) - a - d) / 16.0
}

/// A point's noise, -1..1: a hash of where it is.
fn noise(i: usize, j: usize) -> f32 {
    let h = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77) ^ 0x5bd1_e995;
    let h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    let h = h ^ h >> 13;
    (h >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

/// How much the ground of `class` is roughened, metres.
fn roughness(class: Class) -> f32 {
    match class {
        Class::Rock | Class::Scree => 1.4,
        Class::Alpine | Class::Snow => 0.7,
        Class::Forest => 0.5,
        Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB => 0.3,
        Class::Sand => 0.15,
        Class::Water | Class::Shallow | Class::Road | Class::Pad | Class::PadMark => 0.0,
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The ground (not the surface: under the sea it is the sea bed) at 4 m point (`i`, `j`) of `hf`, the
/// fine grid (0..=2 * cells on a side).
pub fn height(hf: &Heightfield, i: usize, j: usize) -> f32 {
    let (ci, cj) = (i / 2, j / 2);
    if i % 2 == 0 && j % 2 == 0 {
        return hf.at(ci, cj);
    }
    let last = hf.grid as isize - 1;
    let at = |a: isize, b: isize| hf.at(a.clamp(0, last) as usize, b.clamp(0, last) as usize);
    let (x, z) = (ci as isize, cj as isize);
    // Along a row of the 8 m grid (z fixed), at this point's x.
    let row = |b: isize| if i % 2 == 0 { at(x, b) } else { half(at(x - 1, b), at(x, b), at(x + 1, b), at(x + 2, b)) };
    let base = if j % 2 == 0 { row(z) } else { half(row(z - 1), row(z), row(z + 1), row(z + 2)) };
    // The noise by the ground's class: none if any 8 m cell the point touches is built or water.
    let cells = hf.cells - 1;
    let mut rough = f32::MAX;
    for (a, b) in [(ci, cj), (ci.wrapping_sub(1 - i % 2), cj), (ci, cj.wrapping_sub(1 - j % 2)), (ci.wrapping_sub(1 - i % 2), cj.wrapping_sub(1 - j % 2))] {
        rough = rough.min(roughness(hf.class_at(a.min(cells), b.min(cells))));
    }
    base + noise(i, j) * rough * smoothstep(0.5, 4.0, base)
}

/// The drawn surface at 4 m point (`i`, `j`): the ground, or the sea over it.
pub fn surface(hf: &Heightfield, i: usize, j: usize) -> f32 {
    height(hf, i, j).max(0.0)
}

/// The sunlit fraction at 4 m point (`i`, `j`): the 8 m points' round it, averaged.
pub fn sun(hf: &Heightfield, i: usize, j: usize) -> f32 {
    let (ci, cj) = (i / 2, j / 2);
    let (di, dj) = (i % 2, j % 2);
    (hf.sun_at(ci, cj) + hf.sun_at(ci + di, cj) + hf.sun_at(ci, cj + dj) + hf.sun_at(ci + di, cj + dj)) / 4.0
}

/// The 4 m grid of `hf` as a terrain grid (`terrain::Grid`): what its detail nodes are built from.
pub struct Detail<'a> {
    pub hf: &'a Heightfield,
}

impl crate::terrain::Grid for Detail<'_> {
    fn cell_m(&self) -> f32 {
        CELL_M
    }
    fn at(&self, i: usize, j: usize) -> f32 {
        height(self.hf, i, j)
    }
    fn surface_at(&self, i: usize, j: usize) -> f32 {
        surface(self.hf, i, j)
    }
    fn class_at(&self, i: usize, j: usize) -> Class {
        self.hf.class_at(i / 2, j / 2)
    }
    fn sun_at(&self, i: usize, j: usize) -> f32 {
        sun(self.hf, i, j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island;

    /// The 8 m points are kept exactly; between them the ground is near the 8 m grid's, and smooth
    /// where nothing roughens it; nothing on pads and roads.
    #[test]
    fn the_fine_points_are_kept() {
        let island = island::generate_war(1983);
        let hf = Heightfield::build_fine(&island);
        for j in (0..hf.grid).step_by(37) {
            for i in (0..hf.grid).step_by(41) {
                assert_eq!(height(&hf, 2 * i, 2 * j).to_bits(), hf.at(i, j).to_bits());
            }
        }
        let mut most = 0.0f32;
        // (Away from the map's edge, where the curve's outer points are clamped.)
        for j in (3..2 * hf.cells - 4).step_by(13) {
            for i in (3..2 * hf.cells - 4).step_by(11) {
                let h = height(&hf, i, j);
                let (a, b) = (hf.at(i / 2, j / 2), hf.at(i.div_ceil(2), j.div_ceil(2)));
                // Within the noise and the curve's overshoot of the points round it.
                most = most.max((h - (a + b) / 2.0).abs() - (a - b).abs());
                let built = |c: Class| c.is_built() || c.is_water();
                if built(hf.class_at(i / 2, j / 2)) && i % 2 == 1 && j % 2 == 0 {
                    let line = half(hf.at(i / 2 - 1, j / 2), hf.at(i / 2, j / 2), hf.at(i / 2 + 1, j / 2), hf.at(i / 2 + 2, j / 2));
                    assert!((h - line).abs() < 1e-4, "no noise on built ground or water: {h} {line} at {i} {j}");
                }
            }
        }
        assert!(most < 6.0, "{most}");
    }

    #[test]
    fn noise_is_even() {
        let n: Vec<f32> = (0..4096).map(|k| noise(k % 64, k / 64)).collect();
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        assert!(n.iter().all(|v| (-1.0..=1.0).contains(v)) && mean.abs() < 0.05, "{mean}");
    }
}

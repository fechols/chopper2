//! The ground as the war sees it: heights (the sea bed kept, unlike `ground`), what each cell is made of
//! (so roads, forest and water are known), slope, and line of sight.
//!
//! Owned by the war rather than installed process-wide, so tests can build flat or made-up ground.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// Terrain classes, numbered as `chopper_world::island::Class` (`repr(u8)`; a test checks they agree).
pub mod class {
    pub const WATER: u8 = 0;
    pub const SHALLOW: u8 = 1;
    pub const SAND: u8 = 2;
    pub const GRASS: u8 = 3;
    pub const MEADOW: u8 = 4;
    pub const FOREST: u8 = 5;
    pub const FIELD_A: u8 = 6;
    pub const FIELD_B: u8 = 7;
    pub const ROCK: u8 = 8;
    pub const SCREE: u8 = 9;
    pub const ROAD: u8 = 10;
    pub const PAD: u8 = 11;
    pub const PAD_MARK: u8 = 12;
    pub const SNOW: u8 = 13;
    pub const ALPINE: u8 = 14;

    pub fn is_water(c: u8) -> bool {
        c == WATER || c == SHALLOW
    }
    pub fn is_road(c: u8) -> bool {
        matches!(c, ROAD | PAD | PAD_MARK)
    }
}

pub struct Terrain {
    /// Grid points on a side.
    n: usize,
    /// Texels per grid cell.
    cell: f32,
    /// Ground height per grid point (`j * n + i`), texels; negative under the sea.
    height: Vec<f32>,
    /// Class per cell (`j * (n - 1) + i`).
    class: Vec<u8>,
}

impl Terrain {
    /// `height` in metres on an `n` x `n` grid `cell_m` metres apart from texel (0, 0), one texel being
    /// `texel_m` metres; `class` per cell, `(n - 1)` squared.
    pub fn new(height_m: &[f32], n: usize, cell_m: f32, texel_m: f32, class: &[u8]) -> Self {
        assert_eq!(height_m.len(), n * n);
        assert_eq!(class.len(), (n - 1) * (n - 1));
        Self { n, cell: cell_m / texel_m, height: height_m.iter().map(|h| h / texel_m).collect(), class: class.to_vec() }
    }

    /// Flat land at height `h` texels, `size` texels on a side in cells of `cell` texels, all `class`.
    pub fn flat(size: f32, cell: f32, h: f32, class: u8) -> Self {
        let cells = (size / cell) as usize;
        let n = cells + 1;
        Self { n, cell, height: vec![h; n * n], class: vec![class; cells * cells] }
    }

    /// Sets the height at grid point (i, j) (made-up ground for tests).
    pub fn set_height(&mut self, i: usize, j: usize, h: f32) {
        self.height[j * self.n + i] = h;
    }
    /// Sets the class of cell (i, j).
    pub fn set_class(&mut self, i: usize, j: usize, c: u8) {
        let cells = self.n - 1;
        self.class[j * cells + i] = c;
    }

    /// The map's side, texels.
    pub fn size(&self) -> f32 {
        (self.n - 1) as f32 * self.cell
    }
    /// Texels per grid cell.
    pub fn cell(&self) -> f32 {
        self.cell
    }

    fn at(&self, i: usize, j: usize) -> f32 {
        self.height[j.min(self.n - 1) * self.n + i.min(self.n - 1)]
    }

    /// Ground height at texel (u, v), texels, on the triangles the port draws; negative under the sea.
    /// Off the map: the edge's.
    pub fn ground(&self, u: f32, v: f32) -> f32 {
        let cells = (self.n - 1) as f32;
        let gx = (u / self.cell).clamp(0.0, cells - 1e-3);
        let gz = (v / self.cell).clamp(0.0, cells - 1e-3);
        let (i, j) = (gx as usize, gz as usize);
        let (fx, fz) = (gx - i as f32, gz - j as f32);
        let (h00, h10, h01, h11) = (self.at(i, j), self.at(i + 1, j), self.at(i, j + 1), self.at(i + 1, j + 1));
        if fx >= fz { h00 + (h10 - h00) * fx + (h11 - h10) * fz } else { h00 + (h01 - h00) * fz + (h11 - h01) * fx }
    }

    /// What stands out of the ground or the sea: the ground, or the sea surface (0).
    pub fn surface(&self, u: f32, v: f32) -> f32 {
        self.ground(u, v).max(0.0)
    }

    /// The class at texel (u, v).
    pub fn class_at(&self, u: f32, v: f32) -> u8 {
        let cells = self.n - 1;
        let i = ((u / self.cell).max(0.0) as usize).min(cells - 1);
        let j = ((v / self.cell).max(0.0) as usize).min(cells - 1);
        self.class[j * cells + i]
    }

    pub fn water(&self, u: f32, v: f32) -> bool {
        class::is_water(self.class_at(u, v))
    }

    /// The ground's slope at (u, v) (rise over run), from the heights a cell either side.
    pub fn slope(&self, u: f32, v: f32) -> f32 {
        let d = self.cell;
        let gu = (self.ground(u + d, v) - self.ground(u - d, v)) / (2.0 * d);
        let gv = (self.ground(u, v + d) - self.ground(u, v - d)) / (2.0 * d);
        (gu * gu + gv * gv).sqrt()
    }

    /// Whether (u1, v1, h1) is in sight from (u0, v0, h0) (texels): no surface between rises above the
    /// line. Sampled every cell.
    pub fn sight(&self, (u0, v0, h0): (f32, f32, f32), (u1, v1, h1): (f32, f32, f32)) -> bool {
        let (du, dv, dh) = (u1 - u0, v1 - v0, h1 - h0);
        let len = (du * du + dv * dv).sqrt();
        let steps = (len / self.cell) as usize;
        for s in 1..steps {
            let t = s as f32 / steps as f32;
            if self.surface(u0 + du * t, v0 + dv * t) > h0 + dh * t {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hill_blocks_the_view() {
        let mut t = Terrain::flat(256.0, 2.0, 1.0, class::GRASS);
        // A ridge along u = 64 texels (grid column 32), 10 texels high.
        for j in 0..t.n {
            t.set_height(32, j, 10.0);
        }
        assert!(!t.sight((20.0, 50.0, 2.0), (100.0, 50.0, 2.0)));
        assert!(t.sight((20.0, 50.0, 2.0), (50.0, 50.0, 2.0)));
        assert!(t.sight((20.0, 50.0, 30.0), (100.0, 50.0, 30.0)), "over the top");
        assert!(t.slope(64.0, 50.0) < 0.1 && t.slope(63.0, 50.0) > 1.0);
    }
}

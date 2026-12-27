//! The ground's height under the simulation (added for the DE25-Nano port; not in the C64 build).
//!
//! The C64 game's ground is flat at height 0, its mountains obstacles standing on it. The port's ground
//! is a heightmap: [`install`] it once at start-up and the agent, the units, the projectiles and the
//! effects stand on it. Until one is installed (the C64 build's own tests) the ground is flat at 0 and
//! the simulation behaves exactly as before.
//!
//! Heights are of the drawn surface: the ground, or the sea surface (0) over the sea bed.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::OnceLock;

struct Ground {
    /// Surface height per grid point, texels (`j * n + i`); or, `quantized`, in steps of `step` texels.
    height: Vec<f32>,
    quantized: Vec<u16>,
    step: f32,
    n: usize,
    /// Texels per grid cell.
    cell: f32,
}

impl Ground {
    fn at(&self, i: usize, j: usize) -> f32 {
        if self.quantized.is_empty() { self.height[j * self.n + i] } else { self.quantized[j * self.n + i] as f32 * self.step }
    }
}

static GROUND: OnceLock<Ground> = OnceLock::new();

/// Installs the heightmap: `height` in metres on an `n` x `n` grid of points `cell_m` metres apart from
/// the map's north-west corner (texel 0, 0), one texel being `texel_m` metres. Heights below the sea
/// surface count as the surface. Once per process; later calls are ignored (returns false).
pub fn install(height: &[f32], n: usize, cell_m: f32, texel_m: f32) -> bool {
    assert_eq!(height.len(), n * n);
    let g = Ground { height: height.iter().map(|h| h.max(0.0) / texel_m).collect(), quantized: Vec::new(), step: 0.0, n, cell: cell_m / texel_m };
    GROUND.set(g).is_ok()
}

/// As [`install`], the surface heights in steps of `1 / q` m (`chopper_world`'s `detail_grid`: the 4 m
/// grid, half the memory of f32s).
pub fn install_quantized(height: Vec<u16>, q: f32, n: usize, cell_m: f32, texel_m: f32) -> bool {
    assert_eq!(height.len(), n * n);
    let g = Ground { height: Vec::new(), quantized: height, step: 1.0 / (q * texel_m), n, cell: cell_m / texel_m };
    GROUND.set(g).is_ok()
}

/// Whether a heightmap is installed.
pub fn installed() -> bool {
    GROUND.get().is_some()
}

/// Surface height at texel (u, v), texels: on the same two triangles per cell the port draws (split along
/// the north-west to south-east diagonal). 0 with no heightmap or off the map.
pub fn texels(u: f32, v: f32) -> f32 {
    let Some(g) = GROUND.get() else { return 0.0 };
    let cells = (g.n - 1) as f32;
    let (gx, gz) = (u / g.cell, v / g.cell);
    if !(0.0..cells).contains(&gx) || !(0.0..cells).contains(&gz) {
        return 0.0;
    }
    let (i, j) = (gx as usize, gz as usize);
    let (fx, fz) = (gx - i as f32, gz - j as f32);
    let at = |i: usize, j: usize| g.at(i, j);
    let (h00, h10, h01, h11) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
    if fx >= fz { h00 + (h10 - h00) * fx + (h11 - h10) * fz } else { h00 + (h01 - h00) * fz + (h11 - h01) * fx }
}

/// The agent's units: 8.8 texels at a position in 8.8 texels.
pub fn h88(u: i32, v: i32) -> i32 {
    (texels(u as f32 / 256.0, v as f32 / 256.0) * 256.0) as i32
}

/// The units' and projectiles' units: 1/16 texel at a position in 1/16 texel (u16 map coordinates).
pub fn h16(u: u16, v: u16) -> u16 {
    (texels(u as f32 / 16.0, v as f32 / 16.0) * 16.0) as u16
}

/// The highest surface within `r` texels of texel (u, v) (the point and four round it), whole texels.
pub fn top(u: i16, v: i16, r: i16) -> i16 {
    let (u, v, r) = (u as f32, v as f32, r as f32);
    [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)]
        .iter()
        .map(|(du, dv)| texels(u + du, v + dv))
        .fold(0.0, f32::max)
        .ceil() as i16
}

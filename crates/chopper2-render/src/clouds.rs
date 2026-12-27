//! The cloud base: a layer of flat slabs between `BASE` and `TOP`, on a grid of `CELL` m with its corners
//! shaken, drifting with the wind. A cell is there once the sky's cloud passes the cell's own threshold,
//! and grows to meet its neighbours, so the cloud comes cell by cell and closes over when it is overcast.
//! From below it is a dark ceiling, from above a pale floor; the helicopter can climb through it
//! (`inside`: the fog closes in) and out into a clear sky (`above`).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::Vec3;

use crate::camera::{Camera, Frustum};
use crate::list::{DrawList, Kind};
use crate::weather::{Sky, hash};

/// The layer's underside and top, metres over the sea (each corner a little off them).
pub const BASE: f32 = 650.0;
pub const TOP: f32 = 900.0;
/// A cell's side, metres.
const CELL: f32 = 1000.0;
/// Cells are drawn this far from the eye at most (and no further than the fog's end), and this many.
const REACH: f32 = 6500.0;
const MOST: usize = 300;
/// How far a corner's underside and top are off `BASE` and `TOP` at most.
const SAG: f32 = 70.0;
const HEAP: f32 = 110.0;

#[derive(Default)]
pub struct CloudLayer {
    /// How far the wind has carried the layer, metres east and south, and the time it was carried to.
    drift: [f32; 2],
    time: Option<f32>,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    /// What the last frame drew.
    pub cells: usize,
    pub triangles: usize,
}

fn h(i: i32, j: i32, k: u32) -> f32 {
    hash((i as u32).wrapping_mul(73_856_093) ^ (j as u32).wrapping_mul(19_349_663), k)
}

/// How grown cell (i, j) is under `cloud` of cover: 0 not there, 1 meeting its neighbours.
fn grown(cloud: f32, i: i32, j: i32) -> f32 {
    ((cloud - (0.08 + 0.8 * h(i, j, 1))) / 0.12).clamp(0.0, 1.0)
}

/// Grid corner (i, j): where it is (east, south, on the grid) and how far its underside sags and its
/// top heaps.
fn corner(i: i32, j: i32) -> (f32, f32, f32, f32) {
    ((i as f32 + (h(i, j, 2) - 0.5) * 0.5) * CELL, (j as f32 + (h(i, j, 3) - 0.5) * 0.5) * CELL, SAG * h(i, j, 4), HEAP * h(i, j, 5))
}

fn bytes(c: [f32; 3], k: f32) -> [u8; 4] {
    [(c[0] * k * 255.0).clamp(0.0, 255.0) as u8, (c[1] * k * 255.0).clamp(0.0, 255.0) as u8, (c[2] * k * 255.0).clamp(0.0, 255.0) as u8, 255]
}

/// How far above the layer's underside a height is, as a share of the layer: 0 below it, 1 above its top
/// (where the sky is clear whatever falls below).
pub fn above(y: f32) -> f32 {
    ((y - BASE) / (TOP - BASE)).clamp(0.0, 1.0)
}

impl CloudLayer {
    /// Carries the layer with `wind` (metres a second east and south) up to `time` seconds.
    pub fn step(&mut self, wind: [f32; 2], time: f32) {
        if let Some(then) = self.time {
            let dt = time - then;
            if dt > 0.0 && dt < 0.5 {
                self.drift = [self.drift[0] + wind[0] * dt, self.drift[1] + wind[1] * dt];
            }
        }
        self.time = Some(time);
    }

    /// How deep in cloud `eye` is under `cloud` of cover: 0 in clear air, 1 well inside a cell.
    pub fn inside(&self, eye: Vec3, cloud: f32) -> f32 {
        let (i, j) = (((eye.x - self.drift[0]) / CELL).floor() as i32, ((eye.z - self.drift[1]) / CELL).floor() as i32);
        let g = grown(cloud, i, j);
        if g <= 0.0 {
            return 0.0;
        }
        let (lo, hi) = (BASE + 0.5 * SAG, TOP + 0.5 * HEAP);
        ((eye.y - lo).min(hi - eye.y) / 50.0).clamp(0.0, 1.0) * g
    }

    /// Draws the layer for `camera` into `list`, in the world's space: its underside in `under`'s colour,
    /// its top in `top`'s; no further than `reach` metres (the fog's end).
    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, frustum: &Frustum, sky: &Sky, under: [f32; 3], top: [f32; 3], reach: f32) {
        self.pos.clear();
        self.col.clear();
        self.cells = 0;
        if sky.cloud > 0.08 {
            let reach = reach.min(REACH).min(camera.far);
            let eye = camera.eye;
            let (ex, ez) = (eye.x - self.drift[0], eye.z - self.drift[1]);
            let n = (reach / CELL).ceil() as i32 + 1;
            let (ci, cj) = ((ex / CELL).floor() as i32, (ez / CELL).floor() as i32);
            'all: for j in cj - n..=cj + n {
                for i in ci - n..=ci + n {
                    let g = grown(sky.cloud, i, j);
                    if g <= 0.0 {
                        continue;
                    }
                    let centre = ((i as f32 + 0.5) * CELL, (j as f32 + 0.5) * CELL);
                    if (centre.0 - ex).hypot(centre.1 - ez) > reach + CELL {
                        continue;
                    }
                    // Its corners, drawn in about its middle while it grows; thin until it is grown.
                    let mid = 0.5 * (BASE + TOP);
                    let s = 0.45 + 0.55 * g;
                    let c = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(a, b)| {
                        let (x, z, sag, heap) = corner(a, b);
                        let (x, z) = (centre.0 + (x - centre.0) * s + self.drift[0], centre.1 + (z - centre.1) * s + self.drift[1]);
                        (Vec3::new(x, mid + (BASE + sag - mid) * g, z), Vec3::new(x, mid + (TOP + heap - mid) * g, z))
                    });
                    let lo = c.iter().fold(c[0].0, |m, p| Vec3::new(m.x.min(p.0.x), m.y.min(p.0.y), m.z.min(p.0.z)));
                    let hi = c.iter().fold(c[0].1, |m, p| Vec3::new(m.x.max(p.1.x), m.y.max(p.1.y), m.z.max(p.1.z)));
                    if !frustum.sees(lo, hi) {
                        continue;
                    }
                    if self.cells == MOST {
                        break 'all;
                    }
                    self.cells += 1;
                    let mut tri = |a: Vec3, b: Vec3, c: Vec3, col: [u8; 4]| {
                        self.pos.extend([[a.x, a.y, a.z], [b.x, b.y, b.z], [c.x, c.y, c.z]]);
                        self.col.extend([col; 3]);
                    };
                    // The underside from below it, the top from above (each facet its own shade).
                    if eye.y < hi.y {
                        tri(c[0].0, c[2].0, c[3].0, bytes(under, 0.93 + 0.10 * h(i, j, 6)));
                        tri(c[0].0, c[1].0, c[2].0, bytes(under, 0.93 + 0.10 * h(i, j, 7)));
                    }
                    if eye.y > lo.y {
                        tri(c[0].1, c[3].1, c[2].1, bytes(top, 0.93 + 0.07 * h(i, j, 8)));
                        tri(c[0].1, c[2].1, c[1].1, bytes(top, 0.93 + 0.07 * h(i, j, 9)));
                    }
                    // Its sides, where the neighbour does not meet it.
                    let beside = [(i, j - 1), (i + 1, j), (i, j + 1), (i - 1, j)];
                    for e in 0..4 {
                        if g >= 1.0 && grown(sky.cloud, beside[e].0, beside[e].1) >= 1.0 {
                            continue;
                        }
                        let (a, b) = (c[e], c[(e + 1) % 4]);
                        let k = 0.80 + 0.12 * h(i, j, 10 + e as u32);
                        let side = bytes([0.5 * (under[0] + top[0]), 0.5 * (under[1] + top[1]), 0.5 * (under[2] + top[2])], k);
                        tri(a.0, a.1, b.1, side);
                        tri(a.0, b.1, b.0, side);
                    }
                }
            }
        }
        self.triangles = self.pos.len() / 3;
        list.plain(Kind::Flat, &self.pos, &self.col);
    }
}

/// The stars: `STARS` small squares on the sky's dome round the eye, the same ones every night.
const STARS: u32 = 220;

/// Draws the stars for `camera` into `list` (before the world: whatever is drawn after covers them),
/// `show` of them (0 to 1: the night, less the cloud over the eye).
pub fn stars(list: &mut DrawList, camera: &Camera, show: f32) {
    if show <= 0.05 {
        return;
    }
    let (mut pos, mut col) = (Vec::with_capacity(6 * STARS as usize), Vec::with_capacity(6 * STARS as usize));
    let d = camera.far * 0.9;
    let fwd = camera.forward();
    for k in 0..STARS {
        // A direction over the horizon, evenly over the dome.
        let (a, up) = (hash(k, 61) * core::f32::consts::TAU, 0.04 + 0.96 * hash(k, 62));
        let flat = (1.0 - up * up).sqrt();
        let dir = Vec3::new(flat * a.cos(), up, flat * a.sin());
        // The faint ones come out as it darkens.
        let bright = hash(k, 63);
        if dir.dot(fwd) < 0.2 || bright < 1.0 - show {
            continue;
        }
        let c = (140.0 + 115.0 * bright) as u8;
        let s = d * (0.0011 + 0.0009 * bright);
        let right = Vec3::new(-dir.z, 0.0, dir.x).normalized() * s;
        let over = dir.cross(right);
        let p = camera.eye + dir * d;
        let q = [p - right - over, p + right - over, p + right + over, p - right + over].map(|v| [v.x, v.y, v.z]);
        pos.extend([q[0], q[1], q[2], q[0], q[2], q[3], q[0], q[2], q[1], q[0], q[3], q[2]]);
        col.extend([[c, c, (c as u16 + 20).min(255) as u8, 255]; 12]);
    }
    list.fogged(false);
    list.plain(Kind::Flat, &pos, &col);
    list.fogged(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cloud_comes_cell_by_cell_and_closes_over() {
        let cells = |cloud: f32| (-20..20).flat_map(|j| (-20..20).map(move |i| (i, j))).filter(|&(i, j)| grown(cloud, i, j) > 0.0).count();
        assert_eq!(cells(0.0), 0);
        assert!(cells(0.3) > 100 && cells(0.3) < cells(0.6) && cells(0.6) < 1600);
        assert_eq!(cells(1.0), 1600);
        assert!((-20..20).all(|i| grown(1.0, i, 3 * i) == 1.0));
    }

    #[test]
    fn the_layer_is_drawn_from_below_and_from_above_and_drifts() {
        let mut layer = CloudLayer::default();
        let sky = Sky { cloud: 1.0, ..Sky::default() };
        let mut list = DrawList::default();
        for (y, pitch) in [(100.0, 0.5), (2000.0, -0.5)] {
            let cam = Camera { eye: Vec3::new(8000.0, y, 8000.0), yaw: 0.3, pitch, roll: 0.0, fov: 1.0, aspect: 16.0 / 9.0, near: 1.0, far: 9500.0 };
            list.clear();
            layer.draw(&mut list, &cam, &cam.frustum(), &sky, [0.4; 3], [0.9; 3], 9000.0);
            assert!(layer.cells > 5 && layer.cells <= MOST, "{} cells from {y} m", layer.cells);
            // Overcast: a ceiling (or a floor) with no sides, two faces a cell.
            assert_eq!(layer.triangles, 2 * layer.cells);
        }
        // In it the fog closes in; under it and over it the air is clear.
        let at = |y: f32| layer.inside(Vec3::new(500.0, y, 500.0), 1.0);
        assert_eq!((at(300.0), at(1200.0)), (0.0, 0.0));
        assert_eq!(at(800.0), 1.0);
        assert_eq!((above(100.0), above(1000.0)), (0.0, 1.0));
        // The wind carries it.
        layer.step([10.0, 0.0], 0.0);
        layer.step([10.0, 0.0], 0.1);
        assert!((layer.drift[0] - 1.0).abs() < 1e-4 && layer.drift[1] == 0.0);
    }
}

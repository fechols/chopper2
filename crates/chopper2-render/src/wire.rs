//! Night vision: the helicopter's sensor draws the ground, the scenery and the units as green lines over
//! the dark (and through rain, snow and fog: its lines are not fogged). The lines are in the world,
//! drawn after its faces and depth-tested against them, so a hill hides what is behind it.
//!
//! It is a sensor at work, not a perfect drawing: a beam sweeps round the helicopter (`SWEEP` seconds a
//! turn) and what it has just passed is bright and where it belongs; until it comes round again the
//! lines dim and drift a little from their places (`WARP`, more the further off), and far ones are
//! missed now and then. Switched on, the picture builds outwards from the helicopter.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;

use chopper_world::math::Vec3;
use chopper_world::models::Model;
use chopper_world::terrain::{Leaf, NODE_CELLS, Terrain};

use crate::camera::Frustum;
use crate::list::{DrawList, Kind};
use crate::objects::{Instance, placement};
use crate::weather::hash;

/// Segments drawn in a frame, at most (the units' first, then the ground's from the nearest out, then
/// the scenery's); the ground's middle lines are drawn this near, metres.
pub const MOST: usize = 8000;
const FINE: f32 = 1500.0;
/// How far the sensor sees, metres; scenery is outlined this near.
pub const RANGE: f32 = 3000.0;
pub const SCENERY: f32 = 800.0;
/// Lines lie this far over the faces they are the edges of, metres, and their depth this much nearer the
/// eye (of the whole range: a few steps of the board's 16-bit depth). Polygon offset does nothing for lines.
const LIFT: f32 = 0.3;
pub const NEARER: f32 = 4.0e-4;
/// Seconds a turn of the beam, and how far a line a kilometre off has drifted when the beam comes back.
const SWEEP: f32 = 2.4;
const WARP: f32 = 2.2;
/// The share of the furthest, stalest lines that is missed.
const MISSED: f32 = 0.5;
/// The ground's lines' brightness (of the HUD's green), the units', and how bright what the beam has
/// just passed is over what it passed a turn ago.
const GROUND: f32 = 0.42;
const UNIT: f32 = 0.95;
const STALE: f32 = 0.45;

const SIDE: usize = NODE_CELLS + 1;

type Edge = [[f32; 3]; 2];

/// The edges of `tris` worth drawing: where a face ends, or meets another at an angle (not the edges
/// across a flat side).
pub fn edges_of(tris: impl Iterator<Item = [[f32; 3]; 3]>) -> Vec<Edge> {
    let key = |p: [f32; 3]| p.map(|c| (c * 200.0).round() as i32);
    // An edge: its ends, its first face's normal, and whether to draw it so far (it has one face, or two
    // at an angle).
    let mut seen: HashMap<([i32; 3], [i32; 3]), (Edge, [f32; 3], bool)> = HashMap::new();
    // (In the order met, so a model's edges are the same every time.)
    let mut order = Vec::new();
    for t in tris {
        let (u, v) = ([0, 1, 2].map(|k| t[1][k] - t[0][k]), [0, 1, 2].map(|k| t[2][k] - t[0][k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len < 1e-9 {
            continue;
        }
        let n = n.map(|c| c / len);
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (ka, kb) = (key(a), key(b));
            if ka == kb {
                continue;
            }
            let k = if ka < kb { (ka, kb) } else { (kb, ka) };
            match seen.get_mut(&k) {
                Some(e) => e.2 = (e.1[0] * n[0] + e.1[1] * n[1] + e.1[2] * n[2]) < 0.94,
                None => {
                    seen.insert(k, ([a, b], n, true));
                    order.push(k);
                }
            }
        }
    }
    order.iter().filter_map(|k| seen.get(k).filter(|e| e.2).map(|e| e.0)).collect()
}

/// What the sensor is doing this frame.
#[derive(Clone, Copy)]
struct Scan {
    eye: Vec3,
    time: f32,
    /// How far out the picture has built, metres.
    reach: f32,
    /// What spoils it (rain, snow), 0 to 1.
    noise: f32,
}

impl Scan {
    /// How long ago the beam passed `p`, 0 (just now) to 1 (it is about to again), and how far off it is.
    fn age(&self, p: [f32; 3]) -> (f32, f32) {
        let (dx, dy, dz) = (p[0] - self.eye.x, p[1] - self.eye.y, p[2] - self.eye.z);
        let turn = dx.atan2(dz) / core::f32::consts::TAU;
        ((self.time / SWEEP - turn).rem_euclid(1.0), (dx * dx + dy * dy + dz * dz).sqrt())
    }

    /// Where the sensor has `p`: lifted off its face, and drifted since the beam passed it (the same for
    /// every line that ends there, so the picture bends and does not break).
    fn place(&self, p: [f32; 3], age: f32, d: f32) -> [f32; 3] {
        let amp = WARP * (d / 1000.0).min(2.5) * age * age * (1.0 + self.noise);
        let t = self.time;
        let (a, b) = ((p[0] * 0.013 + t * 1.7).sin() * (p[2] * 0.011 - t * 1.3).sin(), (p[2] * 0.017 + t * 1.1).sin() * (p[0] * 0.009 + t * 0.7).cos());
        [p[0] + amp * 0.5 * b, p[1] + LIFT + amp * (0.5 + 0.5 * a), p[2] + amp * 0.5 * a * b]
    }
}

pub struct Wire {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    /// Each unit model's edges, by the model's address (models live as long as the world).
    models: HashMap<usize, Vec<Edge>>,
    /// The frame's leaves by distance.
    order: Vec<(f32, u32)>,
    /// 0 off, 1 on: it comes on and goes over a moment (`step`).
    pub level: f32,
    /// Segments drawn in the last frame.
    pub segments: usize,
}

impl Default for Wire {
    fn default() -> Self {
        Wire { pos: Vec::with_capacity(2 * MOST), col: Vec::with_capacity(2 * MOST), models: HashMap::new(), order: Vec::with_capacity(1024), level: 0.0, segments: 0 }
    }
}

impl Wire {
    /// Switches it towards on or off over `dt` seconds (on in two thirds of a second; off at once).
    pub fn step(&mut self, on: bool, dt: f32) {
        self.level = if on { (self.level + dt.clamp(0.0, 0.1) * 1.5).min(1.0) } else { 0.0 };
    }

    /// One line from `a` to `b` in `colour` at `gain`, as the sensor has it; `id` is its own.
    fn seg(&mut self, s: &Scan, a: [f32; 3], b: [f32; 3], colour: [u8; 4], gain: f32, id: u32) {
        if self.pos.len() >= 2 * MOST {
            return;
        }
        let ((age_a, da), (age_b, db)) = (s.age(a), s.age(b));
        let (age, d) = ((age_a + age_b) * 0.5, (da + db) * 0.5);
        if d > s.reach {
            return;
        }
        // Far and stale, it is missed for a while (a twelfth of a second at a time).
        let far = d / RANGE;
        if hash(id, (s.time * 12.0) as u32) < (MISSED * far * far * (0.3 + age) + 0.12 * s.noise * age).min(0.9) {
            return;
        }
        // (The beam's two sides of now are a turn apart: no line is bent across it.)
        let (age_a, age_b) = if (age_a - age_b).abs() > 0.5 { (age, age) } else { (age_a, age_b) };
        // Bright where the beam has just been, and nearer; in eight steps.
        let k = gain * (1.0 - STALE * age) * (1.0 - 0.6 * far);
        let k = ((k * 8.0).ceil() / 8.0).clamp(0.0, 1.0);
        let c = [(colour[0] as f32 * k) as u8, (colour[1] as f32 * k) as u8, (colour[2] as f32 * k) as u8, 255];
        self.pos.extend([s.place(a, age_a, da), s.place(b, age_b, db)]);
        self.col.extend([c, c]);
    }

    /// Makes the frame's lines, of what `frustum` sees: the drawn ground (`leaves` of `terrain`), `units`, and what `scenery`
    /// hands over (it is called with a function that takes a cell's edges). `low`: the helicopter is too
    /// near the ground, which is shown red under it. `noise`: the rain and snow in the way.
    #[allow(clippy::too_many_arguments)]
    pub fn build(&mut self, terrain: &Terrain, leaves: &[Leaf], units: &[Instance], eye: Vec3, frustum: &Frustum, time: f32, low: bool, noise: f32, scenery: impl FnOnce(&mut dyn FnMut(&[Edge], u32))) {
        self.pos.clear();
        self.col.clear();
        self.segments = 0;
        if self.level <= 0.0 {
            return;
        }
        let s = Scan { eye, time, reach: RANGE * self.level, noise: noise.clamp(0.0, 1.0) };
        // (The whole picture wavers a little, a tenth of a second at a time.)
        let waver = 0.9 + 0.1 * hash(7, (time * 10.0) as u32);
        let green = crate::hud::GREEN;
        self.units(&s, units, waver);
        // The ground, from the nearest leaf out: each one's north and west edges, and near by, past the
        // finest level, its middle lines.
        self.order.clear();
        for (k, leaf) in leaves.iter().enumerate() {
            let node = &terrain.nodes[leaf.node as usize];
            let (lo, hi) = node.bounds();
            let near = Vec3::new(eye.x.clamp(lo.x, hi.x), eye.y.clamp(lo.y, hi.y), eye.z.clamp(lo.z, hi.z));
            let d = (near - eye).length();
            if !node.sea && d <= s.reach && frustum.sees(lo, hi) {
                self.order.push((d, k as u32));
            }
        }
        self.order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for k in 0..self.order.len() {
            let (d, leaf) = (self.order[k].0, &leaves[self.order[k].1 as usize]);
            let node = &terrain.nodes[leaf.node as usize];
            let at = |x: usize, z: usize| terrain.pos[node.first as usize + z * SIDE + x];
            let colour = if low && d < 90.0 { crate::hud::RED } else { green };
            let gain = GROUND * waver * if low && d < 90.0 { 2.0 } else { 1.0 };
            let lines: &[usize] = if node.level == 0 || d > FINE { &[0] } else { &[0, NODE_CELLS / 2] };
            for &r in lines {
                // (Every second point, as a stitched edge of the mesh has: half the lines, and what such a
                // line cuts off a bump is less than the depth's offset allows.)
                for k in (0..NODE_CELLS).step_by(2) {
                    self.seg(&s, at(k, r), at(k + 2, r), colour, gain, node.first ^ ((r * 64 + k) as u32) << 20);
                    self.seg(&s, at(r, k), at(r, k + 2), colour, gain, node.first ^ ((r * 64 + k + 32) as u32) << 20);
                }
            }
        }
        // The scenery near by.
        let near = Scan { reach: s.reach.min(SCENERY), ..s };
        scenery(&mut |edges: &[Edge], id: u32| {
            for (i, e) in edges.iter().enumerate() {
                self.seg(&near, e[0], e[1], green, GROUND * 1.3 * waver, id << 14 ^ i as u32 ^ 0x2A00_0000);
            }
        });
        self.segments = self.pos.len() / 2;
    }

    /// The units: their simple models' edges, the enemy's amber.
    fn units(&mut self, s: &Scan, units: &[Instance], waver: f32) {
        let green = crate::hud::GREEN;
        for (k, u) in units.iter().enumerate() {
            if (u.pos - s.eye).length() > s.reach {
                continue;
            }
            let model = u.far.unwrap_or(u.model);
            let edges = self.models.entry(model as *const Model as usize).or_insert_with(|| edges_of(model.tris.iter().map(|t| t.map(|v| [v.x, v.y, v.z]))));
            let edges = core::mem::take(edges);
            let to_world = placement(u.pos, u.yaw);
            let colour = match u.foe {
                Some(true) => crate::hud::AMBER,
                _ => green,
            };
            let point = |p: [f32; 3]| {
                let w = to_world.transform_point(Vec3::new(p[0], p[1], p[2]));
                [w.x, w.y, w.z]
            };
            for (i, e) in edges.iter().enumerate() {
                self.seg(s, point(e[0]), point(e[1]), colour, UNIT * waver, (k as u32) << 16 ^ i as u32 ^ 0x5555_0000);
            }
            self.models.insert(model as *const Model as usize, edges);
        }
    }

    /// Draws the lines made by `build` into `list` (in the world's space; the world's depth range starts
    /// at `depth`): not fogged, and marked as the HUD's are, so no raindrop is drawn over them.
    pub fn draw(&self, list: &mut DrawList, depth: f32) {
        if self.pos.is_empty() {
            return;
        }
        list.depth_range(depth, 1.0 - NEARER);
        list.fogged(false);
        list.marked(true);
        list.plain(Kind::Wire, &self.pos, &self.col);
        list.marked(false);
        list.fogged(true);
        list.depth_range(depth, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box's twelve triangles.
    fn cube() -> Vec<[[f32; 3]; 3]> {
        let p = |k: usize| [(k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2 & 1) as f32];
        let quads = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
        quads.iter().flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]]).collect()
    }

    #[test]
    fn a_box_has_twelve_edges_and_an_open_sheet_its_rim() {
        assert_eq!(edges_of(cube().into_iter()).len(), 12);
        // Two triangles of one flat square: its four sides, not the line across it.
        let sheet = [[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0]], [[0.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]]];
        assert_eq!(edges_of(sheet.into_iter()).len(), 4);
    }

    #[test]
    fn lines_come_with_the_switch_stay_in_the_budget_and_are_drawn_unfogged() {
        let cube = Model { tris: cube().iter().map(|t| t.map(|p| Vec3::new(p[0], p[1], p[2]))).collect(), ..Model::default() };
        let terrain = Terrain::empty();
        let eye = Vec3::new(0.0, 20.0, -60.0);
        let cam = crate::camera::Camera { eye, yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 1.2, aspect: 16.0 / 9.0, near: 1.0, far: 9500.0 };
        let fr = cam.frustum();
        let unit = |x: f32, foe| Instance { model: &cube, far: None, pos: Vec3::new(x, 0.0, 0.0), yaw: 0.3, rotor: 0.0, blur: false, foe };
        let units: Vec<Instance> = (0..700).map(|k| unit(k as f32 * 0.5, Some(k % 2 == 0))).collect();
        let mut w = Wire::default();
        // Off: nothing.
        w.build(&terrain, &[], &units[..2], eye, &fr, 1.0, false, 0.0, |_| {});
        assert_eq!(w.segments, 0);
        let mut list = DrawList::default();
        list.clear();
        w.draw(&mut list, 0.0);
        assert!(list.draws.is_empty());
        // On: a box's edges each (none missed so near), the enemy's amber and the others green.
        w.step(true, 0.1);
        assert!(w.level > 0.0 && w.level < 1.0);
        w.level = 1.0;
        w.build(&terrain, &[], &units[..2], eye, &fr, 1.0, false, 0.0, |_| {});
        assert_eq!(w.segments, 24);
        assert!(w.col[0][0] > w.col[0][1] && w.col[24][1] > w.col[24][0], "{:?} {:?}", w.col[0], w.col[24]);
        w.draw(&mut list, 0.25);
        let d = list.draws.last().unwrap();
        let s = list.state(d);
        assert!(d.kind == Kind::Wire && !s.fog && s.mark && s.depth == (0.25, 1.0 - NEARER));
        // More than the budget: no more than it. The scenery's lines only near by.
        w.build(&terrain, &[], &units, eye, &fr, 1.0, false, 0.0, |_| {});
        assert_eq!(w.segments, MOST);
        let far = [[[0.0, 0.0, 2000.0], [9.0, 0.0, 2000.0]], [[0.0, 0.0, 100.0], [9.0, 0.0, 100.0]]];
        w.build(&terrain, &[], &[], eye, &fr, 1.0, false, 0.0, |f| f(&far, 3));
        assert_eq!(w.segments, 1);
        // Off again: at once.
        w.step(false, 0.016);
        assert_eq!(w.level, 0.0);
    }

    #[test]
    fn what_the_beam_has_just_passed_is_brighter_and_in_its_place() {
        let s = Scan { eye: Vec3::new(0.0, 100.0, 0.0), time: 0.0, reach: RANGE, noise: 0.0 };
        // At time 0 the beam points along +z: a point just behind it (towards -x, the way it has come
        // from) is fresh, one just ahead of it stale.
        let (fresh, _) = s.age([-1.0, 0.0, 1000.0]);
        let (stale, d) = s.age([1.0, 0.0, 1000.0]);
        assert!(fresh < 0.01 && stale > 0.99, "{fresh} {stale}");
        let p = [1.0, 0.0, 1000.0];
        let (near, far) = (s.place(p, 0.0, d), s.place(p, stale, d));
        assert_eq!(near, [p[0], p[1] + LIFT, p[2]]);
        let off = (0..3).map(|k| (far[k] - near[k]).abs()).fold(0.0, f32::max);
        assert!(off > 0.05 && off < 2.0 * WARP && far[1] >= near[1], "{off}");
    }
}

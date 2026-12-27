//! What moving units leave behind them: ruts in snow and in mud, and wakes on the water. The renderer
//! remembers them (the war knows nothing of it): each frame it is told where the units it draws are
//! (`Mover`), and a unit that has moved a few metres over a surface that takes a mark stamps a segment
//! there. Segments live in a ring made once (`MOST`), are drawn as flat faces lying on the ground
//! (`Kind::Decal`), and go as the weather takes them: snow fills ruts in, mud dries, a wake spreads and
//! fades into the sea.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::heightfield::Heightfield;
use chopper_world::island::Class;
use chopper_world::math::Vec3;

use crate::camera::{Camera, Frustum};
use crate::effects::{Fx, kind};
use crate::list::{DrawList, Kind};
use crate::weather::{Light, SNOW, Sky, snow_key};

/// What a unit moves on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tread {
    Wheels,
    Tracks,
    Boots,
    Boat,
    Ship,
}

/// A unit that may leave marks: `id` its own for as long as it lives, `pos` where it stands (metres).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Mover {
    pub id: u32,
    pub pos: Vec3,
    pub tread: Tread,
    /// Its wheels or tracks, measured from its model (`ruts_of`): how far out from its middle they run
    /// and half their width, metres. None: a usual vehicle's.
    pub ruts: Option<[f32; 2]>,
}

/// Where `model`'s wheels or tracks meet the ground: how far out from its middle line and half how wide,
/// from the lowest of it. None if what is lowest reaches to its middle (a hull, feet).
pub fn ruts_of(model: &chopper_world::models::Model) -> Option<[f32; 2]> {
    let ys = || model.tris.iter().flatten().map(|v| v.y);
    let (low, high) = (ys().fold(f32::MAX, f32::min), ys().fold(f32::MIN, f32::max));
    let on = || model.tris.iter().flatten().filter(|v| v.y < low + 0.04 * (high - low)).map(|v| v.x.abs());
    let (inner, outer) = (on().fold(f32::MAX, f32::min), on().fold(0.0, f32::max));
    (outer > 0.3 && inner > 0.25 * outer).then(|| [(inner + outer) / 2.0, ((outer - inner) / 2.0).max(0.12)])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Snow,
    Mud,
    Wake,
}

/// Each endpoint remembers how fast that part of the wake spreads. Adjacent
/// segments share an endpoint, even while a vessel turns or changes speed.
#[derive(Clone, Copy, Default)]
struct Crest {
    side: [f32; 2],
    spread: f32,
}
#[derive(Clone, Copy)]
struct Seg {
    live: bool,
    mark: Mark,
    tread: Tread,
    /// From `a` (the older end) to `b`.
    a: Vec3,
    b: Vec3,
    wake: [Crest; 2],
    /// Seconds between the unit's being at `a` and at `b`.
    took: f32,
    /// 0 new, 1 gone.
    fade: f32,
    /// A rut's corners (two ruts of four; boots leave one).
    ruts: [[[f32; 3]; 4]; 2],
}

impl Seg {
    fn draw_wake(&self, light: &Light, close: bool, mut quad: impl FnMut([[f32; 3]; 4], [u8; 4])) {
        let width = if self.tread == Tread::Ship { 2.65 } else { 1.36 };
        let ages = [(self.fade * WAKE + self.took).min(WAKE), self.fade * WAKE];
        let at = |i: usize, offset: f32| {
            let p = [self.a, self.b][i];
            let [x, z] = self.wake[i].side;
            [p.x + x * offset, LIFT + 0.08, p.z + z * offset]
        };
        // Fade by breaking the crests into narrower wisps. Water underneath
        // supplies the actual seabed colour, including in shallow bays.
        let power = (self.wake[1].spread * 0.62).clamp(0.22, 1.);
        let foam = |k: f32| {
            let f = k * power * (1. - self.fade);
            light.open([0.21 + 0.75 * f, 0.62 + 0.37 * f, 0.73 + 0.27 * f], 1.)
        };
        let seed = (self.a.x as u32).wrapping_mul(197) ^ self.a.z as u32;
        let jitter = |salt| crate::weather::hash(seed, salt);
        let between = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + t * (b[i] - a[i]));
        if self.fade < 0.25 {
            let half = |i: usize| width * (1. - ages[i] / 6.).max(0.06);
            let (a, b) = (half(0), half(1));
            quad([at(0, -a), at(0, a), at(1, b), at(1, -b)], foam(0.22 + 0.24 * jitter(2)));
            if close {
                for j in 0..3 {
                    let x = jitter(7 + j) * 1.6 - 0.8;
                    let y = jitter(10 + j) * 1.3 - 0.65;
                    let (u, v) = (at(0, a * x), at(1, b * y));
                    quad(
                        [u, between(at(0, a * (x + 0.5)), v, 0.26), v, between(at(1, b * (y - 0.6)), u, 0.44)],
                        foam(0.69 + 0.31 * jitter(23 + j)),
                    );
                }
            }
        }
        for (k, sign) in [(40, -1.), (60, 1.)] {
            let crest = |i: usize, offset: f32| {
                let w = width + ages[i] * self.wake[i].spread;
                let p = [self.a, self.b][i];
                let wave = crate::weather::hash(p.x as u32 + k, p.z as u32);
                let lip = (0.13 * width + 0.18 + 0.055 * ages[i]) * (1. - ages[i] / WAKE);
                at(i, sign * (w + (offset + wave - 0.5) * lip))
            };
            let (a, b) = (crest(0, 0.), crest(1, 0.));
            let lit = foam(0.5 + 0.48 * jitter(k + 1));
            if close {
                // Broken crests with little fans of aerated water inboard.
                let inside = between(crest(0, -2.9), crest(1, -2.9), jitter(k + 2));
                let ridge = between(crest(0, 1.7), crest(1, 1.7), 0.25 + 0.5 * jitter(k + 3));
                quad([a, inside, b, ridge], foam(0.12 + 0.23 * jitter(k + 4)));
                quad([a, between(inside, b, 0.78), b, ridge], lit);
                let tip = between(crest(0, -4.2), crest(1, -4.2), jitter(k + 5));
                quad([between(a, b, 0.17), tip, between(a, b, 0.43), between(a, ridge, 0.35)], foam(0.64));
                let tail = between(crest(0, 1.9), crest(1, 1.9), jitter(k + 6));
                quad([between(a, b, 0.55), tail, b, between(b, inside, 0.22)], foam(0.95));
            } else {
                quad([crest(0, -0.8), crest(0, 0.8), crest(1, 0.8), crest(1, -0.8)], lit);
            }
        }
    }
}

/// A unit seen: where it last stamped and when, where it was last frame, when it was last seen.
#[derive(Clone, Copy)]
struct Last {
    id: u32,
    at: Vec3,
    when: f32,
    was: Vec3,
    seen: f32,
    crest: Option<Crest>,
}

/// Segments kept, and units remembered.
pub const MOST: usize = 2048;
const KNOWN: usize = 64;
/// Marks are drawn this near the eye, and this many faces of them at most.
const RANGE: f32 = 1500.0;
const FACES: usize = 3000;
/// How far over the ground a mark lies, metres (the decal's depth offset does the rest).
const LIFT: f32 = 0.10;
/// A wake's life, seconds; how fast its arms part, as a share of the boat's speed (a wake's angle is
/// the same at any speed).
const WAKE: f32 = 24.0;
const PART: f32 = 0.3;

pub struct Trails {
    segs: Vec<Seg>,
    next: usize,
    last: Vec<Last>,
    time: Option<f32>,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    /// The spray, snow and bow waves moving units throw up this frame (for the effects).
    pub puffs: Vec<Fx>,
    /// Segments alive, and faces drawn in the last frame.
    pub live: usize,
    pub triangles: usize,
}

impl Default for Trails {
    fn default() -> Self {
        let dead = Seg { live: false, mark: Mark::Mud, tread: Tread::Boots, a: Vec3::default(), b: Vec3::default(), wake: [Crest::default(); 2], took: 0.0, fade: 0.0, ruts: [[[0.0; 3]; 4]; 2] };
        Trails { segs: vec![dead; MOST], next: 0, last: Vec::with_capacity(KNOWN), time: None, pos: Vec::with_capacity(3 * FACES), col: Vec::with_capacity(3 * FACES), puffs: Vec::with_capacity(KNOWN), live: 0, triangles: 0 }
    }
}

/// What mark `tread` leaves at `p`, if any, in `light`'s weather (None: none, the world as baked).
fn takes(hf: &Heightfield, light: Option<&Light>, p: Vec3, tread: Tread) -> Option<Mark> {
    let wet = hf.ground(p.x, p.z) < 0.0;
    if matches!(tread, Tread::Boat | Tread::Ship) {
        return wet.then_some(Mark::Wake);
    }
    let class = hf.class_at((p.x / hf.cell_m).max(0.0) as usize, (p.z / hf.cell_m).max(0.0) as usize);
    let light = light?;
    if wet || class.is_water() {
        return None;
    }
    let made = matches!(class, Class::Road | Class::Pad | Class::PadMark);
    // Snow: where the ground there is white (as `Light::ground` has it).
    let key = snow_key(p.x, p.y, p.z, 0.5) + if made { 0.3 } else { 0.0 };
    if light.depth > 0.15 && light.cover(1.0, key.min(1.0)) > 0.5 {
        return Some(Mark::Snow);
    }
    let damp = (1.0 - light.wet) * 5.0;
    (damp > 0.3 && matches!(class, Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB | Class::Sand | Class::Forest)).then_some(Mark::Mud)
}

impl Trails {
    /// Forgets every mark.
    pub fn clear(&mut self) {
        for s in &mut self.segs {
            s.live = false;
        }
        self.last.clear();
        self.puffs.clear();
        self.live = 0;
        self.time = None;
    }

    /// Ages the marks to `time` seconds and stamps new ones behind `movers`.
    pub fn update(&mut self, movers: &[Mover], hf: &Heightfield, light: Option<&Light>, sky: &Sky, time: f32) {
        // A frame in which no time has passed (the display is faster than the game): all as it was, the
        // spray too.
        if self.time == Some(time) {
            return;
        }
        self.puffs.clear();
        let dt = self.time.map_or(-1.0, |t| time - t);
        if dt < 0. { self.clear(); }
        self.time = Some(time);
        if dt >= 0.5 { self.last.clear(); }
        if dt > 0. {
            // (A unit not seen for some seconds is forgotten.)
            self.last.retain(|l| time - l.seen < 3.0);
            let snow = dt * (sky.snow / 90.0 + if sky.depth < 0.12 { 0.4 } else { 0.0 });
            let mud = dt * if sky.wet < 0.15 { 0.25 } else { 1.0 / 600.0 };
            self.live = 0;
            for s in self.segs.iter_mut().filter(|s| s.live) {
                s.fade += match s.mark {
                    Mark::Snow => snow,
                    Mark::Mud => mud,
                    Mark::Wake => dt / WAKE,
                };
                s.live = s.fade < 1.0;
                self.live += s.live as usize;
            }
        }
        for m in movers {
            let k = match self.last.iter().position(|l| l.id == m.id) {
                Some(k) => k,
                None => {
                    let new = Last { id: m.id, at: m.pos, when: time, was: m.pos, seen: time, crest: None };
                    if self.last.len() < KNOWN {
                        self.last.push(new);
                    } else if let Some(old) = self.last.iter_mut().filter(|l| l.seen < time).min_by(|a, b| a.seen.total_cmp(&b.seen)) {
                        // (Only in the place of one that is not here now: two that are would put each
                        // other out for ever.)
                        *old = new;
                    }
                    continue;
                }
            };
            let l = self.last[k];
            let (dx, dz) = (m.pos.x - l.at.x, m.pos.z - l.at.z);
            let len = dx.hypot(dz);
            let step = match m.tread {
                Tread::Ship | Tread::Boat => 5.0,
                _ => 4.0,
            };
            let speed = if dt > 0.0 { (m.pos.x - l.was.x).hypot(m.pos.z - l.was.z) / dt } else { 0.0 };
            let mark = if len >= step || speed > 2.0 { takes(hf, light, m.pos, m.tread) } else { None };
            // What it throws up as it goes.
            if let (Some(mark), true) = (mark, speed > 2.0 && speed < 200.0) {
                let what = match mark {
                    Mark::Snow => kind::PLUME,
                    Mark::Mud => kind::SPRAY,
                    Mark::Wake => kind::BOW,
                };
                // Behind it (a boat's at its bow).
                let (wx, wz) = (m.pos.x - l.was.x, m.pos.z - l.was.z);
                let w = wx.hypot(wz).max(1e-3);
                let off = match m.tread {
                    Tread::Ship => 7.0,
                    Tread::Boat => 4.0,
                    _ => -6.0,
                };
                let pos = Vec3::new(m.pos.x + wx / w * off, m.pos.y, m.pos.z + wz / w * off);
                self.puffs.push(Fx { kind: what, age: time * 60.0 + (m.id % 64) as f32, pos });
            }
            let l = &mut self.last[k];
            l.was = m.pos;
            let gap = time - l.seen;
            l.seen = time;
            if len > 60.0 || gap > 0.5 {
                l.crest = None;
                (l.at, l.when) = (m.pos, time);
            } else if len >= step {
                let (a, when) = (l.at, l.when);
                (l.at, l.when) = (m.pos, time);
                if let Some(mark) = mark {
                    let took = time - when;
                    let end = Crest { side: [-dz / len, dx / len], spread: PART * (len / took.max(0.05)).min(14.) };
                    let start = l
                        .crest
                        .filter(|old| took < 3. && old.side[0] * end.side[0] + old.side[1] * end.side[1] > 0.)
                        .unwrap_or(end);
                    l.crest = (mark == Mark::Wake).then_some(end);
                    self.stamp(hf, mark, m.tread, m.ruts, a, m.pos, [start, end], took);
                } else {
                    l.crest = None;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stamp(&mut self, hf: &Heightfield, mark: Mark, tread: Tread, measured: Option<[f32; 2]>, a: Vec3, b: Vec3, wake: [Crest; 2], took: f32) {
        let side = wake[1].side;
        // Where the ruts run: how far out from the middle, and half their width.
        let (out, half) = match (tread, measured) {
            (Tread::Wheels | Tread::Tracks, Some([out, half])) => (out, half),
            (Tread::Wheels, _) => (0.95, 0.22),
            (Tread::Tracks, _) => (1.25, 0.42),
            _ => (0.0, 0.35),
        };
        let mut ruts = [[[0.0; 3]; 4]; 2];
        if mark != Mark::Wake {
            for (r, sign) in [-1.0f32, 1.0].into_iter().enumerate() {
                let o = sign * out;
                for (c, (p, w)) in [(a, o - half), (a, o + half), (b, o + half), (b, o - half)].into_iter().enumerate() {
                    let (x, z) = (p.x + side[0] * w, p.z + side[1] * w);
                    ruts[r][c] = [x, hf.ground(x, z) + LIFT, z];
                }
            }
        }
        self.segs[self.next] = Seg { live: true, mark, tread, a, b, wake, took, fade: 0.0, ruts };
        self.next = (self.next + 1) % MOST;
    }

    /// Draws the marks for `camera` into `list`, in the world's space, lit by `light`; `up` is how much of
    /// the sun level ground gets (the sun's height).
    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, frustum: &Frustum, light: &Light, up: f32) {
        self.pos.clear();
        self.col.clear();
        let pressed = [SNOW[0] * 0.70, SNOW[1] * 0.74, SNOW[2] * 0.82];
        for s in self.segs.iter().filter(|s| s.live) {
            if self.pos.len() + 3 * 24 > 3 * FACES {
                break;
            }
            let mid = (s.a + s.b) * 0.5;
            let wide = if s.mark == Mark::Wake { 110.0 } else { 8.0 };
            let r = Vec3::new(wide, 2.0, wide);
            if (mid - camera.eye).length() > RANGE || !frustum.sees(mid - r, mid + r) {
                continue;
            }
            // In four steps from new to gone.
            let t = (s.fade * 4.0).floor() / 4.0;
            let mut quad = |q: [[f32; 3]; 4], col: [u8; 4]| {
                self.pos.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
                self.col.extend([col; 6]);
            };
            match s.mark {
                Mark::Snow | Mark::Mud => {
                    let a = match s.mark {
                        Mark::Snow => [0, 1, 2].map(|k| pressed[k] + (SNOW[k] - pressed[k]) * t),
                        _ => [0.20 + 0.06 * t, 0.15 + 0.07 * t, 0.10 + 0.05 * t],
                    };
                    let col = light.open(a, up);
                    quad(s.ruts[0], col);
                    if s.tread != Tread::Boots {
                        quad(s.ruts[1], col);
                    }
                }
                Mark::Wake => {
                    s.draw_wake(light, (mid - camera.eye).length() < 280., quad);
                }
            }
        }
        self.triangles = self.pos.len() / 3;
        list.plain(Kind::Decal, &self.pos, &self.col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper_world::terrain::Look;

    /// A level field of grass with a road down its west edge and the sea in its east.
    fn field() -> Heightfield {
        let cells = 64;
        let grid = cells + 1;
        let height = (0..grid * grid).map(|k| if k % grid > 48 { -5.0 } else { 10.0 }).collect();
        let class = (0..cells * cells).map(|k| if k % cells < 2 { Class::Road } else if k % cells >= 48 { Class::Water } else { Class::Grass }).collect();
        Heightfield { cell_m: 8.0, cells, grid, height, class, sun: vec![1.0; grid * grid], max_height: 10.0, detail: false }
    }

    fn drive(t: &mut Trails, hf: &Heightfield, sky: &Sky, x: f32, tread: Tread, metres: f32) {
        let light = (!sky.plain()).then(|| sky.light(&Look::default()));
        for k in 0..=(metres * 6.0) as u32 {
            // 10 m/s, 60 frames a second, heading south.
            let m = Mover { id: 7, pos: Vec3::new(x, 10.0, 100.0 + k as f32 / 6.0), tread, ruts: None };
            t.update(&[m], hf, light.as_ref(), sky, k as f32 / 60.0);
        }
    }

    #[test]
    fn a_tank_leaves_ruts_in_snow_and_in_mud_and_none_on_dry_ground() {
        let hf = field();
        let count = |sky: &Sky, x: f32| {
            let mut t = Trails::default();
            drive(&mut t, &hf, sky, x, Tread::Tracks, 100.0);
            (t.segs.iter().filter(|s| s.live).count(), t.puffs.len())
        };
        let snow = Sky { cloud: 1.0, depth: 1.0, ..Sky::default() };
        let rain = Sky { cloud: 1.0, rain: 1.0, wet: 1.0, ..Sky::default() };
        // A segment each 4 m (the first frame only meets the tank), and snow thrown up as it goes.
        let (n, puffs) = count(&snow, 200.0);
        assert!((23..=25).contains(&n) && puffs == 1, "{n} {puffs}");
        assert_eq!(count(&rain, 200.0), (n, 1));
        assert_eq!(count(&Sky::default(), 200.0), (0, 0));
        // A wet road is not mud; a road under deep snow takes ruts.
        assert_eq!(count(&rain, 8.0), (0, 0));
        assert!(count(&snow, 8.0).0 >= 23);
    }

    #[test]
    fn frames_with_no_time_between_them_and_more_units_than_are_remembered() {
        let hf = field();
        let snow = Sky { cloud: 1.0, depth: 1.0, ..Sky::default() };
        let light = snow.light(&Look::default());
        let live = |t: &Trails| t.segs.iter().filter(|s| s.live).count();
        // Each frame drawn twice (a display twice as fast as the game): the same ruts, and the snow
        // thrown up is there in the second too.
        let mut once = Trails::default();
        drive(&mut once, &hf, &snow, 200.0, Tread::Tracks, 100.0);
        let mut twice = Trails::default();
        for k in 0..=600u32 {
            let m = Mover { id: 7, pos: Vec3::new(200.0, 10.0, 100.0 + k as f32 / 6.0), tread: Tread::Tracks, ruts: None };
            twice.update(&[m], &hf, Some(&light), &snow, k as f32 / 60.0);
            twice.update(&[m], &hf, Some(&light), &snow, k as f32 / 60.0);
        }
        assert!(live(&once) > 20 && live(&twice) == live(&once), "{} {}", live(&once), live(&twice));
        assert_eq!(twice.puffs.len(), 1);
        // Seventy at once: the 64 remembered all leave theirs (as each would alone).
        let at = |i: usize, k: u32| Mover { id: i as u32, pos: Vec3::new(40.0 + 4.0 * i as f32, 10.0, 100.0 + k as f32 / 6.0), tread: Tread::Wheels, ruts: None };
        let mut all = Trails::default();
        for k in 0..=240u32 {
            let movers: Vec<Mover> = (0..70).map(|i| at(i, k)).collect();
            all.update(&movers, &hf, Some(&light), &snow, k as f32 / 60.0);
        }
        let mut alone = 0;
        for i in 0..KNOWN {
            let mut t = Trails::default();
            for k in 0..=240u32 {
                t.update(&[at(i, k)], &hf, Some(&light), &snow, k as f32 / 60.0);
            }
            alone += live(&t);
        }
        assert!(alone >= KNOWN * 8 && live(&all) == alone, "{} {alone}", live(&all));
    }

    #[test]
    fn ruts_are_as_far_apart_as_the_models_tracks() {
        use chopper_world::models::{Models, kind};
        let models = Models::build();
        let tank = &models.unit[kind::TANK as usize][0];
        let [out, half] = ruts_of(tank).expect("a tank has tracks");
        let wide = tank.tris.iter().flatten().map(|v| v.x.abs()).fold(0.0, f32::max);
        assert!(out + half > 0.8 * wide && out + half <= wide + 1e-3 && half > 0.05 * wide && half < 0.4 * wide, "{out} {half} of {wide}");
        // Stamped that wide.
        let hf = field();
        let snow = Sky { cloud: 1.0, depth: 1.0, ..Sky::default() };
        let light = snow.light(&Look::default());
        let mut t = Trails::default();
        for k in 0..=120u32 {
            let m = Mover { id: 1, pos: Vec3::new(200.0, 10.0, 100.0 + k as f32 / 6.0), tread: Tread::Tracks, ruts: Some([out, half]) };
            t.update(&[m], &hf, Some(&light), &snow, k as f32 / 60.0);
        }
        let s = t.segs.iter().find(|s| s.live).unwrap();
        let xs = s.ruts.iter().flatten().map(|c| (c[0] - 200.0).abs());
        assert!((xs.clone().fold(0.0, f32::max) - (out + half)).abs() < 1e-3 && (xs.fold(f32::MAX, f32::min) - (out - half)).abs() < 1e-3);
        for (k, m) in models.unit.iter().enumerate() {
            println!("{k}: {:?}", ruts_of(&m[0]));
        }
    }

    #[test]
    fn adjacent_crests_join_on_a_turn_without_bridging_a_gap() {
        let hf = field();
        let mut t = Trails::default();
        let sail = |t: &mut Trails, tick: u32, x, z| {
            let m = Mover { id: 0x8000_0002, pos: Vec3::new(x, 0., z), tread: Tread::Boat, ruts: None };
            t.update(&[m], &hf, None, &Sky::default(), tick as f32 * 0.1);
        };
        for i in 0..=5 {
            sail(&mut t, i, 450., 100. + i as f32);
        }
        for i in 1..=5 {
            sail(&mut t, i + 5, 450. + 0.7 * i as f32, 105. + i as f32);
        }
        let [a, b] = [t.segs[0], t.segs[1]];
        assert!(a.live && b.live);
        assert_eq!(a.wake[1].side, b.wake[0].side);
        assert_eq!(a.wake[1].spread, b.wake[0].spread);
        assert_ne!(a.wake[1].side, b.wake[1].side);
        assert!((a.fade * WAKE - (b.fade * WAKE + b.took)).abs() < 1e-5);
        for i in 11..=19 {
            t.update(&[], &hf, None, &Sky::default(), i as f32 * 0.1);
        }
        sail(&mut t, 20, 440., 127.);
        assert_eq!(t.next, 2);
        let mut detailed = 0;
        a.draw_wake(&Light::clear(&Look::default()), true, |q, _| {
            assert!(q.iter().flatten().all(|p| p.is_finite()));
            detailed += 1;
        });
        assert_eq!(detailed, 12);
        // No immortal foam on a long stall, clock rewind or a new flight.
        t.update(&[], &hf, None, &Sky::default(), 30.);
        assert_eq!(t.live, 0);
        assert!(t.segs.iter().all(|s| !s.live));
        sail(&mut t, 1, 440., 127.);
        assert_eq!(t.live, 0);
    }

    #[test]
    fn a_boat_leaves_a_wake_that_fades_and_the_ring_wraps() {
        let hf = field();
        let mut t = Trails::default();
        let clear = Sky::default();
        drive(&mut t, &hf, &clear, 450.0, Tread::Boat, 60.0);
        let n = t.segs.iter().filter(|s| s.live).count();
        assert!((11..=12).contains(&n), "a wake needs no weather: {n}");
        // Not on land.
        let mut land = Trails::default();
        drive(&mut land, &hf, &clear, 200.0, Tread::Boat, 60.0);
        assert_eq!(land.segs.iter().filter(|s| s.live).count(), 0);
        // Drawn: three faces' worth of quads a segment while it is new.
        let cam = Camera { eye: Vec3::new(450.0, 300.0, 130.0), yaw: 0.0, pitch: -1.56, roll: 0.0, fov: 1.2, aspect: 16.0 / 9.0, near: 1.0, far: 9500.0 };
        let mut list = DrawList::default();
        list.clear();
        t.draw(&mut list, &cam, &cam.frustum(), &Light::clear(&Look::default()), 0.5);
        assert_eq!(t.triangles, n * 6);
        assert_eq!(list.draws[0].kind, Kind::Decal);
        // Half a minute on it is gone.
        for k in 0..(30 * 60) {
            t.update(&[], &hf, None, &clear, 6.0 + k as f32 / 60.0);
        }
        assert_eq!(t.live, 0);
        // More marks than the ring holds: the oldest are written over.
        let mut many = Trails::default();
        drive(&mut many, &hf, &Sky { cloud: 1.0, depth: 1.0, ..clear }, 200.0, Tread::Wheels, 4.0 * MOST as f32 + 400.0);
        assert_eq!(many.segs.iter().filter(|s| s.live).count(), MOST);
    }
}

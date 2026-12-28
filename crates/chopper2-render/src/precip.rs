//! What falls and what strikes: rain and snow round the eye, and lightning bolts. All of it opaque flat
//! faces, as everything else is (nothing here is blended).
//!
//! Rain and snow are a fixed set of particles in a box round the eye that wraps as the eye moves: each
//! has its own place in the box and falls (and blows with the wind) through it, in the world's space, so
//! flying through them streaks them past. A raindrop is one thin triangle along its way past the eye; a
//! snowflake a small square.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::Vec3;

use crate::camera::Camera;
use crate::list::{DrawList, Kind};
use crate::weather::{SNOW, Sky, hash};

/// The most particles of each kind (at its heaviest).
const MOST: u32 = 1500;
/// Half the side of the box of rain, and of snow, metres.
const RAIN_BOX: f32 = 28.0;
const SNOW_BOX: f32 = 18.0;
/// How fast each falls, metres a second.
const RAIN_FALL: f32 = 11.0;
const SNOW_FALL: f32 = 1.6;
/// Nothing nearer the eye than this is drawn (it would be inside the cabin), metres.
const NEAR: f32 = 1.6;
/// A raindrop's streak is its way past the eye in this long, seconds.
const SHUTTER: f32 = 1.0 / 40.0;

/// A lightning strike to draw.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Bolt {
    /// Where it meets the ground.
    pub at: Vec3,
    /// Its shape's number.
    pub seed: u32,
    /// Ticks since it struck.
    pub age: f32,
}

/// A bolt is seen, and lights the sky, for this many ticks.
pub const BOLT_TICKS: f32 = 16.0;
/// The cloud base a bolt comes from, metres over the sea (a strike on ground as high has a short bolt).
const BOLT_TOP: f32 = crate::clouds::BASE + 60.0;
const BOLT_COLOUR: [u8; 4] = [250, 248, 255, 255];

impl Bolt {
    /// Whether the bolt itself shows now (it flickers: the first stroke, then two more).
    pub fn shows(&self) -> bool {
        let a = self.age;
        (0.0..4.0).contains(&a) || (6.0..9.0).contains(&a) || (11.0..12.5).contains(&a)
    }

    /// Its light now, 0 to 1 (before distance).
    pub fn light(&self) -> f32 {
        let a = self.age;
        if !(0.0..BOLT_TICKS).contains(&a) {
            return 0.0;
        }
        let stroke = |from: f32, peak: f32, len: f32| if a >= from { peak * (1.0 - (a - from) / len).max(0.0) } else { 0.0 };
        stroke(0.0, 1.0, 5.0).max(stroke(6.0, 0.7, 4.0)).max(stroke(11.0, 0.4, 5.0))
    }

    /// Its light at `eye`: less from far off.
    pub fn light_at(&self, eye: Vec3) -> f32 {
        self.light() / (1.0 + (self.at - eye).length() / 4000.0)
    }
}

#[derive(Default)]
pub struct Precip {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    /// The eye and the time at the last frame (how fast the eye moves).
    last: Option<(Vec3, f32)>,
    /// Triangles drawn last frame.
    pub triangles: usize,
    /// How fast the eye was moving at the last frame, metres a second.
    pub speed: f32,
}

/// `x` wrapped into -half..half round `centre`.
fn wrap(x: f32, centre: f32, half: f32) -> f32 {
    centre + (x - centre + half).rem_euclid(2.0 * half) - half
}

impl Precip {
    /// A ribbon from `a` to `b`, `width` wide, turned to face `eye`.
    fn ribbon(&mut self, a: Vec3, b: Vec3, width: f32, eye: Vec3, col: [u8; 4]) {
        let side = (b - a).cross((a + b) * 0.5 - eye);
        let len = side.length();
        if len < 1e-6 {
            return;
        }
        let s = side * (0.5 * width / len);
        // (Both ways round: whichever side faces the eye is drawn.)
        for v in [a - s, a + s, b + s, a - s, b + s, b - s, a + s, a - s, b + s, b + s, a - s, b - s] {
            self.pos.push(v.into());
            self.col.push(col);
        }
    }

    /// Draws the rain, the snow and `bolts` for `camera` at `time` seconds into `list`, in the world's
    /// space (the view as its modelview).
    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, sky: &Sky, bolts: &[Bolt], time: f32) {
        self.pos.clear();
        self.col.clear();
        let eye = camera.eye;
        let moving = match self.last {
            Some((was, then)) if time > then && time - then < 0.2 => {
                let v = (eye - was) * (1.0 / (time - then));
                if v.length() < 400.0 { v } else { Vec3::default() }
            }
            _ => Vec3::default(),
        };
        self.last = Some((eye, time));
        self.speed = moving.length();
        let haze = sky.haze();
        let wind = Vec3::new(sky.wind[0], 0.0, sky.wind[1]);
        // Rain: lighter than the sky behind it.
        let n = (sky.rain * MOST as f32) as u32;
        if n > 0 {
            let c = haze.map(|h| ((h * 1.2 + 0.12) * 255.0).min(255.0) as u8);
            let col = [c[0], c[1], c[2], 255];
            let fall = Vec3::new(0.0, -RAIN_FALL, 0.0) + wind;
            // Its way past the eye: a streak along that.
            let past = (fall - moving) * SHUTTER;
            let past = if past.length() > 4.0 { past * (4.0 / past.length()) } else { past };
            for i in 0..n {
                let p0 = Vec3::new(hash(i, 11), hash(i, 12), hash(i, 13)) * (2.0 * RAIN_BOX) + fall * time;
                let p = Vec3::new(wrap(p0.x, eye.x, RAIN_BOX), wrap(p0.y, eye.y, RAIN_BOX), wrap(p0.z, eye.z, RAIN_BOX));
                let d = (p - eye).length();
                if d < NEAR {
                    continue;
                }
                let tail = p - past;
                let side = past.cross(p - eye);
                let len = side.length();
                if len < 1e-6 {
                    continue;
                }
                let s = side * ((0.012 + d * 0.0011) / len);
                for v in [p, tail + s, tail - s] {
                    self.pos.push(v.into());
                    self.col.push(col);
                }
            }
        }
        // Snow: flakes that sway as they fall.
        let n = (sky.snow * MOST as f32) as u32;
        if n > 0 {
            let k = 0.75 + 0.25 * haze[1];
            let col = [(SNOW[0] * k * 255.0) as u8, (SNOW[1] * k * 255.0) as u8, (SNOW[2] * k * 255.0) as u8, 255];
            let fall = Vec3::new(0.0, -SNOW_FALL, 0.0) + wind * 0.6;
            let view = camera.view();
            // The eye's right and up, in the world.
            let (r, u) = (view.row(0), view.row(1));
            let (right, up) = (Vec3::new(r[0], r[1], r[2]), Vec3::new(u[0], u[1], u[2]));
            for i in 0..n {
                let phase = hash(i, 24) * core::f32::consts::TAU;
                let sway = Vec3::new((time * 1.3 + phase).sin(), 0.0, (time * 0.9 + phase * 1.7).cos()) * 0.35;
                let p0 = Vec3::new(hash(i, 21), hash(i, 22), hash(i, 23)) * (2.0 * SNOW_BOX) + fall * time + sway;
                let p = Vec3::new(wrap(p0.x, eye.x, SNOW_BOX), wrap(p0.y, eye.y, SNOW_BOX), wrap(p0.z, eye.z, SNOW_BOX));
                let d = (p - eye).length();
                if d < NEAR {
                    continue;
                }
                let h = 0.018 + d * 0.0014;
                let (r, u) = (right * h, up * h);
                for v in [p - r - u, p + r - u, p + r + u, p - r - u, p + r + u, p - r + u] {
                    self.pos.push(v.into());
                    self.col.push(col);
                }
            }
        }
        list.plain(Kind::Flat, &self.pos, &self.col);
        let fallen = self.pos.len() / 3;
        // Lightning: not fogged (it shines through the rain).
        self.pos.clear();
        self.col.clear();
        for b in bolts.iter().filter(|b| b.shows()) {
            let top = Vec3::new(b.at.x + (hash(b.seed, 1) - 0.5) * 500.0, BOLT_TOP.max(b.at.y + 100.0), b.at.z + (hash(b.seed, 2) - 0.5) * 500.0);
            let width = (2.0 + (b.at - eye).length() * 0.0024).min(40.0);
            const STEPS: u32 = 14;
            let point = |k: u32, seed: u32, from: Vec3, to: Vec3, wander: f32, steps: u32| {
                let t = k as f32 / steps as f32;
                // Jagged in the middle, exact at both ends.
                let j = wander * (t * (1.0 - t) * 4.0).min(1.0).max(if k == 0 || k == steps { 0.0 } else { 0.4 });
                let j = if k == 0 || k == steps { 0.0 } else { j };
                from + (to - from) * t + Vec3::new((hash(seed, 10 + k) - 0.5) * j, (hash(seed, 40 + k) - 0.5) * j * 0.3, (hash(seed, 70 + k) - 0.5) * j)
            };
            for k in 0..STEPS {
                let (a, c) = (point(k, b.seed, top, b.at, 90.0, STEPS), point(k + 1, b.seed, top, b.at, 90.0, STEPS));
                self.ribbon(a, c, width, eye, BOLT_COLOUR);
            }
            // Two forks, off the stroke part of the way down, thinner, ending in the air.
            for (f, from) in [(1u32, 4u32), (2, 8)] {
                let seed = b.seed.wrapping_add(f * 977);
                let start = point(from, b.seed, top, b.at, 90.0, STEPS);
                let end = start + Vec3::new((hash(seed, 3) - 0.5) * 500.0, -(150.0 + 200.0 * hash(seed, 4)), (hash(seed, 5) - 0.5) * 500.0);
                for k in 0..5 {
                    let (a, c) = (point(k, seed, start, end, 50.0, 5), point(k + 1, seed, start, end, 50.0, 5));
                    self.ribbon(a, c, width * 0.55, eye, BOLT_COLOUR);
                }
            }
        }
        if !self.pos.is_empty() {
            list.fogged(false);
            list.plain(Kind::Flat, &self.pos, &self.col);
            list.fogged(true);
        }
        self.triangles = fallen + self.pos.len() / 3;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera { eye: Vec3::new(5000.0, 120.0, 5000.0), yaw: 0.3, pitch: -0.1, roll: 0.0, fov: 1.0, aspect: 16.0 / 9.0, near: 1.0, far: 9500.0 }
    }

    #[test]
    fn rain_and_snow_stay_round_the_eye_and_out_of_the_cabin() {
        let cam = camera();
        let mut p = Precip::default();
        let mut list = DrawList::default();
        list.clear();
        p.draw(&mut list, &cam, &Sky::default(), &[], 3.0);
        assert_eq!(p.triangles, 0, "a clear sky drops nothing");
        for (sky, half) in [(Sky { cloud: 1.0, rain: 1.0, wind: [6.0, -3.0], ..Sky::default() }, RAIN_BOX), (Sky { cloud: 1.0, snow: 0.6, ..Sky::default() }, SNOW_BOX)] {
            for time in [0.0, 17.3, 4000.0] {
                list.clear();
                p.draw(&mut list, &cam, &sky, &[], time);
                assert!(p.triangles > 500, "{}", p.triangles);
                for v in &list.pos {
                    let d = Vec3::from(*v) - cam.eye;
                    assert!(d.x.abs() < half + 5.0 && d.y.abs() < half + 5.0 && d.z.abs() < half + 5.0, "{d:?}");
                    assert!(d.length() > NEAR - 0.6, "{d:?}");
                }
            }
        }
    }

    #[test]
    fn a_bolt_reaches_the_ground_flickers_and_fades() {
        let cam = camera();
        let at = Vec3::new(5600.0, 30.0, 4200.0);
        let mut p = Precip::default();
        let mut list = DrawList::default();
        list.clear();
        let b = Bolt { at, seed: 7, age: 1.0 };
        p.draw(&mut list, &cam, &Sky::default(), &[b], 1.0);
        assert!(p.triangles >= 2 * 14);
        let low = list.pos.iter().map(|v| v[1]).fold(f32::MAX, f32::min);
        let high = list.pos.iter().map(|v| v[1]).fold(f32::MIN, f32::max);
        assert!((low - at.y).abs() < 30.0 && high > BOLT_TOP.max(at.y + 100.0) - 30.0 && high < BOLT_TOP.max(at.y + 100.0) + 60.0, "{low} {high}");
        assert!(!list.state(list.draws.last().unwrap()).fog);
        assert!(b.shows() && !Bolt { age: 5.0, ..b }.shows() && Bolt { age: 7.0, ..b }.shows() && !Bolt { age: 20.0, ..b }.shows());
        assert!(b.light() > Bolt { age: 4.0, ..b }.light() && Bolt { age: BOLT_TICKS, ..b }.light() == 0.0);
        assert!(b.light_at(at) > b.light_at(cam.eye));
    }
}

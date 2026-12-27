//! Effects and clouds as low-poly puffs (stretched octahedra), built each frame in world space and drawn
//! in one batch: the C64's effect sprites (explosions, hits, splashes, smoke, muzzle flashes, burning
//! wrecks) redone in the port's flat-shaded style, from the simulation's effect list (kind, age, place).
//! Fire is emissive; smoke, dust, spray and clouds are lit by the sun.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::Vec3;
use chopper_world::terrain::Look;

use crate::camera::{Camera, Frustum};
use crate::list::{DrawList, Kind};

#[cfg(any(not(feature = "std"), test))]
#[path = "smoke.rs"]
mod smoke;

/// Effect kinds (`chopper::effects::effect`, then the wrecks' smoke).
pub mod kind {
    pub const EXPLOSION: u8 = 0;
    pub const IMPACT: u8 = 1;
    pub const SPLASH: u8 = 2;
    pub const SMOKE: u8 = 3;
    pub const MUZZLE: u8 = 4;
    pub const WRECK_FIRE: u8 = 5;
    pub const WRECK_SMOKE: u8 = 6;
    /// What a moving unit throws up (`trails`): spray off wet ground, snow, a boat's bow wave. Their age
    /// only turns their puffs over.
    pub const SPRAY: u8 = 7;
    pub const PLUME: u8 = 8;
    pub const BOW: u8 = 9;
    /// The rotor's wash on what is under the helicopter: water, snow, dust, wet ground.
    pub const WASH_WATER: u8 = 10;
    pub const WASH_SNOW: u8 = 11;
    pub const WASH_DUST: u8 = 12;
    pub const WASH_MIST: u8 = 13;
    /// A flak burst: an AA gun's miss where it expected the helicopter (the simulation's `SMOKE` in a
    /// slot, its `effect::FLAK`: drawn as a column of smoke it stood in the sky).
    pub const FLAK: u8 = 14;
}

/// How long a flak burst shows, ticks (the simulation's `combat::FLAK_LIFE`, checked in play.rs).
pub const FLAK_TICKS: f32 = 150.0;

/// An effect to draw: its kind, its age (ticks, 60 a second) and where it is (metres).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Fx {
    pub kind: u8,
    pub age: f32,
    pub pos: Vec3,
}

struct Cloud {
    centre: Vec3,
    /// Puffs: offset from the centre and radii (x, y, z).
    puffs: Vec<(Vec3, Vec3)>,
    radius: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EffectStats {
    pub puffs: usize,
    pub triangles: usize,
}

pub struct EffectRenderer {
    look: Look,
    /// The weather's light, and the clouds' colour in it (the scene sets both each frame).
    pub light: crate::weather::Light,
    pub cloud: [f32; 3],
    clouds: Vec<Cloud>,
    /// Horizontal velocity in world metres per second.
    pub wind: Vec3,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    pub stats: EffectStats,
    #[cfg(not(feature = "std"))]
    sprites: smoke::Batch,
}

fn hash(a: u32, b: u32) -> f32 {
    let x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    let x = (x ^ x >> 15).wrapping_mul(0x2C1B_3C6D);
    ((x ^ x >> 13) >> 8) as f32 / (1u32 << 24) as f32
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

const FIRE_WHITE: [f32; 3] = [1.0, 0.95, 0.7];
const FIRE_ORANGE: [f32; 3] = [1.0, 0.55, 0.12];
const FIRE_RED: [f32; 3] = [0.75, 0.18, 0.06];
const SMOKE_DARK: [f32; 3] = [0.16, 0.15, 0.15];
const SMOKE_GREY: [f32; 3] = [0.45, 0.45, 0.46];
const DUST: [f32; 3] = [0.55, 0.45, 0.32];
const SPRAY: [f32; 3] = [0.92, 0.95, 0.98];
const CLOUD: [f32; 3] = [0.97, 0.97, 0.98];
const MIST: [f32; 3] = [0.72, 0.75, 0.78];

/// The octahedron's faces: corners +x, -x, +y, -y, +z, -z, wound anticlockwise from outside.
const OCTA: [[usize; 3]; 8] = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]];

impl EffectRenderer {
    pub fn new(look: Look, map_size: f32) -> Self {
        // The sky: clusters of flattened puffs 700-1000 m up over and round the island.
        let mut clouds = Vec::new();
        for k in 0..48u32 {
            let x = -6000.0 + hash(k, 1) * (map_size + 12000.0);
            let z = -6000.0 + hash(k, 2) * (map_size + 12000.0);
            let y = 700.0 + hash(k, 3) * 300.0;
            let size = 180.0 + hash(k, 4) * 220.0;
            let n = 4 + (hash(k, 5) * 4.0) as u32;
            let puffs = (0..n)
                .map(|i| {
                    let a = hash(k * 16 + i, 6) * core::f32::consts::TAU;
                    let d = size * (0.2 + 0.8 * hash(k * 16 + i, 7));
                    let r = size * (0.45 + 0.35 * hash(k * 16 + i, 8));
                    (Vec3::new(d * a.cos(), r * 0.15 * hash(k * 16 + i, 9), d * a.sin() * 0.6), Vec3::new(r, r * 0.42, r * 0.8))
                })
                .collect();
            clouds.push(Cloud { centre: Vec3::new(x, y, z), puffs, radius: size * 2.2 });
        }
        Self {
            look,
            light: crate::weather::Light::clear(&look),
            cloud: CLOUD,
            clouds,
            wind: Vec3::new(3., 0., 0.),
            pos: Vec::new(),
            col: Vec::new(),
            stats: EffectStats::default(),
            #[cfg(not(feature = "std"))]
            sprites: smoke::Batch::default(),
        }
    }

    // The native reference renderer retains the original faceted smoke.
    fn smoke(&mut self, p: Vec3, radii: Vec3, rgb: [f32; 3], seed: u32, age: f32, opacity: f32, shade: u8) {
        #[cfg(feature = "std")]
        {
            let _ = (seed, age, opacity, shade);
            self.puff(p, radii, rgb, false);
        }
        #[cfg(not(feature = "std"))]
        {
            let _ = rgb;
            let radius = radii.x.max(radii.z) * 1.32;
            self.sprites.add(p, radius, seed, age, opacity, shade);
        }
    }

    #[cfg(not(feature = "std"))]
    pub(crate) fn draw_smoke(&mut self, list: &mut DrawList, camera: &Camera, full: bool) {
        self.stats.triangles += self.sprites.draw(list, camera, self.light, full);
    }

    /// One puff: an octahedron at `c` with radii `r`, coloured `rgb` (lit by the sun unless `emissive`;
    /// a cloud's light is mostly scattered, so its shade side is light too).
    fn puff(&mut self, c: Vec3, r: Vec3, rgb: [f32; 3], emissive: bool) {
        self.puff_lit(c, r, rgb, if emissive { None } else { Some(self.light.ambient + 0.25) });
    }

    fn puff_lit(&mut self, c: Vec3, r: Vec3, rgb: [f32; 3], ambient: Option<f32>) {
        let p = [
            Vec3::new(c.x + r.x, c.y, c.z),
            Vec3::new(c.x - r.x, c.y, c.z),
            Vec3::new(c.x, c.y + r.y, c.z),
            Vec3::new(c.x, c.y - r.y, c.z),
            Vec3::new(c.x, c.y, c.z + r.z),
            Vec3::new(c.x, c.y, c.z - r.z),
        ];
        for f in OCTA {
            let (a, b, d) = (p[f[0]], p[f[1]], p[f[2]]);
            let k = match ambient {
                None => 1.0,
                Some(amb) => {
                    let n = (b - a).cross(d - a).normalized();
                    amb + (1.0 - amb) * n.dot(self.look.sun).max(0.0) * self.light.sun
                }
            };
            // (What burns is not tinted by the sky.)
            let tint = if ambient.is_some() { self.light.tint } else { [1.0; 3] };
            let c = [0, 1, 2].map(|i| (rgb[i] * k * tint[i] * 255.0).clamp(0.0, 255.0) as u8);
            for v in [a, b, d] {
                self.pos.push(v.into());
                self.col.push([c[0], c[1], c[2], 255]);
            }
        }
        self.stats.puffs += 1;
    }

    /// An effect's puffs. `seed` varies the shapes of effects alike.
    fn effect(&mut self, fx: &Fx, seed: u32) {
        let t = fx.age;
        let o = fx.pos;
        let h = |i: u32, j: u32| hash(seed.wrapping_add(i * 7), j) * 2.0 - 1.0;
        match fx.kind {
            kind::EXPLOSION => {
                // A fireball for the first 0.7 s, then smoke rising and spreading for 3.5 s.
                for i in 0..6u32 {
                    let dir = Vec3::new(h(i, 1), h(i, 2).abs() * 0.8 + 0.2, h(i, 3));
                    if t < 45.0 {
                        let s = (t / 45.0).sqrt();
                        let r = 2.0 + 7.0 * s * (0.7 + 0.3 * h(i, 4).abs());
                        let rgb = if t < 12.0 { mix(FIRE_WHITE, FIRE_ORANGE, t / 12.0) } else { mix(FIRE_ORANGE, FIRE_RED, (t - 12.0) / 33.0) };
                        self.puff(o + dir * (8.0 * s), Vec3::new(r, r, r), rgb, true);
                    } else if t < 256.0 {
                        let u = (t - 45.0) / 211.0;
                        let r = (7.0 + 6.0 * u) * (1.0 - ((u - 0.75) / 0.25).max(0.0));
                        let rise = Vec3::new(0.0, 30.0 * u, 0.0);
                        self.smoke(o + dir * 9. + rise + self.wind * (3.5*u), Vec3::new(r, r * 0.85, r),
                            mix(SMOKE_DARK, SMOKE_GREY, u), seed ^ i, u, 0.96 * (1. - u), (i % 2) as u8);
                    }
                }
            }
            kind::IMPACT => {
                for i in 0..3u32 {
                    let s = (t / 24.0).min(1.0);
                    let r = (0.6 + 2.0 * s) * (1.0 - s * 0.5);
                    let d = Vec3::new(h(i, 1), 0.5 + h(i, 2).abs(), h(i, 3)) * (2.5 * s);
                    self.puff(o + d + self.wind*(s*0.4), Vec3::new(r, r, r), DUST, false);
                }
            }
            kind::SPLASH => {
                let s = t / 24.0;
                let up = 10.0 * (s * core::f32::consts::PI).sin();
                for i in 0..3u32 {
                    let r = 1.8 - 0.4 * i as f32;
                    self.puff(o +self.wind*(s*0.35)+ Vec3::new(h(i, 1) * 0.8, up * (0.4 + 0.3 * i as f32), h(i, 3) * 0.8), Vec3::new(r, r * 1.6, r), SPRAY, false);
                }
            }
            kind::MUZZLE => {
                let r = 0.9 * (1.0 - t / 16.0).max(0.0) + 0.2;
                self.puff(o, Vec3::new(r, r, r), FIRE_WHITE, true);
            }
            kind::SMOKE | kind::WRECK_SMOKE => {
                // A column of puffs, each rising and spreading over 4 s, then starting again.
                // A wreck's: whole for 30 s, then thinning away by `WRECK_SMOKE_TICKS` (chopper-sim's port.rs).
                let fade = if fx.kind == kind::WRECK_SMOKE { 1.0 - ((t - 1800.0) / 1800.0).clamp(0.0, 1.0) } else { 1.0 };
                for i in 0..5u32 {
                    let p = ((t + i as f32 * 48.0) % 240.0) / 240.0;
                    // Each puff its own shape, wobbling as it rises and leans downwind.
                    let cycle = ((t + i as f32 * 48.0) / 240.0) as u32;
                    let j = |k: u32| hash(seed.wrapping_add(i * 13 + cycle * 101), k);
                    let r = (2.0 + 6.0 * p) * fade.max(0.3);
                    let radii = Vec3::new(r * (0.8 + 0.5 * j(1)), r * (0.6 + 0.4 * j(2)), r * (0.8 + 0.5 * j(3)));
                    let wobble = (p * 9.0 + j(4) * 6.0).sin() * 2.0 * p;
                    let drift = self.wind * (4.*p)+Vec3::new(wobble, 40.0 * p * fade.max(0.4), 5.0 * p * (j(5) - 0.5) + wobble * 0.5);
                    let opacity = (p * 12.5).min(1.) * (1. - p) * fade;
                    self.smoke(o + drift, radii, mix(SMOKE_DARK, SMOKE_GREY, p + 0.2 * j(6)),
                        seed ^ i ^ (cycle << 8), p, opacity, u8::from(j(6) > 0.55));
                }
            }
            kind::FLAK => {
                // A flash, then a few dark puffs blooming, drifting downwind and shrinking away.
                if t < 6.0 {
                    let r = 1.5 + 2.5 * t / 6.0;
                    self.puff(o, Vec3::new(r, r, r), mix(FIRE_WHITE, FIRE_ORANGE, t / 6.0), true);
                }
                if t < FLAK_TICKS {
                    let u = t / FLAK_TICKS;
                    for i in 0..4u32 {
                        let r = (2.5 + 4.5 * u.sqrt()) * (0.7 + 0.3 * h(i, 4).abs()) * (1.0 - ((u - 0.6) / 0.4).max(0.0));
                        // Flak follows the same wind as smoke and spray.
                        let d = Vec3::new(h(i, 1), h(i, 2) * 0.6, h(i, 3)) * (2.5 + 2.0 * u) + self.wind * (2. * u) + Vec3::new(0.,2.5*u,0.);
                        self.smoke(o + d, Vec3::new(r, r * 0.9, r), mix(SMOKE_DARK, SMOKE_GREY, 0.15 + 0.5 * u),
                            seed ^ i, u, (u * 20.).min(1.) * (1. - u), 0);
                    }
                }
            }
            kind::WRECK_FIRE => {
                for i in 0..3u32 {
                    let flicker = hash(seed + i, (t / 3.0) as u32);
                    let r = 1.2 + 1.2 * flicker;
                    let base = o + Vec3::new(h(i, 1) * 2., 0., h(i, 3) * 2.);
                    #[cfg(not(feature = "std"))]
                    self.sprites.flame(base, r * 2.6, self.wind, seed ^ i, (t / 5.) as u32);
                    #[cfg(feature = "std")]
                    self.puff(base + Vec3::new(0., r * 0.8, 0.), Vec3::new(r * 0.7, r * 1.4, r * 0.7), mix(FIRE_ORANGE, FIRE_RED, flicker), true);
                }
            }
            kind::SPRAY | kind::PLUME | kind::BOW => {
                // Two puffs low behind it, each swelling and rising for two thirds of a second.
                let (rgb, big, rise) = match fx.kind {
                    kind::SPRAY => (MIST, 1.6, 1.2),
                    kind::PLUME => (crate::weather::SNOW, 2.3, 1.9),
                    _ => (SPRAY, 0.69, 0.27),
                };
                for i in 0..2u32 {
                    let p = ((t + i as f32 * 20.0) % 40.0) / 40.0;
                    let cycle = ((t + i as f32 * 20.0) / 40.0) as u32;
                    let j = |k: u32| hash(i * 13 + cycle * 101, k) * 2.0 - 1.0;
                    let r = if fx.kind == kind::BOW { (0.21 + big * p) * (1. - p * p) } else { 0.5 + big * p };
                    self.puff(o +self.wind*(p*0.6)+ Vec3::new(j(1) * 1.3, 0.4 + rise * p, j(2) * 1.3), Vec3::new(r, r * 0.7, r), rgb, false);
                }
            }
            kind::WASH_WATER | kind::WASH_SNOW | kind::WASH_DUST | kind::WASH_MIST => {
                // A ring blown outwards from under the rotor.
                let rgb = match fx.kind {
                    kind::WASH_WATER => SPRAY,
                    kind::WASH_SNOW => crate::weather::SNOW,
                    kind::WASH_DUST => DUST,
                    _ => MIST,
                };
                for i in 0..6u32 {
                    let p = ((t + i as f32 * 10.0) % 60.0) / 60.0;
                    let cycle = ((t + i as f32 * 10.0) / 60.0) as u32;
                    let a = (i as f32 + hash(i * 13 + cycle * 101, 1)) * core::f32::consts::TAU / 6.0;
                    let (d, r) = (5.0 + 6.0 * p, 1.0 + 2.4 * p);
                    self.puff(o + Vec3::new(d * a.cos(), 0.6 + 2.2 * p, d * a.sin()), Vec3::new(r, r * 0.7, r), rgb, false);
                }
            }
            _ => {}
        }
    }

    // A broad base on the ground and a narrow tip that bends in the
    // wind. A pair of these costs the same as one octahedral smoke puff.
    #[cfg(feature = "std")]
    fn tongue(&mut self, at: Vec3, wind: Vec3, height: f32, radius: f32, hot: bool) {
        let dx = Vec3::new(radius, 0., 0.);
        let dz = Vec3::new(0., 0., radius);
        let rim = [at + dx, at + dz, at - dx, at - dz];
        let tip = at + Vec3::new(0., height, 0.) + wind * (height * 0.065);
        for i in 0..4 {
            let colour = match (hot, i % 2) {
                (true, 0) => [255, 226, 94, 255],
                (true, _) => [255, 192, 49, 255],
                (false, 0) => [249, 94, 16, 255],
                _ => [255, 129, 19, 255],
            };
            self.pos.extend([rim[i], tip, rim[(i + 1) % 4]].map(<[f32; 3]>::from));
            self.col.extend([colour; 3]);
        }
    }

    /// The island's extra effects have a separate budget. Keep a column for
    /// each distant fire before spending any of the budget on individual cells.
    pub(crate) fn island(
        &mut self,
        list: &mut DrawList,
        camera: &Camera,
        frustum: &Frustum,
        env: &crate::environment::Environment,
        h: &chopper_world::Heightfield,
        time: f32,
    ) {
        if env.fire.is_empty() && env.smoke.is_empty() && !env.wake.rings.iter().any(|r| r.power > 0.02) {
            return;
        }
        self.pos.clear();
        self.col.clear();
        let up = Vec3::new(0., 1., 0.);
        let full = env.detail.full();
        let capacity = if cfg!(feature = "std") {
            10560
        } else if full {
            4992
        } else {
            3504
        };
        // Dense soot near the fuel, rolling grey billows and a thinning cap.
        // Reserve space for flames and rotor spray even with four large fires.
        for parcel in &env.smoke {
            if !full && parcel.secondary {
                continue;
            }
            let age = (time - parcel.born as f32) / crate::environment::Plume::LIFETIME as f32;
            // Preserve the continuous base of a column at low detail.
            // Fade alternate parcels early, once the wind carries them aloft.
            let thinning = if !full && parcel.born % 2 != 0 { (3. - age * 14.).min(1.) } else { 1. };
            if !(0.0..1.0).contains(&age) || thinning <= 0. {
                continue;
            }
            let p = parcel.position(time);
            let bounds = Vec3::new(48., 38., 48.);
            if !frustum.sees(p - bounds, p + bounds) {
                continue;
            }
            let seed = parcel.seed;
            let radius = (6.8 + 21. * age) * parcel.scale * (1. - age.powi(5)) * (age * 26.).min(1.);
            if radius < 0.08 {
                continue;
            }
            let r = Vec3::new(1. + hash(seed, 4) * 0.4, 1.44 - age, 1. + hash(seed, 5) * 0.4) * radius;
            let rgb = mix(SMOKE_DARK, [0.72, 0.71, 0.66], (age * 0.88 + hash(seed, 6) * 0.11).min(1.));
            let opacity = (age * 20.).min(1.) * (1. - age * age) * thinning;
            let shade = if parcel.secondary { 2 } else { u8::from(hash(seed, 4) > 0.56) };
            self.smoke(p, r, rgb, seed, age, opacity, shade);
            if full && !parcel.secondary && (p - camera.eye).length() < 850. && self.pos.len() + 24 < capacity / 2 {
                let (s, c) = (age * 5. + hash(seed, 8) * core::f32::consts::TAU).sin_cos();
                let edge = p + Vec3::new(s, 0.31, c) * radius;
                self.smoke(edge, r * 0.63, mix(rgb, SMOKE_GREY, 0.35), !seed, age, opacity * 0.62, 1);
            }
        }
        for (k, r) in env.wake.rings.iter().enumerate().step_by(2) {
            if r.power <= 0.02 || (r.at - camera.eye).length() > 230. {
                continue;
            }
            for i in 0..if k == 0 { if full { 26 } else { 14 } } else { if full { 6 } else { 2 } } {
                let seed = k as u32 * 31 + i;
                let phase = (time * 0.94 + hash(seed, 33)).rem_euclid(1.);
                let angle = seed as f32 * 2.39996 + phase * 0.84;
                let (s, c) = angle.sin_cos();
                let radial = Vec3::new(s, 0., c);
                let at = r.at + radial * (r.radius * (0.27 + 0.66 * phase)) + self.wind * (phase * 0.4);
                let y = h.surface(at.x, at.z).max(h.grid_ground(at.x, at.z));
                let class = h.class_at((at.x / h.cell_m) as usize, (at.z / h.cell_m) as usize);
                use chopper_world::island::Class;
                let water = y < 0. || class.is_water();
                let snow = self.light.depth > 0.15;
                let wet = self.light.wet < 0.94;
                let leaf = !water
                    && !snow
                    && !wet
                    && matches!(class, Class::Grass | Class::Meadow | Class::Forest)
                    && i % 2 == 0;
                let colour = if water {
                    SPRAY
                } else if snow {
                    crate::weather::SNOW
                } else if wet {
                    MIST
                } else if leaf {
                    [0.38, 0.49, 0.13]
                } else {
                    DUST
                };
                let strength = r.power.sqrt();
                let size = (0.32 + 2.3 * phase) * (1. - phase.powi(3)) * strength;
                let height = (phase * core::f32::consts::PI).sin() * strength;
                let radii = if leaf {
                    Vec3::new(0.22, 0.06, 0.37) * strength
                } else {
                    Vec3::new(size * 1.25, size * 0.76, size)
                };
                self.puff(
                    Vec3::new(at.x, y.max(0.) + 0.18 + height * if leaf { 5. } else { 2.5 }, at.z),
                    radii,
                    colour,
                    false,
                );
            }
        }
        // A wide front can contain hundreds of overlapping cells. Select
        // a stable subset across all fronts before sampling terrain height.
        let fire_budget = if full { 132 } else { 46 };
        let density = (fire_budget as f32 / env.fire.len().max(1) as f32).min(1.);
        let mut remaining = fire_budget;
        for a in &env.fire {
            let o = a.at;
            let extent = Vec3::new(7., 16., 7.);
            if self.pos.len() + 120 > capacity {
                break;
            }
            if !frustum.sees(o - extent, o + extent) {
                continue;
            }
            let seed = (o.x as u32).wrapping_mul(197) ^ o.z as u32;
            if !cfg!(feature = "std") {
                if remaining == 0 { break; }
                if hash(seed, 51) > density { continue; }
                remaining -= 1;
            }
            let near = (o - camera.eye).length() < if full { 300. } else { 125. };
            if a.heat > 0. {
                let flicker = (time * 11. + o.z * 0.3 + o.x).sin();
                let flame = a.heat * (4.8 + 2.1 * hash(seed, 31) + flicker);
                let offset = Vec3::new(hash(seed, 11) - 0.5, 0., hash(seed, 12) - 0.5) * 3.;
                let at = o + offset;
                let at = Vec3::new(at.x, h.surface(at.x, at.z) + 0.32, at.z);
                let breeze = a.wind + Vec3::new(flicker, 0., flicker * 0.6);
                #[cfg(not(feature = "std"))]
                self.sprites.flame(at, flame * 1.36, breeze, seed, (time * 9. + hash(seed, 15)) as u32);
                #[cfg(feature = "std")]
                self.tongue(at, breeze, flame * 1.22, 2.8 * a.heat.min(1.), false);
                if near {
                    #[cfg(feature = "std")]
                    {
                        self.tongue(at - offset * 0.76, breeze, flame * 0.82, 2.1, true);
                        self.tongue(at + offset * 0.89, breeze, flame * 0.56, 1.8, true);
                    }
                    let t = (hash(seed, 32) + time * 0.68).rem_euclid(1.);
                    self.puff(
                        o + up * (4. + t * 11.) + a.wind * t * 1.5,
                        Vec3::new(0.13, 0.42, 0.14),
                        FIRE_ORANGE,
                        true,
                    );
                }
            }
            if (near && seed.is_multiple_of(3)) || a.heat < 0. {
                let x = (hash(seed, 34) + time * 0.26).rem_euclid(1.);
                let r = (2.3 + 3.2 * x) * (1. - x * x) * a.heat.abs();
                self.smoke(o + up * (3. + 19. * x) + a.wind * x * 3., Vec3::new(r, r * 1.24, r),
                    SMOKE_GREY, seed, x, (x * 10.).min(1.) * (1. - x), 1);
            }
        }
        let n = self.pos.len().min(340000usize.saturating_sub(list.pos.len())) / 3 * 3;
        list.limited |= n < self.pos.len();
        list.plain(Kind::Flat, &self.pos[..n], &self.col[..n]);
        self.stats.triangles += n / 3;
    }

    /// Draws `fxs`, `more` and the clouds (at `time` seconds, for their drift) into `list`, in the world's space.
    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, frustum: &Frustum, fxs: &[Fx], more: &[Fx], time: f32) {
        self.pos.clear();
        self.col.clear();
        self.stats = EffectStats::default();
        for fx in fxs.iter().chain(more) {
            let r = Vec3::new(20.0, 40.0, 20.0);
            if (fx.pos - camera.eye).length() > 6000.0 || !frustum.sees(fx.pos - r, fx.pos + r) {
                continue;
            }
            let seed = (fx.pos.x as u32).wrapping_mul(31) ^ (fx.pos.z as u32);
            self.effect(fx, seed);
        }
        let drift = self.wind * time;
        let (clouds, far) = (core::mem::take(&mut self.clouds), camera.far);
        for c in &clouds {
            let centre = c.centre + drift;
            let r = Vec3::new(c.radius, c.radius, c.radius);
            if (centre - camera.eye).length() - c.radius > far || !frustum.sees(centre - r, centre + r) {
                continue;
            }
            for &(off, radii) in &c.puffs {
                self.puff_lit(centre + off, radii, self.cloud, Some(0.78));
            }
        }
        self.clouds = clouds;
        self.stats.triangles = self.pos.len() / 3;
        list.plain(Kind::Flat, &self.pos, &self.col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flak burst shows for `FLAK_TICKS` and is gone after, and the simulation frees its slot then.
    #[test]
    fn flak_bursts_and_is_gone() {
        let mut e = EffectRenderer::new(Look::default(), 8192.0);
        let mut puffs = |age: f32| {
            e.stats = EffectStats::default();
            e.effect(&Fx { kind: kind::FLAK, age, pos: Vec3::new(100.0, 300.0, 100.0) }, 7);
            e.stats.puffs
        };
        assert_eq!(puffs(2.0), 5, "the flash and four puffs");
        assert_eq!(puffs(60.0), 4);
        assert_eq!(puffs(FLAK_TICKS + 1.0), 0);
        assert_eq!(puffs(1000.0), 0);
    }
}

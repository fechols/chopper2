//! The island, forked from Chopper's ground map (`../chopper/src/world.rs`, MIT) and mountain lattice
//! (`../chopper/src/scene.rs`, `objects`): the same 2048 x 2048-texel island from the same noise, but as a
//! map of terrain classes (the C64 build stored four-colour texel patterns, and roads shared rock's) with
//! its elevation kept, since here the ground has height.
//!
//! One texel is about 8 m. `u` runs east and `v` south.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// The fixed war island used by the port and its benchmarks.
pub const WAR_SEED: u32 = 1983;

/// Texels on a side.
pub const MAP: usize = 2048;
/// Metres per texel.
pub const TEXEL_M: f32 = 8.0;

/// What the ground is made of.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Water,
    Shallow,
    Sand,
    Grass,
    Meadow,
    Forest,
    FieldA,
    FieldB,
    Rock,
    Scree,
    Road,
    Pad,
    PadMark,
    /// Not painted by the generator: the terrain's colouring puts it on high gentle ground.
    Snow,
    /// Likewise: gentle ground on the range.
    Alpine,
}

impl Class {
    pub const ALL: [Class; 15] = [
        Class::Water,
        Class::Shallow,
        Class::Sand,
        Class::Grass,
        Class::Meadow,
        Class::Forest,
        Class::FieldA,
        Class::FieldB,
        Class::Rock,
        Class::Scree,
        Class::Road,
        Class::Pad,
        Class::PadMark,
        Class::Snow,
        Class::Alpine,
    ];

    pub fn is_water(self) -> bool {
        matches!(self, Class::Water | Class::Shallow)
    }

    /// Man-made ground, kept where it is painted when cells are merged.
    pub fn is_built(self) -> bool {
        matches!(self, Class::Road | Class::Pad | Class::PadMark)
    }
}

fn hash(x: i32, y: i32, seed: u32) -> f64 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f64 / 65535.0
}

fn value_noise(x: f64, y: f64, seed: u32) -> f64 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f64, y - yi as f64);
    let s = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let (a, b) = (hash(xi, yi, seed), hash(xi + 1, yi, seed));
    let (c, d) = (hash(xi, yi + 1, seed), hash(xi + 1, yi + 1, seed));
    let top = a + (b - a) * sx;
    top + (c + (d - c) * sx - top) * sy
}

fn fbm(x: f64, y: f64, octaves: u32, seed: u32) -> f64 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp * value_noise(x * freq, y * freq, seed + o);
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / norm
}

/// A landing pad: centre texel and half-size.
#[derive(Clone, Copy, Debug)]
pub struct Pad {
    pub u: usize,
    pub v: usize,
    pub half: usize,
}

/// The home base and the training pads.
pub const PADS: [Pad; 5] = [
    Pad { u: 1024, v: 760, half: 10 },
    Pad { u: 1180, v: 900, half: 6 },
    Pad { u: 860, v: 1060, half: 6 },
    Pad { u: 1240, v: 1250, half: 6 },
    Pad { u: 980, v: 1400, half: 6 },
];

/// A mountain on the range: centre (texels), base radius and peak height (texels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mountain {
    pub u: f32,
    pub v: f32,
    pub radius: f32,
    pub height: f32,
    pub seed: u32,
}

/// The C64 build's mountain meshes' (base radius, peak height), texels.
pub const MOUNTAIN_SHAPES: [(f32, f32); 3] = [(40.0, 34.0), (30.0, 22.0), (50.0, 28.0)];

pub struct Island {
    /// Row-major (`v * MAP + u`).
    pub class: Vec<Class>,
    /// The generator's elevation, roughly -0.3..1.2 (0 is the shoreline).
    pub elevation: Vec<f32>,
    pub pads: Vec<Pad>,
    pub mountains: Vec<Mountain>,
    /// The war's sites and roads (`generate_war`); `None` on the C64 build's island.
    pub layout: Option<crate::layout::Layout>,
}

impl Island {
    pub fn class_at(&self, u: usize, v: usize) -> Class {
        self.class[v.min(MAP - 1) * MAP + u.min(MAP - 1)]
    }
    pub fn elevation_at(&self, u: usize, v: usize) -> f32 {
        self.elevation[v.min(MAP - 1) * MAP + u.min(MAP - 1)]
    }
}

/// The C64 build's island: its five pads, straight roads between them.
pub fn generate(seed: u32) -> Island {
    let mut island = base(seed);
    roads(&mut island);
    for pad in PADS {
        paint_pad(&mut island, pad);
    }
    island.mountains = mountains(&island);
    island
}

/// The island for the war (docs/war.md): the same ground, with a pad at every site slot and the roads
/// routed over the ground between them (`layout`).
pub fn generate_war(seed: u32) -> Island {
    let mut island = base(seed);
    let slots = crate::layout::slots(&island, seed);
    island.pads = slots.iter().map(|s| Pad { u: s.u, v: s.v, half: s.half }).collect();
    island.mountains = mountains(&island);
    let roads = crate::layout::roads(&island, &slots);
    for road in &roads {
        for w in road.path.windows(2) {
            let ((au, av), (bu, bv)) = (w[0], w[1]);
            let steps = ((bu - au).abs().max((bv - av).abs()) * 2.0).ceil().max(1.0) as usize;
            for s in 0..=steps {
                let t = s as f32 / steps as f32;
                let (u, v) = ((au + (bu - au) * t) as usize, (av + (bv - av) * t) as usize);
                for (du, dv) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let k = (v + dv).min(MAP - 1) * MAP + (u + du).min(MAP - 1);
                    if !island.class[k].is_water() {
                        island.class[k] = Class::Road;
                    }
                }
            }
        }
    }
    for pad in island.pads.clone() {
        paint_pad(&mut island, pad);
    }
    island.layout = Some(crate::layout::Layout { slots, roads });
    island
}

/// The ground before anything is built on it.
fn base(seed: u32) -> Island {
    const N: usize = MAP;
    let c = (N - 1) as f64 / 2.0;
    let rows: Vec<(Vec<Class>, Vec<f32>)> = crate::par::map(N, |v| {
            let mut class = Vec::with_capacity(N);
            let mut elevation = Vec::with_capacity(N);
            for u in 0..N {
                let (x, y) = (u as f64 / c - 1.0, v as f64 / c - 1.0);
                let angle = y.atan2(x);
                let wobble = 0.08 * (3.0 * angle + 1.3).sin()
                    + 0.05 * (5.0 * angle).cos()
                    + 0.06 * (fbm(x * 3.0, y * 3.0, 3, seed + 50) - 0.5);
                let r = (x * x + y * y).sqrt() / (0.8 + wobble);
                let mask = 1.0 - r * r;
                let hills = fbm(x * 5.0 + 50.0, y * 5.0 + 50.0, 6, seed);
                let range = (-((x - y * 0.6 - 0.2).powi(2) / 0.03)).exp() * (1.0 - (y + 0.1).abs()).max(0.0);
                let e = mask * 0.3 + (hills - 0.45) * 0.5 + range * 0.7 * mask.max(0.0);
                elevation.push(e as f32);
                let detail = hash(u as i32, v as i32, seed + 7);
                let patch = fbm(x * 40.0, y * 40.0, 2, seed + 9);
                class.push(if e < -0.04 {
                    Class::Water
                } else if e < 0.0 {
                    Class::Shallow
                } else if e < 0.03 {
                    Class::Sand
                } else if e > 0.42 {
                    if detail < 0.3 { Class::Scree } else { Class::Rock }
                } else if patch > 0.6 {
                    Class::Forest
                } else if patch < 0.3 && e < 0.25 {
                    // Fields in strips.
                    if (u / 3 + v / 11) % 2 == 0 { Class::FieldA } else { Class::FieldB }
                } else if detail < 0.08 {
                    Class::Meadow
                } else {
                    Class::Grass
                });
            }
            (class, elevation)
        });
    let mut class = Vec::with_capacity(N * N);
    let mut elevation = Vec::with_capacity(N * N);
    for (c, e) in rows {
        class.extend(c);
        elevation.extend(e);
    }
    Island { class, elevation, pads: PADS.to_vec(), mountains: Vec::new(), layout: None }
}

/// Dirt roads between consecutive pads (straight, 2 texels wide).
fn roads(island: &mut Island) {
    for w in PADS.windows(2) {
        let (a, b) = (w[0], w[1]);
        let steps = (a.u.abs_diff(b.u)).max(a.v.abs_diff(b.v)) * 2;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let u = (a.u as f64 + (b.u as f64 - a.u as f64) * t) as usize;
            let v = (a.v as f64 + (b.v as f64 - a.v as f64) * t) as usize;
            for (du, dv) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let k = (v + dv) * MAP + u + du;
                if island.class[k] != Class::Water {
                    island.class[k] = Class::Road;
                }
            }
        }
    }
}

/// A square pad with an H.
fn paint_pad(island: &mut Island, pad: Pad) {
    let h = pad.half as isize;
    for dv in -h..=h {
        for du in -h..=h {
            let (u, v) = ((pad.u as isize + du) as usize, (pad.v as isize + dv) as usize);
            let (a, b) = (du.abs(), dv.abs());
            let mark = a < h - 1 && b < h - 1 && ((a >= h / 2 - 1 && a <= h / 2) || (b == 0 && a < h / 2));
            island.class[v * MAP + u] = if mark { Class::PadMark } else { Class::Pad };
        }
    }
}

/// `scene.rs`'s hash (a different one from the ground's).
fn scene_hash(u: i32, v: i32, salt: u32) -> f32 {
    let x = (u as u32).wrapping_mul(0x9E37_79B1) ^ (v as u32).wrapping_mul(0x85EB_CA77) ^ salt.wrapping_mul(0xC2B2_AE3D);
    let x = (x ^ x >> 15).wrapping_mul(0x2C1B_3C6D);
    ((x ^ x >> 13) >> 8) as f32 / (1u32 << 24) as f32
}

/// The mountains where the C64 build stood its cones: on a jittered 56-texel lattice where the range is
/// high, none over a pad.
fn mountains(island: &Island) -> Vec<Mountain> {
    let mut out = Vec::new();
    for v in (28..MAP - 28).step_by(56) {
        for u in (28..MAP - 28).step_by(56) {
            let ju = u as f32 + (scene_hash(u as i32, v as i32, 1) - 0.5) * 30.0;
            let jv = v as f32 + (scene_hash(u as i32, v as i32, 2) - 0.5) * 30.0;
            let e = island.elevation_at(ju as usize, jv as usize);
            let k = (scene_hash(u as i32, v as i32, 4) * MOUNTAIN_SHAPES.len() as f32) as usize;
            let (radius, height) = MOUNTAIN_SHAPES[k];
            let clear = radius + 24.0;
            let on_pad = island.pads.iter().any(|p| (ju - p.u as f32).hypot(jv - p.v as f32) < clear + p.half as f32);
            if e > 0.5 && !on_pad {
                out.push(Mountain { u: ju, v: jv, radius, height, seed: (u * 7919 + v) as u32 });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_matches_the_c64_layout() {
        let island = generate(1983);
        // The home pad is painted, the corners are sea, and the range has mountains.
        let home = PADS[0];
        assert_eq!(island.class_at(home.u - home.half as usize, home.v), Class::Pad);
        assert_eq!(island.class_at(0, 0), Class::Water);
        assert_eq!(island.class_at(MAP - 1, MAP - 1), Class::Water);
        assert!(island.mountains.len() > 5, "{} mountains", island.mountains.len());
        let land = island.class.iter().filter(|c| !c.is_water()).count() as f32 / (MAP * MAP) as f32;
        assert!((0.2..0.7).contains(&land), "land fraction {land}");
    }
}

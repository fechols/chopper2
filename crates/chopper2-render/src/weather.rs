//! The weather as it looks: the sky's colour, how far the fog lets one see, how much sun there is, and
//! what lies on the ground. A `Sky` is plain numbers (the application fills it from the war's weather);
//! from it come the frame's haze and fog, the `Light` every face is lit by, and how much snow a face
//! carries. Faces are still lit on the CPU, one colour a face: the weather only changes which colour.
//!
//! A plain sky (`Sky::default()`: clear, dry, nothing lying, no lightning) is the world as it was before
//! there was weather, and its colours are then not touched at all.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::island::Class;
use chopper_world::math::Vec3;
use chopper_world::terrain::{Look, albedo};

use crate::scene::{Atmosphere, HAZE};

/// The weather a frame is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sky {
    /// Cloud cover, 0 (clear) to 1 (overcast).
    pub cloud: f32,
    /// Rain and snow falling, 0 to 1.
    pub rain: f32,
    pub snow: f32,
    /// How much of a thunderstorm it is, 0 to 1.
    pub storm: f32,
    /// How wet the ground is, 0 to 1.
    pub wet: f32,
    /// Snow lying, 0 to 1.
    pub depth: f32,
    /// The wind, metres a second east and south (what falls leans with it).
    pub wind: [f32; 2],
    /// Lightning's light just now, 0 to 1: the sky's colour here, and the whole frame brightened by it
    /// as it is drawn (`DrawList::flash`), so no face is lit again for a flash.
    pub flash: f32,
    /// Fog lying in the low ground, 0 to 1 (its top is higher the more there is: `mist_top`).
    pub fog: f32,
    /// How much of night it is, 0 (day) to 1, and how much of dawn or dusk (the low sun's colour).
    pub night: f32,
    pub dusk: f32,
}

/// The light faces are lit by: `ambient` in full shadow, the sun's share on top scaled by `sun`, all of
/// it tinted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub ambient: f32,
    pub sun: f32,
    pub tint: [f32; 3],
    /// What the ground's own colour is scaled by (wet ground is darker).
    pub wet: f32,
    /// Snow lying, 0 to 1.
    pub depth: f32,
    /// The clear sky's ambient (the look the world was baked with).
    pub base: f32,
    /// A puddle's colour: the sky's, seen in it.
    pub pool: [f32; 3],
    /// Fog lying in the low ground: how much (0 to 1) and its colour. What is under its top is seen
    /// through it, so it takes its colour, the more the deeper it is in it.
    pub mist: f32,
    pub mist_colour: [f32; 3],
}

/// The top of `fog` of lying fog, metres over the sea.
pub fn mist_top(fog: f32) -> f32 {
    60.0 + 100.0 * fog
}

/// Snow's colour in full sun.
pub const SNOW: [f32; 3] = [0.93, 0.94, 0.96];

/// The sky's rows: its colour, the fog's start and end (metres), the ambient light, the sun's share, the
/// light's tint. (The clear row's fog and ambient are the scene's own.)
struct Row {
    sky: [f32; 3],
    fog: (f32, f32),
    ambient: f32,
    sun: f32,
    tint: [f32; 3],
}

const OVERCAST: Row = Row { sky: [0.60, 0.63, 0.66], fog: (1800.0, 7000.0), ambient: 0.50, sun: 0.25, tint: [0.93, 0.95, 1.0] };
const RAIN: Row = Row { sky: [0.42, 0.46, 0.50], fog: (250.0, 2600.0), ambient: 0.40, sun: 0.10, tint: [0.88, 0.92, 1.0] };
const SNOWING: Row = Row { sky: [0.78, 0.80, 0.83], fog: (120.0, 1400.0), ambient: 0.56, sun: 0.12, tint: [0.97, 0.98, 1.0] };
const FOGGY: Row = Row { sky: [0.74, 0.76, 0.78], fog: (2500.0, 9000.0), ambient: 0.50, sun: 0.30, tint: [0.97, 0.98, 1.0] };
/// Night (a moon's worth of light, too little to cast the atlas's shadows) and the low sun of dawn and
/// dusk. Their fog distances are not used.
const NIGHT: Row = Row { sky: [0.035, 0.045, 0.09], fog: (0.0, 0.0), ambient: 0.11, sun: 0.13, tint: [0.55, 0.66, 1.0] };
const DUSK: Row = Row { sky: [0.86, 0.60, 0.46], fog: (0.0, 0.0), ambient: 0.30, sun: 0.55, tint: [1.0, 0.78, 0.62] };
const STORM: Row = Row { sky: [0.24, 0.26, 0.31], fog: (200.0, 2200.0), ambient: 0.27, sun: 0.04, tint: [0.84, 0.88, 1.0] };
/// What `DUSK` and `NIGHT` are shares of: the clear day (its sky is the scene's haze, its ambient the
/// world's look: near enough these).
const CLEAR_AS_DUSK: Row = Row { sky: [0.66, 0.76, 0.86], fog: (0.0, 0.0), ambient: 0.32, sun: 1.0, tint: [1.0; 3] };
/// How much brighter lightning at its brightest makes everything (the sky here, each pixel drawn in the
/// frame's shaders).
pub const FLASH: f32 = 1.2;

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)]
}

fn bytes(c: [f32; 3]) -> [u8; 4] {
    [(c[0] * 255.0).clamp(0.0, 255.0) as u8, (c[1] * 255.0).clamp(0.0, 255.0) as u8, (c[2] * 255.0).clamp(0.0, 255.0) as u8, 255]
}

/// A number 0..1 from two (the same for the same two, everywhere).
pub fn hash(a: u32, b: u32) -> f32 {
    let x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    let x = (x ^ x >> 15).wrapping_mul(0x2C1B_3C6D);
    ((x ^ x >> 13) >> 8) as f32 / (1u32 << 24) as f32
}

/// A number 0..1 that changes smoothly over the ground, on a lattice of `size` metres (`seed` picks which).
pub fn patch(x: f32, z: f32, size: f32, seed: u32) -> f32 {
    let (fx, fz) = (x / size, z / size);
    let (ix, iz) = (fx.floor(), fz.floor());
    let (tx, tz) = (fx - ix, fz - iz);
    let at = |i: f32, j: f32| hash((i as i32 as u32).wrapping_mul(0x0001_F123) ^ (j as i32 as u32).wrapping_mul(0x0005_E1D7), seed);
    let (a, b) = (mix(at(ix, iz), at(ix + 1.0, iz), tx), mix(at(ix, iz + 1.0), at(ix + 1.0, iz + 1.0), tx));
    mix(a, b, tz)
}

/// A face's number for the snow (`Light::cover`: low numbers go white first) at a place: snow lies in
/// drifts (two sizes of `patch`), on high ground before low, and `own`, the face's own number, frays the
/// drifts' edges.
pub fn snow_key(x: f32, y: f32, z: f32, own: f32) -> f32 {
    let drift = 0.65 * patch(x, z, 140.0, 31) + 0.35 * patch(x, z, 37.0, 32);
    let low = 1.0 - (y / 320.0).clamp(0.0, 1.0);
    (0.50 * drift + 0.32 * low + 0.18 * own).clamp(0.0, 1.0)
}

/// A place's number for puddles (`Light::ground`: the lowest fill first), in pools a few faces wide.
pub fn pool_key(x: f32, z: f32) -> f32 {
    0.7 * patch(x, z, 28.0, 41) + 0.3 * patch(x, z, 90.0, 42)
}

/// The clouds' colour under `sky`: white in a clear one, the sky's own grey as it closes in.
pub fn cloud_colour(sky: &Sky) -> [f32; 3] {
    let h = sky.haze();
    // (White by day; by night only as bright as the moon makes it.)
    let k = 1.0 - 0.8 * sky.night;
    mix3([0.97 * k, 0.97 * k, 0.98 * k], [h[0] * 1.08, h[1] * 1.08, h[2] * 1.08], 0.85 * sky.cloud)
}

impl Sky {
    /// Nothing of the weather shows: the world is drawn as it was baked.
    pub fn plain(&self) -> bool {
        self.cloud == 0.0 && self.rain == 0.0 && self.snow == 0.0 && self.storm == 0.0 && self.wet == 0.0 && self.depth == 0.0 && self.flash == 0.0 && self.fog == 0.0 && self.night == 0.0 && self.dusk == 0.0
    }

    /// The rows' blend of one of their numbers, from the clear sky's `clear`.
    fn blend(&self, clear: f32, of: impl Fn(&Row) -> f32) -> f32 {
        let x = mix(clear, of(&OVERCAST), self.cloud);
        let x = mix(x, of(&RAIN), self.rain);
        let x = mix(x, of(&STORM), self.storm);
        mix(x, of(&SNOWING), self.snow)
    }

    /// As `blend`, then the lying fog and the hour: a number of the sky's colour or of the light.
    fn shade(&self, clear: f32, of: impl Fn(&Row) -> f32) -> f32 {
        let x = mix(self.blend(clear, &of), of(&FOGGY), self.fog);
        // (The low sun colours a clear sky more than a clouded one; night darkens whatever there is.)
        let x = mix(x, x.min(1.0) * of(&DUSK) / of(&CLEAR_AS_DUSK), self.dusk * (1.0 - 0.6 * self.cloud));
        mix(x, x * of(&NIGHT) / of(&CLEAR_AS_DUSK), self.night)
    }

    /// The sky's colour (the fog's; the frame's clear colour is `lit_haze`).
    pub fn haze(&self) -> [f32; 3] {
        [0, 1, 2].map(|k| self.shade(HAZE[k], |r| r.sky[k]))
    }

    /// The sky's colour as lightning lights it now: what the frame is cleared to (the fog's colour is
    /// brightened the same as it is drawn).
    pub fn lit_haze(&self) -> [f32; 3] {
        self.haze().map(|c| (c * (1.0 + FLASH * self.flash)).min(1.0))
    }

    /// The fog's start and end, from the clear sky's (`clear`): never further than that.
    pub fn fog(&self, clear: Atmosphere) -> (f32, f32) {
        (self.blend(clear.fog_start, |r| r.fog.0.min(clear.fog_start)), self.blend(clear.fog_end, |r| r.fog.1.min(clear.fog_end)))
    }

    /// The light, from the look the world was baked with.
    pub fn light(&self, look: &Look) -> Light {
        let tint = [0, 1, 2].map(|k| self.shade(1.0, |r| r.tint[k]));
        Light {
            ambient: self.shade(look.ambient, |r| r.ambient),
            sun: self.shade(1.0, |r| r.sun),
            tint,
            wet: 1.0 - 0.2 * self.wet,
            depth: self.depth,
            base: look.ambient,
            pool: self.haze().map(|c| c * 0.78),
            mist: self.fog,
            mist_colour: self.haze(),
        }
    }
}

/// What the weather goes by for a class of ground: how much snow it holds (steep rock little), how
/// late it goes white (roads and pads last), how much of it puddles stand on (level made ground, and
/// the fields' and the sand's hollows), and its kind. `Light::ground` and the GPU (`world`) both
/// light the ground by these.
pub fn ground_traits(class: Class) -> [f32; 4] {
    let (up, late) = match class {
        Class::Rock => (0.45, 0.0),
        Class::Scree => (0.7, 0.0),
        Class::Road | Class::Pad | Class::PadMark => (1.0, 0.3),
        Class::Forest => (0.8, 0.1),
        _ => (1.0, 0.0),
    };
    let (holds, kind) = match class {
        Class::Water | Class::Shallow => (0.0, WATER),
        Class::Snow => (0.0, SNOW_GROUND),
        Class::Road | Class::Pad | Class::PadMark => (0.38, HARD_GROUND),
        Class::FieldA | Class::FieldB | Class::Sand => (0.26, 0.0),
        _ => (0.0, 0.0),
    };
    [up, late, holds, kind]
}

/// The ground's texture (`assets/ground`, `texture.glsl`): a tile for each class of ground, laid over
/// the map at every size from `TILE_M` up, scaling the face's lit colour about 1. How much of it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Texture {
    pub strength: f32,
    /// How much of the meshes' materials shows (`surface.rs`).
    pub meshes: f32,
}

impl Texture {
    /// The smallest tile's side on the ground, metres.
    pub const TILE_M: f32 = 8.0;
    /// The tiles in the cartridge, in layer order (`assets/ground/bake.py` has the same list).
    pub const LAYERS: [&'static str; 12] = ["grass", "meadow", "forest", "field_a", "field_b", "rock", "scree", "sand", "road", "pad", "snow", "alpine"];
}

/// A class's layer of the ground's texture: water has none.
pub fn ground_layer(class: Class) -> Option<u8> {
    Some(match class {
        Class::Water | Class::Shallow => return None,
        Class::Grass => 0,
        Class::Meadow => 1,
        Class::Forest => 2,
        Class::FieldA => 3,
        Class::FieldB => 4,
        Class::Rock => 5,
        Class::Scree => 6,
        Class::Sand => 7,
        Class::Road => 8,
        Class::Pad | Class::PadMark => 9,
        Class::Snow => 10,
        Class::Alpine => 11,
    })
}

/// The kinds of ground in `ground_traits`: hard (a wet road is darker than wet grass), water (not lit:
/// it takes the sky's brightness) and snow (snow already). 0 is any other.
const HARD_GROUND: f32 = 1.0;
const WATER: f32 = 2.0;
const SNOW_GROUND: f32 = 3.0;

/// The numbers the GPU lights the ground by (the `World` block of `world.glsl`, as many `vec4`):
/// `light`, or None for the world as it was baked; `shaded`, each class's colour in shadow as baked.
/// What `Light::ground` works out per vertex, the GPU works out from these.
pub const WORLD: usize = 5 + 3 * Class::ALL.len() + 1 + WIND;
/// Its last rows: what plants move by (`DrawList::wind`, put there as the frame is shown).
pub const WIND: usize = 11;
/// `texture`: how much of the ground's texture shows (`Texture`; 0 for none).
pub fn world(light: Option<&Light>, shaded: &[[u8; 4]], texture: Texture) -> Vec<[f32; 4]> {
    let l = light.copied().unwrap_or(Light { ambient: 0.0, sun: 0.0, tint: [1.0; 3], wet: 1.0, depth: 0.0, base: 0.0, pool: [0.0; 3], mist: 0.0, mist_colour: [0.0; 3] });
    let mut w = Vec::with_capacity(WORLD);
    w.push([l.ambient, l.sun, l.wet, l.depth]);
    w.push([l.tint[0], l.tint[1], l.tint[2], l.base]);
    w.push([l.pool[0], l.pool[1], l.pool[2], if l.mist > 0.0 { l.mist.min(1.0) * 0.9 } else { 0.0 }]);
    w.push([l.mist_colour[0], l.mist_colour[1], l.mist_colour[2], light.is_some() as u32 as f32]);
    w.push([SNOW[0], SNOW[1], SNOW[2], mist_top(l.mist)]);
    w.extend(Class::ALL.iter().map(|&c| {
        let a = albedo(c);
        [a[0], a[1], a[2], ground_layer(c).map_or(0.0, |k| k as f32 + 1.0)]
    }));
    w.extend((0..Class::ALL.len()).map(|k| shaded.get(k).map_or([0.0; 4], |s| [s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0, 0.0])));
    w.extend(Class::ALL.iter().map(|&c| ground_traits(c)));
    w.push([1.0 / Texture::TILE_M, texture.strength, texture.meshes, 0.0]);
    w.extend([[0.0; 4]; WIND]);
    w
}

impl Light {
    /// The light in steps coarse enough that slowly changing weather re-colours the world only now and
    /// then, not every frame.
    pub fn stepped(&self) -> Light {
        let q = |x: f32| (x * 48.0).round() / 48.0;
        Light { ambient: q(self.ambient), sun: q(self.sun), tint: self.tint.map(q), wet: q(self.wet), depth: q(self.depth), base: self.base, pool: self.pool.map(q), mist: q(self.mist), mist_colour: self.mist_colour.map(q) }
    }

    /// The clear sky's light: what the world was baked with.
    pub fn clear(look: &Look) -> Light {
        Sky::default().light(look)
    }

    /// How much light a face turned `nl` to the sun gets (its N.L, 0 if turned away), where the sun reaches
    /// `sunlit` of it.
    fn level(&self, nl: f32, sunlit: f32) -> f32 {
        self.ambient + (1.0 - self.base) * nl.max(0.0) * sunlit * self.sun
    }

    /// `c`, a colour `y` metres over the sea, as the lying fog lets it be seen.
    fn misted(&self, c: [f32; 3], y: f32) -> [f32; 3] {
        if self.mist <= 0.0 {
            return c;
        }
        let t = self.mist.min(1.0) * 0.9 * ((mist_top(self.mist) - y) / 50.0).clamp(0.0, 1.0);
        mix3(c, self.mist_colour, t)
    }

    /// The colour of a face of `albedo` lying in the open, `nl` its share of the sun (level ground's is the
    /// sun's height).
    pub fn open(&self, albedo: [f32; 3], nl: f32) -> [u8; 4] {
        let k = self.level(nl, 1.0);
        bytes([albedo[0] * k * self.tint[0], albedo[1] * k * self.tint[1], albedo[2] * k * self.tint[2]])
    }

    /// The share of a face that is under snow: `up` its normal's height (1 flat, 0 a wall), `key` a
    /// number of its own (faces go white one by one as the snow deepens: flat ones first, walls hardly).
    pub fn cover(&self, up: f32, key: f32) -> f32 {
        if self.depth <= 0.0 {
            return 0.0;
        }
        let catch = ((up - 0.15) / 0.6).clamp(0.0, 1.0);
        let from = 0.04 + 0.5 * key + 0.3 * (1.0 - catch);
        ((self.depth - from) / 0.3).clamp(0.0, 1.0) * catch
    }

    /// A face's colour under light `k`, `cover` of it under snow. Snow throws back more of what light
    /// there is than anything else does (it is bright under the dullest sky).
    fn snowed(&self, albedo: [f32; 3], k: f32, cover: f32) -> [f32; 3] {
        let bare = [albedo[0] * k * self.tint[0], albedo[1] * k * self.tint[1], albedo[2] * k * self.tint[2]];
        let ks = k + (1.0 - k).max(0.0) * 0.45;
        mix3(bare, [SNOW[0] * ks * self.tint[0], SNOW[1] * ks * self.tint[1], SNOW[2] * ks * self.tint[2]], cover)
    }

    /// A model's face: its colour `albedo`, its normal `n`, the sun towards `sun`, `sunlit` of it out of
    /// the ground's shadow; `key` its own number for the snow (`cover`); `y` its height over the sea.
    pub fn face(&self, albedo: [f32; 3], n: Vec3, sun: Vec3, sunlit: f32, key: f32, y: f32) -> [u8; 4] {
        bytes(self.misted(self.snowed(albedo, self.level(n.dot(sun), sunlit), self.cover(n.y, key)), y))
    }

    /// The same face where the sun does not reach (a receiver's colour in shadow).
    pub fn face_shade(&self, albedo: [f32; 3], n: Vec3, key: f32) -> [f32; 3] {
        self.snowed(albedo, self.ambient, self.cover(n.y, key))
    }

    /// A terrain face, from what it was baked as: its colour `col` in the clear sky's light, its `class`,
    /// `key`, its number for the snow (`snow_key`), and `pool`, its number for puddles (`pool_key`). Its
    /// colour now, and its colour in shadow; `y` its height over the sea.
    pub fn ground(&self, col: [u8; 4], class: Class, key: f32, pool: f32, y: f32) -> ([u8; 4], [f32; 3]) {
        let (c, s) = self.bare_ground(col, class, key, pool);
        if self.mist <= 0.0 {
            return (c, s);
        }
        let lit = self.misted([c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0], y);
        ([(lit[0] * 255.0) as u8, (lit[1] * 255.0) as u8, (lit[2] * 255.0) as u8, c[3]], self.misted(s, y))
    }

    fn bare_ground(&self, col: [u8; 4], class: Class, key: f32, pool: f32) -> ([u8; 4], [f32; 3]) {
        let c = [col[0] as f32 / 255.0, col[1] as f32 / 255.0, col[2] as f32 / 255.0];
        if class.is_water() {
            // Water's colour is its depth's, not lit: it takes the sky's brightness.
            let k = self.level(0.6, 1.0) / (self.base + (1.0 - self.base) * 0.6);
            let w = [c[0] * k * self.tint[0], c[1] * k * self.tint[1], c[2] * k * self.tint[2]];
            return (bytes(w), [w[0] * 0.6, w[1] * 0.6, w[2] * 0.6]);
        }
        let a = albedo(class);
        // What the bake lit it by (its brightest channel is the truest), and the sun's share of that.
        let m = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let direct = (c[m] / a[m] - self.base).max(0.0);
        let [up, late, holds, kind] = ground_traits(class);
        let cover = self.cover(up, (key + late).min(1.0));
        // How wet it is, 0 to 1. Water stands on level made ground and in the fields' and the sand's
        // hollows, the lowest first, and shows the sky; a wet road is darker than wet grass.
        let damp = ((1.0 - self.wet) * 5.0).clamp(0.0, 1.0);
        if pool < holds && damp > 0.25 + 1.8 * pool && cover < 0.5 {
            let p = [self.pool[0] * self.tint[0], self.pool[1] * self.tint[1], self.pool[2] * self.tint[2]];
            return (bytes(p), [p[0] * 0.85, p[1] * 0.85, p[2] * 0.85]);
        }
        let wet = match kind {
            SNOW_GROUND => 1.0,
            HARD_GROUND => self.wet * (1.0 - 0.15 * damp),
            _ => self.wet,
        };
        let a = [a[0] * wet, a[1] * wet, a[2] * wet];
        (bytes(self.snowed(a, self.ambient + direct * self.sun, cover)), self.snowed(a, self.ambient, cover))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snow_lies_in_drifts_and_on_high_ground_first() {
        // Neighbouring faces have nearly the same number (drifts, not a checkerboard) ...
        let step: f32 = (0..200).map(|k| (snow_key(k as f32 * 8.0, 50.0, 300.0, 0.5) - snow_key(k as f32 * 8.0 + 8.0, 50.0, 300.0, 0.5)).abs()).sum::<f32>() / 200.0;
        assert!(step < 0.03, "{step}");
        // ... but the numbers range widely over the map, and are lower up a mountain.
        let keys: Vec<f32> = (0..400).map(|k| snow_key(k as f32 * 97.0, 50.0, k as f32 * 41.0, 0.5)).collect();
        let (lo, hi) = keys.iter().fold((1.0f32, 0.0f32), |(l, h), &k| (l.min(k), h.max(k)));
        assert!(hi - lo > 0.3, "{lo} {hi}");
        assert!(snow_key(700.0, 400.0, 900.0, 0.5) < snow_key(700.0, 20.0, 900.0, 0.5) - 0.2);
        let look = Look::default();
        let light = Sky { cloud: 1.0, depth: 0.35, ..Sky::default() }.light(&look);
        assert!(light.cover(1.0, snow_key(700.0, 400.0, 900.0, 0.5)) > light.cover(1.0, snow_key(700.0, 5.0, 900.0, 0.5)));
    }

    #[test]
    fn fog_lies_in_the_low_ground_and_night_is_dark_and_blue() {
        let look = Look::default();
        let grass = [80, 120, 45, 255];
        let foggy = Sky { fog: 1.0, ..Sky::default() }.light(&look);
        let (low, _) = foggy.ground(grass, Class::Grass, 0.5, 1.0, 20.0);
        let (high, _) = foggy.ground(grass, Class::Grass, 0.5, 1.0, 300.0);
        // The valley floor is nearly the fog's colour; the hill over the fog's top is green.
        assert!(low[0] > 150 && low[0].abs_diff(low[1]) < 20, "{low:?}");
        assert!(high[1] > high[0] + 20, "{high:?}");
        assert!(mist_top(1.0) < 300.0 && mist_top(0.2) < mist_top(1.0));
        // Night: a dark sky, little light and blue, no sun to cast with; lightning shows more.
        let night = Sky { night: 1.0, ..Sky::default() };
        let l = night.light(&look);
        assert!(night.haze().iter().sum::<f32>() < 0.3 && l.sun <= 0.15 && l.ambient < 0.15 && l.tint[2] > l.tint[0] + 0.3, "{l:?}");
        // Dusk: a warm sky and light, the sun still casting.
        let dusk = Sky { dusk: 1.0, ..Sky::default() };
        let (h, l) = (dusk.haze(), dusk.light(&look));
        assert!(h[0] > h[2] + 0.2 && l.sun > 0.15 && l.tint[0] > l.tint[2] + 0.2, "{h:?} {l:?}");
        assert!(!night.plain() && !dusk.plain());
    }

    #[test]
    fn puddles_stand_on_wet_roads_and_show_the_sky() {
        let look = Look::default();
        let road = [110, 108, 100, 255];
        let wet = Sky { cloud: 1.0, rain: 1.0, wet: 1.0, ..Sky::default() };
        let (dry, _) = Sky { cloud: 1.0, ..Sky::default() }.light(&look).ground(road, Class::Road, 0.5, 0.01, 50.0);
        let (pool, _) = wet.light(&look).ground(road, Class::Road, 0.5, 0.01, 50.0);
        let (tar, _) = wet.light(&look).ground(road, Class::Road, 0.5, 0.9, 50.0);
        // The puddle is the sky's colour (bluer than tar); the road round it darker than it was dry.
        assert!(pool[2] > pool[0] && pool != tar, "{pool:?} {tar:?}");
        assert!(tar[0] < dry[0], "{tar:?} {dry:?}");
        // None on grass, none where it is nearly dry, none under snow.
        let (grass, _) = wet.light(&look).ground([80, 120, 45, 255], Class::Grass, 0.5, 0.01, 50.0);
        assert!(grass[1] > grass[2], "{grass:?}");
        let (damp, _) = Sky { wet: 0.2, ..wet }.light(&look).ground(road, Class::Road, 0.5, 0.01, 50.0);
        assert!(damp[2] <= damp[0], "{damp:?}");
        let (snowed, _) = Sky { depth: 1.0, ..wet }.light(&look).ground(road, Class::Road, 0.2, 0.01, 50.0);
        assert!(snowed[0] > 120, "{snowed:?}");
    }

    #[test]
    fn a_plain_sky_is_the_world_as_baked() {
        let (sky, look) = (Sky::default(), Look::default());
        assert!(sky.plain());
        assert_eq!(sky.haze(), [HAZE[0], HAZE[1], HAZE[2]]);
        assert_eq!(sky.fog(Atmosphere::default()), (2500.0, 9000.0));
        let l = sky.light(&look);
        assert_eq!((l.ambient, l.sun, l.tint, l.wet), (look.ambient, 1.0, [1.0; 3], 1.0));
        // A model's face is lit as `objects::lit` lit it.
        let n = Vec3::new(0.3, 0.8, 0.2).normalized();
        assert_eq!(l.face([0.5, 0.6, 0.7], n, look.sun, 0.8, 0.3, 50.0), crate::objects::lit([0.5, 0.6, 0.7], n, &look, 0.8));
    }

    #[test]
    fn worse_weather_is_darker_and_nearer() {
        let look = Look::default();
        let clear = Sky::default();
        let overcast = Sky { cloud: 1.0, ..clear };
        let rain = Sky { rain: 1.0, wet: 1.0, ..overcast };
        let storm = Sky { storm: 1.0, ..rain };
        let lum = |s: &Sky| s.haze().iter().sum::<f32>();
        assert!(lum(&clear) > lum(&overcast) && lum(&overcast) > lum(&rain) && lum(&rain) > lum(&storm));
        let end = |s: &Sky| s.fog(Atmosphere::default()).1;
        assert!(end(&clear) > end(&overcast) && end(&overcast) > end(&rain) && end(&rain) > end(&storm));
        // Overcast: sunlit ground darker, ground in shadow lighter (the light comes from everywhere).
        let grass = [80, 120, 45, 255];
        let (c0, s0) = clear.light(&look).ground(grass, Class::Grass, 0.5, 1.0, 50.0);
        let (c1, s1) = overcast.light(&look).ground(grass, Class::Grass, 0.5, 1.0, 50.0);
        assert!(c1[1] < c0[1] && s1[1] > s0[1], "{c0:?} {s0:?} {c1:?} {s1:?}");
        // Lightning lights the storm's sky (the ground is brightened as the frame is drawn).
        assert_eq!(Sky { flash: 1.0, ..storm }.light(&look), storm.light(&look));
        assert!(Sky { flash: 1.0, ..storm }.lit_haze().iter().sum::<f32>() > lum(&storm) * 2.0);
        assert_eq!(clear.lit_haze(), clear.haze());
        // The fog never reaches further than the clear sky's (a high view's wide fog stays so).
        let wide = Atmosphere { fog_start: 100.0, fog_end: 800.0 };
        assert!(storm.fog(wide).1 <= 800.0 && Sky { snow: 1.0, ..overcast }.fog(wide).0 <= 100.0);
    }

    #[test]
    fn snow_covers_flat_faces_first_and_everything_in_the_end() {
        let look = Look::default();
        let at = |depth: f32| Sky { cloud: 1.0, depth, ..Sky::default() }.light(&look);
        assert_eq!(at(0.0).cover(1.0, 0.0), 0.0);
        // A little snow: some flat faces, no walls.
        let some = at(0.3);
        let flat: Vec<f32> = (0..100).map(|k| some.cover(1.0, hash(k, 1))).collect();
        assert!(flat.iter().any(|&c| c > 0.5) && flat.iter().any(|&c| c == 0.0));
        assert!((0..100).all(|k| some.cover(0.1, hash(k, 1)) == 0.0));
        // Deeper snow never covers less.
        for k in 0..100 {
            let key = hash(k, 2);
            assert!(at(0.6).cover(0.9, key) >= at(0.3).cover(0.9, key));
        }
        // All of it: every flat face white, walls still bare, the grass's colour nearly the snow's.
        let full = at(1.0);
        assert!((0..100).all(|k| full.cover(1.0, hash(k, 1)) == 1.0));
        assert_eq!(full.cover(0.1, 0.0), 0.0);
        let (c, _) = full.ground([80, 120, 45, 255], Class::Grass, 0.9, 1.0, 50.0);
        assert!(c[0] > 150 && c[0].abs_diff(c[1]) < 12, "{c:?}");
        // Water takes none.
        let (w, _) = full.ground([20, 61, 107, 255], Class::Water, 0.0, 1.0, 0.0);
        assert!(w[2] > w[0] + 40, "{w:?}");
    }
}

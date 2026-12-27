//! Small, immutable pieces of the environment carried with a picture.
//! All positions are in world metres and velocities in metres per second.
#[cfg(not(feature = "std"))]
use chopper_nostd::prelude::*;
use chopper_world::math::Vec3 as V;

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Wash {
    pub at: V,
    pub radius: f32,
    pub power: f32,
    pub age: f32,
}

impl Wash {
    pub fn push(&self, p: V) -> V {
        let d = V::new(p.x - self.at.x, 0., p.z - self.at.z);
        let r2 = d.dot(d);
        if r2 >= self.radius * self.radius {
            return V::default();
        }
        let r = r2.sqrt();
        d * (self.power * (1. - r / self.radius) / r.max(2.))
    }
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct Wake {
    pub rings: [Wash; 9],
}

impl Wake {
    pub fn push(&self, p: V) -> V {
        let mut best = V::default();
        for ring in &self.rings {
            if ring.power <= 0. {
                continue;
            }
            let d = ring.push(p);
            if d.dot(d) > best.dot(best) {
                best = d;
            }
        }
        best
    }
}

/// One bit per 8 m fuel cell, grouped like the vegetation cache.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct BurnTile {
    pub key: (i32, i32),
    pub bits: [u64; 4],
    // Neighbouring tufts in each 32 m square recover together. Keep the
    // original 8 m scar mask for trees and spent fuel throughout the flight.
    pub last_fire: [u32; 16],
}
impl BurnTile {
    pub fn plot(p: V) -> usize {
        ((p.x / 32.) as usize & 3) + 4 * ((p.z / 32.) as usize & 3)
    }

    pub fn regrowth(&self, p: V, seconds: u32) -> f32 {
        let age = seconds.saturating_sub(self.last_fire[Self::plot(p)]);
        (age.saturating_sub(50) as f32 / 300.).min(1.)
    }

    pub fn address(p: V) -> ((i32, i32), usize, u64) {
        let (x, z) = ((p.x / 8.) as i32, (p.z / 8.) as i32);
        let k = ((x & 15) + (z & 15) * 16) as usize;
        ((x >> 4, z >> 4), k >> 6, 1u64 << (k & 63))
    }
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Flame {
    pub at: V,
    pub wind: V,
    pub heat: f32,
}

/// A second of smoke detached from its fire. The simulation advects it at
/// 1 Hz. Between samples the renderer continues at the last wind velocity.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Plume {
    pub at: V,
    pub wind: V,
    pub born: u32,
    pub seed: u32,
    pub secondary: bool,
    pub scale: f32,
}
impl Plume {
    pub const LIFETIME: u32 = 14;
    pub fn position(&self, time: f32) -> V {
        let age = (time - self.born as f32).clamp(0., Self::LIFETIME as f32);
        let turn = (self.seed % 1000) as f32 * 0.0628 + age * 0.63;
        let swirl = age * 0.41;
        let (sin, cos) = turn.sin_cos();
        self.at + self.wind * time.fract() + V::new(sin * swirl, 4. + age * (14. - 0.42 * age), cos * swirl)
    }
}

/// A local sample of a persistent grazing area. Zero radius means dry ground.
#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct Pasture {
    pub at: V,
    pub grass: f32,
    pub pool_radius: f32,
}

/// The same gently lobed shore guides muzzles, the water mesh and tufts.
/// Direction is a horizontal unit vector pointing out from the centre.
pub fn bank(at: V, d: V, radius: f32) -> f32 {
    let (x, z) = if at.x as u32 & 1 == 0 { (d.x, d.z) } else { (d.z, d.x) };
    let side = if at.z as u32 & 1 == 0 { 1. } else { -1. };
    radius * (0.89 + 0.14 * (x * x - z * z) + side * 0.11 * z * (3. * x * x - z * z) + 0.09 * x * z)
}

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Environment {
    pub managed: bool,
    #[serde(skip)]
    pub detail: crate::quality::Quality,
    pub flutter: f32,
    pub wind: V,
    pub wake: Wake,
    pub pastures: Vec<Pasture>,
    pub seconds: u32,
    pub scars: Vec<BurnTile>,
    pub fire: Vec<Flame>,
    pub smoke: Vec<Plume>,
}
impl Environment {
    /// Adjacent plants share the passing gust. Shorter oscillations vary by crown.
    pub fn bend(&self, p: V, time: f32, stiffness: f32) -> V {
        let gust = (p.x * 0.038 + p.z * 0.024 - time * 1.75).sin();
        let flutter = (time * 4.8 + p.x * 0.32 - p.z * 0.65).sin();
        let air = self.wind * (self.flutter * (0.010 + gust * 0.006 + flutter * 0.003));
        let wash = if self.managed { self.wake.push(p) } else { V::default() };
        (air + wash * 0.72) * stiffness
    }

    pub fn grass(&self, p: V) -> f32 {
        let (key, i, bit) = BurnTile::address(p);
        let mut cover = 1.0f32;
        if let Ok(k) = self.scars.binary_search_by_key(&key, |t| t.key) {
            let tile = &self.scars[k];
            if tile.bits[i] & bit != 0 {
                cover = tile.regrowth(p, self.seconds);
            }
        }
        for pasture in &self.pastures {
            let d2 = (pasture.at.x - p.x).powi(2) + (pasture.at.z - p.z).powi(2);
            if pasture.pool_radius > 0. && d2 < 16. * 16. {
                let d = d2.sqrt();
                let dir = V::new(p.x - pasture.at.x, 0., p.z - pasture.at.z) * (1. / d.max(0.001));
                if d < bank(pasture.at, dir, 14.) {
                    return 0.;
                }
            }
            let edge = ((d2 - 32. * 32.) / (48. * 48. - 32. * 32.)).clamp(0., 1.);
            cover = cover.min(pasture.grass + (1. - pasture.grass) * edge);
        }
        cover
    }

    pub fn burnt(&self, p: V) -> bool {
        if self.scars.is_empty() {
            return false;
        }
        let (key, i, mask) = BurnTile::address(p);
        self.scars.binary_search_by_key(&key, |t| t.key).is_ok_and(|k| self.scars[k].bits[i] & mask != 0)
    }
}

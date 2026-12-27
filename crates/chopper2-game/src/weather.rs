//! The war's weather (`chopper::warsim::weather`) as the renderer takes it: the sky (`chopper2_render::Sky`)
//! and the lightning bolts to show, and what it sounds like.
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use chopper::warsim::Weather;
use chopper_world::Heightfield;
use chopper_world::island::TEXEL_M;
use chopper_world::math::Vec3;
use chopper2_render::precip::BOLT_TICKS;
use chopper2_render::{Bolt, Sky};

/// A full wind (`Weather::wind` 1), metres a second.
const GALE: f32 = 10.0;

/// The explicit flight wind, in east and south metres per second.
pub(crate) fn wind_override(air: chopper::flight::Air) -> [f32; 2] {
    let (sin, cos) = air.from.sin_cos();
    let speed = air.strength * GALE;
    [-sin * speed, -cos * speed]
}

/// The sky of weather `w`: the island's (its middle's, and the ground's means).
pub fn sky(w: &Weather) -> Sky {
    // The wind blows from `from` (the simulation's heading: 0 along +v, south, turning towards +u, east).
    let (s, c) = w.from.sin_cos();
    let speed = w.wind * GALE;
    Sky { cloud: w.cloud, rain: w.rain, snow: w.snow, storm: w.storm, wet: w.wet, depth: w.depth, wind: [-s * speed, -c * speed], ..Sky::default() }
}

/// The sky of weather `w` over (u, v), texels: what is seen from there (a front comes to the eye when it
/// comes to the place), with the wind the place has.
pub fn sky_at(w: &Weather, u: f32, v: f32) -> Sky {
    let (here, (wet, depth)) = (w.at(u, v), w.ground_at(u, v));
    let (s, c) = w.from.sin_cos();
    let speed = w.air_at(u, v).map_or(w.wind, |a| a.strength) * GALE;
    Sky { cloud: here.cloud, rain: here.rain, snow: here.snow, storm: here.storm, wet, depth, wind: [-s * speed, -c * speed], ..Sky::default() }
}

/// What the weather sounds like from `eye`, moving at `speed` metres a second: the rain (none over the
/// cloud), the wind and the air going past, and the thunder of a strike at `struck`, which comes at the
/// speed of sound (3 s a kilometre), fainter and duller the further off.
pub fn ambience(sky: &Sky, eye: Vec3, speed: f32, cockpit: bool, struck: Option<Vec3>) -> chopper_audio::Ambience {
    // (No weather, no sound of it: the game then sounds as it did.)
    if sky.plain() {
        return Default::default();
    }
    let under = 1.0 - chopper2_render::clouds::above(eye.y);
    let blow = (sky.wind[0].hypot(sky.wind[1]) / GALE).clamp(0.0, 1.0);
    let thunder = struck.map(|at| {
        let d = (at - eye).length();
        chopper_audio::Thunder { delay: (d / 343.0 * 60.0) as u32, gain: (1.15 - d / 7000.0).clamp(0.12, 1.0), dull: (d / 4500.0).clamp(0.0, 1.0) }
    });
    chopper_audio::Ambience { rain: sky.rain * under, wind: (0.75 * blow * blow + 0.5 * (speed / 70.0).min(1.0) * blow.max(0.3) - 0.1).clamp(0.0, 1.0), canopy: cockpit, thunder, ..Default::default() }
}

/// The lightning being shown.
#[derive(Default)]
pub struct Lightning {
    /// The last strike seen (`Strike::count`).
    seen: u32,
    pub bolts: Vec<Bolt>,
    /// Where lightning struck in the last `update` (for its thunder).
    pub struck: Option<Vec3>,
}

impl Lightning {
    /// `ticks` have passed: the bolts age, and a new strike of `w`'s becomes one.
    pub fn update(&mut self, w: &Weather, hf: &Heightfield, ticks: f32) {
        self.struck = None;
        for b in &mut self.bolts {
            b.age += ticks;
        }
        self.bolts.retain(|b| b.age < BOLT_TICKS);
        if w.strike.count != self.seen {
            self.seen = w.strike.count;
            if w.strike.count > 0 {
                let (x, z) = (w.strike.u * TEXEL_M, w.strike.v * TEXEL_M);
                let at = Vec3::new(x, hf.surface(x, z), z);
                self.bolts.push(Bolt { at, seed: w.strike.count, age: 0.0 });
                self.struck = Some(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper::warsim::weather::{CLOUD_BASE, Climate, Kind};

    /// The war's cloud base is the one drawn.
    #[test]
    fn the_cloud_base_is_the_one_drawn() {
        assert_eq!(CLOUD_BASE * TEXEL_M, chopper2_render::clouds::BASE);
    }

    /// Clear, the sky over a place is the island's (the stills of a war without weather do not change);
    /// and a place's sky is its own while a front crosses.
    #[test]
    fn the_sky_is_the_place_s() {
        let clear = Weather::new(1983, Climate::Clear);
        assert_eq!(sky_at(&clear, 300.0, 1700.0), sky(&clear));
        assert!(sky_at(&clear, 300.0, 1700.0).plain());
        let storm = Weather::new(1983, Climate::Fixed(Kind::Storm));
        let s = sky_at(&storm, 300.0, 1700.0);
        assert!(s.storm == 1.0 && s.cloud == 1.0 && s.rain > 0.5);
    }
}

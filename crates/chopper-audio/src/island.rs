//! Procedural island voices for the same 16 kHz bus on desktop and Zeus.
//! The game supplies one stereo target per family. Synthesis has its own
//! clocks, filters and noise, independent of the weather and game RNGs.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

const RATE: f32 = 16_000.;
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Birds,
    Gulls,
    Hooves,
    Road,
    Boat,
    Fire,
    Surf,
    Battle,
}
use Source::*;
const SOURCES: [Source; 8] = [Birds, Gulls, Hooves, Road, Boat, Fire, Surf, Battle];

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Level {
    pub ears: [f32; 2],
    pub speed: f32,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Island([Level; SOURCES.len()]);
impl Island {
    pub fn level(&self, source: Source) -> Level {
        self.0[source as usize]
    }
    pub fn set(&mut self, source: Source, level: Level) {
        self.0[source as usize] = level;
    }
    pub fn silent(&self) -> bool {
        self.0.iter().all(|l| l.ears == [0.; 2])
    }
}

#[derive(Default)]
struct Voice {
    level: Level,
    phase: f32,
    beat: f32,
    rate: f32,
    low: f32,
    high: f32,
    envelope: f32,
    noise: u32,
}
impl Voice {
    fn random(&mut self) -> f32 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        (self.noise >> 8) as f32 / (1u32 << 23) as f32 - 1.
    }
    fn tone(&mut self, hz: f32) -> f32 {
        self.phase += hz / RATE;
        self.phase -= self.phase.floor();
        // A soft, nearly sinusoidal wave, also used for the engine harmonics.
        let x = (self.phase - 0.5).abs() * 4. - 1.;
        x * (1.5 - 0.5 * x * x)
    }

    fn sample(&mut self, source: Source) -> f32 {
        let n = self.random();
        let speed = self.level.speed;
        match source {
            Birds | Gulls => {
                // Short, rising double chirps inland and a longer descending call over water.
                let gull = source == Gulls;
                if self.beat <= 0. {
                    self.beat = if gull { 2.5 + n * 1.2 } else { 1.05 + n * 0.58 };
                    self.rate = 1. + self.random() * 0.14;
                }
                self.beat -= 1. / RATE;
                let time = self.beat;
                let t = if gull {
                    time / 0.65
                } else if time < 0.15 {
                    time / 0.098
                } else {
                    (time - 0.15) / 0.116
                };
                if !(0.0..1.0).contains(&t) {
                    return 0.;
                }
                let sweep = if gull { 630. + 495. * t + 22. * n } else { 3070. - 1220. * t + 16. * n };
                let x = self.tone(sweep * self.rate);
                let v = if gull { 0.055 * (x + 0.48 * (2. * x * x - 1.) + 0.16 * n) } else { 0.043 * x };
                v * (4. * t * (1. - t))
            }
            Road | Boat => {
                let afloat = source == Boat;
                let hz = if afloat { 29. + 27. * speed } else { 52. + 71. * speed };
                self.low += (n - self.low) * 0.13;
                let x = self.tone(hz + self.low * 1.7);
                let motor = x + 0.52 * (2. * x * x - 1.) + 0.22 * (4. * x * x - 3.) * x;
                if afloat {
                    // Exhaust pulses and water hissing along the hull.
                    0.082 * motor + (0.025 + 0.026 * speed) * (n - self.low) * (0.62 + 0.38 * x)
                } else {
                    0.058 * motor + 0.064 * self.low * speed
                }
            }
            Hooves => {
                self.beat -= (8. + speed * 15.) / RATE;
                if self.beat <= 0. {
                    self.beat += 1. + self.random() * 0.55;
                    self.envelope = 0.58 + n * 0.42;
                }
                self.envelope *= 0.996;
                self.low += 0.115 * (n - self.low);
                self.envelope * (self.tone(88. + self.envelope * 75.) * 0.11 + self.low * 0.22)
            }
            Fire => {
                // A rolling bottom end with independent, sharply decaying pops.
                self.low += (n - self.low) * 0.064;
                if n > 0.996 {
                    self.envelope = 0.16 + 0.10 * self.random();
                }
                self.envelope *= 0.978;
                0.19 * self.low + n * (0.023 + self.envelope)
            }
            Surf => {
                self.beat += 1. / (5.7 * RATE);
                self.beat -= self.beat.floor();
                let swell = (1. - (self.beat * 2. - 1.).abs()).powi(2);
                self.low += (n - self.low) * (0.04 + 0.19 * swell);
                self.high += (self.low - self.high) * 0.017;
                (self.low - self.high) * (0.065 + 0.09 * swell)
            }
            Battle => {
                self.low += (n - self.low) * 0.053;
                self.high += (self.low - self.high) * 0.049;
                0.72 * self.high + n * 0.11 * speed
            }
        }
    }
}

pub(super) struct Chorus {
    voices: [Voice; SOURCES.len()],
    active: bool,
}
impl Default for Chorus {
    fn default() -> Self {
        Self {
            voices: SOURCES.map(|s| Voice { noise: 0xa511e9b3 ^ (s as u32 * 71513), ..Voice::default() }),
            active: false,
        }
    }
}
impl Chorus {
    pub(super) fn silent(&self) -> bool {
        !self.active
    }
    pub(super) fn mix(&mut self, target: &Island, out: &mut [f32; 2]) {
        self.active = false;
        for (source, v) in SOURCES.into_iter().zip(&mut self.voices) {
            let want = target.level(source);
            if want.ears == [0.; 2] && v.level.ears == [0.; 2] {
                continue;
            }
            // Faster attack on gunfire. Keep a short ramp even when a source
            // disappears or the view turns sharply.
            let k = if source == Battle { 0.026 } else { 0.00165 };
            for (gain, to) in v.level.ears.iter_mut().zip(want.ears) {
                *gain += (to - *gain) * k;
                if to == 0. && *gain < 0.0001 {
                    *gain = 0.;
                }
            }
            v.level.speed += (want.speed - v.level.speed) * k;
            self.active = true;
            let sound = v.sample(source);
            for (ear, gain) in out.iter_mut().zip(v.level.ears) {
                *ear += sound * gain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ambience, TICK, ambience::Air};

    #[test]
    fn each_voice_reaches_its_ear_and_fades_without_disturbing_weather() {
        for source in SOURCES {
            let mut island = Island::default();
            island.set(source, Level { ears: [0., 0.82], speed: 0.65 });
            let mut air = Air::default();
            air.set(&Ambience { island, ..Default::default() });
            let mut peak = 0f32;
            for _ in 0..240 {
                let mut block = [[0.; 2]; TICK];
                air.render(&mut block);
                for [l, r] in block {
                    assert_eq!(l, 0.);
                    peak = peak.max(r.abs());
                }
            }
            assert!((0.02..0.7).contains(&peak), "{source:?} {peak}");
            air.set(&Ambience::default());
            for _ in 0..60 {
                air.render(&mut [[0.; 2]; TICK]);
            }
            assert!(air.silent());
        }
    }

    #[test]
    fn mix_does_not_depend_on_audio_block_boundaries() {
        let mut island = Island::default();
        for s in SOURCES {
            island.set(s, Level { ears: [0.58, 0.77], speed: 0.78 });
        }
        let render = |len| {
            let mut air = Air::default();
            air.set(&Ambience { island, wind: 0.2, ..Default::default() });
            let mut out = vec![[0.; 2]; crate::OUT_HZ as usize * 3];
            for chunk in out.chunks_mut(len) {
                air.render(chunk);
            }
            out
        };
        let a = render(800);
        let b = render(517);
        assert_eq!(a, b);
        assert!(a.iter().flatten().all(|x| x.abs() < 1.));
    }
}

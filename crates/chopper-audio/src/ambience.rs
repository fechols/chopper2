//! Weather and local island sounds. Hold each 8-bit sample for three
//! output frames for the character and cost of a 16 kHz weather channel.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// Weather and the island at the listener this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Ambience {
    pub island: crate::island::Island,
    /// Rain heard, 0 to 1 (louder and sharper on a canopy: `canopy`).
    pub rain: f32,
    /// Wind heard, 0 to 1 (the weather's, and the air past the helicopter).
    pub wind: f32,
    /// Heard from inside the cockpit.
    pub canopy: bool,
    /// A thunderclap that begins with this tick's lightning.
    pub thunder: Option<Thunder>,
}

/// A thunderclap.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Thunder {
    /// Ticks (60 a second) until it is heard: its distance at the speed of sound.
    pub delay: u32,
    /// How loud, 0 to 1.
    pub gain: f32,
    /// How far off it sounds, 0 (a crack overhead) to 1 (a long low rumble).
    pub dull: f32,
}

/// Samples made a second, and output samples each is held for.
const HZ: f32 = 16_000.0;
const HOLD: usize = 3;
/// Thunderclaps sounding or waiting at once, at most (a louder new one takes the quietest's place).
const CLAPS: usize = 4;
/// The loudest each is in the mix (1 is full scale).
const RAIN: f32 = 0.22;
const CANOPY: f32 = 0.34;
const WIND: f32 = 0.30;
const THUNDER: f32 = 1.6;

#[derive(Clone, Copy, Default)]
struct Clap {
    /// Samples until it begins; then samples since.
    wait: u32,
    t: u32,
    gain: f32,
    dull: f32,
    low: [f32; 2],
    live: bool,
}

pub struct Air {
    want: Ambience,
    island: crate::island::Chorus,
    /// The levels as they are now (they follow `want` over a third of a second).
    rain: f32,
    wind: f32,
    rng: u32,
    /// Filters' states: the rain's (each ear), the wind's (two stages each ear), its swell.
    rain_lp: [[f32; 2]; 2],
    wind_lp: [[f32; 2]; 2],
    swell: f32,
    swell_to: f32,
    claps: [Clap; CLAPS],
    /// The sample held, and how many output samples it is still held for.
    held: [f32; 2],
    left: usize,
}

impl Default for Air {
    fn default() -> Self {
        Air { want: Ambience::default(), island: Default::default(), rain: 0.0, wind: 0.0, rng: 0x2F6E_2B1D, rain_lp: [[0.0; 2]; 2], wind_lp: [[0.0; 2]; 2], swell: 0.5, swell_to: 0.5, claps: [Clap::default(); CLAPS], held: [0.0; 2], left: 0 }
    }
}

impl Air {
    /// The weather's sound from now on; a thunderclap in it is begun (once).
    pub fn set(&mut self, a: &Ambience) {
        self.want = Ambience { thunder: None, ..*a };
        if let Some(t) = a.thunder {
            let new = Clap { wait: (t.delay as f32 * HZ / 60.0) as u32, t: 0, gain: t.gain.clamp(0.0, 1.0), dull: t.dull.clamp(0.0, 1.0), low: [0.0; 2], live: true };
            let slot = match self.claps.iter().position(|c| !c.live) {
                Some(k) => k,
                None => {
                    // The quietest's place, if this one is louder (a faint one does not cut one off).
                    let k = (0..CLAPS).min_by(|&a, &b| self.claps[a].gain.total_cmp(&self.claps[b].gain)).unwrap();
                    if self.claps[k].gain >= new.gain {
                        return;
                    }
                    k
                }
            };
            self.claps[slot] = new;
        }
    }

    /// Nothing is sounding and nothing is to come.
    pub fn silent(&self) -> bool {
        self.want.island.silent() && self.island.silent()
            && self.want.rain <= 0.0 && self.want.wind <= 0.0 && self.rain < 1e-4 && self.wind < 1e-4 && self.claps.iter().all(|c| !c.live)
    }

    /// White noise, -1 to 1.
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }

    /// One sample at `HZ`, left and right.
    fn sample(&mut self) -> [f32; 2] {
        let k = 1.0 / (0.33 * HZ);
        self.rain += (self.want.rain.clamp(0.0, 1.0) - self.rain).clamp(-k, k);
        self.wind += (self.want.wind.clamp(0.0, 1.0) - self.wind).clamp(-k, k);
        let mut out = [0.0f32; 2];
        if self.rain > 0.0 {
            // A hiss with its lows taken out; on the canopy more of the highs, and louder.
            let (cut, level) = if self.want.canopy { (0.30, CANOPY) } else { (0.55, RAIN) };
            for (e, o) in out.iter_mut().enumerate() {
                let n = self.noise();
                let lp = &mut self.rain_lp[e];
                lp[0] += (n - lp[0]) * cut;
                lp[1] += (lp[0] - lp[1]) * 0.04;
                *o += (lp[0] - lp[1]) * level * self.rain;
            }
        }
        if self.wind > 0.0 {
            // Low noise whose pitch and loudness swell and fall away.
            if self.noise() > 0.9995 {
                self.swell_to = 0.5 + 0.5 * self.noise();
            }
            self.swell += (self.swell_to - self.swell) * 0.00008;
            let cut = 0.012 + 0.05 * self.swell * (0.4 + 0.6 * self.wind);
            for (e, o) in out.iter_mut().enumerate() {
                let n = self.noise();
                let lp = &mut self.wind_lp[e];
                lp[0] += (n - lp[0]) * cut;
                lp[1] += (lp[0] - lp[1]) * cut;
                *o += lp[1] * 6.0 * WIND * self.wind * (0.55 + 0.45 * self.swell);
            }
        }
        for k in 0..CLAPS {
            let mut c = self.claps[k];
            if !c.live {
                continue;
            }
            if c.wait > 0 {
                c.wait -= 1;
            } else {
                // A crack (near ones) and a rumble that rolls on and dies away over some seconds.
                let secs = c.t as f32 / HZ;
                let long = 1.1 + 3.2 * c.dull;
                let crack = (1.0 - c.dull) * (-secs * 22.0).exp();
                let roll = (secs * 9.0).min(1.0) * (-secs / long).exp() * (0.7 + 0.3 * (secs * (2.3 + 3.0 * c.dull)).sin());
                let n = self.noise();
                let cut = 0.02 + 0.10 * (1.0 - c.dull);
                c.low[0] += (n - c.low[0]) * cut;
                c.low[1] += (c.low[0] - c.low[1]) * cut;
                let v = (n * crack * 0.5 + c.low[1] * 4.0 * roll) * THUNDER * c.gain;
                out[0] += v;
                out[1] += v;
                c.t += 1;
                c.live = secs < 6.0 * long;
            }
            self.claps[k] = c;
        }
        self.island.mix(&self.want.island, &mut out);
        // Eight-bit weather channel.
        out.map(|v| (v.clamp(-1.0, 1.0) * 127.0).round() / 127.0)
    }

    /// Adds a tick of it to `acc` (output samples, left and right, 1 full scale).
    pub fn render(&mut self, acc: &mut [[f32; 2]]) {
        if self.silent() {
            return;
        }
        for a in acc.iter_mut() {
            if self.left == 0 {
                self.held = self.sample();
                self.left = HOLD;
            }
            self.left -= 1;
            a[0] += self.held[0];
            a[1] += self.held[1];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(a: &[[f32; 2]]) -> f32 {
        a.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn tick(air: &mut Air) -> Vec<[f32; 2]> {
        let mut acc = vec![[0.0; 2]; 800];
        air.render(&mut acc);
        acc
    }

    #[test]
    fn nothing_is_nothing_and_rain_and_wind_are_heard() {
        let mut air = Air::default();
        assert!(air.silent() && peak(&tick(&mut air)) == 0.0);
        air.set(&Ambience { rain: 1.0, wind: 1.0, canopy: true, ..Default::default() });
        let loud = (0..60).map(|_| peak(&tick(&mut air))).fold(0.0, f32::max);
        assert!(loud > 0.1 && loud < 0.8, "{loud}");
        // Stopped, it dies away to nothing within a second.
        air.set(&Ambience::default());
        for _ in 0..60 {
            tick(&mut air);
        }
        assert!(air.silent() && peak(&tick(&mut air)) == 0.0);
    }

    #[test]
    fn thunder_comes_after_its_delay_and_dies_away() {
        let mut air = Air::default();
        air.set(&Ambience { thunder: Some(Thunder { delay: 30, gain: 1.0, dull: 0.2 }), ..Ambience::default() });
        // (A later frame with no thunder in it does not stop the one that is coming.)
        air.set(&Ambience::default());
        let heard: Vec<f32> = (0..40).map(|_| peak(&tick(&mut air))).collect();
        assert!(heard[..29].iter().all(|&p| p == 0.0), "{heard:?}");
        assert!(heard[30..].iter().any(|&p| p > 0.1), "{heard:?}");
        assert!(heard.iter().all(|&p| p <= 1.0));
        for _ in 0..(60 * 20) {
            tick(&mut air);
        }
        assert!(air.silent());
        // A fifth clap takes the quietest one's place, if it is louder than it.
        for g in [0.9, 0.8, 0.1, 0.7, 0.6, 0.05] {
            air.set(&Ambience { thunder: Some(Thunder { delay: 600, gain: g, dull: 0.5 }), ..Ambience::default() });
        }
        let mut gains: Vec<f32> = air.claps.iter().map(|c| c.gain).collect();
        gains.sort_by(f32::total_cmp);
        assert_eq!(gains, [0.6, 0.7, 0.8, 0.9]);
    }
}

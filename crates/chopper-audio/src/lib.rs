//! The mixer emulates eight MOS 8580s with reSID and adds weather and turbine sound at 48 kHz stereo.
//!
//! The simulation (`chopper::port::Game`) logs every SID write with its time in raster lines; a frame's
//! writes arrive here as a [`Frame`]. The mixer renders a tick (800 samples, 1/60 s) at a time, each chip's
//! writes applied at their sample: so the effects' interaural lag (the far ear's chip gated a few lines
//! late) survives. Chips 0-3 are the left ear's, 4-7 the right's.
//!
//! The engine follows the instrument packet, including airspeed and torque.
//!
//! Web Audio schedules the radio clips and score separately on the same clock.
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// What is `std`'s where there is one, and `chopper_nostd`'s where there is not.
#[allow(unused_imports)]
pub(crate) mod compat {
    #[cfg(not(feature = "std"))]
    pub use chopper_nostd::{HashMap, HashSet, OnceLock};
    #[cfg(feature = "std")]
    pub use std::{
        collections::{HashMap, HashSet},
        sync::OnceLock,
    };
}
#[cfg(feature = "std")]
use alloc::collections::VecDeque;

pub mod ambience;
pub mod island;
pub mod score;
pub mod turbine;
#[cfg(feature = "std")]
pub mod chip;

pub use ambience::{Ambience, Thunder};

#[cfg(feature = "std")]
pub use chip::SamplingMethod;
#[cfg(feature = "std")]
use chip::SidChip;
#[cfg(feature = "std")]
use resid::ChipModel;

pub const OUT_HZ: u32 = 48_000;
/// Samples in a tick (60 a second).
pub const TICK: usize = (OUT_HZ / 60) as usize;
/// The NTSC raster's line rate: the simulation's write times are in lines.
const LINE_HZ: f64 = 15_734.264;
/// Raster lines in a tick.
const LINES: u32 = 262;
/// Frames queued past this are applied at once (the game ran ahead of the sound).
pub const QUEUE_MAX: usize = 3;

/// One write to a SID (`chopper::port::SidWrite`, without the dependency).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SidWrite {
    pub line: u32,
    pub chip: u8,
    pub reg: u8,
    pub value: u8,
}

/// A frame of the game's sound: its SID writes and the game clock (ticks) at its end.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    pub writes: Vec<SidWrite>,
    pub clock: u32,
    pub drive: turbine::Drive,
    /// The weather's sound from this frame on (`ambience`).
    pub ambience: Ambience,
}

/// Sample offset in a tick for an NTSC raster line, including late writes.
pub fn sid_sample(line: u32) -> usize {
    ((line.min(LINES) as f64 * OUT_HZ as f64 / LINE_HZ) as usize).min(TICK)
}

#[cfg(feature = "std")]
pub struct Mixer {
    chips: Vec<SidChip>,
    queue: VecDeque<Frame>,
    player: turbine::Turbine,
    buf: Vec<i16>,
    acc: Vec<[f32; 2]>,
    /// The weather's rain, wind and thunder, and a tick of them.
    air: ambience::Air,
    amb: Vec<[f32; 2]>,
    pub sid_gain: f32,
    pub rotor_gain: f32,
}

#[cfg(feature = "std")]
impl Default for Mixer {
    fn default() -> Self { Self::new() }
}

#[cfg(feature = "std")]
impl Mixer {
    pub fn new() -> Self {
        Self::with_method(SamplingMethod::Interpolate)
    }

    /// With resid's sampling `method` (`Fast` is several times cheaper than `Interpolate`, a little
    /// rougher in the highs).
    pub fn with_method(method: SamplingMethod) -> Self {
        let chips = (0..8).map(|_| SidChip::new(ChipModel::Mos8580, method, OUT_HZ)).collect();
        Self {
            chips,
            queue: VecDeque::new(),
            player: turbine::Turbine::default(),
            buf: vec![0; TICK],
            acc: vec![[0.0; 2]; TICK],
            air: ambience::Air::default(),
            amb: vec![[0.0; 2]; TICK],
            sid_gain: 0.55 / 32768.0,
            rotor_gain: 0.86,
        }
    }

    pub fn push(&mut self, frame: Frame) {
        self.queue.push_back(frame);
    }

    /// Frames waiting.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    fn apply(&mut self, f: &Frame) {
        for w in &f.writes {
            self.chips[w.chip as usize & 7].write(w.reg, w.value);
        }
        self.air.set(&f.ambience);
    }

    /// The next tick of sound into `out` (`TICK` frames, left and right): the oldest queued frame's writes
    /// at their times. Returns whether a frame was played (false: the game is behind; the chips run on).
    pub fn render_tick(&mut self, out: &mut [[i16; 2]]) -> bool {
        assert_eq!(out.len(), TICK);
        while self.queue.len() > QUEUE_MAX {
            let f = self.queue.pop_front().unwrap();
            self.apply(&f);
            self.player.set(f.drive);
        }
        let frame = self.queue.pop_front();
        if let Some(f) = &frame {
            self.player.set(f.drive);
            self.air.set(&f.ambience);
        }
        for a in self.acc.iter_mut() {
            *a = [0.0; 2];
        }
        for a in self.amb.iter_mut() {
            *a = [0.0; 2];
        }
        self.air.render(&mut self.amb);
        for c in 0..self.chips.len() {
            let side = c / 4;
            let mut at = 0;
            let writes = frame.iter().flat_map(|f| f.writes.iter()).filter(|w| w.chip as usize == c);
            for w in writes {
                let s = sid_sample(w.line);
                if s > at {
                    self.chips[c].render(&mut self.buf[at..s]);
                    for (k, v) in self.buf[at..s].iter().enumerate() {
                        self.acc[at + k][side] += *v as f32;
                    }
                    at = s;
                }
                self.chips[c].write(w.reg, w.value);
            }
            if at < TICK {
                self.chips[c].render(&mut self.buf[at..]);
                for (k, v) in self.buf[at..].iter().enumerate() {
                    self.acc[at + k][side] += *v as f32;
                }
            }
        }
        for (k, o) in out.iter_mut().enumerate() {
            let [left, right] = self.player.sample();
            let mix = |sid: f32, rotor: f32, air: f32| soft_clip(sid * self.sid_gain + rotor * self.rotor_gain + air);
            *o = [mix(self.acc[k][0], left, self.amb[k][0]), mix(self.acc[k][1], right, self.amb[k][1])];
        }
        frame.is_some()
    }
}

#[cfg(feature = "std")]
/// Into 16 bits, rounding off peaks over 0.8 instead of clipping them.
fn soft_clip(x: f32) -> i16 {
    let a = x.abs();
    let y = if a <= 0.8 { a } else { 0.8 + 0.2 * ((a - 0.8) / 0.2).tanh() };
    (y.copysign(x) * 32767.0) as i16
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    #[test]
    fn raster_lines_keep_their_sample_offsets() {
        assert_eq!(sid_sample(0), 0);
        assert_eq!(sid_sample(1), 3);
        assert_eq!(sid_sample(131), 399);
        assert_eq!(sid_sample(262), 799);
        assert_eq!(sid_sample(u32::MAX), sid_sample(262));
    }

    /// A gated voice written into chip 0 only is heard in the left ear only, from the sample its line
    /// falls on.
    #[test]
    fn writes_land_in_their_ear_at_their_time() {
        let mut m = Mixer::new();
        let w = |line, reg, value| SidWrite { line, chip: 0, reg, value };
        // Set up (the volume write is a step the external filter settles), then gate half way through the
        // next tick.
        m.push(Frame { writes: vec![w(0, 24, 15), w(0, 1, 0x30), w(0, 5, 0x00), w(0, 6, 0xF0)], clock: 0, ..Default::default() });
        m.push(Frame { writes: vec![w(131, 4, 0x21)], clock: 1, ..Default::default() });
        let mut out = vec![[0i16; 2]; TICK];
        for _ in 0..2 {
            assert!(m.render_tick(&mut out));
        }
        let half = (131.0 * OUT_HZ as f64 / LINE_HZ) as usize;
        let before = out[200..half - 8].iter().map(|s| s[0].saturating_abs()).max().unwrap();
        let after = out[half + 40..].iter().map(|s| s[0].saturating_abs()).max().unwrap();
        let right = out.iter().map(|s| s[1].saturating_abs()).max().unwrap();
        assert!(before < 300 && after > 1000 && right < 64, "before {before}, after {after}, right {right}");
    }
}

//! (From IMPACT HD, `../impactpihd/crates/ihd-audio/src/chip.rs`, GPL-3.0-or-later, itself from Seven
//! Heavens of Shara's `shara-audio`.)
//!
//! One emulated SID (resid-rs, a port of reSID). The sampler is driven by output samples: asked for
//! `n` samples it clocks the chip exactly as far as those samples reach, so the result never depends on
//! how the mixer splits its blocks, and an idle chip simply stands still.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use resid::{ChipModel, Sid};
pub use resid::SamplingMethod;

/// The chips run at the NTSC clock (14.31818 MHz / 14), whose 60 Hz frame is the effects engine's tick.
pub const SID_CLOCK_HZ: u32 = 1_022_727;

/// The sampling method's name (resid-rs's enum has no `Debug`).
pub fn method_name(method: SamplingMethod) -> &'static str {
    match method {
        SamplingMethod::Fast => "fast",
        SamplingMethod::Interpolate => "interpolate",
        SamplingMethod::ResampleFast => "resample-fast",
        SamplingMethod::Resample => "resample",
    }
}

pub struct SidChip {
    sid: Sid,
}

impl SidChip {
    pub fn new(model: ChipModel, method: SamplingMethod, sample_rate: u32) -> SidChip {
        let mut sid = Sid::new(model);
        sid.set_sampling_parameters(method, SID_CLOCK_HZ, sample_rate);
        sid.enable_filter(true);
        sid.enable_external_filter(true);
        SidChip { sid }
    }

    pub fn write(&mut self, reg: u8, value: u8) { self.sid.write(reg, value); }

    /// Fills `out` with the next samples, clocking the chip exactly as far as they reach.
    pub fn render(&mut self, out: &mut [i16]) {
        let mut filled = 0;
        while filled < out.len() {
            // A cycle budget far beyond the buffer: the sampler stops when the buffer is full and
            // returns the cycles it did not need, which are never spent.
            let (written, _left) = self.sid.sample(1 << 30, &mut out[filled..], 1);
            if written == 0 {
                break;
            }
            filled += written;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone() -> SidChip {
        let mut chip = SidChip::new(ChipModel::Mos8580, SamplingMethod::Interpolate, 48_000);
        chip.write(24, 15); // volume
        chip.write(0, 0x00);
        chip.write(1, 0x20); // frequency
        chip.write(5, 0x00);
        chip.write(6, 0xf0); // sustain full
        chip.write(4, 0x11); // triangle, gate on
        chip
    }

    #[test]
    fn a_gated_voice_makes_sound() {
        let mut chip = tone();
        let mut out = vec![0i16; 48_000 / 4];
        chip.render(&mut out);
        let peak = out[2400..].iter().map(|v| v.saturating_abs()).max().unwrap();
        assert!(peak > 500, "the chip is audible: peak {peak}");
    }

    #[test]
    fn block_sizes_do_not_change_the_samples() {
        let mut whole = tone();
        let mut a = vec![0i16; 9600];
        whole.render(&mut a);
        let mut pieces = tone();
        let mut b = vec![0i16; 9600];
        let mut at = 0;
        for size in [1usize, 3, 100, 799, 800, 1234].iter().cycle() {
            if at >= b.len() {
                break;
            }
            let n = (*size).min(b.len() - at);
            pieces.render(&mut b[at..at + n]);
            at += n;
        }
        assert_eq!(a, b);
    }

    #[test]
    fn resampling_methods_all_run() {
        for method in [SamplingMethod::Fast, SamplingMethod::Interpolate, SamplingMethod::ResampleFast, SamplingMethod::Resample] {
            let mut chip = SidChip::new(ChipModel::Mos8580, method, 48_000);
            chip.write(24, 15);
            chip.write(1, 0x18);
            chip.write(6, 0xf0);
            chip.write(4, 0x21);
            let mut out = vec![0i16; 4800];
            chip.render(&mut out);
            assert!(out.iter().any(|&v| v != 0), "{} produced sound", method_name(method));
        }
    }
}

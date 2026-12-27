//! The frame's dither, which Chopper 2's colour shaders reproduce: every pixel written goes to six
//! bits a channel (held in the frame's eight) through a noise that changes each frame shown, so that a slow gradient
//! (the fog, the sky) has no bands. The noise is the FPGA GPU's (IcarusCE:
//! `../chopperfpga/gpu/model/plum_model.h`'s `plum_dither_seed` and `plum_dither`), which once took the
//! frame to five bits a channel: `dither_golden.txt` holds vectors written from that model
//! (`tools/dither_golden.c`), of which the seeds and the noise still hold. The frame of eight bits and
//! its dither were decided with the user on 2026-12-24. The shader (`shaders/dither.glsl`) is tested
//! against this.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// The noise is a hash in 22 bits.
const MASK: u32 = (1 << 22) - 1;
/// What each frame shown adds to the seed.
pub const STEP: u32 = 0x27_8DD1;

/// The seed of the frame drawn after `frames` have been shown.
pub fn seed(frames: u32) -> u32 {
    frames.wrapping_mul(STEP) & MASK
}

/// The noise at a pixel, 0..=15: a hash of its 11-bit x and y and the frame's seed (adds and exclusive
/// ors of shifted copies, modulo 2^22), its top four bits.
pub fn noise(x: u32, y: u32, seed: u32) -> u32 {
    let mut v = (y & 0x7FF) << 11 | (x & 0x7FF);
    v = v.wrapping_add(v << 10).wrapping_add(0x2C_1B3C).wrapping_add(seed) & MASK;
    v ^= v >> 7;
    v = v.wrapping_add(v << 3) & MASK;
    v ^= v >> 11;
    v = v.wrapping_add(v << 15) & MASK;
    v ^= v >> 5;
    v = v.wrapping_add(v << 9) & MASK;
    v >> 18
}

/// The dither's steps a channel: six bits' (the user's choice of 2026-12-24: eight bits' left no grain
/// to see, the FPGA GPU's five too much). The frame holds them as eight bits.
pub const STEPS: u32 = 63;
/// A whole step, in the levels the dither takes: sixteenths of a step.
pub const FINE: u32 = 16;
/// The level of white.
pub const WHITE: u32 = STEPS * FINE;

/// A channel (0 to 1) as the level the dither takes, 0..=[`WHITE`].
pub fn level(c: f32) -> u32 {
    (c.clamp(0.0, 1.0) * WHITE as f32 + 0.5) as u32
}

/// A step (0..=[`STEPS`]) as the frame's 8 bits: black 0, white 255.
pub fn expand(step: u32) -> u8 {
    (step << 2 | step >> 4) as u8
}

/// A level as a step, dithered by the pixel's `noise`: over the sixteen noises its mean is the level,
/// and a level that is a whole step stays as it is.
pub fn step(level: u32, noise: u32) -> u32 {
    ((level + noise) / FINE).min(STEPS)
}

/// A level as the frame's 8 bits, dithered by the pixel's `noise`.
pub fn quantise(level: u32, noise: u32) -> u8 {
    expand(step(level, noise))
}

/// A pixel as the frame holds it. One noise serves all three channels.
pub fn pixel(levels: [u32; 3], x: u32, y: u32, seed: u32) -> [u8; 3] {
    let n = noise(x, y, seed);
    levels.map(|l| quantise(l, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = include_str!("dither_golden.txt");

    /// Every line of the vectors written from the GPU's C model.
    #[test]
    fn the_reference_matches_the_gpu_model() {
        let mut seen = [0u32; 3];
        for line in GOLDEN.lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = line.split_whitespace().collect();
            let n = |i: usize| f[i].parse::<u32>().unwrap();
            match f[0] {
                "seed" => {
                    assert_eq!(seed(n(1)), u32::from_str_radix(f[2], 16).unwrap(), "{line}");
                    seen[0] += 1;
                }
                "field" => {
                    let s = seed(n(1));
                    let mut h = 2_166_136_261u32;
                    for y in 0..540 {
                        for x in 0..960 {
                            h = (h ^ noise(x, y, s)).wrapping_mul(16_777_619);
                        }
                    }
                    assert_eq!(h, u32::from_str_radix(f[2], 16).unwrap(), "{line}");
                    seen[1] += 1;
                }
                "noise" => {
                    assert_eq!(noise(n(2), n(3), seed(n(1))), n(4), "{line}");
                    seen[2] += 1;
                }
                // (What the model made of a colour on five bits: not this frame's.)
                "pack" | "plain" | "pixel" => {}
                other => panic!("unknown line {other}"),
            }
        }
        assert_eq!(seen, [6, 6, 54], "lines of each kind");
    }

    /// The noise is fair: over a frame each of the 16 values turns up about as often as the others, so a
    /// flat colour keeps its mean brightness.
    #[test]
    fn the_noise_is_even() {
        let mut count = [0u32; 16];
        for y in 0..540 {
            for x in 0..960 {
                count[noise(x, y, seed(7)) as usize] += 1;
            }
        }
        let mean = 960 * 540 / 16;
        for (n, c) in count.iter().enumerate() {
            assert!(c.abs_diff(mean) < mean / 20, "noise {n}: {c} of {mean}");
        }
    }

    /// Black stays black and white white, and a whole step stays as it is whatever the noise.
    #[test]
    fn whole_steps_stay() {
        for n in 0..16 {
            for c in 0..=STEPS {
                assert_eq!(step(c * FINE, n), c);
            }
        }
        assert_eq!((expand(0), expand(STEPS)), (0, 255));
        assert_eq!((level(0.0), level(1.0), level(2.0), level(-1.0)), (0, WHITE, WHITE, 0));
    }

    /// Between two steps the dither's mean is the level: no brightness is lost or made.
    #[test]
    fn the_mean_of_the_dither_is_the_level() {
        for l in 0..=WHITE {
            let sum: u32 = (0..16).map(|n| step(l, n)).sum();
            assert_eq!(sum, l, "level {l}");
        }
    }
}

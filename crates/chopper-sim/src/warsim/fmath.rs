//! The war's own trigonometry and random numbers.
//!
//! `f32::sin_cos` and `atan2` call the platform's maths library, and MSVC's and glibc's need not agree to
//! the last bit; the war must play out the same on a PC as on the board, so it uses these (plain adds and
//! multiplies, which IEEE arithmetic rounds the same everywhere). Accurate to about 1e-6 (sin, cos) and
//! 1e-5 (atan2), far finer than anything the war does with them.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// `x` brought into -π..π.
pub fn wrap(x: f32) -> f32 {
    let k = (x / TAU + 0.5).floor();
    x - k * TAU
}

fn sin_poly(x: f32) -> f32 {
    // |x| <= π/4: Taylor to x^9.
    let x2 = x * x;
    x * (1.0 + x2 * (-1.0 / 6.0 + x2 * (1.0 / 120.0 + x2 * (-1.0 / 5040.0 + x2 * (1.0 / 362_880.0)))))
}

fn cos_poly(x: f32) -> f32 {
    let x2 = x * x;
    1.0 + x2 * (-0.5 + x2 * (1.0 / 24.0 + x2 * (-1.0 / 720.0 + x2 * (1.0 / 40_320.0 + x2 * (-1.0 / 3_628_800.0)))))
}

/// (sin x, cos x).
pub fn sin_cos(x: f32) -> (f32, f32) {
    let x = wrap(x);
    // The quadrant about 0, π/2, π, -π/2, and the remainder within π/4 of it.
    let q = (x / FRAC_PI_2 + 0.5).floor();
    let r = x - q * FRAC_PI_2;
    let (s, c) = (sin_poly(r), cos_poly(r));
    match (q as i32).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// atan(t) for 0 <= t <= 1.
fn atan_unit(t: f32) -> f32 {
    // Reduce about tan(π/8) so the series converges fast: atan t = π/4 + atan((t - 1)/(t + 1)) above it.
    let (base, t) = if t > 0.414_213_57 { (FRAC_PI_4, (t - 1.0) / (t + 1.0)) } else { (0.0, t) };
    let t2 = t * t;
    base + t * (1.0 + t2 * (-1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (-1.0 / 7.0 + t2 * (1.0 / 9.0 + t2 * (-1.0 / 11.0))))))
}

/// The angle of (x, y) from +x towards +y, -π..π (as `f32::atan2(y, x)`).
pub fn atan2(y: f32, x: f32) -> f32 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let (ax, ay) = (x.abs(), y.abs());
    let a = if ay <= ax { atan_unit(ay / ax) } else { FRAC_PI_2 - atan_unit(ax / ay) };
    let a = if x < 0.0 { PI - a } else { a };
    if y < 0.0 { -a } else { a }
}

/// The simulation's heading of a step (du, dv): 0 along +v, increasing towards +u.
pub fn heading(du: f32, dv: f32) -> f32 {
    atan2(du, dv)
}

/// A step of `len` along heading `yaw` (as `heading`): (du, dv).
pub fn step(yaw: f32, len: f32) -> (f32, f32) {
    let (s, c) = sin_cos(yaw);
    (s * len, c * len)
}

/// Xorshift32: small, fast, the same everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rng(pub u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        // Never zero (xorshift's fixed point); spread nearby seeds apart.
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9) ^ 0x6A09_E667);
        if r.0 == 0 {
            r.0 = 0x6A09_E667;
        }
        r.next();
        r
    }
    pub fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// 0..n (n > 0).
    pub fn below(&mut self, n: u32) -> u32 {
        ((self.next() as u64 * n as u64) >> 32) as u32
    }
    /// 0..1.
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }
    /// True with probability p.
    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trig_matches_the_library() {
        for k in -4000..4000 {
            let x = k as f32 * 0.00731;
            let (s, c) = sin_cos(x);
            assert!((s - x.sin()).abs() < 2e-6 && (c - x.cos()).abs() < 2e-6, "{x}: {s} {c}");
        }
        for i in -40..=40 {
            for j in -40..=40 {
                let (y, x) = (i as f32 * 0.37, j as f32 * 0.29);
                assert!((atan2(y, x) - y.atan2(x)).abs() < 2e-5 || (i == 0 && j == 0), "{y},{x}");
            }
        }
    }

    #[test]
    fn heading_and_step_agree() {
        for k in 0..64 {
            let yaw = wrap(k as f32 * 0.1);
            let (du, dv) = step(yaw, 3.0);
            assert!((heading(du, dv) - yaw).abs() < 1e-4, "{yaw}");
        }
        // 0 is along +v (south), a quarter turn is +u (east).
        assert!(heading(0.0, 1.0).abs() < 1e-6);
        assert!((heading(1.0, 0.0) - FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn the_rng_is_fair_enough() {
        let mut r = Rng::new(1);
        let mut bins = [0u32; 10];
        for _ in 0..100_000 {
            bins[r.below(10) as usize] += 1;
        }
        assert!(bins.iter().all(|&b| (9_000..11_000).contains(&b)), "{bins:?}");
        assert_ne!(Rng::new(0).0, 0);
    }
}

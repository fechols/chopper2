//! f32 helpers for the simulation's motion (the port; the C64's was fixed point, `fixed`).
//!
//! Positions are texels (8 m): x along +u (east), z along +v (south), heights up. Headings are radians
//! in the C64's sense: 0 along +v, increasing towards +u (so a heading's direction is `(sin, cos)` in
//! (u, v)). The C64's binary angles (65536 a turn) convert with [`from_bin`] and [`to_bin`].
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

pub use core::f32::consts::{PI, TAU};

/// A binary angle (65536 a turn) in radians, in `[0, τ)`.
#[inline]
pub fn from_bin(a: u16) -> f32 {
    a as f32 * (TAU / 65536.0)
}

/// A signed binary angle (an attitude, ±32768) in radians.
#[inline]
pub fn from_bin_signed(a: i16) -> f32 {
    a as f32 * (TAU / 65536.0)
}

/// Radians as a binary angle (65536 a turn), rounded.
#[inline]
pub fn to_bin(a: f32) -> u16 {
    (a * (65536.0 / TAU)).round() as i64 as u16
}

/// A byte angle (256 a turn) in radians.
#[inline]
pub fn from_byte(a: u8) -> f32 {
    a as f32 * (TAU / 256.0)
}

/// Radians as a byte angle (256 a turn), rounded.
#[inline]
pub fn to_byte(a: f32) -> u8 {
    (a * (256.0 / TAU)).round() as i64 as u8
}

/// An angle in `(-π, π]`.
#[inline]
pub fn wrap(a: f32) -> f32 {
    let a = a.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

/// An angle in `[0, τ)`.
#[inline]
pub fn norm(a: f32) -> f32 {
    let a = a.rem_euclid(TAU);
    if a >= TAU { 0.0 } else { a }
}

/// The heading of the direction (`du`, `dv`): 0 along +v, increasing towards +u; in `[0, τ)`.
#[inline]
pub fn heading(du: f32, dv: f32) -> f32 {
    norm(du.atan2(dv))
}

/// The distance across (`du`, `dv`).
#[inline]
pub fn dist(du: f32, dv: f32) -> f32 {
    (du * du + dv * dv).sqrt()
}

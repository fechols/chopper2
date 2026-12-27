//! The vehicles listed near the player (`state::State::members`, listed by `combat::list` from what
//! `port::Game` puts in `state::State::near`): finding one by id, and the ground under a point. (The
//! C64's platoons were expanded into their vehicles here; the war's units are each their own now.)
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::hw::Hw;

/// The list's slots.
pub const SLOTS: u8 = crate::state::SLOTS as u8;

/// The listed vehicle with id `vid`, if it is listed.
#[inline(never)]
pub fn find<H: Hw + ?Sized>(hw: &mut H, vid: u16) -> Option<crate::state::Member> {
    let s = hw.state();
    s.members[..s.listed.min(SLOTS) as usize].iter().find(|e| e.vid == vid).copied()
}

/// The ground's height under (u, v) (texels): the heightmap's, or 0 with none installed.
#[inline(always)]
pub fn ground(u: f32, v: f32) -> f32 {
    #[cfg(feature = "host")]
    return crate::ground::texels(u, v);
    #[cfg(not(feature = "host"))]
    {
        let _ = (u, v);
        0.0
    }
}

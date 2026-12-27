//! The simulation's moving state as Rust structs (the port; the C64 kept it in RAM and REU bytes): the
//! vehicles listed near the player, the draw list, the projectiles, the effects playing, the wrecks'
//! smoke and the HUD's targets. [`Hw::state`](crate::hw::Hw::state) reaches it. The war itself is
//! `warsim` (docs/war.md); `port::Game` lists its units near the helicopter here each frame (`near`).
//!
//! Positions are texels (f32), headings radians (`math`: 0 along +v, increasing towards +u).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use alloc::vec::Vec;

/// A vehicle listed near the player: its id (a war unit's `warsim::entity::Vid`, the carrier group's
/// `deck::CARRIER_ID` and on, `deck::NOBODY` for the deck), as drawn (mesh, heading, position in texels
/// with `h` over sea level), and its distance (texels / 2, at most 255: the list's order).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Member {
    pub vid: u16,
    pub mesh: u8,
    pub yaw: f32,
    pub u: f32,
    pub v: f32,
    pub h: f32,
    pub d: u8,
}

/// Something to draw (`combat::OBJLIST`): a mesh in the vehicles' table, its heading and its position
/// (texels; `h` over sea level).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Object {
    pub mesh: u8,
    pub yaw: f32,
    pub u: f32,
    pub v: f32,
    pub h: f32,
}

/// A projectile in flight (`combat::PROJ`): kind (`actors::kind`, 0 free, `combat::LANDED`), ticks left,
/// position (texels), heading, climb (texels a tick), target (missiles).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Projectile {
    pub kind: u8,
    pub ttl: u8,
    pub u: f32,
    pub v: f32,
    pub h: f32,
    pub yaw: f32,
    pub climb: f32,
    pub target: u16,
}

/// An effect playing (`combat::FX`): effect + 1 (0 free), `combat::FAR` or 0, the tick it began, where
/// (texels; `h` over sea level).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fx {
    pub id: u8,
    pub far: u8,
    pub start: u16,
    pub u: f32,
    pub v: f32,
    pub h: f32,
}

/// A wreck near the player smoking (`combat::WRECKS`): where (texels; `h` over sea level), its age.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wreck {
    pub u: f32,
    pub v: f32,
    pub h: f32,
    pub age: u16,
}

/// A target the HUD marks (`hud::S_TARGETS`): position (texels; `h` the centre's height over sea level)
/// and the vehicle it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Target {
    pub u: f32,
    pub v: f32,
    pub h: f32,
    pub vid: u16,
}

pub const PROJ_MAX: usize = 6;
pub const FX_MAX: usize = 16;
pub const SLOTS: usize = 20;

#[derive(Clone, Debug)]
pub struct State {
    /// The vehicles near the player this frame (`combat::list`, from `near`): `members` slots in use, and
    /// `order`, the slots nearest first.
    pub members: [Member; SLOTS],
    pub listed: u8,
    pub order: [u8; SLOTS],
    /// The frame's objects to draw: the near units, then the projectiles.
    pub objlist: Vec<Object>,
    pub proj: [Projectile; PROJ_MAX],
    pub fx: [Fx; FX_MAX],
    pub wrecks: Vec<Wreck>,
    pub targets: Vec<Target>,
    /// The player's airspeed, texels a tick (the war's fire at it is worse when it is fast).
    pub player_speed: f32,
    /// What is near the player this frame (`port::Game`: the war's units and the carrier group), the war
    /// units' hit points by id, and the player's hits on them (for `port::Game` to pass on).
    pub near: Vec<Member>,
    pub war_hp: Vec<(u16, u16)>,
    pub war_hits: Vec<(u16, u8)>,
    /// Where else the helicopter is rearmed and repaired when landed (the allies' HQ and airfields).
    pub bases: Vec<(f32, f32)>,
    /// Sounds the radio asked for (`radio::cue` bits; `sfx` plays and clears them).
    pub cues: u8,
    /// The share of its range the missile's seeker keeps (`port::Game`, from the war's weather: less
    /// through rain and snow, none down through cloud).
    pub seeker_range: f32,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    pub fn new() -> Self {
        State {
            members: [Member::default(); SLOTS],
            listed: 0,
            order: [0; SLOTS],
            objlist: Vec::new(),
            proj: [Projectile::default(); PROJ_MAX],
            fx: [Fx::default(); FX_MAX],
            wrecks: Vec::new(),
            targets: Vec::new(),
            player_speed: 0.0,
            near: Vec::new(),
            war_hp: Vec::new(),
            war_hits: Vec::new(),
            bases: Vec::new(),
            cues: 0,
            seeker_range: 1.0,
        }
    }

    /// The listed vehicle `k`th nearest.
    #[inline(always)]
    pub fn nth(&self, k: u8) -> &Member {
        &self.members[self.order[k as usize] as usize]
    }
}

/// Texels in the C64's 1/16 texel (u16, wrapping), rounded.
#[inline]
pub fn sixteenths(x: f32) -> u16 {
    (x * 16.0).round() as i32 as u16
}

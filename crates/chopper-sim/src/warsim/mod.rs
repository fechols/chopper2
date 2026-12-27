//! The war, rebuilt for the port (docs/war.md): every vehicle and infantry squad its own entity with its
//! own plan, sites that matter (supply, ammunition, production, radar, the hospital), physical supply,
//! a commander per side, and a war that can be won. It replaced the C64's war (480 platoons fought by dice
//! in map sectors) at W5.
//!
//! Plain Rust, no dependencies, deterministic from its seed on every platform (`fmath`). Units are the
//! simulation's: texels, radians (0 along +v, increasing towards +u), 60 ticks a second.
//!
//! The ground as the war sees it (`terrain`), the ways across it (`nav`), who is near whom (`grid`), where
//! the sites and roads are (`Layout`, made by `chopper_world::layout`); the entities (`entity`, `kinds`),
//! their minds (`goap`, `brains`), groups (`group`), commanders (`commander`), sites (`site`), the start
//! (`setup`) and the war that steps them all (`war`).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
pub mod brains;
pub mod bridge;
pub mod commander;
pub mod doctrine;
pub mod economy;
pub mod entity;
pub mod fmath;
pub mod goap;
pub mod grid;
pub mod group;
pub mod kinds;
pub mod nav;
pub mod ops;
pub mod setup;
pub mod site;
pub mod terrain;
pub mod transport;
pub mod war;
pub mod weather;

pub use war::{Event, Map, Setup, War};
pub use weather::{Climate, Weather};

/// A place a site can stand (texels): a levelled pad's centre and half-size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub u: f32,
    pub v: f32,
    pub half: f32,
    /// By the sea: a port can stand here, ships can reach it.
    pub coastal: bool,
}

/// A road from slot `a` to slot `b` along `path` (texels).
#[derive(Clone, Debug, PartialEq)]
pub struct Road {
    pub a: usize,
    pub b: usize,
    pub path: Vec<(f32, f32)>,
}

/// Where the war is fought: its slots (the first is the allies' home) and the roads between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub slots: Vec<Slot>,
    pub roads: Vec<Road>,
}

impl Layout {
    /// The slots' centres.
    pub fn sites(&self) -> Vec<(f32, f32)> {
        self.slots.iter().map(|s| (s.u, s.v)).collect()
    }
    pub fn coastal(&self) -> Vec<bool> {
        self.slots.iter().map(|s| s.coastal).collect()
    }
}

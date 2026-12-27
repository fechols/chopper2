//! Chopper — a Super Huey tribute for the 64 MHz C64 Ultimate with a 16 MiB REU: a helicopter over a
//! 2048×2048-texel "mode 7" ground map (one REU DMA per bitmap byte, any altitude, pitch and roll) with
//! streamed flat-shaded 3D objects. The renderer comes from `../mode7` (itself from TALON HD). Without the
//! `host` feature the core is what the C64 build has. Without `std` (and with `nostd`) it is `no_std`
//! with `alloc`, for the Zeus console: `chopper_nostd` stands in.
#![cfg_attr(not(feature = "std"), no_std)]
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

extern crate alloc;

pub mod actors;
pub mod agent;
pub mod brain;
pub mod camera;
pub mod clouds;
pub mod cockpit;
pub mod combat;
pub mod deck;
pub mod effects;
pub mod fixed;
pub mod flight;
#[cfg(feature = "host")]
pub mod ground;
pub mod format;
pub mod geom;
pub mod hud;
pub mod hw;
pub mod layout;
pub mod math;
pub mod floor;
pub mod palette;
pub mod poly;
pub mod sprite;
pub mod squad;
pub mod state;
pub mod sfx;

#[cfg(feature = "host")]
pub mod effects_bake;
#[cfg(feature = "host")]
pub mod encode;
#[cfg(feature = "host")]
pub mod goap;
#[cfg(feature = "host")]
pub mod model;
#[cfg(feature = "host")]
pub mod mission;
pub mod port;
#[cfg(feature = "host")]
pub mod radio;
#[cfg(feature = "host")]
pub mod speech;
#[cfg(feature = "host")]
pub mod scene;
#[cfg(feature = "host")]
pub mod warsim;
#[cfg(feature = "host")]
pub mod world;

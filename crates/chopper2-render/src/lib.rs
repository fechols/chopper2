//! Chopper 2's renderer, forked from chopperfpga's `chopper-render`. This crate works out what to draw
//! (the camera, the terrain's leaves, the models lit face by face, the effects, the HUD's lines) as a
//! list of draws (`list`), and holds no graphics API calls: the Vulkan backend (`chopper2-gpu`) draws
//! the list.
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
pub mod camera;
pub mod probe;
pub mod clouds;
pub mod cockpit;
pub mod dither;
pub mod effects;
pub mod environment;
pub mod quality;
pub mod font;
pub mod glass;
pub mod hud;
pub mod letters;
pub use chopper_text as text;
pub mod list;
pub mod life;
pub mod objects;
pub mod own_shadow;
pub mod panel;
pub mod precip;
pub mod scene;
pub mod shadow;
pub mod surface;
pub mod terrain;
pub mod trails;
pub mod wire;
pub mod weather;

pub use camera::Camera;
pub use cockpit::Gauges;
pub use list::DrawList;
pub use objects::{Instance, Own};
pub use precip::Bolt;
pub use scene::{Contents, SceneRenderer};
pub use trails::{Mover, Tread};
pub use weather::Sky;

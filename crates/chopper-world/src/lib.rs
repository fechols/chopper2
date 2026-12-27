//! Chopper's world without any drawing: the island (forked from the C64 build), its heights, and the
//! terrain meshes and level-of-detail choice the renderer draws.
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
pub mod detail;
pub mod gltf_models;
pub mod heightfield;
pub mod island;
pub mod island_models;
pub mod layout;
pub mod math;
pub mod models;
pub mod par;
pub mod terrain;

pub use heightfield::Heightfield;
pub use island::Island;
pub use terrain::{DetailLeaf, Leaf, Lod, Look, Terrain};

/// Everything the world needs at start-up, timed.
pub struct World {
    pub island: Island,
    /// The ground that is drawn and flown over: the fine grid (8 m).
    pub heightfield: Heightfield,
    /// The war's ground: the coarse grid (16 m), whose points the fine grid has too. Its sun is not baked.
    pub war_field: Heightfield,
    pub terrain: Terrain,
    pub models: models::Models,
    /// The scenery on the ground (trees, buildings, pad markers), `models.scenery` by index.
    pub scenery: Vec<models::Placed>,
}

impl World {
    /// Generates the island from `seed` (the C64 build uses 1983), its heights and sun, and every terrain
    /// node. Prints how long each step took when `verbose`.
    pub fn build(seed: u32, look: Look, verbose: bool) -> Self {
        Self::build_from(island::generate(seed), look, verbose)
    }

    /// The same for the war's island: a pad at every site slot, roads routed over the ground
    /// (`island::generate_war`).
    pub fn build_war(seed: u32, look: Look, verbose: bool) -> Self {
        Self::build_from(island::generate_war(seed), look, verbose)
    }

    fn build_from(island: Island, look: Look, verbose: bool) -> Self {
        // (Timed where there is a clock.)
        #[cfg(feature = "std")]
        let t = std::time::Instant::now();
        #[cfg(feature = "std")]
        let now = || t.elapsed();
        #[cfg(not(feature = "std"))]
        let now = || core::time::Duration::ZERO;
        let t_island = core::time::Duration::ZERO;
        let mut heightfield = Heightfield::build_fine(&island);
        let war_field = Heightfield::build(&island);
        let t_heights = now();
        heightfield.bake_sun(look.sun);
        let t_sun = now();
        let terrain = Terrain::build(&heightfield, look);
        let t_terrain = now();
        let models = models::Models::build();
        let scenery = models::place_scenery(&island, |x, z| heightfield.surface(x, z));
        #[cfg(not(feature = "std"))]
        let _ = (verbose, t_island, t_heights, t_sun, t_terrain);
        #[cfg(feature = "std")]
        if verbose {
            println!(
                "world: heights {:.0} ms, sun {:.0} ms, terrain {:.0} ms ({} nodes, {:.0} MB); {} pieces of scenery",
                (t_heights - t_island).as_secs_f64() * 1e3,
                (t_sun - t_heights).as_secs_f64() * 1e3,
                (t_terrain - t_sun).as_secs_f64() * 1e3,
                terrain.nodes.len(),
                terrain.bytes() as f64 / 1e6,
                scenery.len()
            );
        }
        Self { island, heightfield, war_field, terrain, models, scenery }
    }
}

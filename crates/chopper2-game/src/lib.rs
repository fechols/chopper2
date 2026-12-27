//! Gameplay, cockpit and island simulation for Chopper 2.
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

pub mod controls;
pub mod dashboard;
pub mod life;
pub mod play;
pub mod show;
pub mod war;
pub mod weather;

use chopper_world::island::{Class, Island, TEXEL_M};
use chopper_world::math::Vec3;
use chopper2_render::Camera;

/// Fixed-map data that can be computed on the build machine. Dynamic
/// simulation state, weather and the opening battle still start in-game.
pub struct Prepared {
    pub ground: Vec<u16>,
    pub reu: Vec<u8>,
    pub nav: chopper::warsim::nav::Nav,
}

/// 2 cm vertical increments for the helicopter's 4 m ground grid.
pub const GROUND_Q: f32 = 50.0;

fn boot(world: &chopper_world::World, prepared: Option<Prepared>) -> (chopper::port::Game, Option<chopper::warsim::nav::Nav>) {
    use chopper::port::Game;
    let hf = &world.heightfield;
    let install = |ground| {
        chopper::ground::install_quantized(ground, GROUND_Q, 2 * hf.cells + 1, chopper_world::detail::CELL_M, TEXEL_M);
    };
    if let Some(p) = prepared {
        assert!(hf.detail);
        if !chopper::ground::installed() { install(p.ground); }
        return (Game::from_image(p.reu), Some(p.nav));
    }
    if hf.detail {
        install(hf.detail_grid(GROUND_Q));
    } else {
        chopper::ground::install(&hf.height, hf.grid, hf.cell_m, TEXEL_M);
    }
    (Game::new(&c64_world(&world.island)), None)
}

/// The simulation's world (the C64 game's: texels, elevation, pads) of the port's island.
pub fn c64_world(island: &Island) -> chopper::world::World {
    use chopper::world::texel;
    let texels = island
        .class
        .iter()
        .map(|c| match c {
            Class::Water => texel::WATER,
            Class::Shallow => texel::SHALLOW,
            Class::Sand => texel::SAND,
            Class::Grass => texel::GRASS,
            Class::Meadow => texel::MEADOW,
            Class::Forest => texel::FOREST,
            Class::FieldA => texel::FIELD_A,
            Class::FieldB => texel::FIELD_B,
            Class::Rock | Class::Snow | Class::Alpine => texel::ROCK,
            Class::Scree => texel::SCREE,
            Class::Road => texel::ROAD,
            Class::Pad => texel::PAD,
            Class::PadMark => texel::PAD_MARK,
        })
        .collect();
    let pads = island.pads.iter().map(|p| chopper::world::Pad { u: p.u, v: p.v, half: p.half }).collect();
    chopper::world::World { texels, elevation: island.elevation.clone(), pads }
}

/// The pilot's view: the helicopter's place and attitude, the rest `base`'s.
pub fn camera(a: &chopper::agent::Agent, base: Camera) -> Camera {
    Camera { eye: Vec3::new(a.u, a.h, a.v) * TEXEL_M, yaw: core::f32::consts::PI - a.yaw, pitch: a.pitch, roll: -a.roll, ..base }
}

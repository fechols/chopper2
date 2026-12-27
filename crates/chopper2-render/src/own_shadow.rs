//! The player's helicopter's own sharp shadow (forked from chopperfpga's `chopper-render`).
//!
//! The world shadow rect's texels are coarse: the helicopter comes out a blob and its blades a dotted
//! line. So it casts into a small rect of its own instead (`ShadowMap::own`), and the terrain under it is
//! drawn a second time as a receiver of that rect: the terrain's patches the own box covers, from where
//! the GPU keeps them, over the same pixels and only inside the rect (`Kind::GroundOwn`;
//! `TerrainRenderer::draw_own`). Lit pixels come out as they were;
//! shadowed ones take the class's shadowed colour, as world receivers do, so nothing darkens twice
//! (ground in a hill's baked shadow already has that colour). No blending.
//!
//! Scenery and units near the patch cast into the own rect too, so their shadows on the patch (which the
//! second drawing hides) come back, sharper.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::Heightfield;
use chopper_world::math::Vec3;

use crate::objects::Own;

/// Half the own box's side, metres: the helicopter from nose to tail rotor and across the rotor, at any
/// attitude, from its middle.
pub const HALF: f32 = 11.0;
/// The own shadow is drawn sharp only when its ground is nearer than this, metres (further, a screen
/// pixel covers about a world texel anyway).
pub const RANGE: f32 = 700.0;
/// The helicopter's middle in its model's space (between nose and tail rotor, at mid-height).
const MIDDLE: Vec3 = Vec3 { x: 0.0, y: 2.8, z: -2.4 };
/// Where the helicopter's middle is, and where its shadow falls: marching from it away from the sun over
/// the heightfield. `None` when that does not reach the ground within `RANGE` of the eye.
pub fn ground(own: &Own, sun: Vec3, hf: &Heightfield, eye: Vec3) -> Option<(Vec3, Vec3)> {
    let middle = own.to_world.transform_point(MIDDLE);
    let step = 4.0;
    let mut p = middle;
    for _ in 0..400 {
        let next = p - sun * step;
        if next.y <= hf.surface(next.x, next.z) {
            return ((next - eye).length() < RANGE).then_some((middle, next));
        }
        p = next;
    }
    None
}

/// What the patch drew (`TerrainRenderer::draw_own` draws it: the terrain's own vertices, where the GPU
/// keeps them, over themselves inside the own rect).
#[derive(Default)]
pub struct OwnShadow {
    /// Triangles drawn last frame.
    pub triangles: usize,
}

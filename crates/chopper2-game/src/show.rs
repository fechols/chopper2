//! What the game shows, from the simulation's state: its objects as the renderer's instances, the
//! rotor's turning. The same on every platform.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use chopper::port::Object;
use chopper_world::island::TEXEL_M;
use chopper_world::math::{Mat4, Vec3};
use chopper_world::models::{Model, Models};
use chopper2_render::{Camera, Instance};

pub fn model_of(models: &Models, mesh: u8) -> Option<&Model> {
    use chopper::actors::{DECK, kind};
    let (n, m) = (kind::COUNT, mesh);
    if m < 2 * n {
        Some(&models.unit[(m / 2) as usize][(m % 2) as usize])
    } else if m < 3 * n {
        Some(&models.wreck[(m - 2 * n) as usize])
    } else if m == DECK {
        Some(&models.deck)
    } else if (chopper::actors::SQUAD..chopper::actors::SQUAD + 2).contains(&m) {
        Some(&models.squad[(m - chopper::actors::SQUAD) as usize])
    } else if (chopper::actors::FLAG..chopper::actors::FLAG + 3).contains(&m) {
        Some(&models.flag[(m - chopper::actors::FLAG) as usize])
    } else {
        None
    }
}

/// Simulation units (texels) to metres in the port's axes. The simulation's yaw (radians) is 0 along +v
/// (south here) and increases towards +u (east): the mirror of a compass heading in these axes.
pub fn metres(x: f32) -> f32 {
    x * TEXEL_M
}

pub fn instance<'a>(models: &'a Models, o: &Object, rotor: f32) -> Option<Instance<'a>> {
    let model = model_of(models, o.mesh)?;
    // A live unit's simple model, for distance and shadows (wrecks and the deck have one model).
    let (n, m) = (chopper::actors::kind::COUNT, o.mesh);
    let squad = chopper::actors::SQUAD;
    let far = if m < 2 * n {
        Some(&models.unit_far[(m / 2) as usize][(m % 2) as usize])
    } else if (squad..squad + 2).contains(&m) {
        Some(&models.squad_far[(m - squad) as usize])
    } else {
        None
    };
    // The models face +z (the C64's +v); the renderer turns them by -yaw, so the simulation's yaw y is
    // the renderer's -y. Units are at speed whenever they are about: their rotors are always their blur.
    Some(Instance { model, far, pos: Vec3::new(metres(o.u), metres(o.h), metres(o.v)), yaw: -o.yaw, rotor, blur: true, foe: (m < 2 * n).then_some(m % 2 == 0).or((squad..squad + 2).contains(&m).then_some(m == squad)) })
}

/// `unit` as it sits in the drawn ground. Units stand on the ground under their middle (`war::objects`),
/// and a bunker is 20 m across and does not move: on a slope its downhill side hung in the air. It is
/// dug in to the lowest ground under its walls, by no more than leaves its roof and gun slits out.
pub fn grounded<'a>(h: &chopper_world::Heightfield, o: &Object, mut unit: Instance<'a>) -> Instance<'a> {
    use chopper::actors::kind;
    if o.mesh < 2 * kind::COUNT && o.mesh / 2 == kind::BUNKER {
        let r = unit.model.tris.iter().flatten().fold(0.0_f32, |r, p| r.max(p.x.abs()).max(p.z.abs()));
        let (x, z) = (unit.pos.x, unit.pos.z);
        let mut low = unit.pos.y;
        for k in 0..8 {
            let a = k as f32 * core::f32::consts::FRAC_PI_4;
            low = low.min(h.surface(x + r * a.cos(), z + r * a.sin()));
        }
        unit.pos.y = low.max(unit.pos.y - 5.0);
    }
    unit
}

/// The rotor's speed when up to speed, turns a second. A UH-1's turns about 5.4 times a second, but at 60
/// frames a second a two-bladed rotor turning 5 times seems to stand still (30 degrees a frame, six
/// positions), so a little less.
pub const ROTOR_RATE: f64 = 4.4;

/// Turns during the run-up, then at nominal speed. The dashboard integrates actual RPM in flight.
pub fn rotor_turns(t: u32) -> f64 {
    ROTOR_RATE * chopper_audio::turbine::run_up(t as f64 / 60.0).full_speed_seconds
}

/// The rotor's speed at tick `t`, as a fraction of full speed (the spool-up `rotor_turns` follows).
pub fn rotor_speed(t: u32) -> f64 {
    chopper_audio::turbine::run_up(t as f64 / 60.0).rotor
}

/// The rotor is drawn as its blur from this fraction of full speed on.
pub const BLUR_FROM: f64 = 0.6;

/// A rotor angle, radians, from turns.
pub fn rotor_angle(turns: f64) -> f32 {
    (turns.fract() * core::f64::consts::TAU) as f32
}

/// Vertical field of view that includes the bottom row of instruments and switches.
pub const COCKPIT_FOV: f32 = 60f32.to_radians();
/// The eye's height over the skids (`agent::EYE`, texels), metres.
pub const EYE_M: f32 = chopper::agent::EYE * TEXEL_M;
/// The pilot's seat, the left one, this far from the middle of the cabin, metres.
pub const SEAT_X: f32 = 0.6;

/// The player's helicopter's placement for the eye `cam`: the model rides with the eye, so it banks and
/// pitches as the cockpit does. (The eye in the model's space: y up, the nose towards +z, the left +x.)
pub fn own_placement(cam: &Camera) -> Mat4 {
    cam.to_world() * Mat4::rotation_y(core::f32::consts::PI) * Mat4::translation(-SEAT_X, -EYE_M, -2.2)
}

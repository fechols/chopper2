//! The helicopter's airframe (the port): what flies the pilot's targets.
//!
//! The pilot (the autopilot's trees, the copilot, the arcade stick: `agent`) still sets the C64's
//! targets each tick: a bank, a pitch attitude (which sets the speed) and a climb rate. The C64 made its
//! attitude, speed and height those targets through a lag; here they are a body's:
//!
//! - **Attitude**: the C64's lagged, rate-limited targets are the rotor disc's command, which the
//!   airframe follows as a damped spring (roll ωn 6 rad/s, pitch 4, ζ 0.7: the stick answers as on the C64): a little overshoot, and
//!   disturbances (turbulence, gusts) rock it before the loop takes them out.
//! - **Translation**: the ground velocity is a state. It follows the heading's speed with inertia, so
//!   it lags the nose through a turn (a little skid outward), and the air's motion pushes it: turbulence,
//!   gusts and a little of the mean wind (the pilot holds the course against the rest; the disc leans
//!   into it).
//! - **Height**: the collective holds a height the pilot's climb rate moves (a damped spring, ωn 3
//!   rad/s), so the air bobs it about that height and the loop brings it back. Near the ground the rotor's
//!   cushion slows a descent and its wash bobs it; through translational lift (the gauge's 16-24 kt) it
//!   shudders, and balloons accelerating through it (sinking slowing through it); a flare balloons.
//! - **Never a perfect bank**: the loaded disc wanders a little all the time (air of uneven density, the
//!   rotor's own unsteadiness), more the harder it banks and the rougher the air: a held 30° bank rides
//!   between about 29° and 31°, never exactly on it.
//! - **The air** ([`Air`], per game): a mean wind wandering slowly in strength and direction, weaker
//!   near the ground; turbulence (first-order filtered noise, Dryden-like) stronger low, over rough
//!   ground and in a ridge's lee; air rising up the windward slopes and sinking down the lee; gusts (1 −
//!   cos) now and then. All seeded: a game's weather is the same each run. Under a thunderstorm
//!   (`Air::storm`, from the war's weather where the helicopter is) all of it is rougher, more of the
//!   wind is drift, and the cell's draughts and microbursts lift and drop it: a rough ride, which near
//!   the ground lets go.
//!
//! The game's world is scaled (the cruise, 0.5 texel a tick, reads 80 kt but is 240 m/s), so the turn
//! stays the game's (yaw rate ∝ bank: g·tanφ/V would be 20 times slower) and the air's speeds are in the
//! gauge's terms. Physically shaped, not physically scaled.
//!
//! Units: texels and ticks (60 a second); angles radians.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use crate::agent::Agent;
use crate::math::{PI, TAU};

/// The weather: the mean wind's strength (0 calm .. 1 a strong, gusty day), where it blows from
/// (radians, the simulation's heading convention), and how much of a thunderstorm stands over the
/// helicopter (0 none .. 1 the middle of a cell: rougher air, draughts, more of the wind's drift).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub strength: f32,
    pub from: f32,
    pub storm: f32,
}

impl Air {
    pub const CALM: Air = Air { strength: 0.0, from: 0.0, storm: 0.0 };
    /// The game's default: a light south-westerly (a compass bearing of 225°: the simulation's π − 225°).
    pub const LIGHT: Air = Air { strength: 0.25, from: -0.25 * PI, storm: 0.0 };

    /// A wind of `strength` from `from`, no storm in it.
    pub const fn wind(strength: f32, from: f32) -> Air {
        Air { strength, from, storm: 0.0 }
    }
}

impl Default for Air {
    fn default() -> Self {
        Self::CALM
    }
}

/// A gust: ticks into it, its length, and its peak push (u, v, h texels a tick; roll radians).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gust {
    pub at: u16,
    pub len: u16,
    pub push: [f32; 4],
}

// Weather and rotor noise are sampled once per world tick. Both
// control samples see the same air, even when the stick reverses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forces {
    pub push: [f32; 3],
    pub kick: [f32; 3],
    pub lift: f32,
    pub wash: f32,
}

/// The airframe's state beside the agent's position and attitude.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    /// A cartridge solver supplies measured velocities during takeoff and contact.
    pub solved: bool,
    /// The weather.
    pub air: Air,
    /// Ground velocity (u, v) and vertical speed, texels a tick.
    pub vel: [f32; 3],
    /// Roll and pitch rates (radians a tick), and the attitude commanded (the C64's lagged targets).
    pub rate: [f32; 2],
    pub cmd: [f32; 2],
    /// The height the collective holds (texels over sea level).
    pub hold: f32,
    /// The mean wind's slow wander: direction (radians) and strength (a fraction).
    pub wander: [f32; 2],
    /// Turbulence: velocity (u, v, h: texels a tick), then roll, pitch, yaw (radians).
    pub turb: [f32; 6],
    /// The loaded disc's wander (roll, pitch radians): never a perfect bank.
    pub wobble: [f32; 2],
    pub gust: Gust,
    pub rng: u32,
    /// Translational lift last tick (0 below it, 1 through it).
    pub etl: f32,
    /// The rotor's vibration, for the view only (roll, pitch radians), and its phase.
    pub shake: [f32; 2],
    pub phase: f32,
    /// The wind where it is now (u, v, h; texels a tick).
    pub wind: [f32; 3],
    /// A storm cell's draught (texels a tick, up positive): its slow rise and sink.
    pub draft: f32,
    pub(crate) half: Option<Forces>,
}

impl Body {
    /// A fresh airframe in the same weather (its random state carried on).
    pub fn reset(&self) -> Self {
        Body { air: self.air, rng: self.rng, wander: self.wander, ..Body::default() }
    }

    /// The weather `air`, seeded with `seed`.
    pub fn with_air(air: Air, seed: u32) -> Self {
        Body { air, rng: seed | 1, ..Body::default() }
    }

    fn uniform(&mut self) -> f32 {
        let mut x = if self.rng == 0 { 0x9E37_79B9 } else { self.rng };
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// About N(0, 1): the sum of four uniforms, centred and scaled.
    fn normal(&mut self) -> f32 {
        let s = self.uniform() + self.uniform() + self.uniform() + self.uniform();
        (s - 2.0) * 1.732
    }

    /// On the floor at `floor` (the ground or the deck, eye height): no sinking into it, and the
    /// collective's height not far under it.
    pub fn floor(&mut self, floor: f32) {
        self.vel[2] = self.vel[2].max(0.0);
        self.hold = self.hold.max(floor - HOLD_UNDER);
    }
}

/// The attitude's spring: natural frequencies (radians a tick) and damping.
const ROLL_W: f32 = 6.0 / 60.0;
const PITCH_W: f32 = 4.0 / 60.0;
const ZETA: f32 = 0.7;
/// The C64's lag and rate limits on the commanded attitude (radians a tick: about 21°/s roll, 11°/s
/// pitch, after a 1/8 lag).
pub const ROLL_RATE: f32 = 64.0 / 65536.0 * TAU;
pub const PITCH_RATE: f32 = 32.0 / 65536.0 * TAU;
/// Yaw rate = bank / TURN (the C64's `>> 6`: 30° of bank about 28°/s).
pub const TURN: f32 = 64.0;
/// The speed a pitch settles at (texels a tick per radian nose down: −11° cruises at 0.5), and how fast
/// (ticks).
pub const SPEED_PER_PITCH: f32 = 16.0 / TAU;
const SPEED_LAG: f32 = 32.0;
/// The ground velocity's lag behind the heading's speed and the air's push (ticks).
const VEL_LAG: f32 = 10.0;
/// The collective's spring (radians a tick) and damping; how far under the floor its height may go (so a
/// descent onto it lands).
const HEIGHT_W: f32 = 3.0 / 60.0;
const HEIGHT_ZETA: f32 = 0.8;
const HOLD_UNDER: f32 = 1.0;
/// The mean wind at full strength (texels a tick: 0.12 reads about 19 kt), and the share of it the pilot
/// does not hold against (the drift and crab).
const WIND_MAX: f32 = 0.12;
const DRIFT: f32 = 0.08;
/// Turbulence at full strength: velocity (texels a tick) and attitude (radians), and their correlation
/// times (ticks).
const TURB_V: f32 = 0.012;
const TURB_A: f32 = 0.02;
const TURB_LV: f32 = 40.0;
const TURB_LA: f32 = 20.0;
/// The hover's own wobble, calm or not (velocity, attitude).
const HOVER_V: f32 = 0.0008;
const HOVER_A: f32 = 0.0015;
/// The disc's wander (radians: calm, level; more with the bank and the air) and its correlation time
/// (ticks).
const WOBBLE: f32 = 0.008;
const WOBBLE_L: f32 = 25.0;
/// A gust at full strength: how often (a tick's chance) and how hard (texels a tick).
const GUST_CHANCE: f32 = 1.0 / 360.0;
const GUST_PUSH: f32 = 0.035;
/// In the middle of a storm cell (`Air::storm` 1; nothing of this at 0). A rough ride, never a crash:
/// - turbulence this many times stronger again, gusts this many times more often and harder;
/// - the share of the mean wind the pilot cannot hold against (in place of `DRIFT`);
/// - the cell's draught: its strength (texels a tick) and correlation time (ticks);
/// - a gust in this many is a microburst: a sink this many times the gust's push, and longer;
/// - what sinks (draught, microburst) fades out between these heights over the ground (texels), as a
///   downdraught turns to outflow there: a storm alone puts nobody into the ground;
/// - the airframe's shake in the view (radians).
/// (About half of what they were: the user found the storm's ride too wild.)
const STORM_TURB: f32 = 0.6;
const STORM_GUSTS: f32 = 1.5;
const STORM_GUST_PUSH: f32 = 0.4;
const STORM_DRIFT: f32 = 0.22;
const STORM_DRAFT: f32 = 0.05;
const STORM_DRAFT_L: f32 = 240.0;
const STORM_BURST: f32 = 0.2;
const STORM_BURST_SINK: f32 = 2.0;
const STORM_FLOOR: [f32; 2] = [2.0, 8.0];
const STORM_SHAKE: f32 = 0.002;
/// Translational lift's band (texels a tick: the gauge's 13-26 kt) and the lift it brings (texels a
/// tick, all told).
const ETL_LO: f32 = 0.08;
const ETL_HI: f32 = 0.16;
const ETL_LIFT: f32 = 0.05;
/// The rotor's cushion: within this height over the ground (texels, a rotor's diameter and a half), a
/// descent slows by up to this much a tick.
const CUSHION: f32 = 1.5;
const CUSHION_DAMP: f32 = 0.08;
/// The flare's lift (texels a tick², per radian nose up per texel a tick).
const FLARE_LIFT: f32 = 0.02;
/// The rotor's vibration in the view (radians): always, through translational lift, in a gust.
const SHAKE: f32 = 0.0009;
const SHAKE_ETL: f32 = 0.006;
const SHAKE_GUST: f32 = 0.08;
/// Rotor turns a second (the 2-bladed rotor's beat is twice that).
const ROTOR_HZ: f32 = 5.4;

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The ground's height (texels).
fn ground(u: f32, v: f32) -> f32 {
    crate::squad::ground(u, v)
}

/// One tick of the airframe flying the pilot's targets: `bank`, `pitch` (radians) and the collective's
/// climb rate (texels a tick; `agent.climb`, eased already). On the ground (`agent.grounded`), pinned:
/// only the attitude follows and the speed decays.
pub fn fly(a: &mut Agent, bank: f32, pitch: f32) {
    integrate(a, bank, pitch, 1.0);
}

/// Velocities and spring coefficients are in 60 Hz units. For manual
/// flight integrate twice, with independent commands half a tick apart.
/// Shared control filters and air. The two half samples use the same gust,
/// wind, lift and rotor noise, whichever solver moves the aircraft.
pub(crate) fn prepare(a: &mut Agent, bank: f32, pitch: f32, dt: f32) -> Forces {
    let b = &mut a.body;
    let flying = a.grounded == 0;
    // The commanded attitude: the C64's lag and rate limit.
    b.cmd[0] += dt * ((bank - b.cmd[0]) / 8.0).clamp(-ROLL_RATE, ROLL_RATE);
    b.cmd[1] += dt * ((pitch - b.cmd[1]) / 8.0).clamp(-PITCH_RATE, PITCH_RATE);
    let ground_here = ground(a.u, a.v);
    let agl = (a.h - crate::agent::EYE - ground_here).max(0.0);
    let (hs, hc) = a.yaw.sin_cos();
    // The air.
    let (s, storm) = (b.air.strength, b.air.storm.clamp(0.0, 1.0));
    let mut push = [0.0f32; 3];
    let (mut kick_roll, mut kick_pitch, mut kick_yaw, mut lift) = (0.0, 0.0, 0.0, 0.0);
    let hover = 1.0 - smoothstep(ETL_LO, ETL_HI, a.speed);
    let previous = b.half.take();
    if let Some(f) = previous {
        push = f.push;
        [kick_roll, kick_pitch, kick_yaw] = f.kick;
        lift = f.lift;
    } else if flying {
        // The mean wind's slow wander (minutes).
        for k in 0..2 {
            let n = b.normal();
            b.wander[k] += -b.wander[k] / 3600.0 + [0.3, 0.25][k] * (2.0 / 3600.0f32).sqrt() * n;
        }
        let profile = (((agl + 0.2) / 0.2).ln() / (40.0f32 / 0.2).ln()).clamp(0.35, 1.15);
        let speed = s * WIND_MAX * (1.0 + b.wander[1]).max(0.0) * profile;
        let from = b.air.from + b.wander[0];
        let wind = [-speed * from.sin(), -speed * from.cos()];
        // The ground's slope here (over 4 texels) and its roughness.
        let (gu, gv) = ((ground(a.u + 2.0, a.v) - ground(a.u - 2.0, a.v)) / 4.0, (ground(a.u, a.v + 2.0) - ground(a.u, a.v - 2.0)) / 4.0);
        let rough = ((gu * gu + gv * gv).sqrt() * 2.0).min(2.0);
        // Up the windward slope, down the lee, fading with height; the lee is rougher.
        let up = (wind[0] * gu + wind[1] * gv) * (-agl / 20.0).exp();
        let lee = if up < 0.0 { 1.5 } else { 1.0 };
        let low = (-agl / 12.0).exp();
        // (A storm's factors are all exactly 1 with no storm, and it draws nothing then.)
        let cell = 1.0 + STORM_TURB * storm;
        let sv = s * TURB_V * (0.4 + 0.6 * low + 0.5 * rough * lee) * cell + HOVER_V * hover;
        let sa = s * TURB_A * (0.5 + 0.5 * low + 0.5 * rough * lee) * cell + HOVER_A * hover;
        for k in 0..6 {
            let (l, sig) = if k < 3 { (TURB_LV, sv) } else { (TURB_LA, if k == 5 { sa * 0.15 } else { sa }) };
            let n = b.normal();
            b.turb[k] += -b.turb[k] / l + sig * (2.0 / l).sqrt() * n;
        }
        // A gust now and then.
        if b.gust.len == 0 && s > 0.0 && b.uniform() < s * GUST_CHANCE * (1.0 + STORM_GUSTS * storm) {
            let mut len = 60 + (b.uniform() * 90.0) as u16;
            let amp = s * GUST_PUSH * (0.5 + 0.5 * b.uniform()) * (1.0 + STORM_GUST_PUSH * storm);
            let dir = from + PI + (b.uniform() - 0.5) * 1.4;
            let mut up = (b.uniform() - 0.5) * 0.6 * amp;
            let roll = (b.uniform() - 0.5) * 2.0 * amp;
            // A microburst: the cell's air coming down, and out along the ground.
            if storm > 0.0 && b.uniform() < STORM_BURST * storm {
                (len, up) = (len * 2, -STORM_BURST_SINK * amp);
            }
            b.gust = Gust { at: 0, len, push: [amp * dir.sin(), amp * dir.cos(), up, roll] };
        }
        let mut gust = [0.0f32; 4];
        if b.gust.len > 0 {
            let f = 0.5 - 0.5 * (TAU * b.gust.at as f32 / b.gust.len as f32).cos();
            for k in 0..4 {
                gust[k] = b.gust.push[k] * f;
            }
            b.gust.at += 1;
            if b.gust.at >= b.gust.len {
                b.gust = Gust::default();
            }
        }
        // The cell's draught, rising and sinking over seconds (dying away outside the cell).
        if storm > 0.0 {
            let n = b.normal();
            b.draft += -b.draft / STORM_DRAFT_L + storm * STORM_DRAFT * (2.0 / STORM_DRAFT_L).sqrt() * n;
        } else if b.draft != 0.0 {
            b.draft -= b.draft / STORM_DRAFT_L;
        }
        // What sinks in a storm is gone near the ground.
        let floor = smoothstep(STORM_FLOOR[0], STORM_FLOOR[1], agl);
        if storm > 0.0 && gust[2] < 0.0 {
            gust[2] *= floor;
        }
        let draft = if b.draft < 0.0 { b.draft * floor } else { b.draft };
        // The pilot holds the course against most of the mean wind: less of it in a storm.
        let drift = DRIFT + (STORM_DRIFT - DRIFT) * storm;
        push = [b.turb[0] + gust[0] + drift * wind[0], b.turb[1] + gust[1] + drift * wind[1], b.turb[2] + gust[2] + up + draft];
        b.wind = [wind[0] + b.turb[0] + gust[0], wind[1] + b.turb[1] + gust[1], b.turb[2] + gust[2] + up + draft];
        // The air rocks the disc: turbulence, a gust's roll, and the gust's push across the heading.
        let across = gust[0] * hc - gust[1] * hs;
        kick_roll = b.turb[3] + gust[3] + across * 2.0;
        kick_pitch = b.turb[4] - (gust[0] * hs + gust[1] * hc) * 1.5;
        kick_yaw = b.turb[5];
        // Never a perfect bank: the loaded disc's wander, harder banked and in rougher air.
        let load = (a.roll.abs() / (30.0 * PI / 180.0)).min(1.5);
        let sw = WOBBLE * (0.35 + load) * (1.0 + 2.0 * s);
        for k in 0..2 {
            let n = b.normal();
            let sig = if k == 0 { sw } else { 0.4 * sw };
            b.wobble[k] += -b.wobble[k] / WOBBLE_L + sig * (2.0 / WOBBLE_L).sqrt() * n;
        }
        kick_roll += b.wobble[0];
        kick_pitch += b.wobble[1];
        // Translational lift: a balloon accelerating through it, a sink slowing through it.
        let etl = smoothstep(ETL_LO, ETL_HI, a.speed);
        lift += (etl - b.etl) * ETL_LIFT;
        b.etl = etl;
        // The flare.
        lift += a.pitch.max(0.0) * a.speed * FLARE_LIFT;
    } else {
        b.etl = smoothstep(ETL_LO, ETL_HI, a.speed);
        b.wind = [0.0; 3];
    }
    let wash = previous.map_or_else(|| if flying { b.normal() } else { 0.0 }, |f| f.wash);
    if dt == 0.5 && previous.is_none() {
        b.half = Some(Forces { push, kick: [kick_roll, kick_pitch, kick_yaw], lift, wash });
    }
    Forces { push, kick: [kick_roll, kick_pitch, kick_yaw], lift, wash }
}

pub(crate) fn integrate(a: &mut Agent, bank: f32, pitch: f32, dt: f32) {
    let Forces { push, kick: [kick_roll, kick_pitch, kick_yaw], lift, wash } = prepare(a, bank, pitch, dt);
    let flying = a.grounded == 0;
    let agl = (a.h - crate::agent::EYE - ground(a.u, a.v)).max(0.0);
    let b = &mut a.body;
    // The attitude: a damped spring toward the command, the air's kicks on it.
    if flying {
        for (k, (w, kick)) in [(ROLL_W, kick_roll), (PITCH_W, kick_pitch)].into_iter().enumerate() {
            let x = if k == 0 { &mut a.roll } else { &mut a.pitch };
            b.rate[k] += dt * (w * w * (b.cmd[k] + kick - *x) - 2.0 * ZETA * w * b.rate[k]);
            *x += dt * b.rate[k];
        }
        a.yaw = crate::math::norm(a.yaw + dt * a.roll / TURN + dt * kick_yaw);
        // The player's pedals turn the nose flat (never the autopilot's: nothing is added to its yaw).
        if a.pedal != 0.0 {
            a.yaw = crate::math::norm(a.yaw + dt * a.pedal);
        }
    } else {
        (a.roll, a.pitch, b.rate) = (b.cmd[0], b.cmd[1], [0.0; 2]);
    }
    // The speed the pitch drives (the C64's law).
    a.speed = (a.speed + dt * (-a.pitch * SPEED_PER_PITCH - a.speed) / SPEED_LAG).max(0.0);
    if flying {
        // The ground velocity: the heading's speed and the air's push, with inertia.
        let (hs, hc) = a.yaw.sin_cos();
        let want = [a.speed * hs + push[0], a.speed * hc + push[1]];
        for k in 0..2 {
            b.vel[k] += dt * (want[k] - b.vel[k]) / VEL_LAG;
        }
        a.u += dt * b.vel[0];
        a.v += dt * b.vel[1];
        // The height: the collective's spring about its held height, the air's push and lifts on it.
        b.hold += dt * a.climb;
        let (kp, kd) = (HEIGHT_W * HEIGHT_W, 2.0 * HEIGHT_ZETA * HEIGHT_W);
        b.vel[2] += dt * (kp * (b.hold - a.h) - kd * (b.vel[2] - a.climb) + push[2] * 0.06 + lift);
        // The cushion near the ground; the wash's bob.
        let cushion = (1.0 - agl / CUSHION).clamp(0.0, 1.0);
        if b.vel[2] < 0.0 {
            b.vel[2] *= 1.0 - dt * CUSHION_DAMP * cushion;
        }
        b.vel[2] += dt * cushion * HOVER_V * wash;
        a.h += dt * b.vel[2];
    } else {
        // On the pad or the deck: the collective lifts it straight up (off at `agent::LIFTED`).
        b.vel[2] = a.climb.max(0.0);
        a.h += dt * b.vel[2];
        b.hold = a.h;
    }
    vibration(a, dt);
}

/// Advance the visual rotor beat using the measured airspeed.
pub fn vibration(a: &mut Agent, dt: f32) {
    let flying = a.grounded == 0;
    let b = &mut a.body;
    let storm = b.air.storm.clamp(0.0, 1.0);
    // The rotor's beat in the view.
    let spool = (a.t as f32 / crate::agent::LIFT as f32).min(1.0);
    b.phase = (b.phase + dt * TAU * ROTOR_HZ * 2.0 / 60.0 * spool) % TAU;
    let band = smoothstep(ETL_LO, 0.5 * (ETL_LO + ETL_HI), a.speed) * (1.0 - smoothstep(0.5 * (ETL_LO + ETL_HI), ETL_HI, a.speed));
    let g = (b.gust.push[0].hypot(b.gust.push[1])) * if b.gust.len > 0 { 1.0 } else { 0.0 };
    let amp = spool * (SHAKE + (SHAKE_ETL * band + STORM_SHAKE * storm) * flying as u8 as f32 + SHAKE_GUST * g);
    b.shake = [amp * b.phase.sin(), 0.7 * amp * (1.3 * b.phase + 1.0).sin()];
}

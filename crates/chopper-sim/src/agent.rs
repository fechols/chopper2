//! The attract-mode helicopter: a small flight sim stepped once per NTSC frame of the clock, with the
//! same bits on the host and the C64, steered by the baked decision tree (`brain`, planned by
//! `goap`). The clock starts with the rotor sound (`asm/audio.S`). The helicopter sits on the carrier's
//! deck (`boot`; home, if the carrier is gone) until the rotor is at full power (the sound's 1:20), lifts
//! off, and then roams: it flies to seeded
//! random waypoints over the island, climbing over or turning round the mountains its probes see in the
//! baked hazard map (`format::HAZARD`).
//!
//! The tree only chooses what to do; a tiny helicopter flight model does the flying. Each action sets
//! targets for the controls: cyclic (a bank angle, a pitch attitude) and collective (a climb rate).
//! The attitude follows its targets through a lag and a rate limit, as a rotor disc would. The bank
//! turns the helicopter (yaw rate ∝ bank), and the pitch tilts the rotor's thrust: nose down
//! accelerates against drag, so each pitch settles at its own speed. Turns toward the waypoint bank in
//! proportion to the heading error. Nothing jumps: the camera shows the attitude itself.
//!
//! On the C64 the code runs from the AI overlay (`.text.ai`, DMA'd to `layout::WORK` each frame).
//!
//! The port: the state is f32 (texels, radians, texels a tick), and the flying is `flight`'s airframe:
//! the pilot's targets as before, flown by a body with inertia in moving air.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use crate::brain::{self, Reu};
use crate::camera::Matrix14;
use crate::floor::FloorCam;
use crate::format::{AI_TREES, HAZARD, HAZARD_CELLS, HAZARD_SHIFT};
use crate::math::{PI, from_bin_signed, norm, to_bin, to_byte, wrap};
use crate::deck::{DECK_HALF, DECK_TOP, Deck, Fleet};

/// On the pad until the rotor is at full power: the sound's 1:20 (`digital::ROTOR_LOOP_START`).
pub const LIFT: u32 = 80 * 60;
/// Eye height on the pad: half a texel.
pub const EYE: f32 = 0.5;
/// Eye height over the carrier's deck (texels): over 1 texel, so the deck at the 2-texel near plane is
/// below the view's bottom edge and the deck fills the view down to it.
pub const DECK_EYE: f32 = 1.125;
/// Where a helicopter placed on the carrier starts: this far aft of the deck's middle (texels: 4 of the
/// modelled 14-texel deck, times `actors::UNIT_SCALE` as drawn).
pub const DECK_AFT: f32 = 4.0 * crate::actors::UNIT_SCALE as f32;
/// The home pad (`world::PADS[0]`), texels.
pub const HOME: (i32, i32) = (1024, 760);
/// The soft boundary at sea, texels beyond the map's edge: the caution lamp (`cockpit::lamp::SEA`) past
/// `SEA_WARN`; past `SEA_LIMIT` the autopilot takes over the player's helicopter and turns it for home.
pub const SEA_WARN: i16 = 150;
pub const SEA_LIMIT: i16 = 300;
/// Waypoints stay this far inside the map's edge (texels): a roaming turn's width and more.
pub const EDGE: i16 = 320;
/// Cruise altitude, texels (over the 6-texel tower; mountains are 22-34).
pub const CRUISE: i16 = 16;
/// Off the pad (`grounded` clears) at this height over the ground, texels: over the tower before moving.
pub const LIFTED: f32 = 10.0;
/// The port's terrain probes: the highest ground within this many texels of each probe point, plus this
/// margin (the C64 hazard map's `goap::TOP_MARGIN` over its mountains).
const PROBE_REACH: i16 = 8;
const PROBE_MARGIN: i16 = 6;

/// The ground's height under (u, v) (texels): 0 on the C64, the heightmap's in the port.
#[inline(always)]
pub fn ground_under(u: f32, v: f32) -> f32 {
    crate::squad::ground(u, v)
}

/// Ticks between decisions.
pub const THINK: u32 = 8;
/// One degree, radians.
const DEG: f32 = PI / 180.0;
/// A binary angle (the C64's, 65536 a turn) in radians.
const fn bin(a: i32) -> f32 {
    a as f32 * (core::f32::consts::TAU / 65536.0)
}
/// The controls' targets per action (indexed by `action`): bank (0 for the turns, whose bank comes from
/// the heading error), pitch attitude (nose down negative: −11° cruises at 0.5 texel a tick), climb
/// rate (texels a tick).
const TARGET_BANK: [f32; 16] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -30.0 * DEG, 30.0 * DEG, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
const TARGET_PITCH: [f32; 16] =
    [0.0, 0.0, bin(-1024), bin(-2048), bin(-2048), bin(-2048), bin(-1024), bin(-1024), bin(-2048), bin(-2048), bin(-2048), bin(-2048), bin(-256), 0.0, 0.0, 0.0];
const TARGET_CLIMB: [f32; 16] =
    [0.0, 24.0 / 256.0, 40.0 / 256.0, 0.0, 0.0, 0.0, 0.0, 0.0, -40.0 / 256.0, 0.0, 0.0, 0.0, 0.0, -24.0 / 256.0, 0.0, 0.0];
/// Turns bank between these, in proportion to the heading error.
const TURN_BANK_MIN: f32 = 10.0 * DEG;
/// In the fight (hunting, or home hurt), turns bank this hard: a circle about 60 texels across at cruise.
const FIGHT_BANK: f32 = 30.0 * DEG;
const TURN_BANK_MAX: f32 = 20.0 * DEG;
/// Bank per unit of heading error (`features`' `steer`: ±1 with the waypoint abeam).
const STEER_GAIN: f32 = bin(32 * 320);
/// The climb rate's change a tick (texels a tick²).
const EASE_CLIMB: f32 = 1.0 / 256.0;
/// The probes: feature, angle off the heading, texels out (two near ahead, one far, one each side).
const PROBES: [(u8, f32, i16); 5] = [
    (feature::HAZ_NEAR as u8, 0.0, 24),
    (feature::HAZ_NEAR as u8, 0.0, 56),
    (feature::HAZ_FAR as u8, 0.0, 112),
    (feature::HAZ_LEFT as u8, -PI / 4.0, 48),
    (feature::HAZ_RIGHT as u8, PI / 4.0, 48),
];

/// The decision features (u8 each; `goap::SYMBOLS` names the thresholds the tree tests).
pub mod feature {
    /// 1 on the ground.
    pub const GROUND: usize = 0;
    /// 1 once the rotor is at full power (the clock at `LIFT`).
    pub const ROTOR: usize = 1;
    /// Altitude − cruise altitude + 128, texels.
    pub const ALT: usize = 2;
    /// The waypoint: 64 left, 128 ahead (within about 14°), 192 right.
    pub const BEARING: usize = 3;
    /// Distance to the waypoint, 8-texel units (capped at 255).
    pub const DIST: usize = 4;
    /// The probes: obstacle top − altitude + 128, texels.
    pub const HAZ_NEAR: usize = 5;
    pub const HAZ_FAR: usize = 6;
    pub const HAZ_LEFT: usize = 7;
    pub const HAZ_RIGHT: usize = 8;
    /// The largest of the four.
    pub const HAZ_MAX: usize = 9;
    /// The fight (`Agent::combat`, set by `combat::update`), 0 or 1 each: a prey chosen (the waypoint is
    /// it), the seeker locked on with a missile left, hurt (the waypoint is home: land, rearm, repair).
    pub const HUNT: usize = 10;
    pub const LOCK: usize = 11;
    pub const HURT: usize = 12;
    /// A fresh random byte: the learn nodes' test (`goap`'s ties, `brain::walk`).
    pub const RAND: usize = 13;
    /// 1 when the waypoint lies inside the turning circle on its side (at this speed and the turn's
    /// bank): no turn brings it ahead; fly on out of the circle first.
    pub const INSIDE: usize = 14;
    pub const COUNT: usize = 15;
    const _: () = assert!(RAND as u8 == crate::brain::PILOT_LEARN && COUNT <= BLOCK);
    /// The feature block's size: a power of two, so slots index it with `& 15` and no bounds check.
    pub const BLOCK: usize = 16;
}

/// The tree's leaves.
pub mod action {
    pub const IDLE: u8 = 0;
    pub const LIFT: u8 = 1;
    pub const CLIMB: u8 = 2;
    pub const FORWARD: u8 = 3;
    pub const TURN_L: u8 = 4;
    pub const TURN_R: u8 = 5;
    pub const EVADE_L: u8 = 6;
    pub const EVADE_R: u8 = 7;
    pub const DESCEND: u8 = 8;
    pub const NEXT_WP: u8 = 9;
    /// The fight: on toward the prey with the gun firing, or loosing a missile at the lock; slowing over
    /// home, then hovering down onto it.
    pub const STRAFE: u8 = 10;
    pub const LAUNCH: u8 = 11;
    pub const SLOW: u8 = 12;
    pub const LAND: u8 = 13;
    pub const COUNT: u8 = 14;
    pub const NAMES: [&str; COUNT as usize] =
        ["idle", "lift", "climb", "forward", "turn-l", "turn-r", "evade-l", "evade-r", "descend", "next-wp", "strafe", "launch", "slow", "land"];
}

/// The helicopter's state (the C64's 48 bytes, as [`Agent::to_bytes`] lays them out, in f32; and the
/// airframe's, `flight::Body`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agent {
    /// Ticks simulated.
    pub t: u32,
    /// Position (the eye), texels: u east, v south, h over sea level.
    pub u: f32,
    pub v: f32,
    pub h: f32,
    /// Heading, radians (0 along +v, increasing towards +u).
    pub yaw: f32,
    /// Airspeed, texels a tick: the speed the pitch drives (the C64's `vf`).
    pub speed: f32,
    /// Attitude, radians: bank (right side down positive, turning right), pitch (nose down negative).
    pub roll: f32,
    pub pitch: f32,
    /// The collective's climb rate, texels a tick (eased toward the action's).
    pub climb: f32,
    /// The waypoint, texels.
    pub wu: i16,
    pub wv: i16,
    /// Where to look for a fight when it picks a new waypoint (the new war's front, `port::Game` sets
    /// it); None: a sector of the old war's holding enemies.
    pub roam: Option<(i16, i16)>,
    /// Land at `roam` (a mission's pick-up or drop: `port::Game` sets it for the autopilot).
    pub land: bool,
    pub seed: u16,
    /// The bank a turn toward the waypoint wants (from the heading error, at each decision), radians.
    pub steer: f32,
    pub action: u8,
    pub grounded: u8,
    /// The stick this frame (`input` bits), who flies (`MODE_*`), the player's speed setting (0..=64).
    pub input: u8,
    pub mode: u8,
    pub throttle: u8,
    /// The analog sticks this frame (None: the digital stick, `input`'s directions); the pedals' turn
    /// now (radians a tick, eased); the height the copilot holds over the ground (texels; `CRUISE`
    /// unless the player moved it); the speed setting held with the stick let go (the cruise hold), and
    /// whether the stick has been let go since it was set (moved after that, it ends the hold).
    pub stick: Option<Stick>,
    pub pedal: f32,
    pub held: f32,
    pub cruise: bool,
    pub cruise_armed: bool,
    /// On the carrier's deck (`ON_DECK`), to be placed on it or at home (`PLACE_CARRIER`, `PLACE_HOME`), or
    /// ditched in the sea (`DITCHED`, for `combat`); 0 otherwise.
    pub deck: u8,
    /// On the deck: where (texels across and along it) and the heading, relative to the carrier's
    /// (radians). In the air, `dyaw` is the player's course instead (the copilot's, `carrot`).
    pub du: f32,
    pub dv: f32,
    pub dyaw: f32,
    /// The fight (`combat` bits, written by `combat::update` each frame; the autopilot's features).
    pub combat: u8,
    /// The last learn node a decision passed and its branch (blob offset | 1 << 15 for its yes branch;
    /// 0 none), for `combat::update` to file on the learning trail (and clear).
    pub learned: [u8; 2],
    /// The airframe (`flight`): velocity, attitude rates, the weather.
    pub body: crate::flight::Body,
}

/// `Agent::combat`.
pub mod combat {
    /// (Bits 0-2: the features read them so.)
    pub const HUNT: u8 = 1;
    pub const LOCKED: u8 = 2;
    pub const HURT: u8 = 4;
    /// An errand to land for (`Agent::land`): the waypoint is its place; the pilot's tree flies it as it
    /// flies home hurt (slow over it, then down), at full speed on the way.
    pub const ERRAND: u8 = 8;
}

/// `Agent::deck`.
pub const ON_DECK: u8 = 1;
pub const DITCHED: u8 = 2;
pub const PLACE_CARRIER: u8 = 3;
pub const PLACE_HOME: u8 = 4;

/// The stick (active high; the main loop reads joystick 2 and button 2 into `Agent::input`).
pub mod input {
    pub const UP: u8 = 1;
    pub const DOWN: u8 = 2;
    pub const LEFT: u8 = 4;
    pub const RIGHT: u8 = 8;
    pub const FIRE: u8 = 16;
    pub const FIRE2: u8 = 32;
}
/// The Xbox controller's sticks (the port's; with none, `Agent::stick`, the C64's digital stick flies:
/// `input`). Each -1..=1, and exactly 0 inside its dead zone (the reader's, `chopper2-app`'s `input.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stick {
    /// Forward (positive) is the speed, as a part of the full throttle: let go, a flare to a hover.
    /// Back is a harder flare.
    pub speed: f32,
    /// The bank of a turn, right positive, as a part of [`PLAYER_BANK_MAX`].
    pub bank: f32,
    /// The pedals: the nose turned flat, right positive.
    pub pedal: f32,
    /// The height the copilot holds over the ground, raised (positive) or lowered; held down in a
    /// hover, a landing; held up on the ground (or the speed forward), the lift.
    pub height: f32,
}

impl Stick {
    /// Any of it out of its dead zone.
    pub fn moved(&self) -> bool {
        self.speed != 0.0 || self.bank != 0.0 || self.pedal != 0.0 || self.height != 0.0
    }
}
/// Who flies: the attract-mode autopilot, or the player (from the first touch of any control: the main loop
/// switches `Agent::mode` as it reads the stick).
pub const MODE_AUTO: u8 = 0;
pub const MODE_PLAYER: u8 = 1;
/// The player's stick: full throttle (64 ticks from a hover), the bank of a turn, the flare when slowing.
pub const THROTTLE_MAX: u8 = 64;
/// The player's course: the copilot flies to a waypoint this far ahead on it (texels).
const CARROT: f32 = 256.0;
const PLAYER_BANK: f32 = 25.0 * DEG;
/// The analog stick's bank at full deflection; the pedals' turn at theirs (radians a tick: 40 degrees a
/// second) and its change a tick; the held height's change a tick at full deflection (texels) and its
/// bounds over the ground (texels: 24 m to 320 m; `CRUISE` is where it starts).
pub const PLAYER_BANK_MAX: f32 = 35.0 * DEG;
pub const PEDAL_RATE: f32 = 40.0 * DEG / 60.0;
const EASE_PEDAL: f32 = PEDAL_RATE / 10.0;
const HEIGHT_RATE: f32 = 0.08;
pub const HELD_MIN: f32 = 3.0;
pub const HELD_MAX: f32 = 40.0;
const FLARE: f32 = bin(768);
/// Hurt, the autopilot flies no faster than this pitch's speed (half the cruise).
const HURT_PITCH: f32 = bin(-1024);
/// Slow enough to land (texels a tick: the C64's `vf` 256), and how far over a speed setting's speed the
/// stick flares (`vf` 512).
const SLOW: f32 = 256.0 / 16384.0;
pub const SLOW_TO_LAND: f32 = SLOW;
const OVER: f32 = 512.0 / 16384.0;

impl Default for Agent {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
fn ease(x: &mut f32, target: f32, rate: f32) {
    *x = if *x < target { (*x + rate).min(target) } else { (*x - rate).max(target) };
}

#[inline(always)]
fn clamp8(x: i32) -> u8 {
    x.clamp(0, 255) as u8
}

#[inline(always)]
fn xorshift(mut x: u16) -> u16 {
    x ^= x << 7;
    x ^= x >> 9;
    x ^ x << 8
}

/// The hazard map's byte for texel (`u`, `v`): the highest obstacle top over its cell (texels), bit 7
/// set over the sea. Off the map: open sea.
#[inline(never)]
fn cell<R: Reu + ?Sized>(reu: &mut R, u: i16, v: i16) -> u8 {
    let (cu, cv) = ((u >> HAZARD_SHIFT) as u16, (v >> HAZARD_SHIFT) as u16);
    if cu >= HAZARD_CELLS || cv >= HAZARD_CELLS {
        return 0x80;
    }
    let mut b = [0u8];
    reu.read(HAZARD + (cv * HAZARD_CELLS + cu) as u32, &mut b);
    b[0]
}

/// An offset (texels) turned into a frame headed `yaw`: world to (across, along); `back`, the other way.
#[inline(always)]
fn turn(x: f32, y: f32, yaw: f32, back: bool) -> (f32, f32) {
    let (s, c) = yaw.sin_cos();
    let s = if back { -s } else { s };
    (x * c - y * s, x * s + y * c)
}

impl Agent {
    pub const BYTES: usize = 48;

    /// On the home pad, facing the island's centre, engine off.
    pub const fn new() -> Self {
        Agent {
            t: 0,
            u: HOME.0 as f32,
            v: HOME.1 as f32,
            h: EYE,
            yaw: 0.0,
            speed: 0.0,
            roll: 0.0,
            pitch: 0.0,
            climb: 0.0,
            roam: None,
            land: false,
            wu: HOME.0 as i16,
            wv: HOME.1 as i16,
            seed: 0xACE1,
            steer: 0.0,
            action: action::IDLE,
            grounded: 1,
            input: 0,
            mode: MODE_AUTO,
            throttle: 0,
            stick: None,
            pedal: 0.0,
            held: CRUISE as f32,
            cruise: false,
            cruise_armed: false,
            deck: 0,
            du: 0.0,
            dv: 0.0,
            dyaw: 0.0,
            combat: 0,
            learned: [0; 2],
            body: crate::flight::Body {
                solved: false,
                air: crate::flight::Air::CALM,
                vel: [0.0; 3],
                rate: [0.0; 2],
                cmd: [0.0; 2],
                hold: EYE,
                wander: [0.0; 2],
                turb: [0.0; 6],
                wobble: [0.0; 2],
                gust: crate::flight::Gust { at: 0, len: 0, push: [0.0; 4] },
                rng: 0x2545_F491,
                etl: 0.0,
                shake: [0.0; 2],
                phase: 0.0,
                wind: [0.0; 3],
                draft: 0.0,
                half: None,
            },
        }
    }

    /// At boot: on the carrier's deck (placed there at the first `fly`). The C64 and the host's reference
    /// flight ([`at`]) both start so.
    pub const fn boot() -> Self {
        let mut a = Self::new();
        a.deck = PLACE_CARRIER;
        a
    }

    /// After going down: back at home, or on the carrier, in turn every 4096 ticks. Placed there (and
    /// started afresh) at the next `fly`; until then still where it went down, so the frame drawn after
    /// it is the crash, not the new place.
    #[inline(always)]
    pub fn reset(&mut self) {
        self.deck = if (self.t >> 12) & 1 == 0 { PLACE_CARRIER } else { PLACE_HOME };
    }

    /// Put a placed agent (`PLACE_HOME`, `PLACE_CARRIER`) at home, or on the carrier's deck: aft, facing
    /// the bow, still (at home if the carrier is gone). The weather carries on.
    #[inline(never)]
    fn place(&mut self) {
        let on_carrier = self.deck == PLACE_CARRIER;
        let body = self.body.reset();
        let (roam, land) = (self.roam, self.land);
        *self = Agent { t: self.t, body, roam, land, ..Self::new() };
        self.body.hold = self.h;
        if on_carrier {
            let d = Fleet::get().deck(self.t);
            (self.deck, self.du, self.dv, self.dyaw) = (ON_DECK, 0.0, -DECK_AFT, 0.0);
            self.ride(&d);
            self.body.vel = [0.0; 3];
        }
    }

    /// On the deck: where the carrier has carried it (and its velocity, the deck's: taken on lifting off).
    #[inline(never)]
    fn ride(&mut self, d: &Deck) {
        let (du, dv) = turn(self.du, self.dv, d.yaw, true);
        let (u, v) = (d.u + du, d.v + dv);
        self.body.vel[0] = u - self.u;
        self.body.vel[1] = v - self.v;
        (self.u, self.v) = (u, v);
        self.yaw = norm(d.yaw + self.dyaw);
        self.speed = 0.0;
        self.h = self.h.max(DECK_EYE + DECK_TOP);
    }

    /// The player takes over from the autopilot (any control, each frame one is held): the copilot
    /// holds the heading it is on now (`dyaw`, the course in the air; riding the deck, it is the deck's,
    /// and the lift takes the course afresh), not the autopilot's waypoint.
    #[inline(always)]
    pub fn take_over(&mut self) {
        if self.mode != MODE_PLAYER {
            self.mode = MODE_PLAYER;
            if self.deck != ON_DECK {
                self.dyaw = self.yaw;
            }
        }
    }

    /// The autopilot takes the helicopter back (the player asked, or flew too far out to sea): the
    /// height and the speed are its own again.
    pub fn hand_back(&mut self) {
        (self.mode, self.throttle, self.held, self.cruise, self.cruise_armed) = (MODE_AUTO, 0, CRUISE as f32, false, false);
    }

    /// The cruise hold, set or let go (the player's, in the air): the speed setting now is kept with the
    /// stick let go, until the stick is moved again. With no speed set there is nothing to hold.
    pub fn hold_speed(&mut self) {
        if self.cruise {
            self.cruise = false;
        } else if self.mode == MODE_PLAYER && self.grounded == 0 && self.throttle > 0 {
            (self.cruise, self.cruise_armed) = (true, false);
        }
    }

    /// What the stick asks, digital or analog: the lift (forward, or the height up), the landing (back
    /// on the digital stick; the height down on the analog one, whose back is only a brake), a turn.
    #[inline(always)]
    fn stick_up(&self) -> bool {
        match self.stick {
            Some(s) => s.speed > 0.0 || s.height > 0.5,
            None => self.input & input::UP != 0,
        }
    }

    #[inline(always)]
    fn stick_down(&self) -> bool {
        match self.stick {
            Some(s) => s.height < -0.5,
            None => self.input & input::DOWN != 0,
        }
    }

    #[inline(always)]
    fn stick_turns(&self) -> bool {
        match self.stick {
            Some(s) => s.bank != 0.0 || s.pedal != 0.0,
            None => self.input & (input::LEFT | input::RIGHT) != 0,
        }
    }

    /// The player's copilot is the same pilot, flying to a carrot [`CARROT`] texels ahead of it on the
    /// course, laid at every decision. So it is always ahead: after a dodge the pilot turns back onto the
    /// course's heading (on a line beside the old one), never round to a point it has passed. Turning
    /// or lifting off (or taken over, `take_over`), the course is the heading now, kept in `dyaw` (riding
    /// the deck it is the deck's, and the carrot means nothing there: the first decision in the air,
    /// after the lift, takes the course afresh).
    #[inline(never)]
    fn carrot(&mut self) {
        if (self.stick_turns() || self.action == action::LIFT) && self.deck != ON_DECK {
            self.dyaw = self.yaw;
        }
        let (du, dv) = turn(0.0, CARROT, self.dyaw, true);
        (self.wu, self.wv) = ((self.u + du).floor() as i16, (self.v + dv).floor() as i16);
    }

    /// The player's part of the pilot's decision `a`: off the ground with the stick forward once the
    /// rotor is up to speed; hovering with it held back, down; turning, the stick's bank (`step_with`), so
    /// a dodge the stick overrides becomes a climb (never into a mountain, whatever the stick does).
    #[inline(never)]
    fn copilot(&self, a: u8, bearing: u8) -> u8 {
        if self.grounded != 0 {
            // (The pilot's own choice there: a lift once the rotor is up to speed.)
            if self.stick_up() { a } else { action::IDLE }
        } else if self.throttle == 0 && self.speed < SLOW && self.stick_down() {
            action::LAND
        } else if self.stick_turns() && a.wrapping_sub(action::EVADE_L) < 2 {
            action::CLIMB
        } else if a == action::FORWARD && bearing != 128 {
            // Off the line with high ground on its side (no turn back allowed): up over it, not on away.
            action::CLIMB
        } else {
            a
        }
    }

    /// Airspeed, texels a tick.
    #[inline(always)]
    pub fn airspeed(&self) -> f32 {
        self.speed
    }

    /// Position (u, v, and h over sea level), texels.
    #[inline(always)]
    pub fn pos(&self) -> (f32, f32, f32) {
        (self.u, self.v, self.h)
    }

    /// Heading, radians (0 along +v, increasing towards +u).
    #[inline(always)]
    pub fn heading(&self) -> f32 {
        self.yaw
    }

    /// The nose's pitch, radians (up positive).
    #[inline(always)]
    pub fn nose_pitch(&self) -> f32 {
        self.pitch
    }

    /// Position, whole texels.
    #[inline(always)]
    pub fn at(&self) -> (i16, i16) {
        (self.u.floor() as i16, self.v.floor() as i16)
    }

    /// The C64's fixed-point views (the HUD's projection, the sound's placing, the gauges' frames):
    /// position 8.8 texels, angles binary (65536 a turn), the airspeed as `vf` (8.8 texels a tick × 64),
    /// the climb 8.8 texels a tick.
    pub fn u88(&self) -> i32 {
        (self.u * 256.0) as i32
    }
    pub fn v88(&self) -> i32 {
        (self.v * 256.0) as i32
    }
    pub fn h88(&self) -> i32 {
        (self.h * 256.0) as i32
    }
    pub fn yaw16(&self) -> u16 {
        to_bin(self.yaw)
    }
    pub fn roll16(&self) -> i16 {
        to_bin(self.roll) as i16
    }
    pub fn pitch16(&self) -> i16 {
        to_bin(self.pitch) as i16
    }
    pub fn vf16(&self) -> i16 {
        (self.speed * 16384.0).min(32767.0) as i16
    }
    pub fn climb88(&self) -> i16 {
        (self.body.vel[2] * 256.0).clamp(-32768.0, 32767.0) as i16
    }

    /// How far beyond the map's edge (texels; 0 over the map).
    #[inline(always)]
    pub fn off_map(&self) -> i16 {
        const FAR: i16 = crate::floor::MAP_TEXELS as i16 - 1;
        let (u, v) = self.at();
        (-u).max(u - FAR).max(-v).max(v - FAR).max(0)
    }

    /// The obstacle top `d` texels along `angle` (texels): the hazard map's mountains, and (the port)
    /// the ground's highest point near there plus [`PROBE_MARGIN`].
    #[inline(never)]
    fn probe<R: Reu + ?Sized>(&self, reu: &mut R, angle: f32, d: i16) -> i16 {
        let (u, v) = self.at();
        let (s, c) = angle.sin_cos();
        let (u, v) = ((u as f32 + s * d as f32).floor() as i16, (v as f32 + c * d as f32).floor() as i16);
        let haz = (cell(reu, u, v) & 0x7F) as i16;
        #[cfg(feature = "host")]
        let haz = if crate::ground::installed() { haz.max(crate::ground::top(u, v, PROBE_REACH) + PROBE_MARGIN) } else { haz };
        haz
    }

    /// The decision features.
    #[inline(never)]
    pub fn features<R: Reu + ?Sized>(&mut self, reu: &mut R, f: &mut [u8; feature::BLOCK]) {
        use feature::*;
        *f = [0; BLOCK];
        let alt = self.h.floor() as i16;
        f[GROUND] = self.grounded;
        f[ROTOR] = (self.t >= LIFT) as u8;
        // Cruise is over the ground beneath (the port; the C64's ground is at 0). The probes below compare
        // obstacle tops with the absolute altitude.
        // (The player's held height is the cruise there: `held`, `CRUISE` itself until the stick moves it.)
        f[ALT] = clamp8((self.h - ground_under(self.u, self.v)).floor() as i32 - self.held.floor() as i32 + 128);
        let (u, v) = self.at();
        let (dx, dy) = (self.wu - u, self.wv - v);
        // Along the heading, and to the left (the side a negative turn swings toward), texels.
        let (s, c) = self.yaw.sin_cos();
        let (ex, ey) = (dx as f32, dy as f32);
        let fwd = ex * s + ey * c;
        let lat = ey * s - ex * c;
        f[BEARING] = if fwd > 0.0 && lat.abs() < fwd / 4.0 { 128 } else if lat > 0.0 { 64 } else { 192 };
        // The heading error, ±1 with the waypoint abeam or behind (left positive): lat / (fwd + |lat|)
        // ahead (half again: the C64's estimate read up to twice that).
        let err = if fwd > 0.0 {
            (1.5 * lat / (fwd + lat.abs())).clamp(-1.0, 1.0)
        } else if lat > 0.0 {
            1.0
        } else {
            -1.0
        };
        self.steer = (-err * STEER_GAIN).clamp(-TURN_BANK_MAX, TURN_BANK_MAX);
        let (ax, ay) = (dx.abs(), dy.abs());
        // In 8-texel units (close: the gun's range). Going home hurt, in 4-texel ones (close: time to slow,
        // within 40 texels; arrived: over the pad, within 16).
        let c = self.combat;
        f[DIST] = clamp8((ax.max(ay) + (ax.min(ay) >> 1)) as i32 >> if c & (combat::HURT | combat::ERRAND) != 0 { 2 } else { 3 });
        // Inside the turning circle on the waypoint's side: lat² + fwd² < 2·R·|lat|, R the circle's radius
        // (speed over the turn rate of the fight's hard turns; the roaming ones swing wider, but roaming
        // never orbits long: its waypoints move on). In 4-texel units (fwd and lat are 1/4 texel).
        // (A circle is at most 2·31 units across: beyond 64 either way, outside; within, the squares fit.)
        // (The circle's radius: the speed over the turn rate, `flight::TURN` over the fight's bank.)
        let r = self.speed * 128.0;
        let (l, w) = (lat.abs(), fwd.abs());
        f[INSIDE] = (l < 256.0 && w < 256.0 && l * l + w * w < 2.0 * r * l) as u8;
        f[HUNT] = c & combat::HUNT;
        f[LOCK] = c >> 1 & 1;
        f[HURT] = (c >> 2 | c >> 3) & 1;
        self.seed = xorshift(self.seed);
        f[RAND] = self.seed as u8;
        // The probes in feature order (the near pair both into HAZ_NEAR), each obstacle top − altitude.
        let mut max = 0;
        for &(slot, angle, d) in &PROBES {
            let haz = clamp8((self.probe(reu, self.yaw + angle, d) - alt) as i32 + 128);
            let slot = slot as usize & 15;
            f[slot] = f[slot].max(haz);
            max = max.max(haz);
        }
        f[HAZ_MAX] = max;
    }

    /// A new waypoint: the war's front (`roam`, set by `port::Game`), else a random 128-texel square's
    /// centre, kept [`EDGE`] inside the map's edge, on clear land (no mountain, no sea) at least 256
    /// texels away (of up to 32 tries; the old one kept if none is).
    #[inline(never)]
    fn next_waypoint<R: Reu + ?Sized>(&mut self, reu: &mut R) {
        let (pu, pv) = self.at();
        if let Some((u, v)) = self.roam {
            (self.wu, self.wv) = (u, v);
            return;
        }
        for _ in 0..32u8 {
            self.seed = xorshift(self.seed);
            let square = self.seed as u8;
            let c = |k: u8| ((k as i16) << 7 | 64).clamp(EDGE, 2048 - EDGE);
            let (u, v) = (c(square & 15), c(square >> 4));
            if (u - pu).abs() + (v - pv).abs() >= 256 && cell(reu, u, v) == 0 {
                (self.wu, self.wv) = (u, v);
                return;
            }
        }
    }

    #[inline(never)]
    fn think<R: Reu + ?Sized>(&mut self, reu: &mut R) {
        let mut f = [0u8; feature::BLOCK];
        let player = self.mode == MODE_PLAYER;
        if player {
            self.carrot();
        }
        self.features(reu, &mut f);
        let (mut a, mut learned) = brain::walk(reu, AI_TREES, brain::PILOT, &f);
        // At the waypoint: the next (unless the fight owns it: the prey, or home; the player's carrot is
        // always ahead).
        if !player && a == action::NEXT_WP && self.combat & (combat::HUNT | combat::HURT | combat::ERRAND) == 0 {
            self.next_waypoint(reu);
            self.features(reu, &mut f);
            (a, learned) = brain::walk(reu, AI_TREES, brain::PILOT, &f);
        }
        let mut a = if a == action::NEXT_WP { action::FORWARD } else { a };
        if player {
            a = self.copilot(a, f[feature::BEARING]);
        }
        self.action = a;
        if learned != 0 {
            self.learned = learned.to_le_bytes();
        }
        if f[feature::BEARING] != 128 {
            // Flying on past an obstacle: wings level until the waypoint is ahead again.
            self.steer = 0.0;
        }
    }

    /// One tick: decide (every [`THINK`] ticks), then fly the action.
    #[inline(never)]
    pub fn step<R: Reu + ?Sized>(&mut self, reu: &mut R) {
        self.advance(reu, false);
    }

    /// A separate player input sample halfway to the next world update.
    /// Autopilot, ground contact and the world clock remain on whole ticks.
    pub(crate) fn player_half<R: Reu + ?Sized>(&mut self, reu: &mut R) {
        if self.mode == MODE_PLAYER && self.body.half.is_none() {
            if self.deck >= PLACE_CARRIER { self.place(); }
            self.advance(reu, true);
        }
    }

    fn advance<R: Reu + ?Sized>(&mut self, reu: &mut R, first_half: bool) {
        let second_half = self.body.half.is_some();
        let dt = if first_half || second_half { 0.5 } else { 1.0 };
        let (bank, pitch) = self.targets(reu, second_half, dt);
        crate::flight::integrate(self, bank, pitch, dt);
        // The pedals turn the course with the nose, to the tick they stop (they ease out after the stick
        // is let go, and `carrot` takes the course only at a decision).
        if self.mode == MODE_PLAYER && self.pedal != 0.0 && self.deck != ON_DECK {
            self.dyaw = self.yaw;
        }
        if !first_half {
            self.settle(reu);
            self.t += 1;
        }
    }

    /// Inputs for a 120 Hz external solver. Only the first half runs the
    /// decision tree. The caller commits the clock after the second solve.
    pub(crate) fn pilot<R: Reu + ?Sized>(&mut self, reu: &mut R) -> crate::flight::Forces {
        if self.deck >= PLACE_CARRIER {
            self.place();
        }
        let (bank, pitch) = self.targets(reu, self.body.half.is_some(), 0.5);
        crate::flight::prepare(self, bank, pitch, 0.5)
    }

    fn targets<R: Reu + ?Sized>(&mut self, reu: &mut R, second_half: bool, dt: f32) -> (f32, f32) {
        // Too far out to sea: the autopilot takes over, for home (every tick: any control held hands the
        // player the controls every frame, and beyond the limit it must not).
        if !second_half && self.mode == MODE_PLAYER && self.off_map() > SEA_LIMIT {
            self.hand_back();
            (self.wu, self.wv) = (HOME.0 as i16, HOME.1 as i16);
        }
        if !second_half && self.t % THINK == 0 {
            self.think(reu);
        }
        // The controls' targets.
        // (Tables of 16 and `& 15`: no bounds checks in the overlay.)
        let k = self.action as usize & 15;
        // (In the fight, the turns are hard: a tight circle onto the prey, or home.)
        let hard = if self.combat != 0 { FIGHT_BANK } else { TURN_BANK_MIN };
        let mut bank = match self.action {
            action::TURN_L => -self.steer.abs().max(hard),
            action::TURN_R => self.steer.abs().max(hard),
            action::FORWARD | action::STRAFE | action::LAUNCH | action::SLOW | action::LAND => self.steer,
            _ => TARGET_BANK[k],
        };
        // Hurt, home at half speed at most (a tighter circle, a gentler arrival); landing, a flare
        // while it still moves, then level as it settles.
        let mut pitch = if self.combat & combat::HURT != 0 { TARGET_PITCH[k].max(HURT_PITCH) } else { TARGET_PITCH[k] };
        if self.action == action::LAND && self.speed > SLOW {
            pitch = FLARE;
        }
        let mut pedal = 0.0;
        if self.mode == MODE_PLAYER {
            // The stick: the bank of a turn (let go, the pilot's: wings level on the course); the speed
            // setting up and down, the nose down to hold it, up to slow (a flare). On the ground, still.
            // The height stays the pilot's.
            let i = self.input;
            let mut brake = 0.0;
            if let Some(s) = self.stick {
                // The analog sticks: the speed setting is the stick's own (let go, none: the flare to
                // a hover; held by the cruise hold until the stick moves again), the bank in proportion;
                // back, a harder flare; the pedals; the height the pilot holds, moved.
                // (The hold is set with the stick still forward: it ends when the stick, let go since,
                // moves again.)
                if s.speed == 0.0 {
                    self.cruise_armed = true;
                } else if self.cruise_armed {
                    self.cruise = false;
                }
                if !self.cruise {
                    self.throttle = (s.speed.clamp(0.0, 1.0) * THROTTLE_MAX as f32 + 0.5) as u8;
                }
                brake = (-s.speed).clamp(0.0, 1.0);
                if self.grounded != 0 {
                    (bank, self.held) = (0.0, CRUISE as f32);
                } else {
                    if s.bank != 0.0 {
                        bank = s.bank.clamp(-1.0, 1.0) * PLAYER_BANK_MAX;
                    }
                    pedal = s.pedal.clamp(-1.0, 1.0) * PEDAL_RATE;
                    self.held = (self.held + s.height.clamp(-1.0, 1.0) * HEIGHT_RATE * dt).clamp(HELD_MIN, HELD_MAX);
                }
            } else {
                if i & input::UP != 0 && self.throttle < THROTTLE_MAX {
                    self.throttle += 1;
                }
                if i & input::DOWN != 0 && self.throttle > 0 {
                    self.throttle -= 1;
                }
                if self.grounded != 0 {
                    bank = 0.0;
                } else if i & input::LEFT != 0 {
                    bank = -PLAYER_BANK;
                } else if i & input::RIGHT != 0 {
                    bank = PLAYER_BANK;
                }
            }
            let want = -bin((self.throttle as i32) << 5);
            pitch = if self.grounded != 0 {
                0.0
            } else if self.speed > -want * crate::flight::SPEED_PER_PITCH + OVER {
                FLARE * (1.0 + brake)
            } else {
                want
            };
        }
        ease(&mut self.pedal, pedal, EASE_PEDAL * dt);
        // The collective's rate eases to the action's; the airframe flies the rest (`flight`).
        ease(&mut self.climb, TARGET_CLIMB[k], EASE_CLIMB * dt);
        (bank, pitch)
    }

    /// The floor: the carrier's deck when over it (it matters when low, or riding it), else the ground.
    /// Settling onto it: the deck (riding it from now), the sea (ditched) or the ground. (In the AI's
    /// overlay: the deck's, in at the same time, is also the war's move phase's.)
    #[inline(never)]
    fn settle<R: Reu + ?Sized>(&mut self, reu: &mut R) {
        let deck = if self.deck == ON_DECK || self.h < DECK_EYE + DECK_TOP + 2.0 { Some(Fleet::get().deck(self.t)) } else { None };
        let mut over = None;
        if let Some(d) = &deck {
            let (du, dv) = (self.u - d.u, self.v - d.v);
            if du.abs() < 16.0 && dv.abs() < 16.0 {
                let (x, y) = turn(du, dv, d.yaw, false);
                if x.abs() <= DECK_HALF.0 && y.abs() <= DECK_HALF.1 {
                    over = Some((x, y, d.yaw));
                }
            }
        }
        let ground = ground_under(self.u, self.v);
        let floor = if over.is_some() { DECK_EYE + DECK_TOP } else { EYE + ground };
        self.body.hold = self.body.hold.max(floor - 1.0);
        if self.h < floor {
            self.h = floor;
            self.climb = self.climb.max(0.0);
            self.body.floor(floor);
            if self.action == action::LAND && self.grounded == 0 {
                self.grounded = 1;
                self.speed = 0.0;
                self.body.vel = [0.0; 3];
                if let Some((x, y, yaw)) = over {
                    (self.deck, self.du, self.dv, self.dyaw) = (ON_DECK, x, y, wrap(self.yaw - yaw));
                } else if cell(reu, self.u.floor() as i16, self.v.floor() as i16) & 0x80 != 0 {
                    self.deck = DITCHED;
                }
            }
        }
        if self.h - ground >= LIFTED {
            self.grounded = 0;
        }
        if self.grounded != 0 && self.deck != ON_DECK {
            self.body.vel = [0.0; 3];
        }
        if self.deck == ON_DECK {
            match deck {
                Some(d) if self.grounded != 0 => self.ride(&d),
                // Lifted off; or the carrier went down under it (into the sea).
                Some(_) => self.deck = 0,
                None => self.deck = if self.grounded != 0 { DITCHED } else { 0 },
            }
        }
    }

    /// Catch up with `clock` (the C64's entry to the AI overlay).
    #[inline(never)]
    pub fn fly<R: Reu + ?Sized>(&mut self, reu: &mut R, clock: u32) {
        if self.deck >= PLACE_CARRIER {
            self.place();
        }
        while self.t < clock {
            self.step(reu);
        }
    }

    /// The floor camera and its yaw (for the objects): the helicopter's attitude, in the C64's fixed point
    /// (the HUD's projection).
    #[inline(never)]
    pub fn camera(&self) -> (FloorCam, u16) {
        let m = Matrix14::orientation(self.yaw16(), self.pitch16() as u16, self.roll16() as u16);
        (FloorCam { u: self.u88(), v: self.v88(), h: self.h88().clamp(0, 65535) as u16, r: m.m }, self.yaw16())
    }

    /// The inverse of [`Agent::to_bytes`] (the airframe at rest, calm).
    pub fn from_bytes(b: &[u8]) -> Self {
        let w = |k: usize| u16::from_le_bytes([b[16 + 2 * k], b[17 + 2 * k]]);
        let d = |k: usize| i32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
        let mut a = Agent {
            t: d(0) as u32,
            u: d(4) as f32 / 256.0,
            v: d(8) as f32 / 256.0,
            h: d(12) as f32 / 256.0,
            yaw: crate::math::from_bin(w(0)),
            speed: w(1) as i16 as f32 / 16384.0,
            roll: from_bin_signed(w(2) as i16),
            pitch: from_bin_signed(w(3) as i16),
            climb: w(4) as i16 as f32 / 256.0,
            wu: w(5) as i16,
            wv: w(6) as i16,
            seed: w(7),
            steer: from_bin_signed(w(8) as i16),
            action: b[34],
            grounded: b[35],
            input: b[36],
            mode: b[37],
            throttle: b[38],
            deck: b[39],
            du: i16::from_le_bytes([b[40], b[41]]) as f32 / 16.0,
            dv: i16::from_le_bytes([b[42], b[43]]) as f32 / 16.0,
            dyaw: crate::math::from_byte(b[44]),
            combat: b[45],
            learned: [b[46], b[47]],
            ..Self::new()
        };
        (a.body.hold, a.body.cmd) = (a.h, [a.roll, a.pitch]);
        a
    }

    /// The C64's 48 bytes (`layout::AGENT`; `tools/emu.py --start` pokes them), rounded to its fixed point.
    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut b = [0u8; Self::BYTES];
        b[0..4].copy_from_slice(&self.t.to_le_bytes());
        b[4..8].copy_from_slice(&self.u88().to_le_bytes());
        b[8..12].copy_from_slice(&self.v88().to_le_bytes());
        b[12..16].copy_from_slice(&self.h88().to_le_bytes());
        let climb = (self.climb * 256.0).round() as i16 as u16;
        for (k, w) in [self.yaw16(), self.vf16() as u16, self.roll16() as u16, self.pitch16() as u16, climb, self.wu as u16, self.wv as u16, self.seed, to_bin(self.steer)]
            .into_iter()
            .enumerate()
        {
            b[16 + 2 * k..18 + 2 * k].copy_from_slice(&w.to_le_bytes());
        }
        b[34] = self.action;
        b[35] = self.grounded;
        b[36] = self.input;
        b[37] = self.mode;
        b[38] = self.throttle;
        b[39] = self.deck;
        b[40..42].copy_from_slice(&((self.du * 16.0).round() as i16).to_le_bytes());
        b[42..44].copy_from_slice(&((self.dv * 16.0).round() as i16).to_le_bytes());
        b[44] = to_byte(self.dyaw);
        b[45] = self.combat;
        b[46..48].copy_from_slice(&self.learned);
        b
    }
}

/// The agent after `t` ticks from boot, on a baked image (host: the reference the C64 must match).
pub fn at(mut reu: &[u8], t: u32) -> Agent {
    let mut a = Agent::boot();
    a.fly(&mut reu, t);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_distinct_controls_move_one_airframe_for_one_world_tick() {
        let mut a = Agent::new();
        let mut reu = &[][..]; // between decisions, high above the ground
        a.t = LIFT + 1;
        a.grounded = 0;
        a.h = 20.0;
        a.yaw = 1.0; // away from the wrap at north
        a.body.hold = a.h;
        a.player_half(&mut reu);
        assert_eq!(a.t, LIFT + 1);
        assert!(a.body.half.is_none()); // autopilot still uses whole steps
        a.take_over();
        let start = a;
        let right = Stick { bank: 1.0, height: 1.0, pedal: 1.0, speed: 1.0 };
        let left = Stick { bank: -1.0, height: -1.0, pedal: -1.0, speed: 0.0 };
        a.stick = Some(right);
        a.player_half(&mut reu);
        assert_eq!(a.t, start.t);
        assert!(a.body.half.is_some());
        assert!(a.roll > 0.0 && a.yaw > start.yaw);
        assert!((a.held - start.held - HEIGHT_RATE * 0.5).abs() < 0.00001);
        let midway = a;
        a.player_half(&mut reu);
        assert_eq!(a, midway);
        a.stick = Some(left);
        a.step(&mut reu);
        assert_eq!(a.t, start.t + 1);
        assert!(a.body.half.is_none());
        assert!((a.held - start.held).abs() < 0.00001);
        let mut latest_only = start;
        latest_only.stick = Some(left);
        latest_only.step(&mut reu);
        assert!(a.roll > latest_only.roll && a.yaw > latest_only.yaw);
        assert_eq!(a.body.rng, latest_only.body.rng);
        assert_eq!(a.body.phase, latest_only.body.phase);
        let mut held = midway;
        held.step(&mut reu);
        assert!((held.held - start.held - HEIGHT_RATE).abs() < 0.00001);
        assert!(held.roll > a.roll);
    }
}

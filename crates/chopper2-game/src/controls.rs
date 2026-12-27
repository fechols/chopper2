//! The controls as every platform reads them: what the keyboard and the gamepads hold (`Keys`, `Pad`,
//! filled in by the platform: SDL3 on the PC and the Pi, the console's input on Zeus) made into what the
//! player did this frame (`Input`), and what the gamepad's motors do about what the helicopter feels.
//!
//! The C64's joystick was digital; the Xbox controller's two sticks and triggers are not, and fly the
//! helicopter as `agent::Stick` (docs/sound-and-controls.md):
//!
//! - Left stick: forward is the speed (let go: a flare to a hover; back: a harder one), sideways the bank.
//!   Clicked: the speed held (the cruise hold) until the stick, let go, moves again.
//! - Right stick: sideways the pedals (the nose turned flat), up and down the height the copilot holds
//!   over the ground (held down in a hover: a landing; held up on the ground: the lift). With LB held it
//!   is the pilot's head instead, which comes back when LB is let go.
//! - RT the gun, RB a missile, LT the focus (the view zoomed in, the sticks finer).
//! - A accepts (landed with no offer: loads or unloads), B skips, X repeats the last radio message, Y
//!   hands the helicopter back to the autopilot. Start pauses. Back, held a second, quits.
//! - The right stick clicked: the night vision, auto, on, off in turn.
//! - The D-pad is the left stick, digital.
//!
//! With more than one gamepad, any of them flies (their sticks add up) and all of them rumble.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use chopper::agent::Stick;

/// The sticks' dead zone and where they are full (of the axis' travel), and the triggers'.
const DEAD: f32 = 0.15;
const FULL: f32 = 0.95;
const TRIGGER_DEAD: f32 = 0.06;
/// The right trigger past this fires the gun.
const TRIGGER_FIRES: f32 = 0.25;
/// The digital controls' bank (the keyboard's, the D-pad's), of the stick's full one: the C64's 25°.
pub const DIGITAL_BANK: f32 = 25.0 / 35.0;
/// In full focus, the bank and the pedals are this much of themselves.
const FOCUS_FINE: f32 = 0.5;
/// The head follows the stick by this much of what is left, a frame.
const LOOK_EASE: f32 = 0.2;
/// Back held this long quits (milliseconds).
const QUIT_HOLD_MS: u64 = 1000;
/// A rumble is asked for this long, and asked again after this long while it lasts (a motor left on
/// stops by itself if the game does).
const RUMBLE_MS: u32 = 700;
const RUMBLE_AGAIN_MS: u64 = 400;

/// An axis (−32768..=32767) as −1..=1: 0 inside the dead zone, ±1 from `FULL` out, straight between.
pub fn axis(raw: i16) -> f32 {
    let x = raw as f32 / 32767.0;
    ((x.abs() - DEAD) / (FULL - DEAD)).clamp(0.0, 1.0).copysign(x)
}

/// The same, finer near the centre (the bank, the pedals, the head): 40% straight, 60% cubed.
pub fn fine(raw: i16) -> f32 {
    let x = axis(raw);
    x * (0.4 + 0.6 * x * x)
}

/// A trigger (0..=32767) as 0..=1.
pub fn trigger(raw: i16) -> f32 {
    ((raw as f32 / 32767.0 - TRIGGER_DEAD) / (FULL - TRIGGER_DEAD)).clamp(0.0, 1.0)
}

/// How the controls are read (`play`'s options).
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The right stick's up and down the other way round (pulled back: up, and the head's too).
    pub invert_y: bool,
    /// The sticks swapped.
    pub southpaw: bool,
    pub rumble: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { invert_y: false, southpaw: false, rumble: true }
    }
}

/// What the helicopter feels this frame, for the rumble.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feel {
    /// The player's damage and missiles left (a rise is a hit, a fall a launch).
    pub damage: u8,
    pub missiles: u8,
    /// The seeker's lock, 0..=1 (1: locked).
    pub lock: f32,
    /// The gun is firing.
    pub gun: bool,
    pub grounded: bool,
    /// Sinking, texels a tick (the touchdown's weight).
    pub sink: f32,
    /// The rotor's shudder and the gusts, 0..=1.
    pub air: f32,
    /// Shot down this frame.
    pub down: bool,
    /// The game stands still (paused): nothing rumbles.
    pub still: bool,
    /// A thunderclap reaching the helicopter this frame: how loud, 0..=1 (0: none).
    pub thunder: f32,
}

/// A gamepad's buttons (`Pad::buttons`).
pub mod button {
    pub const UP: u16 = 1;
    pub const DOWN: u16 = 2;
    pub const LEFT: u16 = 4;
    pub const RIGHT: u16 = 8;
    /// A, B, X, Y as the Xbox controller has them (south, east, west, north).
    pub const A: u16 = 0x10;
    pub const B: u16 = 0x20;
    pub const X: u16 = 0x40;
    pub const Y: u16 = 0x80;
    pub const LB: u16 = 0x100;
    pub const RB: u16 = 0x200;
    pub const START: u16 = 0x400;
    pub const BACK: u16 = 0x800;
    /// The sticks' clicks.
    pub const LEFT_STICK: u16 = 0x1000;
    pub const RIGHT_STICK: u16 = 0x2000;
}

/// A gamepad as it is held: the sticks (x, y; -32768..=32767, right and down positive), the triggers
/// (0..=32767) and the buttons (`button`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Pad {
    pub left: (i16, i16),
    pub right: (i16, i16),
    pub triggers: (i16, i16),
    pub buttons: u16,
}

/// The keyboard as it is held: each control's key (which keys, the platform says).
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub pedal_left: bool,
    pub pedal_right: bool,
    pub up: bool,
    pub down: bool,
    pub gun: bool,
    pub missile: bool,
    pub focus: bool,
    pub accept: bool,
    pub skip: bool,
    pub repeat: bool,
    pub cruise: bool,
    pub auto: bool,
    pub nv: bool,
    pub pause: bool,
}

/// One rumble: the low and the high motor's strength.
pub type Rumble = (u16, u16);

/// What the gamepads' motors are told this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shake {
    /// The motors, and for how many milliseconds (none: as they were told last).
    pub motors: Option<(Rumble, u32)>,
    /// The right trigger's own motor, where a gamepad has one, for 50 ms (0: nothing).
    pub trigger: u16,
}

pub struct Controls {
    opts: Options,
    /// The command buttons held last poll (`port::command` bits), for their presses; and pause.
    held: u8,
    /// The night vision's switch was held last poll.
    nv_held: bool,
    pause_held: bool,
    /// Since when Back has been held (milliseconds).
    back: Option<u64>,
    /// The head now (pitch, heading; -1..=1).
    look: (f32, f32),
    /// The rumble: what was felt last frame (none yet: the first only begins it), a blow still playing
    /// (and its frames left), what the motors were last told and when.
    last: Option<Feel>,
    blow: (Rumble, u32),
    sent: Rumble,
    since: u64,
    frame: u32,
}

/// What the player did this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub menu_keys: u16,
    /// `agent::input` bits: the gun and the missile only (the sticks are `stick`).
    pub bits: u8,
    pub stick: Stick,
    /// Commands pressed this frame (`port::command` bits). They do not take the helicopter from the
    /// autopilot.
    pub cmd: u8,
    /// The pilot's head: up, and to the right (−1..=1 each).
    pub look: (f32, f32),
    /// The focus, 0..=1.
    pub focus: f32,
    /// Pause pressed this frame.
    pub pause: bool,
    pub quit: bool,
    /// The night vision's switch was pressed (N, or the click of the right stick): auto, on, off in turn.
    pub nv: bool,
}

impl Controls {
    pub fn new(opts: Options) -> Self {
        Self { opts, held: 0, pause_held: false, nv_held: false, back: None, look: (0.0, 0.0), last: None, blow: ((0, 0), 0), sent: (0, 0), since: 0, frame: 0 }
    }

    /// A gamepad was plugged in: its motors have been told nothing yet.
    pub fn plugged(&mut self) {
        self.sent = (0, 0);
    }

    /// What the player did, from what is held at `now_ms` (any clock that goes on, milliseconds); and
    /// what the motors do about `feel`.
    pub fn poll(&mut self, keys: &Keys, pads: &[Pad], feel: &Feel, now_ms: u64) -> (Input, Shake) {
        (self.sample(keys, pads, now_ms, LOOK_EASE), self.rumble(feel, !pads.is_empty(), now_ms))
    }

    /// The head has the same response in seconds at two polls a tick.
    /// Only whole ticks advance the gamepad's rumble envelopes.
    pub fn poll_120(&mut self, keys: &Keys, pads: &[Pad], feel: &Feel, now_ms: u64, whole: bool) -> (Input, Shake) {
        let input = self.sample(keys, pads, now_ms, 1.0 - (1.0 - LOOK_EASE).sqrt());
        let shake = if whole { self.rumble(feel, !pads.is_empty(), now_ms) } else { Shake::default() };
        (input, shake)
    }

    fn sample(&mut self, keys: &Keys, pads: &[Pad], now_ms: u64, look_ease: f32) -> Input {
        use chopper::agent::input as bit;
        use chopper::port::command;
        let mut out = Input::default();
        let mut held = 0u8;
        let pair = |neg: bool, pos: bool| pos as i8 as f32 - neg as i8 as f32;
        // The keyboard: every control full on (the bank the C64's).
        let mut st = Stick { speed: pair(keys.back, keys.forward), bank: pair(keys.left, keys.right) * DIGITAL_BANK, pedal: pair(keys.pedal_left, keys.pedal_right), height: pair(keys.down, keys.up) };
        if keys.gun {
            out.bits |= bit::FIRE;
        }
        if keys.missile {
            out.bits |= bit::FIRE2;
        }
        if keys.focus {
            out.focus = 1.0;
        }
        for (k, c) in [(keys.accept, command::ACCEPT), (keys.skip, command::SKIP), (keys.repeat, command::REPEAT), (keys.cruise, command::CRUISE), (keys.auto, command::AUTO)] {
            if k {
                held |= c;
            }
        }
        let mut nv = keys.nv;
        let mut pause = keys.pause;
        let mut look = (0.0, 0.0);
        let mut back = false;
        for p in pads {
            let on = |b: u16| p.buttons & b != 0;
            let (l, r) = if self.opts.southpaw { (p.right, p.left) } else { (p.left, p.right) };
            // (The sticks read down and right positive.)
            let up = if self.opts.invert_y { 1.0 } else { -1.0 };
            let dpad = (pair(on(button::LEFT), on(button::RIGHT)), pair(on(button::DOWN), on(button::UP)));
            let add = |a: f32, b: f32| (a + b).clamp(-1.0, 1.0);
            st.speed = add(st.speed, -axis(l.1) + dpad.1);
            st.bank = add(st.bank, fine(l.0) + dpad.0 * DIGITAL_BANK);
            if on(button::LB) {
                look = (add(look.0, up * fine(r.1)), add(look.1, fine(r.0)));
            } else {
                st.pedal = add(st.pedal, fine(r.0));
                st.height = add(st.height, up * axis(r.1));
            }
            out.focus = out.focus.max(trigger(p.triggers.0));
            if trigger(p.triggers.1) > TRIGGER_FIRES {
                out.bits |= bit::FIRE;
            }
            if on(button::RB) {
                out.bits |= bit::FIRE2;
            }
            // (The hold is the click of the speed's stick; the night vision the click of the other.)
            let (click, other) = if self.opts.southpaw { (button::RIGHT_STICK, button::LEFT_STICK) } else { (button::LEFT_STICK, button::RIGHT_STICK) };
            nv |= on(other);
            for (k, c) in [(button::A, command::ACCEPT), (button::B, command::SKIP), (button::X, command::REPEAT), (button::Y, command::AUTO), (click, command::CRUISE)] {
                if on(k) {
                    held |= c;
                }
            }
            pause |= on(button::START);
            back |= on(button::BACK);
        }
        self.back = if back { self.back.or(Some(now_ms)) } else { None };
        out.quit = self.back.is_some_and(|since| now_ms.saturating_sub(since) >= QUIT_HOLD_MS);
        // In focus the turns are finer.
        let turn = 1.0 - (1.0 - FOCUS_FINE) * out.focus;
        st.bank *= turn;
        st.pedal *= turn;
        out.stick = st;
        // The head eases to where the stick points, and back.
        for (x, to) in [(&mut self.look.0, look.0), (&mut self.look.1, look.1)] {
            *x += (to - *x) * look_ease;
            if to == 0.0 && x.abs() < 0.002 {
                *x = 0.0;
            }
        }
        out.look = self.look;
        // Presses only: a held button commands once.
        out.cmd = held & !self.held;
        self.held = held;
        out.nv = nv && !self.nv_held;
        self.nv_held = nv;
        out.menu_keys = [keys.forward,keys.back,keys.left,keys.right,keys.accept,keys.skip].into_iter().enumerate().fold(0,|b,(i,down)| b | ((down as u16)<<i)) | (pads.iter().fold(0,|b,p|b|p.buttons)&63);
        out.pause = pause && !self.pause_held;
        self.pause_held = pause;
        out
    }

    /// The rumble, from what the helicopter feels: a blow (a hit, a missile away, a touchdown, shot down)
    /// plays out; under it the gun's beat, the seeker's pulse (quicker as the lock builds) and the air.
    /// The low motor is the heavy one. The triggers' own motors, where there are any, beat with the gun.
    fn rumble(&mut self, f: &Feel, pads: bool, now_ms: u64) -> Shake {
        self.frame = self.frame.wrapping_add(1);
        // (The first frame has nothing before it to differ from: no blow for how the game began.)
        let last = self.last.replace(*f).unwrap_or(*f);
        if !self.opts.rumble || !pads {
            return Shake::default();
        }
        let mut blow = |r: Rumble, frames: u32| {
            if r.0 >= self.blow.0.0 || self.blow.1 == 0 {
                self.blow = (r, frames);
            }
        };
        if f.down && !last.down {
            blow((0xFFFF, 0xC000), 50);
        } else if f.damage > last.damage {
            // A harder hit, a harder blow.
            let k = ((f.damage - last.damage) as u32 * 0x1000).min(0x7000) as u16;
            blow((0x8000 + k, 0x6000), 14);
        }
        if f.missiles < last.missiles {
            blow((0x7000, 0xB000), 10);
        }
        if f.grounded && !last.grounded {
            let k = (last.sink.max(0.0) * 4.0e5).min(40_000.0) as u16;
            blow((0x3000 + k, 0x2000), 9);
        }
        // Thunder near enough to feel: the low motor, longer than a hit.
        if f.thunder > 0.3 {
            let k = f.thunder.min(1.0);
            blow(((k * 24000.0) as u16, (k * 6000.0) as u16), 26);
        }
        let mut want: Rumble = (0, 0);
        let mut shake = Shake::default();
        if f.still {
            self.blow.1 = 0;
        } else if self.blow.1 > 0 {
            want = self.blow.0;
            self.blow.1 -= 1;
        } else {
            let air = (f.air.clamp(0.0, 1.0) * 9000.0) as u16;
            want = (air, air / 2);
            if f.gun && self.frame % 6 < 3 {
                want = (want.0.max(0x2800), want.1.max(0x5000));
                shake.trigger = 0x6000;
            }
            // The seeker: a tick every 30 frames at first, every 8 locked.
            if f.lock > 0.0 {
                let period = (30.0 - 22.0 * f.lock.min(1.0)) as u32;
                if self.frame % period.max(8) < 2 {
                    want.1 = want.1.max(if f.lock >= 1.0 { 0x5000 } else { 0x2C00 });
                }
            }
        }
        // (Told only when it changes, and again while it lasts: a motor left on stops by itself if the
        // game does.)
        if want != self.sent || (want != (0, 0) && now_ms.saturating_sub(self.since) >= RUMBLE_AGAIN_MS) {
            shake.motors = Some((want, if want == (0, 0) { 0 } else { RUMBLE_MS }));
            (self.sent, self.since) = (want, now_ms);
        }
        shake
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stick at rest (and a worn one, a tenth off) reads exactly nothing; pushed home, exactly full,
    /// either way; between, it rises all the way, and the fine curve lies under the straight one.
    #[test]
    fn the_sticks_have_a_dead_zone_and_reach_full() {
        for raw in [0, 1500, -1500, 3200, -3200] {
            assert_eq!((axis(raw), fine(raw)), (0.0, 0.0), "{raw}");
        }
        for (raw, full) in [(i16::MAX, 1.0), (i16::MIN, -1.0), (32_000, 1.0), (-32_000, -1.0)] {
            assert_eq!((axis(raw), fine(raw)), (full, full), "{raw}");
        }
        let mut last = (0.0, 0.0);
        for raw in (0..=i16::MAX).step_by(64) {
            let now = (axis(raw), fine(raw));
            assert!(now.0 >= last.0 && now.1 >= last.1, "{raw}");
            assert!(now.1 <= now.0 && axis(-raw) == -now.0 && fine(-raw) == -now.1, "{raw}");
            last = now;
        }
        // Half the stick: a little under half the speed, a quarter of the bank.
        let half = (axis(16_384), fine(16_384));
        assert!((0.4..0.5).contains(&half.0) && (0.2..0.3).contains(&half.1), "{half:?}");
    }

    #[test]
    fn the_triggers_rest_at_nothing_and_pull_to_full() {
        assert_eq!((trigger(0), trigger(1500), trigger(i16::MAX), trigger(31_500)), (0.0, 0.0, 1.0, 1.0));
        assert!(trigger(16_384) > TRIGGER_FIRES);
    }
}

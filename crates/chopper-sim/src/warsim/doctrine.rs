//! What each side's units have learned (todo_war.md, W9), after the way IMPACT HD's fighters learn.
//!
//! A few of a unit's decisions are choices with a probability, not rules: to get away when badly hurt
//! under fire or fight on, to close on a foe seen out of range or keep to its orders, for a gun to shift
//! its position when shot at or stay and shoot. The probabilities are a side's **doctrine**: one byte a
//! choice for each kind of unit (out of 256, the chance of the bolder way), shared by every unit of
//! that kind on that side, since a squad or a tank does not live long enough to learn anything alone.
//!
//! Every ten seconds each unit draws its **nerve** (a random byte): for those ten seconds it takes the
//! bold way of a choice when its nerve is under the doctrine's byte for it, so it does not dither. When
//! the ten seconds are up (or it dies), the trade it made is the lesson: the damage it did less the
//! damage it took. A trade better than `LESSON` moves each choice it faced towards the way it took, a
//! worse one away, a step at a time, kept between `MIN` and `MAX` so that no way is ever given up for
//! good and a side can learn again when its enemy changes. The player's fire counts as any other: an
//! enemy that loses guns to the helicopter learns what to do about it.
//!
//! Whole numbers and the war's own dice only: the same war learns the same things on every machine.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::kinds::KINDS;

/// The choices.
pub mod choice {
    /// Badly hurt and under fire: get away (bold: fight on).
    pub const STAND: usize = 0;
    /// A foe seen out of range: close on it (the bold way) or keep to its orders.
    pub const CLOSE: usize = 1;
    /// A gun shot at: stay and shoot (bold), or shift its position.
    pub const STAY: usize = 2;
    pub const COUNT: usize = 3;
    pub const NAMES: [&str; COUNT] = ["stand when hurt", "close on a foe", "stay under fire"];
}

/// What a side knows before it has learned anything: the war as it was fought before there was
/// learning (hurt, units got away; a foe in sight was closed on), with guns as likely to shift as not.
pub const PRIOR: [u8; choice::COUNT] = [24, 232, 128];
pub const MIN: u8 = 16;
pub const MAX: u8 = 240;
/// A lesson moves a choice this much.
pub const STEP: u8 = 4;
/// A trade this far from even is a lesson (hit points).
pub const LESSON: i32 = 4;
/// A unit's nerve lasts this long (ticks): ten seconds.
pub const WINDOW: u32 = 600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doctrine {
    /// `[side][kind][choice]`: the chance, out of 256, of the bold way.
    pub w: [[[u8; choice::COUNT]; KINDS]; 2],
    /// Lessons taken, by side.
    pub lessons: [u32; 2],
}

impl Default for Doctrine {
    fn default() -> Self {
        Doctrine { w: [[PRIOR; KINDS]; 2], lessons: [0; 2] }
    }
}

impl Doctrine {
    /// Whether a unit of `side` and `kind` with this `nerve` takes the bold way of choice `c`.
    pub fn bold(&self, side: u8, kind: usize, c: usize, nerve: u8) -> bool {
        nerve < self.w[side as usize][kind][c]
    }

    /// The lesson of a trade (damage done less damage taken) for a unit that faced the choices in
    /// `tried` (a bit each) with this `nerve`.
    pub fn learn(&mut self, side: u8, kind: usize, tried: u8, nerve: u8, trade: i32) {
        if tried == 0 || trade.abs() < LESSON {
            return;
        }
        for c in 0..choice::COUNT {
            if tried & 1 << c == 0 {
                continue;
            }
            let w = &mut self.w[side as usize][kind][c];
            let bold = nerve < *w;
            // Good: more of what it did. Bad: less.
            *w = if bold == (trade > 0) { w.saturating_add(STEP).min(MAX) } else { w.saturating_sub(STEP).max(MIN) };
        }
        self.lessons[side as usize] += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Good trades the bold way make a side bolder, bad ones warier, never past the limits; a choice
    /// not faced is not touched.
    #[test]
    fn lessons_move_the_choice_taken() {
        let mut d = Doctrine::default();
        let k = 3;
        let was = d.w[1][k];
        // Nerve 0 is always bold.
        d.learn(1, k, 1 << choice::STAND, 0, 10);
        assert_eq!(d.w[1][k][choice::STAND], was[choice::STAND] + STEP);
        assert_eq!((d.w[1][k][choice::CLOSE], d.w[0][k]), (was[choice::CLOSE], was));
        d.learn(1, k, 1 << choice::STAND, 0, -10);
        assert_eq!(d.w[1][k][choice::STAND], was[choice::STAND]);
        // Nerve 255 is never bold: a good trade the wary way makes it warier.
        d.learn(1, k, 1 << choice::CLOSE, 255, 10);
        assert_eq!(d.w[1][k][choice::CLOSE], was[choice::CLOSE] - STEP);
        // An even trade teaches nothing.
        d.learn(1, k, 7, 0, LESSON - 1);
        assert_eq!(d.lessons, [0, 3]);
        for _ in 0..200 {
            d.learn(0, k, 7, 0, 50);
        }
        assert_eq!(d.w[0][k], [MAX; choice::COUNT]);
        for _ in 0..200 {
            d.learn(0, k, 7, 0, -50);
        }
        // (At the limit a nerve of 0 is still bold: it stays in play.)
        assert_eq!(d.w[0][k], [MIN; choice::COUNT]);
    }
}

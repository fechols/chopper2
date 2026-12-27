//! Each kind's actions for the planner, and how an entity picks its goal.
//!
//! Facts are worked out from the entity's own senses each time it thinks (`War::facts`); the goal follows
//! from them and its order: get away when badly hurt under fire, fight what it can reach, else do what
//! its group asked (infantry ordered into a site stand in it: that is what takes it). The planner then
//! chooses how: infantry going far board their APC and ride rather than walk; a mounted squad that has
//! arrived gets out first; a squad shot at in its APC gets out to fight.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{Entity, Order};
use super::goap::{Act, Op};
use super::kinds::Kind;

pub const MOUNTED: u32 = 1;
pub const HAS_RIDE: u32 = 2;
pub const AT_DEST: u32 = 4;
pub const SEES_FOE: u32 = 8;
pub const IN_RANGE: u32 = 16;
pub const WEAK: u32 = 32;
pub const UNDER_FIRE: u32 = 64;
/// A target worth closing on (near enough its post, for a garrison).
pub const MAY_CLOSE: u32 = 128;
/// Under a quarter of its ammunition left.
pub const SHORT: u32 = 1 << 11;
/// Goals only (never true of a state).
pub const ENGAGED: u32 = 1 << 8;
pub const SAFE: u32 = 1 << 9;
pub const HOLDING: u32 = 1 << 10;
pub const REARMED: u32 = 1 << 12;
/// Woods within a short run (infantry, when it matters: weak and under fire).
pub const COVER_NEAR: u32 = 1 << 13;
/// Goal only: a gun that has been shot at has moved.
pub const SHIFTED: u32 = 1 << 14;

const fn op(act: Act, need: u32, not: u32, set: u32, clear: u32, cost: u8) -> Op {
    Op { act, need, not, set, clear, cost }
}

const INFANTRY: [Op; 10] = [
    op(Act::Board, HAS_RIDE, MOUNTED, MOUNTED, 0, 1),
    op(Act::Ride, MOUNTED, 0, AT_DEST, 0, 1),
    op(Act::Dismount, MOUNTED, 0, 0, MOUNTED, 1),
    op(Act::Move, 0, MOUNTED, AT_DEST, 0, 6),
    op(Act::Close, SEES_FOE | MAY_CLOSE, MOUNTED, IN_RANGE, 0, 2),
    op(Act::Engage, IN_RANGE, MOUNTED, ENGAGED, 0, 1),
    op(Act::Capture, AT_DEST, MOUNTED, HOLDING, 0, 1),
    op(Act::FallBack, 0, MOUNTED, SAFE, AT_DEST, 3),
    op(Act::Resupply, SHORT, MOUNTED, REARMED, AT_DEST, 2),
    // Into the woods near by rather than the long way back to a site.
    op(Act::Cover, COVER_NEAR, MOUNTED, SAFE, AT_DEST, 1),
];
const VEHICLE: [Op; 5] = [
    op(Act::Move, 0, 0, AT_DEST, 0, 2),
    op(Act::Close, SEES_FOE | MAY_CLOSE, 0, IN_RANGE, 0, 2),
    op(Act::Engage, IN_RANGE, 0, ENGAGED, 0, 1),
    op(Act::FallBack, 0, 0, SAFE, AT_DEST, 3),
    op(Act::Resupply, SHORT, 0, REARMED, AT_DEST, 2),
];
/// AA guns hold where they are put and shoot; they do not chase. Shot at, they shift.
const AA: [Op; 5] = [
    op(Act::Move, 0, 0, AT_DEST, 0, 2),
    op(Act::Engage, IN_RANGE, 0, ENGAGED, 0, 1),
    op(Act::FallBack, 0, 0, SAFE, AT_DEST, 3),
    op(Act::Resupply, SHORT, 0, REARMED, AT_DEST, 2),
    op(Act::Relocate, UNDER_FIRE, 0, SHIFTED, AT_DEST, 1),
];
/// Trucks run.
const TRUCK: [Op; 2] = [op(Act::Move, 0, 0, AT_DEST, 0, 2), op(Act::FallBack, 0, 0, SAFE, AT_DEST, 3)];
const BUNKER: [Op; 1] = [op(Act::Engage, IN_RANGE, 0, ENGAGED, 0, 1)];

pub fn ops(kind: Kind) -> &'static [Op] {
    match kind {
        Kind::Infantry => &INFANTRY,
        // (An armed boat keeps to its patrol, as a ship to its course: it fires as it goes.)
        Kind::Truck | Kind::Freighter | Kind::Gunboat | Kind::MissileBoat => &TRUCK,
        Kind::Apc | Kind::Tank | Kind::Gunship => &VEHICLE,
        Kind::Aa => &AA,
        Kind::Bunker | Kind::Sam | Kind::Radar => &BUNKER,
    }
}

/// The goal for `e` with facts `f`, most pressing first; then a fall-back goal if that one has no plan.
/// `bold` answers a learned choice (`doctrine::choice`) for this unit, and notes that it was faced.
pub fn goals(e: &Entity, f: u32, bold: &mut dyn FnMut(usize) -> bool) -> [u32; 2] {
    use super::doctrine::choice;
    let mobile = e.kind.stats().moves.is_some();
    let ordered = match e.order {
        Order::Assault { .. } | Order::Hold { .. } if e.kind == Kind::Infantry => HOLDING,
        _ => AT_DEST,
    };
    // A squad riding along does not get out for every foe it glimpses, only when shot at.
    let riding_calm = f & MOUNTED != 0 && f & UNDER_FIRE == 0;
    // Haulers run from fire; the rest only when badly hurt.
    if e.kind.hauler() && f & UNDER_FIRE != 0 {
        return [SAFE, ordered];
    }
    // (Learned: badly hurt under fire, most get away; some sides learn to stand.)
    if mobile && f & WEAK != 0 && f & UNDER_FIRE != 0 && !matches!(e.order, Order::Hold { .. }) && e.kind != Kind::Infantry && !bold(choice::STAND) {
        return [SAFE, ordered];
    }
    // Short of ammunition: back for more (a garrison is rearmed where it stands).
    if f & SHORT != 0 && !matches!(e.order, Order::Hold { .. }) {
        return [REARMED, ordered];
    }
    if e.kind == Kind::Infantry && f & WEAK != 0 && f & UNDER_FIRE != 0 && !matches!(e.order, Order::Hold { .. } | Order::Assault { .. }) && !bold(choice::STAND) {
        return [SAFE, ordered];
    }
    // A gun under fire that is still whole shifts its position (it goes back to its order when the fire
    // stops).
    // (Learned: how readily.)
    if e.kind == Kind::Aa && f & UNDER_FIRE != 0 && f & WEAK == 0 && !bold(choice::STAY) {
        return [SHIFTED, ordered];
    }
    let withdrawing = matches!(e.order, Order::Withdraw { .. });
    // In range, it fights. A foe seen out of range: learned, whether to close on it or keep to its orders.
    if !riding_calm && !withdrawing && (f & IN_RANGE != 0 || (f & (SEES_FOE | MAY_CLOSE) == SEES_FOE | MAY_CLOSE && bold(choice::CLOSE))) {
        return [ENGAGED, ordered];
    }
    [ordered, ordered]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::warsim::goap::plan;

    fn acts(kind: Kind, start: u32, goal: u32) -> Vec<Act> {
        let o = ops(kind);
        let p = plan(o, start, goal).expect("a plan");
        p.ops[..p.len as usize].iter().map(|&i| o[i as usize].act).collect()
    }

    #[test]
    fn infantry_ride_rather_than_walk_and_get_out_to_take_a_site() {
        assert_eq!(acts(Kind::Infantry, HAS_RIDE, HOLDING), [Act::Board, Act::Ride, Act::Dismount, Act::Capture]);
        assert_eq!(acts(Kind::Infantry, 0, HOLDING), [Act::Move, Act::Capture]);
        assert_eq!(acts(Kind::Infantry, MOUNTED | SEES_FOE | MAY_CLOSE, ENGAGED), [Act::Dismount, Act::Close, Act::Engage]);
        assert_eq!(acts(Kind::Tank, SEES_FOE | MAY_CLOSE, ENGAGED), [Act::Close, Act::Engage]);
        // An AA gun does not chase: no plan to engage what is out of range.
        assert!(plan(ops(Kind::Aa), SEES_FOE | MAY_CLOSE, ENGAGED).is_none());
        // Short of ammunition: rearm (a squad gets out of its APC first).
        assert_eq!(acts(Kind::Tank, SHORT, REARMED), [Act::Resupply]);
        assert_eq!(acts(Kind::Infantry, SHORT | MOUNTED, REARMED), [Act::Dismount, Act::Resupply]);
        // Weak and under fire: the woods near by if there are any, else back to a site.
        assert_eq!(acts(Kind::Infantry, COVER_NEAR | UNDER_FIRE | WEAK, SAFE), [Act::Cover]);
        assert_eq!(acts(Kind::Infantry, UNDER_FIRE | WEAK, SAFE), [Act::FallBack]);
        assert_eq!(acts(Kind::Aa, UNDER_FIRE | IN_RANGE, SHIFTED), [Act::Relocate]);
    }
}

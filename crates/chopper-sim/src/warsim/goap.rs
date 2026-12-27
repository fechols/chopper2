//! A small goal-oriented action planner, run by every entity for itself.
//!
//! A state is a bitset of facts; an action (`Op`) needs some facts true and some false, and sets and
//! clears others. A plan is the cheapest sequence of at most `DEPTH` actions that makes every bit of the
//! goal true. Each kind has a dozen facts and a handful of actions, so plans are found in microseconds and
//! remembered (`Memo`): the same (kind, goal, state) always gives the same plan.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;

/// The most actions in a plan.
pub const DEPTH: usize = 4;

/// What an action does when carried out (the war's motion and fire read it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// Stand.
    Wait,
    /// Go to the order's point.
    Move,
    /// Go towards the target until in range.
    Close,
    /// Stand and fight the target.
    Engage,
    /// Go to the nearest friendly site.
    FallBack,
    /// Walk to the assigned carrier and get in.
    Board,
    /// Sit in the carrier until it has arrived.
    Ride,
    /// Get out.
    Dismount,
    /// Stand in the site (infantry: this is what takes it).
    Capture,
    /// Go to the nearest friendly site with ammunition to rearm (`economy`).
    Resupply,
    /// Go to cover near by (`Entity::spot`: woods) and stay in it.
    Cover,
    /// Shift to another position near by (`Entity::spot`): a gun that has been found.
    Relocate,
}

#[derive(Clone, Copy, Debug)]
pub struct Op {
    pub act: Act,
    pub need: u32,
    pub not: u32,
    pub set: u32,
    pub clear: u32,
    pub cost: u8,
}

impl Op {
    pub fn applies(&self, s: u32) -> bool {
        s & self.need == self.need && s & self.not == 0
    }
    pub fn apply(&self, s: u32) -> u32 {
        (s | self.set) & !self.clear
    }
}

/// A plan: indices into the kind's `Op` table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub ops: [u8; DEPTH],
    pub len: u8,
}

/// The cheapest plan from `start` to a state with every bit of `goal`, or `None`. Ties go to the shorter
/// plan, then to earlier ops in the table (deterministic).
pub fn plan(ops: &[Op], start: u32, goal: u32) -> Option<Plan> {
    use core::cmp::Reverse;
    use alloc::collections::BinaryHeap;
    if start & goal == goal {
        return Some(Plan::default());
    }
    // (cost, length, the ops so far as base-16 digits) ordered smallest first.
    let mut open = BinaryHeap::new();
    open.push(Reverse((0u32, 0u8, 0u32, start)));
    while let Some(Reverse((cost, len, code, s))) = open.pop() {
        if s & goal == goal {
            let mut p = Plan { len, ..Default::default() };
            for k in 0..len as usize {
                p.ops[k] = ((code >> (4 * (len as usize - 1 - k))) & 15) as u8;
            }
            return Some(p);
        }
        if len as usize == DEPTH {
            continue;
        }
        for (i, op) in ops.iter().enumerate() {
            if op.applies(s) {
                let next = op.apply(s);
                if next != s {
                    open.push(Reverse((cost + op.cost as u32, len + 1, code << 4 | i as u32, next)));
                }
            }
        }
    }
    None
}

/// Plans already found.
#[derive(Default)]
pub struct Memo {
    found: HashMap<(u8, u32, u32), Option<Plan>>,
    pub searches: u64,
    pub lookups: u64,
}

impl Memo {
    pub fn get(&mut self, kind: u8, ops: &[Op], start: u32, goal: u32) -> Option<Plan> {
        self.lookups += 1;
        if let Some(p) = self.found.get(&(kind, goal, start)) {
            return *p;
        }
        self.searches += 1;
        let p = plan(ops, start, goal);
        self.found.insert((kind, goal, start), p);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u32 = 1;
    const B: u32 = 2;
    const C: u32 = 4;

    #[test]
    fn the_cheapest_way_is_found() {
        let ops = [
            Op { act: Act::Move, need: 0, not: 0, set: C, clear: 0, cost: 9 },
            Op { act: Act::Board, need: 0, not: A, set: A, clear: 0, cost: 1 },
            Op { act: Act::Ride, need: A, not: 0, set: B, clear: 0, cost: 1 },
            Op { act: Act::Dismount, need: A | B, not: 0, set: C, clear: A, cost: 1 },
        ];
        let p = plan(&ops, 0, C).unwrap();
        assert_eq!(&p.ops[..p.len as usize], &[1, 2, 3]);
        // Already there: nothing to do.
        assert_eq!(plan(&ops, C, C).unwrap().len, 0);
        // A goal no action reaches.
        assert!(plan(&ops, 0, 8).is_none());
    }
}

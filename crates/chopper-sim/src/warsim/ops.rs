//! Operations (todo_war.md, W8): what a commander is about, as lasting things with phases.
//!
//! An operation wraps what the commander already does and changes none of it: an offensive is an attack
//! on a site from its forces gathering to the site taken or the attack given up; a defence is a site
//! under threat until the threat is gone or the site is; a supply run or an evacuation is a site's need
//! until it is met. They are worked out from the commander's tasks each time it thinks (every five
//! seconds) and from the group fighting for the site, keep their number from one time to the next, and
//! stay on the list a minute after they close, with how they ended. Stories (`mission`) follow them.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::commander::{Task, TaskKind};
use super::group::{Phase, Role};
use super::war::War;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpKind {
    Offensive,
    Defence,
    Supply,
    Evacuation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpPhase {
    /// An offensive's forces assembling at their rally.
    Gathering,
    /// On the way to the objective.
    Advancing,
    /// At it: the assault, or a defence under attack.
    Fighting,
    /// The attack given up, falling back.
    Withdrawing,
    /// A need standing (supply, wounded).
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The site taken, held, supplied, cleared of its wounded.
    Won,
    /// The site lost (a defence), or the attack beaten off.
    Lost,
    /// Called off with nothing decided.
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Op {
    /// Its number, from 1, unique in its commander's war.
    pub id: u16,
    pub kind: OpKind,
    pub site: u8,
    /// When it began (the war's tick), and when its phase did.
    pub since: u32,
    pub phase: OpPhase,
    pub phase_since: u32,
    /// How it ended and when; `None` while it goes on.
    pub closed: Option<(Outcome, u32)>,
}

/// A closed operation stays listed this long (ticks): a minute.
pub const KEPT: u32 = 60 * 60;

fn kind_of(t: &Task) -> Option<OpKind> {
    match t.kind {
        TaskKind::Attack => Some(OpKind::Offensive),
        TaskKind::Defend => Some(OpKind::Defence),
        TaskKind::Resupply => Some(OpKind::Supply),
        TaskKind::Medevac => Some(OpKind::Evacuation),
        TaskKind::Intercept => None,
    }
}

impl War {
    /// `side`'s operations brought up to date with its new tasks (which get their operation's number).
    pub(crate) fn operations(&mut self, side: u8, tasks: &mut [Task]) {
        let now = self.now;
        let me = side as usize;
        let mut ops = core::mem::take(&mut self.commanders[me].ops);
        ops.retain(|o| o.closed.is_none_or(|(_, at)| now.wrapping_sub(at) < KEPT));
        let mut live = vec![false; ops.len()];
        for t in tasks.iter_mut() {
            let Some(kind) = kind_of(t) else { continue };
            let phase = match kind {
                OpKind::Offensive => {
                    let group = self.groups.iter().find(|g| g.alive && g.side == side && g.role == Role::Assault && g.site == t.site);
                    match group.map(|g| g.phase) {
                        Some(Phase::Assemble) | None => OpPhase::Gathering,
                        Some(Phase::Move) => OpPhase::Advancing,
                        Some(Phase::Assault) | Some(Phase::Hold) => OpPhase::Fighting,
                        Some(Phase::Withdraw) => OpPhase::Withdrawing,
                    }
                }
                OpKind::Defence => OpPhase::Fighting,
                OpKind::Supply | OpKind::Evacuation => OpPhase::Waiting,
            };
            let k = match ops.iter().position(|o| o.closed.is_none() && o.kind == kind && o.site == t.site) {
                Some(k) => k,
                None => {
                    self.commanders[me].next_op += 1;
                    ops.push(Op { id: self.commanders[me].next_op, kind, site: t.site, since: now, phase, phase_since: now, closed: None });
                    live.push(false);
                    ops.len() - 1
                }
            };
            live[k] = true;
            if ops[k].phase != phase {
                (ops[k].phase, ops[k].phase_since) = (phase, now);
            }
            t.op = ops[k].id;
        }
        // Those with no task left have ended: how, by what became of the site.
        for (o, _) in ops.iter_mut().zip(&live).filter(|(o, live)| o.closed.is_none() && !**live) {
            let ours = self.sites[o.site as usize].owner == Some(side);
            let outcome = match (o.kind, ours) {
                (OpKind::Offensive, true) | (OpKind::Defence, true) | (OpKind::Supply, true) | (OpKind::Evacuation, true) => Outcome::Won,
                (OpKind::Offensive, false) if o.phase == OpPhase::Withdrawing => Outcome::Lost,
                (OpKind::Offensive, false) => Outcome::Off,
                (_, false) => Outcome::Lost,
            };
            o.closed = Some((outcome, now));
        }
        self.commanders[me].ops = ops;
    }

    /// `side`'s operation of `kind` at `site`: the one going on, else the one last closed.
    pub fn op_at(&self, side: u8, kind: OpKind, site: u8) -> Option<&Op> {
        let ops = &self.commanders[side as usize].ops;
        ops.iter().find(|o| o.closed.is_none() && o.kind == kind && o.site == site).or_else(|| ops.iter().rev().find(|o| o.kind == kind && o.site == site))
    }
}

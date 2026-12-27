//! Missions and stories: what the war asks of the player (todo_war.md, W6 to W8).
//!
//! The allied commander's open tasks (`warsim::commander`) are offered one at a time: an offer stands for
//! `OFFER` ticks on the HUD; Accept takes it, Skip turns it down and no other is made for `SNOOZE`; left
//! alone it lapses. A mission accepted is a list of objectives in stages: those of a stage are open
//! together, the next stage opens when every required one is done, and optional ones are passed over
//! when their stage closes. Each is settled by the war itself, never by a script: a site taken, a threat
//! gone, a convoy destroyed or arrived, a cargo put down. So a mission always ends, whatever the player
//! does, and the radio says which way: done with the player's part in it (the score), done without,
//! failed, or called off (its task gone from the commander's list for `OVERTAKEN` ticks: the war moved
//! on; or still open after `LIMIT`).
//!
//! A **story** is a mission bound to one of the commander's operations (`warsim::ops`) that has a shape
//! worth telling: the road to the enemy's headquarters, a siege, a site retaken, the enemy's radar put
//! out, a lifeline flown to a site under attack, wounded lifted from one. Its beats are the operation's
//! phases, spoken on the radio as they come (forces gathering, the column moving, the assault, falling
//! back), so it runs its course whether the player is in it or not; done with his part in it, it scores
//! `STORY_POINTS` more.
//!
//! All of this is outside the war: it reads `War` and never changes it (the player changes the war only by
//! what the helicopter does), so the war's checksum is the same with missions and without.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_text::{Key as K, Lang, Phrase as P};
use crate::radio::{Radio, Tone};
use crate::warsim::commander::{Task, TaskKey, TaskKind};
use crate::warsim::entity::what;
use crate::warsim::entity::{ALLIED, Vid};
use crate::warsim::kinds::Kind;
use crate::warsim::ops::{OpKind, OpPhase, Outcome};
use crate::warsim::site::SiteKind;
use crate::warsim::transport::{self, SQUADS, Want};
use crate::warsim::war::dist;
use crate::warsim::{Event, War};

/// An offer stands this long (ticks): 45 s.
pub const OFFER: u32 = 45 * 60;
/// After a skip, no offer is made for this long: 3 minutes.
pub const SNOOZE: u32 = 3 * 60 * 60;
/// A task gone from the commander's list this long is gone: 10 s (the list is rebuilt every 5).
pub const OVERTAKEN: u32 = 10 * 60;
/// A mission still open this long after it was taken is called off: 12 minutes. (The war settles
/// nearly all of them sooner; this is for what it leaves standing, such as a ship that never docks.)
pub const LIMIT: u32 = 12 * 60 * 60;
/// A task turned down, lapsed or ended is not offered again for this long.
const AGAIN: u32 = 5 * 60 * 60;
/// Points for each objective done, for the mission, and for a story.
pub const OBJECTIVE_POINTS: u32 = 200;
pub const MISSION_POINTS: u32 = 300;
pub const STORY_POINTS: u32 = 500;
/// The player's kills this near an objective's site are his part in it, texels (1.6 km).
const PART: f32 = 200.0;
/// A convoy or ship is worth a mission while it is at least this far from where it is bound, texels: over
/// a minute of road for a truck (which covers 300 in 35 s).
const FAR: f32 = 600.0;
/// Units this near a site are its defences (`Goal::Clear`), texels.
const AROUND: f32 = 90.0;
/// A site lost this recently is one to retake (ticks): 20 minutes.
const RECENT: u32 = 20 * 60 * 60;

/// What an objective asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    /// The allies take this site (the commander is attacking it).
    Take { site: u8 },
    /// This site, under attack, stays the allies' until the threat is gone.
    Hold { site: u8 },
    /// This enemy hauler or ship does not reach the site it is bound for.
    Destroy { target: Vid, site: u8 },
    /// The helicopter takes this cargo aboard at this site of the allies' (`what::SUPPLY`, `AMMO`,
    /// `WOUNDED`, or `transport::SQUADS`): land there and load.
    Load { site: u8, what: u8 },
    /// The helicopter puts this cargo down at this site: land there and unload.
    Deliver { site: u8, what: u8 },
    /// None of the enemy's units of this kind is left round this site (its guns, its bunkers).
    Clear { site: u8, kind: Kind },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Open,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Objective {
    pub goal: Goal,
    pub state: State,
    /// Objectives of one stage are open together; the next stage opens when its required ones are done.
    pub stage: u8,
    /// Worth its points, but the mission does not wait for it or fail by it.
    pub optional: bool,
    /// Its target was destroyed, or its cargo put down where it was wanted.
    hit: bool,
}

/// A planned objective: its goal, stage, and whether it is optional.
pub type Step = (Goal, u8, bool);

/// How a mission ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Every required objective done, with the player's part in it.
    Complete,
    /// Every required objective done, and the player had no part.
    Without,
    Failed,
    /// Its task went from the commander's list unsettled, or it stood open too long.
    Overtaken,
    /// The player gave it up.
    Abandoned,
}

/// The stories (`story`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoryKind {
    /// The offensive on the enemy's headquarters.
    Road,
    /// An offensive on a site with bunkers: the bunkers first.
    Siege,
    /// An offensive on a site the allies lost not long ago.
    Retake,
    /// The enemy's radar: without it his guns lead the helicopter badly.
    EyesOut,
    /// Supply flown to a site under attack.
    Lifeline,
    /// Wounded lifted from a site under attack.
    Dustoff,
}

/// A story's hold on its operation: which one, and the last of its phases told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Story {
    pub kind: StoryKind,
    /// The operation's number (`warsim::ops::Op::id`).
    pub op: u16,
    told: Option<OpPhase>,
    closed: bool,
}

#[derive(Clone, Debug)]
pub struct Mission {
    /// The commander's task it came from.
    pub key: TaskKey,
    pub title: String,
    caption: P,
    pub objectives: Vec<Objective>,
    pub story: Option<Story>,
    /// When it was accepted (the war's tick).
    pub began: u32,
    /// What the player did that counted towards it (kills near its goals, cargo put down).
    pub part: u32,
    /// Since when its task has been off the commander's list.
    gone: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub task: Task,
    pub title: String,
    caption: P,
    /// The objectives it would have, as planned when it was made.
    pub steps: Vec<Step>,
    pub story: Option<Story>,
    /// When it was made (the war's tick).
    pub since: u32,
    gone: Option<u32>,
}

/// What the HUD pins: the offer (with the seconds it has left) or the mission's open objective.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub offer: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Missions {
    pub offer: Option<Offer>,
    pub active: Option<Mission>,
    /// No offers before this tick (a skip).
    quiet_until: u32,
    /// Tasks not to offer again yet: (key, until).
    declined: Vec<(TaskKey, u32)>,
    /// Sites the allies lost, and when (for `StoryKind::Retake`).
    lost: Vec<(u8, u32)>,
    /// Every mission that ended, in order: its title and how.
    pub ended: Vec<(String, Ended)>,
    /// Every story that ended, in order.
    pub stories: Vec<(StoryKind, Ended)>,
}

/// Steps one after another.
fn in_turn(goals: &[Goal]) -> Vec<Step> {
    goals.iter().enumerate().map(|(k, &g)| (g, k as u8, false)).collect()
}

/// Whether any of the enemy's `kind` stands round site `s`.
fn defended_by(war: &War, s: usize, kind: Kind) -> bool {
    let at = (war.sites[s].u, war.sites[s].v);
    war.ents.iter().any(|e| e.alive && e.side != ALLIED && e.kind == kind && dist((e.u, e.v), at) < AROUND)
}

/// What a task is called on the HUD, and its objectives; `None` when there is no way to do it now (no
/// stock to spare anywhere, no hospital held).
fn plan(war: &War, t: &Task) -> Option<(P, Vec<Step>)> {
    let s = t.site as usize;
    let name = war.sites.get(s)?.caption();
    let site = |k: usize| k as u8;
    Some(match t.kind {
        // Ground nobody holds: squads flown in take it (if two stand ready somewhere).
        TaskKind::Attack if war.sites[s].owner.is_none() && war.squads_for(s).is_some() => {
            let from = war.squads_for(s)?;
            (P::new(K::Land, [name]), in_turn(&[Goal::Load { site: site(from), what: SQUADS }, Goal::Deliver { site: t.site, what: SQUADS }, Goal::Take { site: t.site }]))
        }
        TaskKind::Attack => (P::new(K::Attack, [name]), in_turn(&[Goal::Take { site: t.site }])),
        TaskKind::Defend => (P::new(K::Defend, [name]), in_turn(&[Goal::Hold { site: t.site }])),
        TaskKind::Intercept => {
            // (Not one standing still: a ship aground short of its dock is no convoy to stop. And not one
            // nearly there: under `FAR` texels out there is no time to reach it.)
            let e = war.get(t.target)?;
            if e.moved < 0.01 || dist((e.u, e.v), (war.sites[s].u, war.sites[s].v)) < FAR {
                return None;
            }
            let ship = e.kind == Kind::Freighter;
            (P::new(if ship { K::Ship } else { K::Convoy }, [name]), in_turn(&[Goal::Destroy { target: t.target, site: t.site }]))
        }
        TaskKind::Resupply => {
            let from = war.stock_for(s, t.what)?;
            (P::new(K::Fly, [transport::caption(t.what), name]), in_turn(&[Goal::Load { site: site(from), what: t.what }, Goal::Deliver { site: t.site, what: t.what }]))
        }
        TaskKind::Medevac => {
            let to = war.hospital_for(s)?;
            (P::new(K::Evac, [name]), in_turn(&[Goal::Load { site: t.site, what: what::WOUNDED }, Goal::Deliver { site: site(to), what: what::WOUNDED }]))
        }
    })
}

impl Missions {
    /// The story in task `t`, if it has the shape of one: its kind, title and objectives.
    fn story(&self, war: &War, t: &Task) -> Option<(StoryKind, P, Vec<Step>)> {
        let s = t.site as usize;
        let site = war.sites.get(s)?;
        let name = site.caption();
        let under_attack = war.op_at(ALLIED, OpKind::Defence, t.site).is_some_and(|o| o.closed.is_none());
        let enemy = site.owner.is_some_and(|o| o != ALLIED);
        // The site's guns are worth silencing on the way in, where there are any.
        let with_guns = |mut steps: Vec<Step>, stage: u8| {
            if defended_by(war, s, Kind::Aa) {
                steps.insert(0, (Goal::Clear { site: t.site, kind: Kind::Aa }, stage, true));
            }
            steps
        };
        Some(match t.kind {
            TaskKind::Attack if enemy && site.kind == SiteKind::Hq => (StoryKind::Road, P::new(K::Road, [name]), with_guns(vec![(Goal::Take { site: t.site }, 0, false)], 0)),
            TaskKind::Attack if enemy && site.kind == SiteKind::Radar => (StoryKind::EyesOut, P::new(K::Eyes, [name]), with_guns(vec![(Goal::Take { site: t.site }, 0, false)], 0)),
            TaskKind::Attack if self.lost.iter().any(|&(l, at)| l == t.site && war.now.wrapping_sub(at) < RECENT) => {
                (StoryKind::Retake, P::new(K::Retake, [name]), with_guns(vec![(Goal::Take { site: t.site }, 0, false)], 0))
            }
            TaskKind::Attack if enemy && defended_by(war, s, Kind::Bunker) => {
                (StoryKind::Siege, P::new(K::Siege, [name]), with_guns(vec![(Goal::Clear { site: t.site, kind: Kind::Bunker }, 0, false), (Goal::Take { site: t.site }, 1, false)], 0))
            }
            TaskKind::Resupply if under_attack => {
                let from = war.stock_for(s, t.what)?;
                let steps = in_turn(&[Goal::Load { site: from as u8, what: t.what }, Goal::Deliver { site: t.site, what: t.what }, Goal::Hold { site: t.site }]);
                (StoryKind::Lifeline, P::new(K::Lifeline, [name]), steps)
            }
            TaskKind::Medevac if under_attack => {
                let to = war.hospital_for(s)?;
                let steps = in_turn(&[Goal::Load { site: t.site, what: what::WOUNDED }, Goal::Deliver { site: to as u8, what: what::WOUNDED }]);
                (StoryKind::Dustoff, P::new(K::Dustoff, [name]), steps)
            }
            _ => return None,
        })
    }
}

impl Goal {
    /// Where it is (texels), for the waypoint and the autopilot.
    pub fn place(&self, war: &War) -> Option<(f32, f32)> {
        let at = |s: u8| war.sites.get(s as usize).map(|s| (s.u, s.v));
        match *self {
            Goal::Take { site } | Goal::Hold { site } | Goal::Load { site, .. } | Goal::Deliver { site, .. } => at(site),
            Goal::Destroy { target, site } => war.get(target).map(|e| (e.u, e.v)).or_else(|| at(site)),
            // The nearest of them to the site, while any stands.
            Goal::Clear { site, kind } => {
                let c = at(site)?;
                let near = war.ents.iter().filter(|e| e.alive && e.side != ALLIED && e.kind == kind && dist((e.u, e.v), c) < AROUND);
                near.min_by(|a, b| dist((a.u, a.v), c).total_cmp(&dist((b.u, b.v), c))).map(|e| (e.u, e.v)).or(Some(c))
            }
        }
    }

    /// The objective as the HUD words it.
    pub fn words(&self, war: &War) -> String { self.caption(war).show(Lang::EN) }
    pub fn caption(&self, war: &War) -> P {
        let name = |s: u8| war.sites.get(s as usize).map_or(P::Empty, |s| s.caption());
        match *self {
            Goal::Take { site } => P::new(K::Take, [name(site)]),
            Goal::Hold { site } => P::new(K::Hold, [name(site)]),
            Goal::Destroy { target, site } => {
                let ship = war.get(target).is_some_and(|e| e.kind == Kind::Freighter);
                P::new(if ship { K::Sink } else { K::Stop }, [name(site)])
            }
            Goal::Load { site, what: what::WOUNDED } => P::new(K::Lift, [name(site)]),
            Goal::Load { site, what: SQUADS } => P::new(K::Pick, [name(site)]),
            Goal::Load { site, what } => P::new(K::Load, [transport::caption(what), name(site)]),
            Goal::Deliver { site, what: SQUADS } => P::new(K::Drop, [name(site)]),
            Goal::Deliver { site, what } => P::new(K::Deliver, [transport::caption(what), name(site)]),
            Goal::Clear { site, kind: Kind::Aa } => P::new(K::Guns, [name(site)]),
            Goal::Clear { site, kind: Kind::Bunker } => P::new(K::Bunkers, [name(site)]),
            Goal::Clear { site, .. } => P::new(K::Clear, [name(site)]),
        }
    }

    /// Whether it is done by landing at its place (and what to take aboard there, for a load).
    pub fn lands(&self) -> Option<Option<Want>> {
        match *self {
            Goal::Load { what: what::WOUNDED, .. } => Some(Some(Want::Wounded)),
            Goal::Load { what: SQUADS, .. } => Some(Some(Want::Squads)),
            Goal::Load { what, .. } => Some(Some(Want::Stock(what))),
            Goal::Deliver { .. } => Some(None),
            _ => None,
        }
    }

    /// Where it stands in the war now. `hit`: its target was destroyed, or its cargo put down where it
    /// was wanted; `off`: how long the mission's task has been off the commander's list.
    fn judge(&self, war: &War, hit: bool, off: u32) -> State {
        let owner = |s: u8| war.sites.get(s as usize).and_then(|s| s.owner);
        let ours = |s: u8| owner(s) == Some(ALLIED);
        match *self {
            Goal::Take { site } if ours(site) => State::Done,
            Goal::Take { .. } if off >= OVERTAKEN => State::Failed,
            Goal::Take { .. } => State::Open,
            // Held, with no defence of it going on any more (the threat gone); or lost.
            Goal::Hold { site } if !ours(site) => State::Failed,
            Goal::Hold { site } => match war.op_at(ALLIED, OpKind::Defence, site) {
                Some(op) if op.closed.is_none() => State::Open,
                _ => State::Done,
            },
            // Destroyed, by anyone; or off the list with its load landed (or turned back: its port lost).
            Goal::Destroy { .. } if hit => State::Done,
            Goal::Destroy { .. } if off >= OVERTAKEN => State::Failed,
            Goal::Destroy { .. } => State::Open,
            // A load: aboard; the site lost; or the need gone before it was picked up (others saw to it).
            Goal::Load { what, .. } if war.helo.holds(what) > 0 => State::Done,
            Goal::Load { site, .. } if !ours(site) || off >= OVERTAKEN => State::Failed,
            Goal::Load { .. } => State::Open,
            // A delivery: put down there; or no longer aboard (lost with the helicopter, or put down
            // elsewhere); or, for stock and wounded, nowhere to put it (the site lost).
            Goal::Deliver { .. } if hit => State::Done,
            Goal::Deliver { what, .. } if war.helo.holds(what) == 0 => State::Failed,
            Goal::Deliver { site, what } if what != SQUADS && !ours(site) => State::Failed,
            Goal::Deliver { .. } => State::Open,
            // Cleared: none left (whoever destroyed them); or the attack it was for called off.
            Goal::Clear { site, kind } if !defended_by(war, site as usize, kind) => State::Done,
            Goal::Clear { .. } if off >= OVERTAKEN => State::Failed,
            Goal::Clear { .. } => State::Open,
        }
    }
}

impl Mission {
    /// The stage in hand: the lowest with a required objective open.
    fn stage(&self) -> Option<u8> {
        self.objectives.iter().filter(|o| o.state == State::Open && !o.optional).map(|o| o.stage).min()
    }

    /// The objective in hand: the first required one open in the stage in hand.
    pub fn objective(&self) -> Option<&Objective> {
        let stage = self.stage()?;
        self.objectives.iter().find(|o| o.state == State::Open && !o.optional && o.stage == stage)
    }
}

/// A story's beat for its operation's phase, on the radio.
fn beat(kind: OpKind, phase: OpPhase, name: P) -> Option<P> {
    Some(match (kind, phase) {
        (OpKind::Offensive, OpPhase::Gathering) => P::new(K::Gather, [name]),
        (OpKind::Offensive, OpPhase::Advancing) => P::new(K::Advance, [name]),
        (OpKind::Offensive, OpPhase::Fighting) => P::new(K::Fight, [name]),
        (OpKind::Offensive, OpPhase::Withdrawing) => P::new(K::Withdraw, [name]),
        (OpKind::Defence, OpPhase::Fighting) => P::new(K::Under, [name]),
        _ => return None,
    })
}

impl Missions {
    fn listed(war: &War, key: TaskKey) -> bool {
        war.commanders[ALLIED as usize].tasks.iter().any(|t| t.key() == key)
    }

    /// The operation a story of `kind` in task `t` follows: the offensive, or the defence of the site the
    /// supply or the wounded are for.
    fn op_of(war: &War, kind: StoryKind, t: &Task) -> Option<u16> {
        match kind {
            StoryKind::Lifeline | StoryKind::Dustoff => war.op_at(ALLIED, OpKind::Defence, t.site).map(|o| o.id),
            _ => (t.op != 0).then_some(t.op),
        }
    }

    /// A tick of the missions: `war` as it is after this tick's step, `events` what happened in it.
    /// `auto`: the autopilot is flying, and takes whatever is offered.
    pub fn tick(&mut self, war: &War, events: &[Event], radio: &mut Radio, auto: bool) {
        let now = war.now;
        self.declined.retain(|&(_, until)| now < until);
        self.lost.retain(|&(_, at)| now.wrapping_sub(at) < RECENT);
        for ev in events {
            if let Event::Captured { site, from: Some(ALLIED), .. } = *ev {
                self.lost.push((site, now));
            }
        }
        if war.outcome.is_some() {
            // The war is over: nothing more is asked.
            self.offer = None;
            if let Some(m) = self.active.take() {
                self.end(m, Ended::Overtaken, radio, now);
            }
            return;
        }
        self.tell(war, radio);
        self.settle(war, events, radio);
        // The offer: gone with its task, lapsed, or taken by the autopilot.
        if let Some(o) = self.offer.as_mut() {
            let key = o.task.key();
            if Self::listed(war, key) {
                o.gone = None;
            } else if now.wrapping_sub(*o.gone.get_or_insert(now)) >= OVERTAKEN {
                self.offer = None;
            }
            if let Some(o) = &self.offer
                && now.wrapping_sub(o.since) >= OFFER
            {
                self.declined.push((key, now + AGAIN));
                self.offer = None;
            }
        }
        if auto && self.offer.is_some() {
            self.accept(war, radio);
        }
        if self.offer.is_none() && self.active.is_none() && now >= self.quiet_until {
            let tasks = &war.commanders[ALLIED as usize].tasks;
            let open = |t: &&Task| !self.declined.iter().any(|d| d.0 == t.key());
            // The one that could turn the war most (`leverage`); a story counts for half as much again.
            let mut best: Option<(f32, Offer)> = None;
            for t in tasks.iter().filter(open) {
                let story = self.story(war, t).and_then(|(kind, title, steps)| {
                    let op = Self::op_of(war, kind, t)?;
                    Some(Offer { task: *t, title: title.show(Lang::EN), caption: title, steps, story: Some(Story { kind, op, told: None, closed: false }), since: now, gone: None })
                });
                let Some(offer) = story.or_else(|| plan(war, t).map(|(title, steps)| Offer { task: *t, title: title.show(Lang::EN), caption: title, steps, story: None, since: now, gone: None })) else { continue };
                let score = Self::leverage(war, t) * if offer.story.is_some() { 1.5 } else { 1.0 };
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, offer));
                }
            }
            let next = best.map(|b| b.1);
            if let Some(offer) = next {
                // (With the weather it is to be flown in, where that is not fair.)
                let there = war.sites.get(offer.task.site as usize).map_or(P::Empty, |s| match war.weather.at(s.u, s.v) {
                    sky if sky.storm > 0.5 => K::InStorm.into(),
                    sky if sky.snow > 0.3 => K::InSnow.into(),
                    sky if sky.rain > 0.3 => K::InRain.into(),
                    _ => P::Empty,
                });
                radio.broadcast(P::new(K::Mission, [offer.caption.clone(), there]), Tone::News);
                self.offer = Some(offer);
            }
        }
    }

    /// A story's beats: its operation's phase told when it changes, and its end.
    fn tell(&mut self, war: &War, radio: &mut Radio) {
        let Some(m) = self.active.as_mut() else { return };
        let Some(story) = m.story.as_mut() else { return };
        let Some(op) = war.commanders[ALLIED as usize].ops.iter().find(|o| o.id == story.op) else { return };
        let name = war.sites.get(op.site as usize).map_or(P::Empty, |s| s.caption());
        if let Some((outcome, _)) = op.closed {
            if !story.closed {
                story.closed = true;
                let (text, tone) = match (op.kind, outcome) {
                    (OpKind::Offensive, Outcome::Won) => (P::new(K::Ours, [name]), Tone::Good),
                    (OpKind::Offensive, Outcome::Lost) => (P::new(K::Repelled, [name]), Tone::Bad),
                    (OpKind::Offensive, Outcome::Off) => (P::new(K::Off, [name]), Tone::News),
                    (_, Outcome::Won) => (P::new(K::Holds, [name]), Tone::Good),
                    (_, _) => (P::new(K::Fallen, [name]), Tone::Bad),
                };
                radio.broadcast(text, tone);
            }
        } else if story.told != Some(op.phase) {
            story.told = Some(op.phase);
            if let Some(text) = beat(op.kind, op.phase, name) {
                radio.broadcast(text, Tone::News);
            }
        }
    }

    /// The active mission against the war: the player's part counted, the objectives of the stage in
    /// hand settled.
    fn settle(&mut self, war: &War, events: &[Event], radio: &mut Radio) {
        let now = war.now;
        let Some(m) = self.active.as_mut() else { return };
        let Some(stage) = m.stage() else { return };
        // Whether its task still stands, and for how long it has not.
        let off = if Self::listed(war, m.key) {
            m.gone = None;
            0
        } else {
            now.wrapping_sub(*m.gone.get_or_insert(now))
        };
        // (Each thing the player did counts once, however many objectives it bears on.)
        let mut credited = vec![false; events.len()];
        let mut failed = None;
        for o in m.objectives.iter_mut().filter(|o| o.state == State::Open && o.stage == stage) {
            let goal = o.goal;
            for (n, ev) in events.iter().enumerate() {
                match *ev {
                    Event::Destroyed { vid, side, by, u, v, kind } if side != ALLIED => {
                        let it = matches!(goal, Goal::Destroy { target, .. } if target == vid);
                        o.hit |= it;
                        // The player's kills: the target itself, a unit of the kind to clear, or anything
                        // near the goal.
                        let wanted = matches!(goal, Goal::Clear { kind: k, .. } if k == kind);
                        let near = goal.place(war).is_some_and(|p| dist((u, v), p) < PART);
                        if by == Vid::PLAYER && (it || (near && (wanted || !matches!(goal, Goal::Clear { .. })))) {
                            credited[n] = true;
                        }
                    }
                    // The cargo put down where it was wanted.
                    Event::HeloUnloaded { site: at, what: c, amount } if amount > 0 && matches!(goal, Goal::Deliver { site, what } if site == at && what == c) => {
                        o.hit = true;
                        credited[n] = true;
                    }
                    _ => {}
                }
            }
            o.state = goal.judge(war, o.hit, off);
            if o.state == State::Failed && !o.optional {
                failed = Some(goal);
            }
        }
        m.part += credited.iter().filter(|&&c| c).count() as u32;
        if let Some(goal) = failed {
            let m = self.active.take().unwrap();
            let ours = |s: u8| war.sites.get(s as usize).is_some_and(|s| s.owner == Some(ALLIED));
            // (An attack called off, a need met before the load was picked up, a port lost to us before
            // its ship got there: the war moved on.)
            let how = match goal {
                Goal::Take { .. } | Goal::Clear { .. } => Ended::Overtaken,
                Goal::Load { site, .. } if ours(site) => {
                    if matches!(m.key.0, TaskKind::Resupply | TaskKind::Medevac) { Ended::Without } else { Ended::Overtaken }
                }
                Goal::Destroy { site, .. } if ours(site) => Ended::Overtaken,
                _ => Ended::Failed,
            };
            self.end(m, how, radio, now);
            return;
        }
        match m.stage() {
            // The stage goes on.
            Some(s) if s == stage => {
                if now.wrapping_sub(m.began) >= LIMIT {
                    let m = self.active.take().unwrap();
                    self.end(m, Ended::Overtaken, radio, now);
                }
            }
            // The next: what was optional in the last is passed over.
            Some(_) => {
                m.objectives.iter_mut().filter(|o| o.state == State::Open && o.stage <= stage).for_each(|o| o.state = State::Failed);
                if let Some(o) = m.objective() {
                    radio.broadcast(P::new(K::Next, [o.goal.caption(war)]), Tone::News);
                }
            }
            None => {
                let m = self.active.take().unwrap();
                let how = if m.part > 0 { Ended::Complete } else { Ended::Without };
                self.end(m, how, radio, now);
            }
        }
    }

    fn end(&mut self, m: Mission, how: Ended, radio: &mut Radio, now: u32) {
        let done = m.objectives.iter().filter(|o| o.state == State::Done).count() as u32;
        match how {
            Ended::Complete => {
                radio.score += done * OBJECTIVE_POINTS + MISSION_POINTS + if m.story.is_some() { STORY_POINTS } else { 0 };
                radio.broadcast(P::new(K::Complete, [m.caption.clone()]), Tone::Good);
            }
            Ended::Without => radio.broadcast(P::new(K::Without, [m.caption.clone()]), Tone::News),
            Ended::Failed => radio.broadcast(P::new(K::Failed, [m.caption.clone()]), Tone::Bad),
            Ended::Overtaken => radio.broadcast(P::new(K::Cancelled, [m.caption.clone()]), Tone::News),
            Ended::Abandoned => radio.broadcast(P::new(K::Abandoned, [m.caption.clone()]), Tone::News),
        }
        self.declined.push((m.key, now + AGAIN));
        if let Some(s) = m.story {
            self.stories.push((s.kind, how));
        }
        self.ended.push((m.title, how));
    }

    /// The player accepts the offer (nothing without one).
    pub fn accept(&mut self, war: &War, radio: &mut Radio) {
        let Some(o) = self.offer.take() else { return };
        radio.broadcast(P::new(K::Accepted, [o.caption.clone()]), Tone::News);
        let objectives = o.steps.into_iter().map(|(goal, stage, optional)| Objective { goal, state: State::Open, stage, optional, hit: false }).collect();
        self.active = Some(Mission { key: o.task.key(), title: o.title, caption: o.caption, objectives, story: o.story, began: war.now, part: 0, gone: None });
    }

    /// The player skips: the offer is turned down and none is made for `SNOOZE`; with no offer, the
    /// mission in hand is given up.
    pub fn skip(&mut self, war: &War, radio: &mut Radio) {
        let now = war.now;
        if let Some(o) = self.offer.take() {
            self.declined.push((o.task.key(), now + AGAIN));
            self.quiet_until = now + SNOOZE;
        } else if let Some(m) = self.active.take() {
            self.end(m, Ended::Abandoned, radio, now);
            self.quiet_until = now + SNOOZE;
        }
    }

    /// The goal in hand: the mission's objective in hand, else the offer's first required one.
    pub fn goal(&self, _war: &War) -> Option<Goal> {
        match (&self.active, &self.offer) {
            (Some(m), _) => m.objective().map(|o| o.goal),
            (None, Some(o)) => o.steps.iter().find(|s| !s.2).map(|s| s.0),
            (None, None) => None,
        }
    }

    /// The war in a line, at its end: how long it took, and the pilot's missions (done, of those taken:
    /// one still in hand was taken) and stories in it.
    pub fn debrief(&self, war: &War) -> String { self.summary(war).show(Lang::EN) }
    pub fn summary(&self, war: &War) -> P {
        let minutes = war.outcome.map_or(war.now, |o| o.1) / 3600;
        let done = self.ended.iter().filter(|e| e.1 == Ended::Complete).count();
        let stories = self.stories.iter().filter(|s| s.1 == Ended::Complete).count();
        let taken = self.ended.len() + self.active.is_some() as usize;
        let rating = [K::School, K::Explore, K::Rescue, K::Combat][self.rating_index()];
        P::new(K::Debrief, [P::Number(minutes), P::Number(done as u32), P::Number(taken as u32), P::Number(stories as u32), P::Number(war.tally.player_kills as u32), rating.into()])
    }

    /// What the pilot's war was most, in the names of Super Huey's four missions (`radio::nod`): nothing
    /// done, loads and squads flown, wounded lifted, or fighting (which a tie is).
    pub fn rating(&self) -> &'static str { crate::radio::nod::RATINGS[self.rating_index()] }
    fn rating_index(&self) -> usize {
        let (mut flown, mut lifted, mut fought) = (0, 0, 0);
        for (title, _) in self.ended.iter().filter(|e| e.1 == Ended::Complete) {
            let t = title.to_uppercase();
            if t.contains("WOUNDED") || t.contains("DUSTOFF") {
                lifted += 1;
            } else if ["FLY ", "LAND SQUADS", "LIFELINE"].iter().any(|w| t.contains(w)) {
                flown += 1;
            } else {
                fought += 1;
            }
        }
        let r = [0, 1, 2, 3];
        match (flown, lifted, fought) {
            (0, 0, 0) => r[0],
            _ if fought >= flown && fought >= lifted => r[3],
            _ if lifted >= flown => r[2],
            _ => r[1],
        }
    }

    /// The site whose operation the mission in hand is part of, for the allies' commander to back
    /// (`War::back`): an attack's objective, a defended site.
    pub fn backing(&self) -> Option<u8> {
        let m = self.active.as_ref()?;
        matches!(m.key.0, TaskKind::Attack | TaskKind::Defend).then_some(m.key.1)
    }

    /// How much taking task `t` up could turn the war: what its site is worth, how evenly the fight for
    /// it is matched (an even fight is one a helicopter tips), and what hangs on it (a headquarters is
    /// the war; a site lost is worse than one not taken).
    pub fn leverage(war: &War, t: &Task) -> f32 {
        let s = t.site as usize;
        let Some(site) = war.sites.get(s) else { return 0.0 };
        let worth = site.kind.worth();
        let [theirs, ours] = war.forces_at(s);
        let even = 1.0 - (ours - theirs).abs() / (ours + theirs + 1.0);
        let under_attack = war.op_at(ALLIED, OpKind::Defence, t.site).is_some_and(|o| o.closed.is_none());
        let hq = if site.kind == SiteKind::Hq { 2.0 } else { 1.0 };
        match t.kind {
            TaskKind::Attack => worth * hq * (0.4 + even),
            TaskKind::Defend => worth * hq * 1.3 * (0.6 + even),
            TaskKind::Resupply => worth * if under_attack { 1.2 } else { 0.5 },
            TaskKind::Medevac => (0.6 + site.wounded as f32 / 10.0).min(1.6) * if under_attack { 1.3 } else { 1.0 },
            TaskKind::Intercept => if war.get(t.target).is_some_and(|e| e.kind == Kind::Freighter) { 1.4 } else { 0.7 },
        }
    }

    /// What the HUD pins: the objective in hand (and how many optional ones are open beside it), or the
    /// offer.
    pub fn line(&self, war: &War) -> Option<Line> { self.line_in(war,Lang::EN) }
    pub fn line_in(&self, war: &War, lang: Lang) -> Option<Line> {
        if let Some(m) = &self.active {
            let o = m.objective()?;
            let more = m.objectives.iter().filter(|x| x.state == State::Open && x.optional && x.stage == o.stage).map(|x| x.goal.caption(war).show(lang)).collect::<Vec<_>>();
            let main = o.goal.caption(war).show(lang);
            let text = if more.is_empty() { main } else { lang.fmt(K::And, &[&main, &more.join(", ")]) };
            return Some(Line { text, offer: None });
        }
        let o = self.offer.as_ref()?;
        Some(Line { text: o.caption.show(lang), offer: Some(OFFER.saturating_sub(war.now.wrapping_sub(o.since)) / 60) })
    }
}

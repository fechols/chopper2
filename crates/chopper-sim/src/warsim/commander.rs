//! A side's commander: every five seconds it looks over the map and decides what its free units do.
//!
//! Utility, not planning: garrison every site held (most at the HQ and the factories), send help to a
//! site under threat, and when enough are free, attack the site worth most for the effort (near, weakly
//! held, valuable; empty ground cheaper still), more readily the longer the front has stood still. Its
//! open tasks are what the mission layer will offer the player (W6).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{NO_GROUP, Order};
use super::group::Role;
use super::kinds::Kind;
use super::nav::Move;
use super::site::SiteKind;
use super::war::{War, dist};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskKind {
    /// Take this site.
    Attack,
    /// Hold this site against an attack.
    Defend,
    /// This site is short of supply or ammunition and nothing is on its way.
    Resupply,
    /// Wounded are waiting at this site.
    Medevac,
    /// An enemy convoy or ship is bringing stock (`target`) to this site.
    Intercept,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Task {
    pub kind: TaskKind,
    pub site: u8,
    /// The unit it is about (Intercept), else none.
    pub target: super::entity::Vid,
    /// 0..1, most pressing highest.
    pub priority: f32,
    /// What it is short of (Resupply: `entity::what`), else 0.
    pub what: u8,
    /// When the commander first had it (the war's tick): a task is the same one from rebuild to
    /// rebuild while its `key` is.
    pub since: u32,
    /// The operation it belongs to (`ops`), else 0.
    pub op: u16,
}

/// What makes a task the same task from one rebuild to the next: its kind, site, commodity and target.
pub type TaskKey = (TaskKind, u8, u8, super::entity::Vid);

impl Task {
    fn new(kind: TaskKind, site: usize, priority: f32) -> Task {
        Task { kind, site: site as u8, target: super::entity::Vid::NONE, priority, what: 0, since: 0, op: 0 }
    }

    pub fn key(&self) -> TaskKey {
        (self.kind, self.site, self.what, self.target)
    }
}

#[derive(Clone, Debug)]
pub struct Commander {
    pub side: u8,
    /// When it last sent an attack.
    pub last_attack: u32,
    pub tasks: Vec<Task>,
    /// What it is about, as lasting things (`ops`): those going on, and those closed in the last minute.
    pub ops: Vec<super::ops::Op>,
    pub(crate) next_op: u16,
    /// The site whose operation the player has taken up (`War::back`): the commander puts its weight
    /// behind it.
    pub backed: Option<u8>,
    /// Where the helicopter last struck this side's units near a site it holds, and when (`War::hurt`).
    pub alarm: Option<(u8, u32)>,
    /// When it last answered an alarm at each site it has answered one at: (site, tick).
    pub answered: Vec<(u8, u32)>,
}

/// How far round a site units count as its defenders or attackers, texels.
const AROUND: f32 = 160.0;
/// At most this many attacks at once.
const ATTACKS: usize = 2;
/// A side answers the helicopter at a site at most this often (ticks): ten minutes.
const ANSWER_EVERY: u32 = 10 * 60 * 60;
/// The helicopter's strike on a unit this near a site its side holds is at that site, texels.
pub(crate) const ALARM: f32 = 200.0;
/// Units that join a backed operation each time the commander thinks (every five seconds).
const BACKING: usize = 1;
/// When the final offensive begins (ticks): 75 minutes, a quarter of an hour before the time limit.
pub const FINALE: u32 = 75 * 60 * 60;
/// One in this many of what is free is kept back from an attack as a reserve.
const RESERVE: usize = 8;
/// The most units in one attack.
const ATTACK_SIZE: usize = 16;

impl Commander {
    pub fn new(side: u8) -> Self {
        Commander { side, last_attack: 0, tasks: Vec::new(), ops: Vec::new(), next_op: 0, backed: None, alarm: None, answered: Vec::new() }
    }
}

impl War {
    /// The player takes up `side`'s operation at `site` (a mission accepted), or none: the commander
    /// backs it. An act of the player's, as his hits are: a war nobody plays in never calls it.
    pub fn back(&mut self, side: u8, site: Option<u8>) {
        self.commanders[side as usize].backed = site;
    }

    /// The worth of each side's units round site `s`: `[side]`.
    pub fn forces_at(&self, s: usize) -> [f32; 2] {
        let site = &self.sites[s];
        let mut p = [0.0; 2];
        for e in self.ents.iter().filter(|e| e.alive && !e.mounted() && dist((e.u, e.v), (site.u, site.v)) < AROUND) {
            p[e.side as usize] += e.value();
        }
        p
    }

    /// The worth of each side's units round each site: `[site][side]`.
    fn presence(&self) -> Vec<[f32; 2]> {
        self.sites
            .iter()
            .map(|s| {
                let mut p = [0.0; 2];
                self.grid.near(s.u, s.v, AROUND, |id| {
                    let e = &self.ents[id as usize];
                    if dist((e.u, e.v), (s.u, s.v)) < AROUND {
                        p[e.side as usize] += e.value();
                    }
                });
                p
            })
            .collect()
    }

    pub(crate) fn command(&mut self, side: u8) {
        let me = side as usize;
        let them = 1 - me;
        let presence = self.presence();
        let now = self.now;
        // Free units (not bunkers, not trucks).
        let mut pool: Vec<usize> = (0..self.ents.len())
            .filter(|&k| {
                let e = &self.ents[k];
                e.alive && e.side == side && e.group == NO_GROUP && e.kind.drafted()
            })
            .collect();
        // Those of the pool that `want` wants, the nearest site `s` first (then the lower slot): what
        // taking the nearest again and again would give, found with one sort (a large war's pool is
        // thousands, and hundreds are taken at a time).
        let nearest = |w: &War, pool: &[usize], s: usize, want: &dyn Fn(Kind) -> bool| -> Vec<usize> {
            let at = (w.sites[s].u, w.sites[s].v);
            let mut order: Vec<(f32, usize)> = pool.iter().filter(|&&k| want(w.ents[k].kind)).map(|&k| (dist((w.ents[k].u, w.ents[k].v), at), k)).collect();
            order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            order.into_iter().map(|o| o.1).collect()
        };
        // Takes `taken` out of the pool (the rest keep their order).
        let leave = |pool: &mut Vec<usize>, taken: &[usize]| {
            if !taken.is_empty() {
                let gone: crate::compat::HashSet<usize> = taken.iter().copied().collect();
                pool.retain(|k| !gone.contains(k));
            }
        };
        // The `n` nearest of them, taken.
        let take = |w: &War, pool: &mut Vec<usize>, s: usize, want: &dyn Fn(Kind) -> bool, n: usize| -> Vec<usize> {
            let mut taken = nearest(w, pool, s, want);
            taken.truncate(n);
            leave(pool, &taken);
            taken
        };

        // Garrisons: every site held keeps squads in it.
        for s in 0..self.sites.len() {
            if self.sites[s].owner != Some(side) {
                continue;
            }
            let want = match self.sites[s].kind {
                SiteKind::Hq => 3,
                SiteKind::Factory | SiteKind::Barracks => 2,
                _ => 1,
            } * self.scale as usize;
            let g = self.groups.iter().position(|g| g.alive && g.side == side && g.role == Role::Garrison && g.site as usize == s);
            // (Its squads: a gun sent to answer the helicopter, below, is not one.)
            let have = g.map_or(0, |g| self.groups[g].members.iter().filter(|&&v| self.get(v).is_some_and(|e| e.kind == Kind::Infantry)).count());
            if have >= want {
                continue;
            }
            let add = take(self, &mut pool, s, &|k| k == Kind::Infantry, want - have);
            if add.is_empty() {
                continue;
            }
            match g {
                Some(g) => {
                    for &k in &add {
                        let vid = self.vid(k);
                        self.groups[g].members.push(vid);
                        self.assign(k, g as u16, Order::None);
                    }
                    self.lead(g);
                }
                None => {
                    self.new_group(side, Role::Garrison, s, s, &add);
                }
            }
        }

        // The helicopter has been at one of its sites (W10): one free gun goes there, once a site in
        // `ANSWER_EVERY`, and none while a gun sent before still stands there. (Capped so: the enemy
        // answers the player, it does not chase him.)
        if let Some((s, at)) = self.commanders[me].alarm.take()
            && now.wrapping_sub(at) < 60 * 60
            && self.sites[s as usize].owner == Some(side)
            && !self.commanders[me].answered.iter().any(|&(a, t)| a == s && now.wrapping_sub(t) < ANSWER_EVERY)
            && !self.groups.iter().any(|g| g.alive && g.side == side && g.role == Role::Garrison && g.site == s && g.members.iter().any(|&v| self.get(v).is_some_and(|e| e.kind == Kind::Aa)))
            && let Some(&k) = take(self, &mut pool, s as usize, &|k| k == Kind::Aa, 1).first()
        {
            self.commanders[me].answered.retain(|&(_, t)| now.wrapping_sub(t) < ANSWER_EVERY);
            self.commanders[me].answered.push((s, now));
            match self.groups.iter().position(|g| g.alive && g.side == side && g.role == Role::Garrison && g.site == s) {
                Some(g) => {
                    let vid = self.vid(k);
                    self.groups[g].members.push(vid);
                    self.assign(k, g as u16, Order::None);
                    self.lead(g);
                }
                None => {
                    self.new_group(side, Role::Garrison, s as usize, s as usize, &[k]);
                }
            }
        }

        // Defence: a site held under more threat than it has defenders gets help from the free units near it.
        let mut tasks = Vec::new();
        for s in 0..self.sites.len() {
            let [ours, theirs] = [presence[s][me], presence[s][them]];
            let defending = self.groups.iter().position(|g| g.alive && g.side == side && g.role == Role::Defend && g.site as usize == s);
            let backed = self.commanders[me].backed == Some(s as u8);
            if let Some(g) = defending {
                if theirs < 1.0 {
                    self.disband(g);
                } else if self.sites[s].owner == Some(side) {
                    // Backed (the player is in it): more help each time, from anywhere, while the
                    // threat outweighs what is there.
                    if backed && ours < theirs * 1.5 {
                        for k in take(self, &mut pool, s, &|k| k != Kind::Bunker, BACKING) {
                            let vid = self.vid(k);
                            self.groups[g].members.push(vid);
                            self.assign(k, g as u16, Order::None);
                        }
                        self.lead(g);
                    }
                    // The task stands while the threat does (it used to go the rebuild after help was
                    // sent, with the fight still to come).
                    tasks.push(Task::new(TaskKind::Defend, s, (theirs / (ours + theirs)).min(1.0)));
                }
                continue;
            }
            if self.sites[s].owner != Some(side) || theirs < 3.0 || ours > theirs * 1.2 {
                continue;
            }
            tasks.push(Task::new(TaskKind::Defend, s, (theirs / (ours + theirs)).min(1.0)));
            let mut help = Vec::new();
            let mut value = 0.0;
            for k in nearest(self, &pool, s, &|k| k != Kind::Bunker) {
                if value >= theirs * 1.3 - ours {
                    break;
                }
                if !backed && dist((self.ents[k].u, self.ents[k].v), (self.sites[s].u, self.sites[s].v)) > 700.0 {
                    // (Too far to help: it stays free, at the pool's end as when it was taken and put back.)
                    leave(&mut pool, &[k]);
                    pool.push(k);
                    break;
                }
                value += self.ents[k].value();
                help.push(k);
            }
            leave(&mut pool, &help);
            if !help.is_empty() {
                self.new_group(side, Role::Defend, s, s, &help);
            }
        }

        // Attack.
        let attacking: Vec<usize> = self.groups.iter().filter(|g| g.alive && g.side == side && g.role == Role::Assault).map(|g| g.site as usize).collect();
        for &s in &attacking {
            tasks.push(Task::new(TaskKind::Attack, s, (self.sites[s].kind.worth() / 4.0).min(1.0)));
        }
        // Backed (the player is in it): the offensive is fed with what is free, a few each time.
        if let Some(s) = self.commanders[me].backed.map(|s| s as usize)
            && let Some(g) = self.groups.iter().position(|g| g.alive && g.side == side && g.role == Role::Assault && g.site as usize == s)
        {
            let mut joined = false;
            for k in take(self, &mut pool, self.groups[g].rally as usize, &|k| k != Kind::Bunker, BACKING) {
                let vid = self.vid(k);
                self.groups[g].members.push(vid);
                self.groups[g].strength0 += self.ents[k].value();
                self.assign(k, g as u16, Order::None);
                joined = true;
            }
            if joined {
                self.lead(g);
            }
        }
        let free: f32 = pool.iter().map(|&k| self.ents[k].value()).sum();
        let squads = pool.iter().filter(|&&k| self.ents[k].kind == Kind::Infantry).count();
        let restless = now.wrapping_sub(self.commanders[me].last_attack) > 4 * 60 * 60;
        // More free units, more and bigger attacks; a side at its limit always attacks.
        // (A larger war: as many times what is free before another attack, and attacks as many times
        // the size.)
        let (k, kf) = (self.scale as usize, self.scale as f32);
        let free = free / kf;
        let attacks = (ATTACKS + (free / 25.0) as usize).min(5);
        let size = ((ATTACK_SIZE as f32 + free / 3.0) as usize).min(30) * k;
        let crowded = self.alive(side) + 10 * k >= self.cap();
        // The final offensive (W11): from `FINALE` on, whatever is free goes at the enemy's headquarters, and
        // nothing is kept back.
        let finale = now >= FINALE;
        if attacking.len() < attacks && squads >= 2 && (free >= 18.0 || (restless && free >= 10.0) || crowded || (finale && free >= 8.0)) {
            // Aggression grows while the front stands still and as the war goes on; it makes a strongly
            // held target look less daunting (so a long war ends in a push on the HQ).
            let minutes = |t: u32| t as f32 / 3600.0;
            let aggression = 1.0 + (minutes(now.wrapping_sub(self.last_flip)) / 10.0).min(2.0) + (minutes(now) / 20.0).min(3.0);
            let nav = &self.map.nav;
            // A side behind in sites attacks under the weather's cover: through rain and snow a target's
            // defenders look (and are) less able to stop it. (All of the weather's part here is exactly
            // 1 in a war without weather.)
            let held = self.held();
            let behind = held[me] < held[them];
            let mut best: Option<(f32, usize, usize)> = None;
            for t in 0..self.sites.len() {
                if self.sites[t].owner == Some(side) || attacking.contains(&t) {
                    continue;
                }
                // Rally at the site held nearest to it.
                let Some((cost, rally)) = (0..self.sites.len())
                    .filter(|&r| self.sites[r].owner == Some(side))
                    .filter_map(|r| nav.journey(Move::Tracked, r, t).map(|c| (c, r)))
                    .min()
                else {
                    continue;
                };
                let held = if self.sites[t].owner.is_none() { 1.5 } else { 1.0 };
                // The going on the way (mud, snow): a harder journey is a longer one.
                let (a, b) = ((self.sites[rally].u, self.sites[rally].v), (self.sites[t].u, self.sites[t].v));
                let grip = |u: f32, v: f32| self.weather.grip(Move::Tracked, false, u, v);
                let going = (grip(a.0, a.1) + grip((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5) + grip(b.0, b.1)) / 3.0;
                let cover = if behind { self.weather.sight(b.0, b.1) } else { 1.0 };
                let defence = presence[t][them] * cover;
                let mut score = self.sites[t].kind.worth() * held / (1.0 + cost as f32 / 2500.0 / (going * going)) / (1.0 + defence / (5.0 * aggression));
                if finale && self.sites[t].kind == SiteKind::Hq && self.sites[t].owner == Some(them as u8) {
                    score *= 6.0;
                }
                if best.is_none_or(|b| score > b.0) {
                    best = Some((score, t, rally));
                }
            }
            if let Some((_, target, rally)) = best {
                pool.sort_by(|&a, &b| {
                    let r = (self.sites[rally].u, self.sites[rally].v);
                    dist((self.ents[a].u, self.ents[a].v), r).total_cmp(&dist((self.ents[b].u, self.ents[b].v), r)).then(a.cmp(&b))
                });
                // A side level or behind in sites keeps a part of what is free back as a reserve (for the
                // next defence); a side ahead commits everything, which is what ends wars.
                let held = self.held();
                let reserve = if held[me] <= held[them] && !finale { pool.len() / RESERVE } else { 0 };
                let members: Vec<usize> = pool.iter().copied().take(size.min(pool.len() - reserve)).collect();
                self.new_group(side, Role::Assault, target, rally, &members);
                self.commanders[me].last_attack = now;
                tasks.push(Task::new(TaskKind::Attack, target, (self.sites[target].kind.worth() / 4.0).min(1.0)));
            }
        }
        self.economy_tasks(side, &mut tasks);
        tasks.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        // A task the commander already had keeps its age.
        for t in &mut tasks {
            t.since = self.commanders[me].tasks.iter().find(|o| o.key() == t.key()).map_or(now, |o| o.since);
        }
        self.operations(side, &mut tasks);
        self.commanders[me].tasks = tasks;
    }
}

impl War {
    /// The economy's tasks for `side` (the missions' to offer, W6): sites short of what they need with
    /// nothing on its way, wounded waiting, the enemy's laden haulers heading for their sites.
    fn economy_tasks(&self, side: u8, tasks: &mut Vec<Task>) {
        use super::entity::{Job, what};
        let coming = |s: usize, c: u8| self.ents.iter().any(|e| e.alive && e.side == side && matches!(e.job, Job::Haul { to, what: w, .. } if to as usize == s && w == c));
        for (s, site) in self.sites.iter().enumerate() {
            if site.owner != Some(side) {
                continue;
            }
            let keeps = site.kind.keeps().map(|n| n * self.scale);
            for c in [what::SUPPLY, what::AMMO] {
                let k = keeps[c as usize];
                if k > 0 && site.stock[c as usize] * 4 < k && !coming(s, c) {
                    // (One for each commodity it is short of: `what` tells them apart.)
                    tasks.push(Task { what: c, ..Task::new(TaskKind::Resupply, s, 0.6) });
                }
            }
            if site.wounded >= 4 {
                tasks.push(Task::new(TaskKind::Medevac, s, (0.3 + site.wounded as f32 / 20.0).min(0.9)));
            }
        }
        for (k, e) in self.ents.iter().enumerate() {
            if !e.alive || e.side == side || e.cargo.1 == 0 {
                continue;
            }
            let to = match e.job {
                Job::Haul { to, .. } => to,
                Job::Ship { port, .. } => port,
                Job::None | Job::Patrol { .. } => continue,
            };
            tasks.push(Task { target: self.vid(k), ..Task::new(TaskKind::Intercept, to as usize, if e.kind == Kind::Freighter { 0.7 } else { 0.5 }) });
        }
    }
}

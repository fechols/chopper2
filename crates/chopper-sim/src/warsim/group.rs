//! Groups: the units a commander sends somewhere together, led through a few phases.
//!
//! An assault assembles at a rally site (squads boarding the group's APCs), moves on its objective by the
//! flow fields, and when close assaults: vehicles take places round the site, squads go in and stand in
//! it. Taken, the site keeps a few squads as its garrison and the rest go back to the commander; badly
//! hurt or stalled, the group withdraws. A defence goes straight to the assault on its own site; a
//! garrison holds.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{NO_GROUP, Order, Vid};
use super::fmath;
use super::kinds::Kind;
use super::nav::Move;
use super::war::{War, dist};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Assault,
    Defend,
    Garrison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Assemble,
    Move,
    Assault,
    Hold,
    Withdraw,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub side: u8,
    pub role: Role,
    /// The objective (the site held, for a garrison).
    pub site: u8,
    pub rally: u8,
    pub phase: Phase,
    pub members: Vec<Vid>,
    pub strength0: f32,
    /// When the phase began.
    pub since: u32,
    pub alive: bool,
}

/// How long an assault may go on before it gives up (ticks).
const STALL: u32 = 8 * 60 * 60;
/// Squads left to hold a site taken.
const GARRISON: usize = 2;
/// An assault forms up this far from its objective (texels: out of its guns' reach), and goes in when
/// four in five of it are within `FORMED` of the objective, or after `FORM_WAIT`.
const FORM_UP: f32 = 200.0;
const FORMED: f32 = 320.0;
const FORM_WAIT: u32 = 120 * 60;
/// A thunderstorm over the objective that is passing (gone within this long, by the forecast) is waited
/// out at the forming-up line, this long at most (ticks).
const STORM_WAIT: u32 = 180 * 60;

impl War {
    /// A place for the i-th member round site s, about r texels out, on ground it can stand on.
    pub(crate) fn slot(&self, s: usize, i: usize, r: f32, kind: Kind) -> (f32, f32) {
        let site = &self.sites[s];
        let a = i as f32 * 2.399_963 + s as f32 * 0.7;
        let mv = kind.stats().moves.unwrap_or(Move::Tracked);
        for shrink in [1.0, 0.6, 0.3] {
            let (du, dv) = fmath::step(a, (r + 4.0 * (i as f32).sqrt()) * shrink);
            let (u, v) = (site.u + du, site.v + dv);
            if self.map.nav.passable(mv, u, v) {
                return (u, v);
            }
        }
        (site.u, site.v)
    }

    pub fn new_group(&mut self, side: u8, role: Role, site: usize, rally: usize, members: &[usize]) -> u16 {
        let phase = match role {
            Role::Assault => Phase::Assemble,
            Role::Defend => Phase::Assault,
            Role::Garrison => Phase::Hold,
        };
        let g = Group {
            side,
            role,
            site: site as u8,
            rally: rally as u8,
            phase,
            members: members.iter().map(|&k| self.vid(k)).collect(),
            strength0: members.iter().map(|&k| self.ents[k].value()).sum(),
            since: self.now,
            alive: true,
        };
        let id = match self.groups.iter().position(|g| !g.alive) {
            Some(i) => {
                self.groups[i] = g;
                i
            }
            None => {
                self.groups.push(g);
                self.groups.len() - 1
            }
        } as u16;
        for &k in members {
            self.assign(k, id, Order::None);
        }
        self.lead(id as usize);
        id
    }

    /// Lets every member go back to the commander.
    pub(crate) fn disband(&mut self, g: usize) {
        let members = core::mem::take(&mut self.groups[g].members);
        for vid in members {
            if let Some(e) = self.get(vid) {
                if e.group == g as u16 {
                    self.assign(vid.index(), NO_GROUP, Order::None);
                }
            }
        }
        self.groups[g].alive = false;
    }

    pub(crate) fn lead(&mut self, g: usize) {
        // The living members.
        let gid = g as u16;
        let members: Vec<usize> = self.groups[g].members.iter().filter_map(|&v| self.get(v).filter(|e| e.group == gid).map(|_| v.index())).collect();
        self.groups[g].members = members.iter().map(|&k| self.vid(k)).collect();
        if members.is_empty() {
            self.groups[g].alive = false;
            return;
        }
        let gr = self.groups[g].clone();
        let (site, rally) = (gr.site as usize, gr.rally as usize);
        let strength: f32 = members.iter().map(|&k| self.ents[k].value()).sum();
        let now = self.now;
        let at = |w: &War, s: usize| {
            let (mut u, mut v, mut n) = (0.0, 0.0, 0.0);
            for &k in &members {
                if w.ents[k].kind != Kind::Infantry || !w.ents[k].mounted() {
                    u += w.ents[k].u;
                    v += w.ents[k].v;
                    n += 1.0;
                }
            }
            if n == 0.0 {
                return f32::MAX;
            }
            dist((u / n, v / n), (w.sites[s].u, w.sites[s].v))
        };
        let next = |phase| (phase, now);
        let mut change: Option<(Phase, u32)> = None;
        // Once the group has set off, a squad that did not get aboard walks.
        if gr.phase != Phase::Assemble {
            for &k in &members {
                if !self.ents[k].mounted() && !self.ents[k].ride.is_none() {
                    self.ents[k].ride = Vid::NONE;
                    self.ents[k].brain.dirty = true;
                }
            }
        }
        match gr.phase {
            Phase::Assemble => {
                // Squads take seats in the group's APCs.
                let carriers: Vec<usize> = members.iter().copied().filter(|&k| self.ents[k].kind.stats().seats > 0).collect();
                let mut seats: Vec<u8> = carriers.iter().map(|&c| self.ents[c].kind.stats().seats).collect();
                for &k in &members {
                    let r = self.ents[k].ride;
                    if let Some(i) = carriers.iter().position(|&c| self.vid(c) == r) {
                        seats[i] = seats[i].saturating_sub(1);
                    }
                }
                for &k in &members {
                    if self.ents[k].kind != Kind::Infantry || carriers.iter().any(|&c| self.vid(c) == self.ents[k].ride) {
                        continue;
                    }
                    if let Some(i) = seats.iter().position(|&s| s > 0) {
                        seats[i] -= 1;
                        self.ents[k].ride = self.vid(carriers[i]);
                        self.ents[k].brain.dirty = true;
                    }
                }
                for (i, &k) in members.iter().enumerate() {
                    let kind = self.ents[k].kind;
                    let (u, v) = self.slot(rally, i, if kind == Kind::Infantry { 14.0 } else { 26.0 }, kind);
                    // Squads with a seat, once near it, are to be at the objective (so they board and ride);
                    // the rest gather at the rally.
                    let near_ride = self.get(self.ents[k].ride).is_some_and(|c| dist((c.u, c.v), (self.ents[k].u, self.ents[k].v)) < 100.0);
                    let order = if kind == Kind::Infantry && (self.ents[k].mounted() || near_ride) {
                        let (u, v) = self.slot(site, i, 10.0, kind);
                        Order::Go { site: site as u8, u, v }
                    } else {
                        Order::Go { site: rally as u8, u, v }
                    };
                    self.assign(k, gid, order);
                }
                let boarded = members.iter().all(|&k| self.ents[k].ride.is_none() || self.ents[k].mounted());
                let gathered = members.iter().all(|&k| {
                    let e = &self.ents[k];
                    e.mounted() || !e.ride.is_none() || dist((e.u, e.v), (self.sites[rally].u, self.sites[rally].v)) < 70.0
                });
                if (boarded && gathered) || now.wrapping_sub(gr.since) > 120 * 60 {
                    change = Some(next(Phase::Move));
                }
            }
            Phase::Move => {
                for (i, &k) in members.iter().enumerate() {
                    let kind = self.ents[k].kind;
                    // Vehicles wait at the forming-up line for the rest (they used to go on to 70 texels
                    // and fight alone until the infantry came); squads on foot keep walking in.
                    let (u, v) = self.slot(site, i, if kind == Kind::Infantry { 10.0 } else { FORM_UP }, kind);
                    self.assign(k, gid, Order::Go { site: site as u8, u, v });
                }
                let c = (self.sites[site].u, self.sites[site].v);
                let up = members.iter().filter(|&&k| dist((self.ents[k].u, self.ents[k].v), c) < FORMED).count();
                // A side not behind in sites waits out a storm that is passing (a side behind goes in under
                // it); not an attack the player is in, not the last offensive, and not for long.
                let held = self.held();
                let waits = held[gr.side as usize] >= held[1 - gr.side as usize]
                    && self.weather.at(c.0, c.1).storm > 0.5
                    && self.weather.forecast(c.0, c.1, STORM_WAIT / 60).storm < 0.2
                    && self.commanders[gr.side as usize].backed != Some(gr.site)
                    && now < super::commander::FINALE
                    && now.wrapping_sub(gr.since) <= FORM_WAIT + STORM_WAIT;
                if !waits && (up * 5 >= members.len() * 4 || at(self, site) < 170.0 || now.wrapping_sub(gr.since) > FORM_WAIT) {
                    change = Some(next(Phase::Assault));
                }
            }
            Phase::Assault => {
                for (i, &k) in members.iter().enumerate() {
                    let kind = self.ents[k].kind;
                    let r = match kind {
                        Kind::Infantry => 8.0,
                        Kind::Aa => 55.0,
                        _ => 32.0,
                    };
                    let (u, v) = self.slot(site, i, r, kind);
                    self.assign(k, gid, Order::Assault { site: site as u8, u, v });
                }
                let ours = self.sites[site].owner == Some(gr.side);
                let full = self.sites[site].control.abs() >= self.sites[site].limit();
                if ours && full && gr.role == Role::Assault {
                    // Taken: a garrison stays, the rest are free.
                    let mut kept = 0;
                    for &k in &members {
                        if self.ents[k].kind == Kind::Infantry && kept < GARRISON * self.scale as usize {
                            kept += 1;
                        } else {
                            self.assign(k, NO_GROUP, Order::None);
                        }
                    }
                    self.groups[g].role = Role::Garrison;
                    change = Some(next(Phase::Hold));
                } else if gr.role == Role::Assault && (strength < 0.4 * gr.strength0 || (now.wrapping_sub(gr.since) > STALL && self.commanders[gr.side as usize].backed != Some(gr.site))) {
                    // (An assault the player is in is not called off on the clock, only when it is beaten.)
                    change = Some(next(Phase::Withdraw));
                }
            }
            Phase::Hold => {
                for (i, &k) in members.iter().enumerate() {
                    let kind = self.ents[k].kind;
                    let (u, v) = self.slot(site, i, if kind == Kind::Infantry { 8.0 } else { 30.0 }, kind);
                    self.assign(k, gid, Order::Hold { site: site as u8, u, v });
                }
            }
            Phase::Withdraw => {
                let back = self.nearest_held(gr.side, self.sites[site].u, self.sites[site].v).unwrap_or(self.hq[gr.side as usize]);
                for (i, &k) in members.iter().enumerate() {
                    let kind = self.ents[k].kind;
                    let (u, v) = self.slot(back, i, 20.0, kind);
                    self.assign(k, gid, Order::Withdraw { site: back as u8, u, v });
                }
                if at(self, back) < 60.0 || now.wrapping_sub(gr.since) > 90 * 60 {
                    self.disband(g);
                    return;
                }
            }
        }
        if let Some((phase, since)) = change {
            self.groups[g].phase = phase;
            self.groups[g].since = since;
        }
    }
}

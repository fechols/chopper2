//! The war and the player's helicopter (docs/war.md, W2).
//!
//! The war sees the helicopter as `Pilot` (set each tick by `port::Game`) and may shoot at it: AA guns at
//! any height, tanks only at a slow, low helicopter (as the original design had it), small arms only low
//! and near. Those shots are physical: aimed with a lead at where the helicopter will be, scattered, and
//! arriving a flight time later; a helicopter that is not where it was expected is missed (fly fast and
//! turn; do not hover over AA). The player's own hits come back through `hurt`. The game lists the war's
//! units near the helicopter (`near`) where the old war's were, so the HUD, the gun, missiles and the
//! engine sounds work on them unchanged.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{ALLIED, Vid};
use super::kinds::{Armour, Kind};
use super::site::SiteKind;
use super::war::{Event, War, dist};

/// The helicopter as the war sees it: position and velocity (texels, texels a tick), and whether it is in
/// the air.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pilot {
    pub u: f32,
    pub v: f32,
    pub h: f32,
    pub vu: f32,
    pub vv: f32,
    pub vh: f32,
    pub flying: bool,
}

impl Pilot {
    pub fn speed(&self) -> f32 {
        (self.vu * self.vu + self.vv * self.vv).sqrt()
    }
}

/// A shell on its way to where the helicopter was expected to be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shell {
    pub due: u32,
    pub aim: (f32, f32, f32),
    pub from: (f32, f32, f32),
    pub damage: u16,
    pub kind: Kind,
}

/// Shells fly this fast (texels a tick: about 1000 m/s).
const SHELL: f32 = 2.0;
/// A shell this close to the helicopter when it arrives hits it (texels).
const HIT: f32 = 2.2;

impl War {
    /// Whether a unit of `kind` would shoot at the helicopter as it is.
    pub(crate) fn shoots_at(&self, kind: Kind, p: &Pilot) -> bool {
        // On the ground (a hot landing zone): anything that can hurt it.
        if !p.flying {
            return true;
        }
        let over = p.h - self.map.terrain.surface(p.u, p.v);
        match kind {
            Kind::Aa | Kind::Sam => true,
            // Tanks only at a slow, low helicopter.
            Kind::Tank => p.speed() < 0.15 && over < 8.0,
            Kind::Truck => false,
            _ => over < 25.0,
        }
    }

    /// The war's view of where target `vid` is (the helicopter's centre, a unit's middle).
    pub(crate) fn target_at(&self, vid: Vid) -> Option<(f32, f32, f32)> {
        if vid == Vid::PLAYER {
            return self.pilot.map(|p| (p.u, p.v, p.h));
        }
        let e = self.get(vid)?;
        Some((e.u, e.v, self.map.terrain.surface(e.u, e.v) + e.kind.altitude() + 0.5))
    }

    /// Fires a shell at the helicopter: led by the target's velocity (well by AA, roughly by the rest),
    /// scattered more the further it is.
    pub(crate) fn shoot_pilot(&mut self, k: usize, damage: u16) {
        let Some(p) = self.pilot else { return };
        let e = self.ents[k];
        let from = (e.u, e.v, self.map.terrain.surface(e.u, e.v) + e.kind.altitude() + 1.0);
        let d = ((p.u - from.0).powi(2) + (p.v - from.1).powi(2) + (p.h - from.2).powi(2)).sqrt();
        let flight = d / SHELL;
        // AA cued by a radar of its side's leads the helicopter well; the rest roughly.
        let lead = if e.kind.air_defence() && self.radar_near(e.side, e.u, e.v) { 0.85 } else { 0.5 };
        let spread = (0.8 + 0.025 * d) * self.weather.scatter(e.u, e.v);
        let mut scatter = || (self.rng.unit() + self.rng.unit() + self.rng.unit() - 1.5) * spread;
        let aim = (p.u + p.vu * flight * lead + scatter(), p.v + p.vv * flight * lead + scatter(), p.h + p.vh * flight * lead + scatter());
        self.shells.push(Shell { due: self.now + flight.max(1.0) as u32, aim, from, damage, kind: e.kind });
        self.tally.shots += 1;
    }

    /// Shells arriving: a hit if the helicopter is where it was expected.
    pub(crate) fn land_shells(&mut self) {
        let now = self.now;
        if !self.shells.iter().any(|s| s.due <= now) {
            return;
        }
        let due: Vec<Shell> = self.shells.iter().filter(|s| s.due <= now).copied().collect();
        self.shells.retain(|s| s.due > now);
        for s in due {
            let hit = self.pilot.is_some_and(|p| {
                let (du, dv, dh) = (p.u - s.aim.0, p.v - s.aim.1, p.h - s.aim.2);
                du * du + dv * dv + dh * dh < HIT * HIT
            });
            if hit {
                self.pilot_damage += s.damage as u32;
                self.tally.hits += 1;
            }
            self.events.push(Event::AtPilot { from: s.from, at: s.aim, hit, kind: s.kind });
        }
    }

    /// The player's hit on `vid` (gun or missile): whether it destroyed it.
    pub fn hurt(&mut self, vid: Vid, damage: u16) -> bool {
        let Some(k) = self.get(vid).map(|_| vid.index()) else { return false };
        let now = self.now;
        // The enemy's commander hears of it, if it is by a site of theirs (and may send a gun: W10).
        // (Not the allies': the helicopter's stray rounds on its own side are no attack.)
        let (side, at) = (self.ents[k].side, (self.ents[k].u, self.ents[k].v));
        if side == super::entity::ENEMY
            && let Some(s) = self.nearest_held(side, at.0, at.1).filter(|&s| dist((self.sites[s].u, self.sites[s].v), at) < super::commander::ALARM) {
            self.commanders[side as usize].alarm = Some((s as u8, now));
        }
        let e = &mut self.ents[k];
        e.hit_at = now.max(1);
        e.brain.dirty = true;
        let before = e.hp;
        e.hp = e.hp.saturating_sub(damage);
        // (The player's fire is a lesson like any other.)
        e.taken += before - e.hp;
        let dead = e.hp == 0;
        self.casualties(k, before);
        if dead {
            self.kill(k, Vid::PLAYER);
            true
        } else {
            false
        }
    }

    /// Damage done to the helicopter since the last call.
    pub fn take_pilot_damage(&mut self) -> u32 {
        core::mem::take(&mut self.pilot_damage)
    }

    /// The units within `r` of (u, v) on the ground (not riding), nearest first: (slot, distance).
    pub fn near(&self, u: f32, v: f32, r: f32) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        self.grid.near(u, v, r, |id| {
            let e = &self.ents[id as usize];
            let d = dist((e.u, e.v), (u, v));
            if e.alive && !e.mounted() && d <= r {
                out.push((id as usize, d));
            }
        });
        out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        out
    }

    /// Where the allies can rearm a helicopter: their HQ and airfields.
    pub fn bases(&self) -> Vec<(f32, f32)> {
        self.sites.iter().filter(|s| s.owner == Some(ALLIED) && matches!(s.kind, SiteKind::Hq | SiteKind::Airfield)).map(|s| (s.u, s.v)).collect()
    }

    /// The nearest site held by `side`'s enemy to (u, v), if any (the autopilot's hunting ground).
    pub fn front(&self, side: u8, u: f32, v: f32) -> Option<(f32, f32)> {
        self.sites
            .iter()
            .filter(|s| s.owner.is_some_and(|o| o != side))
            .min_by(|a, b| dist((a.u, a.v), (u, v)).total_cmp(&dist((b.u, b.v), (u, v))))
            .map(|s| (s.u, s.v))
    }
}

/// The helicopter's armour, for a weapon's damage table.
pub(crate) const PILOT_ARMOUR: Armour = Armour::Air;

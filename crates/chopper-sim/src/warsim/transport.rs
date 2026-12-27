//! The helicopter as a transport (todo_war.md, W7): what it carries, and loading and unloading it.
//!
//! The hold is the war's (`War::helo`): supply or ammunition (a truck's load), wounded (a truck's
//! stretchers), and two squads. Loading and unloading are acts of the player's, as his hits are (`hurt`):
//! a war nobody plays in never calls these, and is the war it was. What is aboard is still in the books:
//! stock in the hold is in hand (`in_hand`), so the ledger balances with loads in the air, and a hold
//! lost with the helicopter is written off as destroyed.
//!
//! Squads are taken off the map when they board (their slots freed, as a ship gone back to sea) and put
//! back on it where they get out, with the men and ammunition they had.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{ALLIED, NO_GROUP, Order, what};
use super::kinds::Kind;
use super::nav::Move;
use super::site::SiteKind;
use super::war::{Event, War, dist};

/// The most stock aboard (a truck's load), wounded (a truck's stretchers), and squads.
pub const HELO_LOAD: u32 = super::economy::LOAD;
pub const HELO_WOUNDED: u32 = super::economy::STRETCHERS;
pub const HELO_SQUADS: usize = 2;
/// Squads as a cargo, in events (beside `what::SUPPLY`, `AMMO` and `WOUNDED`).
pub const SQUADS: u8 = 3;
/// The helicopter is at a site within this of its edge, texels.
const AT: f32 = 8.0;

/// A squad aboard: its men (hit points) and ammunition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aboard {
    pub hp: u16,
    pub ammo: u8,
}

/// The helicopter's hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Helo {
    /// Supply or ammunition: what (`what`), how much.
    pub stock: (u8, u32),
    pub wounded: u32,
    pub squads: Vec<Aboard>,
}

impl Helo {
    pub fn is_empty(&self) -> bool {
        self.stock.1 == 0 && self.wounded == 0 && self.squads.is_empty()
    }

    /// How much of cargo `c` is aboard (`what::SUPPLY`, `AMMO`, `WOUNDED`, or `SQUADS`).
    pub fn holds(&self, c: u8) -> u32 {
        match c {
            what::WOUNDED => self.wounded,
            SQUADS => self.squads.len() as u32,
            c if c == self.stock.0 => self.stock.1,
            _ => 0,
        }
    }
}

/// What to take aboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// Supply or ammunition (`what`).
    Stock(u8),
    Wounded,
    Squads,
    /// Whatever the site has most need to be rid of: its wounded (unless it is the hospital), else the
    /// stock it holds most of beyond what it keeps.
    Any,
}

impl War {
    /// The site the helicopter stands in at (u, v), whoever holds it.
    pub fn site_at(&self, u: f32, v: f32) -> Option<usize> {
        (0..self.sites.len()).filter(|&s| dist((self.sites[s].u, self.sites[s].v), (u, v)) < self.sites[s].radius + AT).min_by(|&a, &b| {
            let d = |s: usize| dist((self.sites[s].u, self.sites[s].v), (u, v));
            d(a).total_cmp(&d(b))
        })
    }

    /// The allies' squads standing in site `s` that the helicopter could lift (alive, on foot), free
    /// ones first, then nearest.
    pub fn squads_at(&self, s: usize) -> Vec<usize> {
        let site = &self.sites[s];
        let r = site.radius + 15.0;
        let mut out: Vec<usize> = (0..self.ents.len())
            .filter(|&k| {
                let e = &self.ents[k];
                e.alive && e.side == ALLIED && e.kind == Kind::Infantry && !e.mounted() && dist((e.u, e.v), (site.u, site.v)) < r
            })
            .collect();
        out.sort_by(|&a, &b| {
            let key = |k: usize| (self.ents[k].group != NO_GROUP, dist((self.ents[k].u, self.ents[k].v), (site.u, site.v)));
            let (ka, kb) = (key(a), key(b));
            ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(a.cmp(&b))
        });
        out
    }

    /// What `Want::Any` would take at site `s` now.
    fn any(&self, s: usize) -> Option<Want> {
        let site = &self.sites[s];
        if site.wounded > 0 && site.kind != SiteKind::Hospital {
            return Some(Want::Wounded);
        }
        let keeps = site.kind.keeps().map(|n| n * self.scale);
        let over = |c: usize| site.stock[c].saturating_sub(keeps[c]);
        let c = if over(what::AMMO as usize) > over(what::SUPPLY as usize) { what::AMMO } else { what::SUPPLY };
        (over(c as usize) > 0).then_some(Want::Stock(c))
    }

    /// Loads the helicopter, landed in the allies' site `s`: what was taken aboard (the cargo and how
    /// much), or `None` (not theirs, nothing of it there, or no room).
    pub fn helo_load(&mut self, s: usize, want: Want) -> Option<(u8, u32)> {
        if self.sites.get(s)?.owner != Some(ALLIED) {
            return None;
        }
        let want = if want == Want::Any { self.any(s)? } else { want };
        let took = match want {
            Want::Stock(c) => {
                // One kind of stock at a time.
                if self.helo.stock.1 > 0 && self.helo.stock.0 != c {
                    return None;
                }
                let n = self.sites[s].stock[c as usize].min(HELO_LOAD - self.helo.stock.1);
                self.sites[s].stock[c as usize] -= n;
                self.helo.stock = (c, self.helo.stock.1 + n);
                (c, n)
            }
            Want::Wounded => {
                let n = self.sites[s].wounded.min(HELO_WOUNDED - self.helo.wounded);
                self.sites[s].wounded -= n;
                self.helo.wounded += n;
                (what::WOUNDED, n)
            }
            Want::Squads => {
                let room = HELO_SQUADS - self.helo.squads.len();
                let squads: Vec<usize> = self.squads_at(s).into_iter().take(room).collect();
                for &k in &squads {
                    let e = self.ents[k];
                    self.helo.squads.push(Aboard { hp: e.hp, ammo: e.ammo });
                    self.assign(k, NO_GROUP, Order::None);
                    self.retire(k);
                }
                (SQUADS, squads.len() as u32)
            }
            Want::Any => unreachable!(),
        };
        if took.1 == 0 {
            return None;
        }
        self.events.push(Event::HeloLoaded { site: s as u8, what: took.0, amount: took.1 });
        Some(took)
    }

    /// Unloads the helicopter, landed at (u, v): the squads get out wherever it is (on ground they can
    /// stand on); stock and wounded only in a site of the allies'. What was put down: (cargo, how much).
    pub fn helo_unload(&mut self, u: f32, v: f32) -> Vec<(u8, u32)> {
        let site = self.site_at(u, v);
        let mut out = Vec::new();
        // Squads: beside the helicopter, a few texels apart.
        let mut landed = 0;
        while let Some(&a) = self.helo.squads.last() {
            let k = landed + self.helo.squads.len();
            let (du, dv) = super::fmath::step(k as f32 * 2.4, 4.0);
            let (pu, pv) = (u + du, v + dv);
            if !self.map.nav.passable(Move::Tracked, pu, pv) {
                break;
            }
            let Some(vid) = self.spawn(Kind::Infantry, ALLIED, pu, pv, 0.0) else { break };
            // (Not built: put back.)
            self.tally.built[ALLIED as usize][Kind::Infantry as usize] -= 1;
            let e = &mut self.ents[vid.index()];
            (e.hp, e.ammo) = (a.hp, a.ammo);
            self.helo.squads.pop();
            landed += 1;
        }
        if landed > 0 {
            out.push((SQUADS, landed as u32));
        }
        if let Some(s) = site.filter(|&s| self.sites[s].owner == Some(ALLIED)) {
            let (c, n) = core::mem::take(&mut self.helo.stock);
            if n > 0 {
                self.sites[s].stock[c as usize] += n;
                out.push((c, n));
            }
            let n = core::mem::take(&mut self.helo.wounded);
            if n > 0 {
                self.sites[s].wounded += n;
                out.push((what::WOUNDED, n));
            }
        }
        for &(c, n) in &out {
            self.events.push(Event::HeloUnloaded { site: site.map_or(0xFF, |s| s as u8), what: c, amount: n });
        }
        out
    }

    /// The helicopter went down with what it carried: the stock destroyed (the books say so), the
    /// wounded and the squads lost.
    pub fn helo_lost(&mut self) {
        let h = core::mem::take(&mut self.helo);
        if h.stock.1 > 0 {
            self.tally.ledger.destroyed[h.stock.0 as usize] += h.stock.1 as u64;
        }
        self.tally.lost[ALLIED as usize][Kind::Infantry as usize] += h.squads.len() as u32;
        if !h.is_empty() {
            self.events.push(Event::HeloUnloaded { site: 0xFE, what: what::NONE, amount: 0 });
        }
    }

    /// The nearest site of the allies' to site `to` (not itself) with a truck's load of `c` to spare
    /// beyond half of what it keeps.
    pub fn stock_for(&self, to: usize, c: u8) -> Option<usize> {
        let at = (self.sites[to].u, self.sites[to].v);
        (0..self.sites.len())
            .filter(|&s| s != to && self.sites[s].owner == Some(ALLIED) && self.sites[s].stock[c as usize] >= HELO_LOAD + self.sites[s].kind.keeps()[c as usize] * self.scale / 2)
            .min_by(|&a, &b| dist((self.sites[a].u, self.sites[a].v), at).total_cmp(&dist((self.sites[b].u, self.sites[b].v), at)).then(a.cmp(&b)))
    }

    /// The allies' hospital nearest to site `from`.
    pub fn hospital_for(&self, from: usize) -> Option<usize> {
        let at = (self.sites[from].u, self.sites[from].v);
        (0..self.sites.len())
            .filter(|&s| s != from && self.sites[s].owner == Some(ALLIED) && self.sites[s].kind == SiteKind::Hospital)
            .min_by(|&a, &b| dist((self.sites[a].u, self.sites[a].v), at).total_cmp(&dist((self.sites[b].u, self.sites[b].v), at)).then(a.cmp(&b)))
    }

    /// The allies' site nearest to site `to` (not itself) with two squads standing in it.
    pub fn squads_for(&self, to: usize) -> Option<usize> {
        let at = (self.sites[to].u, self.sites[to].v);
        (0..self.sites.len())
            .filter(|&s| s != to && self.sites[s].owner == Some(ALLIED) && self.squads_at(s).len() >= HELO_SQUADS)
            .min_by(|&a, &b| dist((self.sites[a].u, self.sites[a].v), at).total_cmp(&dist((self.sites[b].u, self.sites[b].v), at)).then(a.cmp(&b)))
    }
}

pub fn caption(c: u8) -> chopper_text::Phrase {
    use chopper_text::Key as K;
    match c {what::SUPPLY=>K::Supplies, what::AMMO=>K::Ammo, what::WOUNDED=>K::Wounded, SQUADS=>K::Squads, _=>return chopper_text::Phrase::Empty}.into()
}

/// A cargo's name on the radio.
pub fn name(c: u8) -> &'static str {
    match c {
        what::SUPPLY => "SUPPLY",
        what::AMMO => "AMMUNITION",
        what::WOUNDED => "WOUNDED",
        SQUADS => "SQUADS",
        _ => "",
    }
}

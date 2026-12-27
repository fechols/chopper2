//! The war's economy (docs/war.md, W4): supply and ammunition held at sites, brought in by ships and the
//! HQ, hauled by trucks, spent on building units and rearming them; manpower for infantry, given back by
//! the hospital.
//!
//! - **Income**: each HQ yields `HQ_INCOME` a minute while its side holds it. Each port held gets a ship
//!   every `SHIP_EVERY` (supply and ammunition by turns): a freighter that sails in from the map's edge to
//!   its dock and unloads; sunk on the way, its cargo is lost.
//! - **Spending**: a unit costs supply to build (`Stats::cost`), infantry manpower too (`SQUAD_MEN`); a
//!   site without enough waits. Units shoot their ammunition away (`Stats::ammo`), go back to a friendly
//!   site with ammunition when short, and are rearmed there for a share of `Stats::rearm`. Vehicles are
//!   repaired at depots, factories and HQs for supply.
//! - **Hauling**: every ten seconds a side's quartermaster finds sites below what they should keep
//!   (`SiteKind::keeps`: factories and barracks want supply, the front ammunition) and sends an idle truck
//!   from the nearest site with a surplus; wounded go to the hospital the same way. Trucks run from fire;
//!   destroyed, their load is lost.
//! - **Manpower**: `MANPOWER` to start, a little more each minute (for the first 45) and for each village
//!   held; half the men a squad loses are wounded, waiting at the nearest friendly site (a fifth of them
//!   dying each minute) until carried to the hospital, where they become manpower again.
//! - **The ledger** (`Ledger`): everything brought in is held at a site, carried, spent or destroyed; the
//!   books balance exactly (`tests/war_play.rs`).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::entity::{ALLIED, ENEMY, Job, Order, what};
use super::fmath;
use super::kinds::Kind;
use super::nav::Move;
use super::site::SiteKind;
use super::war::{Event, War, dist};

/// A truck's load.
pub const LOAD: u32 = 60;
/// Wounded a truck carries.
pub const STRETCHERS: u32 = 6;
/// A ship's cargo, and how often a port gets one (ticks).
pub const SHIP_CARGO: u32 = 80;
pub const SHIP_EVERY: u32 = 120 * 60;
/// An HQ's yield a minute: supply, ammunition (more for a side holding fewer sites than its enemy).
pub const HQ_INCOME: [u32; 2] = [24, 6];
/// A side holding fewer sites than its enemy gets more from its HQ: a share more for each site behind
/// (a third each, up to three times as much at six behind).
const BEHIND: u32 = 4;
/// Manpower to start with, a minute's, a village's a minute, and a squad's.
pub const MANPOWER: u32 = 200;
const MEN_A_MINUTE: u32 = 5;
const MEN_A_VILLAGE: u32 = 2;
pub const SQUAD_MEN: u32 = 8;
/// A road is under the enemy's guns within this of a site he holds, texels.
const DANGER: f32 = 90.0;
/// Trucks a side keeps: this many, and one more for each three sites it holds.
const TRUCKS: usize = 5;

/// Every unit of supply and ammunition: brought in, spent, destroyed (by commodity, `what`).
#[derive(Clone, Debug, Default)]
pub struct Ledger {
    pub imported: [u64; 2],
    pub consumed: [u64; 2],
    pub destroyed: [u64; 2],
}

/// A road on which wheels keep less than this share of their speed (`Weather::grip`: deep snow) is too
/// slick for a haul whose need is under `PRESSING` (a factory's supply and an HQ's or a barracks' go
/// whatever the road).
const SLICK: f32 = 0.7;
const PRESSING: f32 = 0.8;

impl War {
    /// Supply or ammunition (`what`) held at sites and carried.
    pub fn in_hand(&self, c: u8) -> u64 {
        let held: u64 = self.sites.iter().map(|s| s.stock[c as usize] as u64).sum();
        let carried: u64 = self.ents.iter().filter(|e| e.alive && e.cargo.0 == c).map(|e| e.cargo.1 as u64).sum();
        // (And what the helicopter has aboard: `transport`.)
        let flown = if self.helo.stock.0 == c { self.helo.stock.1 as u64 } else { 0 };
        held + carried + flown
    }

    /// Whether the books balance: everything brought in is held, carried, spent or destroyed.
    pub fn books_balance(&self) -> bool {
        let l = &self.tally.ledger;
        (0..2).all(|c| l.imported[c] == self.in_hand(c as u8) + l.consumed[c] + l.destroyed[c])
    }

    /// How much more comes in as a war drags on (percent): 5% more a minute after the 20th, at most three
    /// times as much (so a long war ends in a push).
    pub fn ramp(&self) -> u32 {
        let minutes = self.now / 3600;
        100 + 5 * minutes.saturating_sub(20).min(40)
    }

    /// Trucks a side wants (production makes more while it has fewer).
    pub(crate) fn trucks_short(&self, side: u8) -> bool {
        let have = self.ents.iter().filter(|e| e.alive && e.side == side && e.kind == Kind::Truck).count();
        have < (TRUCKS + self.held()[side as usize] / 3) * self.scale as usize
    }

    /// The economy's tick (after production).
    pub(crate) fn economy(&mut self) {
        let now = self.now;
        if now % 3600 == 1800 {
            self.minute();
        }
        for s in 0..self.sites.len() {
            if (now as usize + s * 11) % 60 == 30 {
                self.service(s);
            }
        }
        for side in [ENEMY, ALLIED] {
            if (now + side as u32 * 300) % 600 == 150 {
                self.quartermaster(side);
            }
        }
        self.ships();
        for k in 0..self.ents.len() {
            if self.ents[k].alive && (now as usize + k) % 15 == 7 && self.ents[k].job != Job::None {
                self.errand(k);
            }
        }
    }

    /// Once a minute: the HQs' income, manpower, the wounded.
    fn minute(&mut self) {
        let minutes = self.now / 3600;
        for side in [ENEMY, ALLIED] {
            let hq = self.hq[side as usize];
            let held = self.held();
            let behind = held[1 - side as usize].saturating_sub(held[side as usize]) as u32;
            if self.sites.get(hq).is_some_and(|s| s.owner == Some(side) && s.kind == SiteKind::Hq) {
                for c in 0..2 {
                    let n = HQ_INCOME[c] * self.scale * (BEHIND + behind.min(6)) / BEHIND * self.ramp() / 100;
                    self.sites[hq].stock[c] += n;
                    self.tally.ledger.imported[c] += n as u64;
                }
            }
            let villages = self.sites.iter().filter(|s| s.owner == Some(side) && s.kind == SiteKind::Village).count() as u32;
            self.manpower[side as usize] += (if minutes < 60 { MEN_A_MINUTE } else { 2 } + MEN_A_VILLAGE * villages) * self.scale;
        }
        for s in 0..self.sites.len() {
            // Wounded at a hospital are cared for; elsewhere a fifth die each minute.
            let site = &mut self.sites[s];
            if site.wounded > 0 {
                if site.kind == SiteKind::Hospital {
                    if let Some(side) = site.owner {
                        let men = core::mem::take(&mut site.wounded);
                        self.manpower[side as usize] += men;
                        self.events.push(Event::Recovered { site: s as u8, men });
                    }
                } else {
                    site.wounded -= site.wounded / 5;
                }
            }
        }
    }

    /// A site's service, once a second: its side's units in it rearmed and (vehicles, at depots,
    /// factories and HQs) repaired, from its stock.
    fn service(&mut self, s: usize) {
        let Some(side) = self.sites[s].owner else { return };
        let (su, sv, r) = (self.sites[s].u, self.sites[s].v, self.sites[s].radius + 15.0);
        let repairs = matches!(self.sites[s].kind, SiteKind::Depot | SiteKind::Factory | SiteKind::Hq);
        let mut near = Vec::new();
        self.grid.near(su, sv, r, |id| near.push(id as usize));
        for k in near {
            let e = self.ents[k];
            if !e.alive || e.side != side || e.mounted() || dist((e.u, e.v), (su, sv)) > r {
                continue;
            }
            let st = e.kind.stats();
            if st.ammo > 0 && e.ammo < st.ammo {
                let missing = (st.ammo - e.ammo) as u32;
                let cost = (st.rearm as u32 * missing).div_ceil(st.ammo as u32);
                if self.sites[s].stock[what::AMMO as usize] >= cost {
                    self.sites[s].stock[what::AMMO as usize] -= cost;
                    self.tally.ledger.consumed[what::AMMO as usize] += cost as u64;
                    self.ents[k].ammo = st.ammo;
                    self.ents[k].brain.dirty = true;
                }
            }
            // (Not under fire: a vehicle is mended out of the fight, a point a second.)
            let quiet = e.hit_at == 0 || self.now.wrapping_sub(e.hit_at) > 600;
            if repairs && quiet && e.kind != Kind::Infantry && st.moves.is_some() && e.hp < st.hp && self.sites[s].stock[what::SUPPLY as usize] >= 1 {
                self.sites[s].stock[what::SUPPLY as usize] -= 1;
                self.tally.ledger.consumed[what::SUPPLY as usize] += 1;
                self.ents[k].hp = (e.hp + 1).min(st.hp);
            }
        }
    }

    /// Ships for the ports: one sets out from the sea's edge for each port held that has none on the way,
    /// when its time comes.
    fn ships(&mut self) {
        let now = self.now;
        for s in 0..self.sites.len() {
            let site = &self.sites[s];
            let (Some(side), SiteKind::Port) = (site.owner, site.kind) else { continue };
            if now < site.next_ship {
                continue;
            }
            let nav = &self.map.nav;
            let (Some(gate), Some(dock)) = (nav.gates.get(s).copied().flatten(), nav.docks.get(s).copied().flatten()) else { continue };
            let busy = self.ents.iter().any(|e| e.alive && e.job == Job::Ship { port: s as u8, docked: 0 });
            self.sites[s].next_ship = now + SHIP_EVERY;
            if self.fleet {
                self.boats(s, side, gate, dock);
            }
            if busy {
                continue;
            }
            // Two of supply for each of ammunition.
            let c = if self.sites[s].build % 3 == 2 { what::AMMO } else { what::SUPPLY };
            self.sites[s].build += 1;
            let yaw = fmath::heading(dock.0 - gate.0, dock.1 - gate.1);
            let Some(vid) = self.spawn(Kind::Freighter, side, gate.0, gate.1, yaw) else { continue };
            let load = SHIP_CARGO * self.scale * self.ramp() / 100;
            let e = &mut self.ents[vid.index()];
            e.job = Job::Ship { port: s as u8, docked: 0 };
            e.cargo = (c, load as u16);
            e.order = Order::Go { site: s as u8, u: dock.0, v: dock.1 };
            self.tally.ledger.imported[c as usize] += load as u64;
        }
    }

    /// A larger war's armed boats, from the port `s` each time its ship is due: a few more while it has
    /// fewer than its share on patrol, out to the nearest port the enemy holds (or, if he holds none,
    /// any other) and back.
    fn boats(&mut self, s: usize, side: u8, gate: (f32, f32), dock: (f32, f32)) {
        let on_patrol = |kind| self.ents.iter().any(|e| e.alive && e.side == side && e.kind == kind
            && matches!(e.job, Job::Patrol { home, .. } if home as usize == s));
        let Some(kind) = [Kind::Gunboat, Kind::MissileBoat].into_iter().find(|&k| !on_patrol(k)) else { return };
        let Some(to) = self.patrol_to(s, side) else { return };
        let to_dock = self.map.nav.docks[to].unwrap_or((self.sites[to].u, self.sites[to].v));
        let yaw = fmath::heading(dock.0 - gate.0, dock.1 - gate.1);
        let Some(vid) = self.spawn(kind, side, gate.0, gate.1, yaw) else { return };
        let e = &mut self.ents[vid.index()];
        e.job = Job::Patrol { home: s as u8, to: to as u8 };
        e.order = Order::Go { site: to as u8, u: to_dock.0, v: to_dock.1 };
    }

    /// Where a boat from port `home` patrols to: the nearest port with a dock that the enemy holds;
    /// if there is none, the nearest other.
    fn patrol_to(&self, home: usize, side: u8) -> Option<usize> {
        let nav = &self.map.nav;
        let at = (self.sites[home].u, self.sites[home].v);
        let near = |foe: bool| {
            (0..self.sites.len())
                .filter(|&t| t != home && nav.docks.get(t).copied().flatten().is_some() && (!foe || self.sites[t].owner == Some(1 - side)))
                .min_by(|&a, &b| dist((self.sites[a].u, self.sites[a].v), at).total_cmp(&dist((self.sites[b].u, self.sites[b].v), at)).then(a.cmp(&b)))
        };
        near(true).or_else(|| near(false))
    }

    /// Takes k off the map, not destroyed (a ship gone back to sea).
    pub(crate) fn retire(&mut self, k: usize) {
        let e = &mut self.ents[k];
        e.alive = false;
        // (Long gone: its slot is free at once, and it leaves no wreck.)
        e.died = self.now.wrapping_sub(super::entity::WRECK_TICKS);
        self.free.push_back((k as u16, self.now));
    }

    /// A hauler's errand, a few times a second: where to go, loading, unloading.
    fn errand(&mut self, k: usize) {
        let e = self.ents[k];
        let near = |w: &War, s: usize| dist((e.u, e.v), (w.sites[s].u, w.sites[s].v)) < w.sites[s].radius + 8.0;
        match e.job {
            Job::None => {}
            Job::Patrol { home, to } => {
                // At the far end (or the near one): about, and out again.
                let (h, t) = (home as usize, to as usize);
                let dock = |w: &War, s: usize| w.map.nav.docks[s].unwrap_or((w.sites[s].u, w.sites[s].v));
                let Some((going, _, _)) = e.order.point() else { return };
                if dist((e.u, e.v), dock(self, going as usize)) < 25.0 {
                    let next = if going as usize == t { h } else { self.patrol_to(h, e.side).unwrap_or(t) };
                    let d = dock(self, next);
                    self.ents[k].job = Job::Patrol { home, to: if next == h { to } else { next as u8 } };
                    self.ents[k].order = Order::Go { site: next as u8, u: d.0, v: d.1 };
                    self.ents[k].brain.dirty = true;
                }
            }
            Job::Ship { port, docked } => {
                let p = port as usize;
                let dock = self.map.nav.docks[p].unwrap_or((self.sites[p].u, self.sites[p].v));
                if docked != 0 {
                    // Back to sea a while after unloading.
                    if self.now.wrapping_sub(docked) > 600 {
                        self.retire(k);
                    }
                    return;
                }
                if self.sites[p].owner != Some(e.side) {
                    // The port is lost: it turns back, its cargo never landed.
                    self.tally.ledger.imported[e.cargo.0 as usize] -= e.cargo.1 as u64;
                    self.ents[k].cargo = (what::NONE, 0);
                    self.retire(k);
                    return;
                }
                if dist((e.u, e.v), dock) < 10.0 {
                    let (c, n) = e.cargo;
                    self.sites[p].stock[c as usize] += n as u32;
                    self.ents[k].cargo = (what::NONE, 0);
                    self.ents[k].job = Job::Ship { port, docked: self.now.max(1) };
                    self.ents[k].order = Order::None;
                    self.events.push(Event::ShipArrived { site: port, what: c, amount: n as u32 });
                }
            }
            Job::Haul { from, to, what: c } => {
                let (from, to) = (from as usize, to as usize);
                let loaded = e.cargo.1 > 0;
                // The way lost (a site taken): unload at the nearest site held, or give up.
                let dest_ok = self.sites[to].owner == Some(e.side);
                if !loaded && (self.sites[from].owner != Some(e.side) || !dest_ok) {
                    self.ents[k].job = Job::None;
                    self.ents[k].order = Order::None;
                    return;
                }
                let to = if dest_ok { to } else { self.nearest_held(e.side, e.u, e.v).unwrap_or(to) };
                if !loaded {
                    if near(self, from) {
                        let site = &mut self.sites[from];
                        let take = if c == what::WOUNDED {
                            site.wounded.min(STRETCHERS)
                        } else {
                            let spare = site.stock[c as usize].saturating_sub(site.kind.keeps()[c as usize] * self.scale);
                            spare.min(LOAD)
                        };
                        if take == 0 {
                            self.ents[k].job = Job::None;
                            self.ents[k].order = Order::None;
                            return;
                        }
                        if c == what::WOUNDED {
                            site.wounded -= take;
                        } else {
                            site.stock[c as usize] -= take;
                        }
                        self.ents[k].cargo = (c, take as u16);
                    } else {
                        let (u, v) = self.slot(from, k % 8, 10.0, Kind::Truck);
                        self.assign_hauler(k, Order::Go { site: from as u8, u, v });
                    }
                    return;
                }
                if near(self, to) {
                    let (c, n) = (e.cargo.0, e.cargo.1 as u32);
                    if c == what::WOUNDED {
                        if self.sites[to].kind == SiteKind::Hospital {
                            self.manpower[e.side as usize] += n;
                            self.events.push(Event::Recovered { site: to as u8, men: n });
                        } else {
                            self.sites[to].wounded += n;
                        }
                    } else {
                        self.sites[to].stock[c as usize] += n;
                        self.events.push(Event::Delivered { site: to as u8, what: c, amount: n });
                    }
                    let me = &mut self.ents[k];
                    me.cargo = (what::NONE, 0);
                    me.job = Job::None;
                    me.order = Order::None;
                    me.brain.dirty = true;
                } else {
                    let (u, v) = self.slot(to, k % 8, 10.0, Kind::Truck);
                    self.assign_hauler(k, Order::Go { site: to as u8, u, v });
                }
            }
        }
    }

    fn assign_hauler(&mut self, k: usize, order: Order) {
        let e = &mut self.ents[k];
        if e.order != order {
            e.order = order;
            e.brain.dirty = true;
        }
    }

    /// Whether the road from `from` to site `to` keeps clear of the sites `side`'s enemy holds (by
    /// `DANGER` texels: their guns' reach and a little more). A truck sent past one is a truck lost, with
    /// its load: better the site waits.
    fn safe_road(&self, side: u8, from: (f32, f32), to: usize) -> bool {
        let nav = &self.map.nav;
        let foes: Vec<(f32, f32)> = self.sites.iter().filter(|s| s.owner.is_some_and(|o| o != side)).map(|s| (s.u, s.v)).collect();
        let end = (self.sites[to].u, self.sites[to].v);
        let mut at = from;
        // (The field's steps are a cell or two: 400 of them cross the island twice.)
        for _ in 0..400 {
            if foes.iter().any(|&f| dist(f, at) < DANGER) {
                return false;
            }
            if dist(at, end) < 24.0 {
                break;
            }
            match nav.way(to, Move::Wheeled, at.0, at.1) {
                Some(next) if next != at => at = next,
                _ => break,
            }
        }
        true
    }

    /// A side's quartermaster: what each site it holds is short of, met from the nearest surplus by an
    /// idle truck; wounded to the hospital.
    fn quartermaster(&mut self, side: u8) {
        let mut idle: Vec<usize> = (0..self.ents.len())
            .filter(|&k| {
                let e = &self.ents[k];
                e.alive && e.side == side && e.kind == Kind::Truck && e.job == Job::None
            })
            .collect();
        if idle.is_empty() {
            return;
        }
        // What is on its way to each site, and promised from each (loads not yet taken).
        let n = self.sites.len();
        let (mut coming, mut promised) = (vec![[0u32; 3]; n], vec![[0u32; 3]; n]);
        let mut fetching = vec![false; n];
        for e in self.ents.iter().filter(|e| e.alive && e.side == side) {
            if let Job::Haul { from, to, what: c } = e.job {
                let amount = if e.cargo.1 > 0 { e.cargo.1 as u32 } else { LOAD };
                coming[to as usize][c as usize] += amount;
                if e.cargo.1 == 0 {
                    promised[from as usize][c as usize] += amount;
                }
                if c == what::WOUNDED {
                    fetching[from as usize] = true;
                }
            }
        }
        let hospital = (0..n).find(|&s| self.sites[s].owner == Some(side) && self.sites[s].kind == SiteKind::Hospital);
        // Needs, most pressing first: (priority, site, what).
        let mut needs: Vec<(f32, usize, u8)> = Vec::new();
        for s in (0..n).filter(|&s| self.sites[s].owner == Some(side)) {
            let site = &self.sites[s];
            let keeps = site.kind.keeps().map(|n| n * self.scale);
            for c in [what::SUPPLY, what::AMMO] {
                let have = site.stock[c as usize] + coming[s][c as usize];
                if have + 20 <= keeps[c as usize] {
                    let p = match (site.kind, c) {
                        (SiteKind::Factory, what::SUPPLY) => 1.0,
                        (SiteKind::Hq | SiteKind::Barracks, what::SUPPLY) => 0.8,
                        _ => 0.6,
                    };
                    needs.push((p, s, c));
                }
            }
            if let Some(h) = hospital {
                if s != h && site.wounded >= 3 && !fetching[s] {
                    needs.push((0.7, s, what::WOUNDED));
                }
            }
        }
        needs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let map = self.map.clone();
        let nav = &map.nav;
        for (p, s, c) in needs {
            if idle.is_empty() {
                break;
            }
            // Roads deep in snow keep the trucks at home, unless the need is pressing.
            if p < PRESSING && self.weather.grip(Move::Wheeled, true, self.sites[s].u, self.sites[s].v) < SLICK {
                continue;
            }
            let (from, to) = if c == what::WOUNDED {
                (s, hospital.unwrap())
            } else {
                // The nearest site with a load to spare.
                let Some((_, t)) = (0..n)
                    .filter(|&t| t != s && self.sites[t].owner == Some(side))
                    .filter(|&t| {
                        let site = &self.sites[t];
                        site.stock[c as usize].saturating_sub(site.kind.keeps()[c as usize] * self.scale + promised[t][c as usize]) >= 20
                    })
                    // (Not by a road the enemy has under his guns: W9.)
                    .filter(|&t| self.safe_road(side, (self.sites[t].u, self.sites[t].v), s))
                    .filter_map(|t| nav.journey(Move::Wheeled, t, s).map(|j| (j, t)))
                    .min()
                else {
                    continue;
                };
                (t, s)
            };
            let (fu, fv) = (self.sites[from].u, self.sites[from].v);
            let i = (0..idle.len())
                .min_by(|&a, &b| {
                    let d = |k: usize| dist((self.ents[k].u, self.ents[k].v), (fu, fv));
                    d(idle[a]).total_cmp(&d(idle[b])).then(idle[a].cmp(&idle[b]))
                })
                .unwrap();
            let k = idle.remove(i);
            promised[from][c as usize] += LOAD;
            self.ents[k].job = Job::Haul { from: from as u8, to: to as u8, what: c };
            self.errand(k);
        }
    }

    /// An infantry squad hit: of the men it lost (from `hp_before`), about half are wounded and wait at the
    /// nearest site its side holds (if one is near).
    pub(crate) fn casualties(&mut self, k: usize, hp_before: u16) {
        let e = self.ents[k];
        if e.kind != Kind::Infantry {
            return;
        }
        let lost = hp_before.div_ceil(3).saturating_sub(e.hp.div_ceil(3));
        let wounded = (0..lost).filter(|_| self.rng.chance(0.5)).count() as u32;
        if wounded == 0 {
            return;
        }
        if let Some(s) = self.nearest_held(e.side, e.u, e.v) {
            if dist((e.u, e.v), (self.sites[s].u, self.sites[s].v)) < 400.0 {
                self.sites[s].wounded += wounded;
            }
        }
    }

    /// Where k goes to rearm: the nearest site its side holds with ammunition for it (else its HQ).
    pub(crate) fn armoury(&self, k: usize) -> usize {
        let e = &self.ents[k];
        let need = e.kind.stats().rearm as u32;
        let mut best: Option<(f32, usize)> = None;
        for (s, site) in self.sites.iter().enumerate() {
            if site.owner == Some(e.side) && site.stock[what::AMMO as usize] >= need {
                let d = dist((site.u, site.v), (e.u, e.v));
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, s));
                }
            }
        }
        best.map_or(self.hq[e.side as usize], |b| b.1)
    }

    /// Whether `side` has a working radar near (u, v) (its AA guns are cued by it: `bridge`).
    pub(crate) fn radar_near(&self, side: u8, u: f32, v: f32) -> bool {
        self.sites.iter().any(|s| s.owner == Some(side) && s.kind == SiteKind::Radar && dist((s.u, s.v), (u, v)) < 450.0)
            || self.radars[side as usize].iter().any(|&k| {
                let e = &self.ents[k];
                e.alive && e.kind == Kind::Radar && e.side == side && dist((e.u, e.v), (u, v)) < 450.0
            })
    }
}

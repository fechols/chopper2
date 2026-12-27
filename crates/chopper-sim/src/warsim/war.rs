//! The war itself: entities, sites, groups and commanders, stepped once a tick.
//!
//! Each tick: who is near whom (`grid`); a fifteenth of the entities look for something to shoot and a
//! thirtieth think (more if shot at or newly ordered); everyone acts on the step of their plan and fires
//! if they can; hits land; sites count the infantry in them; factories build; a thirtieth of the groups
//! are led; every five seconds a commander looks over the map. Everything in index order, all randomness
//! from one seeded `Rng`: the same seed is the same war on any machine.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use alloc::collections::VecDeque;
use alloc::sync::Arc;

use super::brains::{self, AT_DEST, COVER_NEAR, HAS_RIDE, IN_RANGE, MAY_CLOSE, MOUNTED, SEES_FOE, SHORT, UNDER_FIRE, WEAK};
use super::commander::Commander;
use super::entity::{ALLIED, ENEMY, Entity, MAX, NO_GROUP, Order, Vid, WRECK_TICKS};
use super::fmath::{self, Rng};
use super::goap::{Act, Memo};
use super::grid::Grid;
use super::group::Group;
use super::kinds::{Armour, KINDS, Kind};
use super::nav::{Move, Nav};
use super::site::Site;
use super::terrain::{Terrain, class};
use super::weather::{Climate, Weather};
use super::Layout;

/// What every war on one island shares: the ground, the ways, the sites' places.
pub struct Map {
    pub terrain: Terrain,
    pub nav: Nav,
    pub layout: Layout,
}

impl Map {
    pub fn new(terrain: Terrain, layout: Layout) -> Self {
        let nav = Nav::build(&terrain, &layout.sites(), &layout.coastal());
        Map { terrain, nav, layout }
    }
}

/// How a war begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub seed: u32,
    /// The sides change ends: the allies' HQ is the enemy's usual one (to test the island's fairness).
    pub swap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// A site changed hands: `from` held it, `side` holds it now (None: neither).
    Captured { site: u8, side: Option<u8>, from: Option<u8> },
    Destroyed { vid: Vid, kind: Kind, side: u8, by: Vid, u: f32, v: f32 },
    Produced { site: u8, kind: Kind },
    Over { winner: u8, timeout: bool },
    /// A shell fired at the helicopter arrived: from where, where it burst, whether it hit, what fired.
    AtPilot { from: (f32, f32, f32), at: (f32, f32, f32), hit: bool, kind: Kind },
    /// A truck unloaded supply or ammunition (`entity::what`) at a site.
    Delivered { site: u8, what: u8, amount: u32 },
    /// Lightning struck a unit of `side`'s at (u, v) (`killed`: and destroyed it).
    Struck { side: u8, kind: Kind, u: f32, v: f32, killed: bool },
    /// A ship unloaded at its port.
    ShipArrived { site: u8, what: u8, amount: u32 },
    /// A hauler was destroyed with its load (`side` its side; at u, v).
    CargoLost { side: u8, what: u8, amount: u32, u: f32, v: f32 },
    /// Wounded reached the hospital (they are manpower again).
    Recovered { site: u8, men: u32 },
    /// The helicopter took `amount` of cargo `what` aboard at a site (`transport`: `what::SUPPLY`, `AMMO`,
    /// `WOUNDED`, or `transport::SQUADS`).
    HeloLoaded { site: u8, what: u8, amount: u32 },
    /// The helicopter put cargo down, at `site` (0xFF: at no site; 0xFE with `what::NONE`: lost with the
    /// helicopter).
    HeloUnloaded { site: u8, what: u8, amount: u32 },
}

/// A shot on its way.
#[derive(Clone, Copy, Debug)]
struct Hit {
    due: u32,
    target: Vid,
    damage: u16,
    by: Vid,
}

/// Infantry that have not moved for this long are dug in (ticks): 20 s.
const DIG_IN: u32 = 20 * 60;
/// A stopped vehicle this far above the one shooting at it is hull down (texels: 6 m).
const HULL_DOWN: f32 = 0.75;
/// How far infantry run for woods, and a gun shifts, texels.
const WOODS: f32 = 24.0;
const RELOCATE: f32 = 25.0;

/// The war ends at this tick if no HQ has fallen (90 minutes): won on sites held.
pub const TIMEOUT: u32 = 90 * 60 * 60;
/// The most entities a side has in a war of scale 1 (production waits): `War::cap` in any war.
pub const CAP: usize = 170;
/// How many times the first war's size a war is, unless it is told (`War::scaled`): its forces at the
/// start, what its sites build and how fast, what comes in to pay for it, how many a side may have,
/// and how large its attacks are.
pub const SCALE: u32 = 1;

/// Running totals for reports and the balance harness.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// Losses by side and kind.
    pub lost: [[u32; KINDS]; 2],
    pub built: [[u32; KINDS]; 2],
    /// Sites that changed hands (to a side or to neither).
    pub flips: u32,
    /// Sites each side has taken.
    pub taken: [u32; 2],
    pub shots: u64,
    pub hits: u64,
    /// Units the player destroyed.
    pub player_kills: u32,
    /// The economy's books (`economy::Ledger`).
    pub ledger: super::economy::Ledger,
    /// Units a site could not build for want of supply or men.
    pub starved: [u32; 2],
}

pub struct War {
    pub map: Arc<Map>,
    pub now: u32,
    pub sites: Vec<Site>,
    pub ents: Vec<Entity>,
    /// Slots free for reuse, and when (in the order they fell).
    pub(crate) free: VecDeque<(u16, u32)>,
    /// How many times the first war's size this one is (`SCALE`).
    pub scale: u32,
    /// It has gunships, missile sites, radars and armed boats (a war larger than the first: the first
    /// is replayed tick for tick, and has what it had).
    pub fleet: bool,
    /// Each side's radars (entity slots: checked for who is in them when read).
    pub(crate) radars: [Vec<usize>; 2],
    /// Each side's men for new infantry (`economy`).
    pub manpower: [u32; 2],
    pub groups: Vec<Group>,
    pub commanders: [Commander; 2],
    /// Each side's HQ (a site).
    pub hq: [usize; 2],
    pub(crate) grid: Grid,
    hits: Vec<Hit>,
    pub(crate) shells: Vec<super::bridge::Shell>,
    /// The player's helicopter, as the war sees it (`port::Game` sets it each tick; None: not about).
    pub pilot: Option<super::bridge::Pilot>,
    pub(crate) pilot_damage: u32,
    /// What the helicopter carries (`transport`).
    pub helo: super::transport::Helo,
    pub(crate) events: Vec<Event>,
    pub(crate) rng: Rng,
    /// What the war's dice were seeded with (the weather's are seeded from it too).
    seed: u32,
    memo: Memo,
    /// (winner, tick, decided on sites at the timeout).
    pub outcome: Option<(u8, u32, bool)>,
    pub tally: Tally,
    /// When a site last changed hands (any site).
    pub last_flip: u32,
    /// The weather (`weather`): none (clear for ever) unless `set_climate` says otherwise.
    pub weather: Weather,
    /// What each side's units have learned (`doctrine`).
    pub doctrine: super::doctrine::Doctrine,
}

/// The distance between two points.
pub fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (du, dv) = (a.0 - b.0, a.1 - b.1);
    (du * du + dv * dv).sqrt()
}

impl War {
    /// A war with no sites and nobody in it (to set up by hand: tests, made-up battles).
    pub fn bare(map: Arc<Map>, seed: u32) -> Self {
        War {
            map,
            now: 0,
            sites: Vec::new(),
            ents: Vec::new(),
            free: VecDeque::new(),
            scale: 1,
            fleet: false,
            radars: [Vec::new(), Vec::new()],
            manpower: [super::economy::MANPOWER; 2],
            groups: Vec::new(),
            commanders: [Commander::new(ENEMY), Commander::new(ALLIED)],
            hq: [0, 0],
            grid: Grid::default(),
            hits: Vec::new(),
            shells: Vec::new(),
            pilot: None,
            pilot_damage: 0,
            helo: Default::default(),
            events: Vec::new(),
            rng: Rng::new(seed),
            seed,
            memo: Memo::default(),
            outcome: None,
            tally: Tally::default(),
            last_flip: 0,
            weather: Weather::new(seed, Climate::Clear),
            doctrine: Default::default(),
        }
    }

    /// Gives the war its weather, from the start (drawn from the war's seed, not from its dice).
    /// The seed it was made from.
    pub fn seed(&self) -> u32 {
        self.seed
    }

    pub fn set_climate(&mut self, climate: Climate) {
        self.weather = Weather::new(self.seed, climate);
        self.weather.set_land(super::weather::Land::of(&self.map.terrain));
    }

    /// Adds a site (a bare war's): fully held by `owner`, or neutral. Its index.
    pub fn add_site(&mut self, kind: super::site::SiteKind, owner: Option<u8>, u: f32, v: f32) -> usize {
        let mut s = Site { kind, name: super::site::NAMES[self.sites.len() % super::site::NAMES.len()], u, v, radius: 30.0, coastal: false, owner, control: 0, build_at: u32::MAX, build: 0, flipped: 0, stock: [0, 0], wounded: 0, next_ship: u32::MAX };
        s.control = match owner {
            Some(ALLIED) => s.limit(),
            Some(_) => -s.limit(),
            None => 0,
        };
        self.sites.push(s);
        self.sites.len() - 1
    }

    /// The live entity `vid` names, if any.
    pub fn get(&self, vid: Vid) -> Option<&Entity> {
        if vid.is_none() {
            return None;
        }
        self.ents.get(vid.index()).filter(|e| e.alive && e.generation == (vid.0 >> 10) as u8)
    }

    fn live(&self, vid: Vid) -> Option<usize> {
        self.get(vid).map(|_| vid.index())
    }

    pub fn vid(&self, k: usize) -> Vid {
        self.ents[k].vid(k)
    }

    /// Events since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        core::mem::take(&mut self.events)
    }

    pub fn spawn(&mut self, kind: Kind, side: u8, u: f32, v: f32, yaw: f32) -> Option<Vid> {
        let mut e = Entity::new(kind, side, u, v, yaw);
        let k = match self.free.front() {
            Some(&(k, at)) if at <= self.now => {
                self.free.pop_front();
                e.generation = self.ents[k as usize].generation.wrapping_add(1) & 63;
                self.ents[k as usize] = e;
                k as usize
            }
            _ if self.ents.len() < MAX => {
                self.ents.push(e);
                self.ents.len() - 1
            }
            _ => return None,
        };
        self.tally.built[side as usize][kind as usize] += 1;
        if kind == Kind::Radar && !self.radars[side as usize].contains(&k) {
            self.radars[side as usize].push(k);
        }
        Some(self.vid(k))
    }

    /// Alive on each side.
    pub fn census(&self) -> [[u32; KINDS]; 2] {
        let mut c = [[0; KINDS]; 2];
        for e in self.ents.iter().filter(|e| e.alive) {
            c[e.side as usize][e.kind as usize] += 1;
        }
        c
    }

    /// The most entities a side has (production waits).
    pub fn cap(&self) -> usize {
        CAP * self.scale as usize
    }

    pub fn alive(&self, side: u8) -> usize {
        self.ents.iter().filter(|e| e.alive && e.side == side).count()
    }

    /// Sites each side holds.
    pub fn held(&self) -> [usize; 2] {
        let mut h = [0; 2];
        for s in &self.sites {
            if let Some(o) = s.owner {
                h[o as usize] += 1;
            }
        }
        h
    }

    /// A hash of the state, to compare runs: the clock, everyone alive, the sites and what they hold, each
    /// side's manpower, the groups.
    pub fn checksum(&self) -> u32 {
        let mut h: u32 = 0x811C_9DC5;
        let mut put = |x: u32| h = (h ^ x).wrapping_mul(0x0100_0193);
        put(self.now);
        for e in self.ents.iter().filter(|e| e.alive) {
            for x in [e.kind as u32, e.side as u32, e.u.to_bits(), e.v.to_bits(), e.hp as u32] {
                put(x);
            }
        }
        for s in &self.sites {
            put(s.owner.map_or(9, |o| o as u32));
            put(s.control as u32);
            // The economy's books (W6.0): what a site holds, and who waits there.
            for x in [s.stock[0], s.stock[1], s.wounded] {
                put(x);
            }
        }
        put(self.manpower[0]);
        put(self.manpower[1]);
        for g in self.groups.iter().filter(|g| g.alive) {
            for x in [g.side as u32, g.role as u32, g.site as u32, g.phase as u32, g.members.len() as u32] {
                put(x);
            }
        }
        // (What each kind has learned: in the first war, of the first war's kinds, as its recordings have it.)
        let kinds = if self.fleet { KINDS } else { Kind::Freighter as usize + 1 };
        for w in self.doctrine.w.iter().flat_map(|side| &side[..kinds]).flatten() {
            put(*w as u32);
        }
        h
    }

    pub fn step(&mut self) {
        if self.outcome.is_some() {
            self.now += 1;
            return;
        }
        let now = self.now;
        if now % 60 == 0 {
            let strikes = self.weather.strike.count;
            self.weather.step();
            if self.weather.strike.count != strikes {
                self.struck();
            }
        }
        self.grid.rebuild(self.ents.iter().enumerate().filter(|(_, e)| e.alive && !e.mounted()).map(|(k, e)| (k as u16, e.u, e.v)));
        for k in 0..self.ents.len() {
            if !self.ents[k].alive {
                continue;
            }
            if (now as usize + k) % 15 == 0 {
                self.sense(k);
            }
            // Every ten seconds: the lesson of the last ten, and a new nerve.
            if (now as usize + k * 37) % super::doctrine::WINDOW as usize == 0 {
                self.lesson(k);
            }
            if self.ents[k].brain.dirty || (now as usize + k) % 30 == 0 {
                self.think(k);
            }
        }
        for k in 0..self.ents.len() {
            if self.ents[k].alive {
                self.act(k);
                self.fire(k);
            }
        }
        // Riders end the tick where their carriers did (some moved before their carrier).
        for k in 0..self.ents.len() {
            let e = &self.ents[k];
            if e.alive && e.mounted() {
                if let Some(c) = self.live(e.carrier) {
                    let (u, v, yaw) = (self.ents[c].u, self.ents[c].v, self.ents[c].yaw);
                    let me = &mut self.ents[k];
                    (me.u, me.v, me.yaw) = (u, v, yaw);
                }
            }
        }
        self.land_hits();
        self.land_shells();
        for s in 0..self.sites.len() {
            if (now as usize + s * 7) % 60 == 0 {
                self.capture(s);
            }
        }
        self.produce();
        self.economy();
        for g in 0..self.groups.len() {
            if self.groups[g].alive && (now as usize + g) % 30 == 0 {
                self.lead(g);
            }
        }
        for side in 0..2u8 {
            if (now + side as u32 * 150) % 300 == 0 {
                self.command(side);
            }
        }
        self.check_over();
        self.now += 1;
    }

    // ---- Senses and thought ----

    /// Chooses what to shoot: the best of what it can hurt within its sight, by damage, the chance of a
    /// hit and nearness (keeping its current target if nearly as good), that it can see.
    fn sense(&mut self, k: usize) {
        let e = self.ents[k];
        let st = e.kind.stats();
        let Some(w) = st.weapon else { return };
        if e.mounted() || !e.armed() {
            self.ents[k].target = Vid::NONE;
            return;
        }
        let mut best: [(f32, usize); 3] = [(0.0, usize::MAX); 3];
        let ents = &self.ents;
        let current = e.target;
        // An AA gun cued by a radar of its side's sees further.
        // Rain and snow shorten everyone's.
        let sight = if e.kind.air_defence() && self.radar_near(e.side, e.u, e.v) { st.sight * 1.4 } else { st.sight } * self.weather.sight(e.u, e.v);
        self.grid.near(e.u, e.v, sight, |id| {
            let id = id as usize;
            let t = &ents[id];
            if t.side == e.side {
                return;
            }
            let dmg = w.damage[t.kind.stats().armour as usize];
            if dmg == 0 {
                return;
            }
            let d = dist((t.u, t.v), (e.u, e.v));
            if d > sight {
                return;
            }
            let mut score = dmg as f32 * w.hit / (1.0 + d / w.range);
            if t.vid(id) == current {
                score *= 1.25;
            }
            if score > best[2].0 {
                best[2] = (score, id);
                best.sort_by(|a, b| b.0.total_cmp(&a.0));
            }
        });
        // The helicopter, if it is the kind of target this unit shoots at (the biggest threat about).
        const PILOT: usize = usize::MAX - 1;
        if let Some(p) = self.pilot.filter(|p| e.side != super::entity::ALLIED && self.shoots_at(e.kind, p)) {
            let dmg = w.damage[super::bridge::PILOT_ARMOUR as usize];
            let d = dist((p.u, p.v), (e.u, e.v));
            if dmg > 0 && d <= sight {
                let mut score = 1.5 * dmg as f32 * w.hit / (1.0 + d / w.range);
                if current == Vid::PLAYER {
                    score *= 1.25;
                }
                if score > best[2].0 {
                    best[2] = (score, PILOT);
                    best.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
            }
        }
        let mut target = Vid::NONE;
        for &(_, id) in best.iter().filter(|b| b.1 != usize::MAX) {
            if id == PILOT {
                if self.sees_pilot(k) {
                    target = Vid::PLAYER;
                    break;
                }
            } else if self.sight(k, id) {
                target = self.vid(id);
                break;
            }
        }
        let was = self.ents[k].target;
        self.ents[k].target = target;
        if was.is_none() != target.is_none() {
            self.ents[k].brain.dirty = true;
        }
    }

    /// Whether entity a can see entity b over the ground.
    fn sight(&self, a: usize, b: usize) -> bool {
        let t = &self.map.terrain;
        let eye = |e: &Entity| (e.u, e.v, t.surface(e.u, e.v) + e.kind.altitude() + if e.kind == Kind::Infantry { 0.4 } else { 0.8 });
        t.sight(eye(&self.ents[a]), eye(&self.ents[b]))
    }

    /// Whether entity a can see the helicopter: over the ground, and not up through cloud (a gun cued by
    /// a radar of its side's has no need to).
    fn sees_pilot(&self, a: usize) -> bool {
        let Some(p) = self.pilot else { return false };
        let t = &self.map.terrain;
        let e = &self.ents[a];
        if self.weather.hides(e.u, e.v, p.h) && !(e.kind.air_defence() && self.radar_near(e.side, e.u, e.v)) {
            return false;
        }
        t.sight((e.u, e.v, t.surface(e.u, e.v) + e.kind.altitude() + 0.8), (p.u, p.v, p.h))
    }

    fn facts(&self, k: usize) -> u32 {
        let e = &self.ents[k];
        let st = e.kind.stats();
        let mut f = 0;
        if e.mounted() {
            f |= MOUNTED;
        }
        let point = e.order.point();
        if let Some((_, u, v)) = point {
            let arrive = if e.kind == Kind::Infantry { 5.0 } else { 9.0 };
            let here = match e.mounted().then(|| self.get(e.carrier)).flatten() {
                // Riding: arrived when the carrier has arrived where it was going.
                Some(c) => c.order.point().map_or(true, |(_, cu, cv)| dist((c.u, c.v), (cu, cv)) < 12.0) && c.moved < 0.01,
                None => dist((e.u, e.v), (u, v)) < arrive,
            };
            if here {
                f |= AT_DEST;
            }
            if e.kind == Kind::Infantry && !e.mounted() && dist((e.u, e.v), (u, v)) > 150.0 {
                if let Some(c) = self.get(e.ride) {
                    if c.side == e.side && c.aboard < c.kind.stats().seats && dist((c.u, c.v), (e.u, e.v)) < 120.0 {
                        f |= HAS_RIDE;
                    }
                }
            }
        } else {
            f |= AT_DEST;
        }
        if let (Some((tu, tv, _)), Some(w)) = (self.target_at(e.target), st.weapon) {
            f |= SEES_FOE;
            let d = dist((tu, tv), (e.u, e.v));
            if d <= w.range * 0.95 {
                f |= IN_RANGE;
            }
            // (Nobody chases the helicopter.)
            let may = e.target != Vid::PLAYER
                && match e.order {
                    Order::Hold { u, v, .. } => dist((tu, tv), (u, v)) < 60.0,
                    Order::Assault { .. } => true,
                    Order::Withdraw { .. } => false,
                    Order::Go { .. } | Order::None => d < w.range * 1.5,
                };
            if may && st.moves.is_some() {
                f |= MAY_CLOSE;
            }
        }
        if e.short() {
            f |= SHORT;
        }
        if (e.hp as u32) * 100 < st.hp as u32 * 35 {
            f |= WEAK;
        }
        if e.hit_at != 0 && self.now.wrapping_sub(e.hit_at) < 180 {
            f |= UNDER_FIRE;
        }
        f
    }

    /// Works out its facts and goal, and keeps its plan if it still holds (skipping steps already done),
    /// else plans again.
    fn think(&mut self, k: usize) {
        let mut f = self.facts(k);
        // Infantry weak and under fire look for woods within a short run (W9: take cover).
        if self.ents[k].kind == Kind::Infantry && f & (WEAK | UNDER_FIRE | MOUNTED) == WEAK | UNDER_FIRE {
            if let Some(spot) = self.woods_near(k) {
                self.ents[k].spot = spot;
                f |= COVER_NEAR;
            }
        }
        let e = self.ents[k];
        let ops = brains::ops(e.kind);
        // Its learned choices, by its nerve and its side's doctrine; those it faces are noted.
        let w = self.doctrine.w[e.side as usize][e.kind as usize];
        let mut tried = 0u8;
        let goals = brains::goals(&e, f, &mut |c| {
            tried |= 1 << c;
            e.nerve < w[c]
        });
        self.ents[k].tried |= tried;
        let b = e.brain;
        if !b.dirty && b.goal == goals[0] && self.now.wrapping_sub(b.planned_at) < 240 && b.plan.len > 0 {
            let mut step = b.step as usize;
            while step < b.plan.len as usize {
                let op = &ops[b.plan.ops[step] as usize];
                if f & op.set == op.set && f & op.clear == 0 {
                    step += 1;
                } else {
                    break;
                }
            }
            if step < b.plan.len as usize && ops[b.plan.ops[step] as usize].applies(f) {
                let brain = &mut self.ents[k].brain;
                brain.step = step as u8;
                brain.facts = f;
                return;
            }
        }
        for (i, &g) in goals.iter().enumerate() {
            if i > 0 && g == goals[0] {
                break;
            }
            if let Some(p) = self.memo.get(e.kind as u8, ops, f, g) {
                let first = (p.len > 0).then(|| ops[p.ops[0] as usize].act);
                let brain = &mut self.ents[k].brain;
                *brain = super::entity::Brain { goal: g, plan: p, step: 0, facts: f, planned_at: self.now, dirty: false };
                // Where to: the nearest site held (falling back), or with ammunition (rearming; after
                // getting out of a carrier, it is the second step).
                let rearm = p.ops[..p.len as usize].iter().any(|&o| ops[o as usize].act == Act::Resupply);
                if first == Some(Act::Relocate) {
                    // A new position 25 texels off, any way it can go (else it stays).
                    let (du, dv) = fmath::step(self.rng.unit() * core::f32::consts::TAU, RELOCATE);
                    let spot = (e.u + du, e.v + dv);
                    self.ents[k].spot = if self.map.nav.passable(Move::Tracked, spot.0, spot.1) { spot } else { (e.u, e.v) };
                }
                if rearm {
                    self.ents[k].fall_to = self.armoury(k) as u8;
                } else if first == Some(Act::FallBack) {
                    self.ents[k].fall_to = self.nearest_held(e.side, e.u, e.v).unwrap_or(self.hq[e.side as usize]) as u8;
                }
                return;
            }
        }
        self.ents[k].brain = super::entity::Brain { goal: 0, facts: f, planned_at: self.now, ..Default::default() };
    }

    /// Woods within `WOODS` texels of infantry k that it can walk to: the nearest of sixteen places
    /// looked at (its own first: in woods already, it stays).
    fn woods_near(&self, k: usize) -> Option<(f32, f32)> {
        let e = &self.ents[k];
        let t = &self.map.terrain;
        if t.class_at(e.u, e.v) == class::FOREST {
            return Some((e.u, e.v));
        }
        for r in [WOODS / 2.0, WOODS] {
            for a in 0..8 {
                let (du, dv) = fmath::step(a as f32 * core::f32::consts::FRAC_PI_4, r);
                let (u, v) = (e.u + du, e.v + dv);
                if (0.0..2047.0).contains(&u) && (0.0..2047.0).contains(&v) && t.class_at(u, v) == class::FOREST && self.map.nav.passable(Move::Tracked, u, v) {
                    return Some((u, v));
                }
            }
        }
        None
    }

    /// The lesson of k's last ten seconds for its side's doctrine (`doctrine`), and its nerve for the next.
    fn lesson(&mut self, k: usize) {
        let e = self.ents[k];
        self.doctrine.learn(e.side, e.kind as usize, e.tried, e.nerve, e.dealt as i32 - e.taken as i32);
        let nerve = self.rng.below(256) as u8;
        let me = &mut self.ents[k];
        (me.nerve, me.tried, me.dealt, me.taken) = (nerve, 0, 0, 0);
    }

    /// What it is doing now.
    pub fn act_of(&self, k: usize) -> Act {
        let e = &self.ents[k];
        let b = &e.brain;
        if b.step < b.plan.len { brains::ops(e.kind)[b.plan.ops[b.step as usize] as usize].act } else { Act::Wait }
    }

    /// The site of `side`'s nearest to (u, v).
    pub fn nearest_held(&self, side: u8, u: f32, v: f32) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for (s, site) in self.sites.iter().enumerate() {
            if site.owner == Some(side) {
                let d = dist((site.u, site.v), (u, v));
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, s));
                }
            }
        }
        best.map(|b| b.1)
    }

    // ---- Action ----

    fn act(&mut self, k: usize) {
        let e = self.ents[k];
        self.ents[k].cool = e.cool.saturating_sub(1);
        self.ents[k].moved = 0.0;
        let act = self.act_of(k);
        if e.mounted() && act != Act::Dismount {
            match self.live(e.carrier) {
                Some(c) => {
                    let (u, v, yaw) = (self.ents[c].u, self.ents[c].v, self.ents[c].yaw);
                    let me = &mut self.ents[k];
                    (me.u, me.v, me.yaw) = (u, v, yaw);
                }
                None => self.get_out(k),
            }
            return;
        }
        match act {
            Act::Wait | Act::Ride => {}
            Act::Move | Act::Capture => {
                if let Some((s, u, v)) = e.order.point() {
                    self.drive(k, Some(s as usize), u, v);
                }
            }
            Act::Close => {
                if let Some(t) = self.get(e.target) {
                    let (tu, tv) = (t.u, t.v);
                    self.drive(k, None, tu, tv);
                }
            }
            Act::Engage => {
                if let Some((tu, tv, _)) = self.target_at(e.target) {
                    let want = fmath::heading(tu - e.u, tv - e.v);
                    let st = e.kind.stats();
                    let turn = fmath::wrap(want - e.yaw).clamp(-st.turn.max(0.02), st.turn.max(0.02));
                    self.ents[k].yaw = fmath::wrap(e.yaw + turn);
                }
            }
            Act::Cover | Act::Relocate => {
                let (u, v) = e.spot;
                self.drive(k, None, u, v);
            }
            Act::FallBack | Act::Resupply => {
                let s = &self.sites[e.fall_to as usize];
                let (u, v) = (s.u, s.v);
                self.drive(k, Some(e.fall_to as usize), u, v);
            }
            Act::Board => {
                if let Some(c) = self.live(e.ride) {
                    let (cu, cv) = (self.ents[c].u, self.ents[c].v);
                    if dist((cu, cv), (e.u, e.v)) < 6.0 {
                        if self.ents[c].aboard < self.ents[c].kind.stats().seats {
                            self.ents[c].aboard += 1;
                            self.ents[k].carrier = e.ride;
                            self.ents[k].brain.dirty = true;
                        }
                    } else {
                        self.drive(k, None, cu, cv);
                    }
                }
            }
            Act::Dismount => {
                self.get_out(k);
            }
        }
    }

    /// Out of its carrier, beside it.
    pub(crate) fn get_out(&mut self, k: usize) {
        let e = self.ents[k];
        if !e.mounted() {
            return;
        }
        if let Some(c) = self.live(e.carrier) {
            self.ents[c].aboard = self.ents[c].aboard.saturating_sub(1);
        }
        let side = if k % 2 == 0 { 1.0 } else { -1.0 };
        let (du, dv) = fmath::step(e.yaw + side * core::f32::consts::FRAC_PI_2, 4.0);
        let me = &mut self.ents[k];
        me.carrier = Vid::NONE;
        let (u, v) = (e.u + du, e.v + dv);
        if self.map.nav.passable(Move::Tracked, u, v) {
            (me.u, me.v) = (u, v);
        }
        me.brain.dirty = true;
    }

    /// Lightning has struck (`Weather::strike`): the unit nearest it within `BOLT` texels, if there is
    /// one, loses half of what it had new (a squad's wounded are not counted: nothing is drawn for it).
    fn struck(&mut self) {
        const BOLT: f32 = 10.0;
        let at = (self.weather.strike.u, self.weather.strike.v);
        let mut best: Option<(f32, usize)> = None;
        for (k, e) in self.ents.iter().enumerate().filter(|(_, e)| e.alive && !e.mounted()) {
            let d = dist((e.u, e.v), at);
            if d < BOLT && best.is_none_or(|b| d < b.0) {
                best = Some((d, k));
            }
        }
        let Some((_, k)) = best else { return };
        let e = self.ents[k];
        let hp = e.hp.saturating_sub((e.kind.stats().hp / 2).max(1));
        let me = &mut self.ents[k];
        (me.hp, me.hit_at) = (hp, self.now.max(1));
        me.brain.dirty = true;
        self.events.push(Event::Struck { side: e.side, kind: e.kind, u: e.u, v: e.v, killed: hp == 0 });
        if hp == 0 {
            self.kill(k, Vid::NONE);
        }
    }

    /// Moves k towards (u, v): along `site`'s flow field while far, then straight.
    fn drive(&mut self, k: usize, site: Option<usize>, u: f32, v: f32) {
        let e = self.ents[k];
        let st = e.kind.stats();
        let Some(mv) = st.moves else { return };
        let nav = &self.map.nav;
        let d = dist((e.u, e.v), (u, v));
        if d < 0.05 {
            return;
        }
        if e.kind.flies() {
            // Straight there over whatever is under it, slower through a sharp turn.
            let off = fmath::wrap(fmath::heading(u - e.u, v - e.v) - e.yaw);
            let yaw = fmath::wrap(e.yaw + off.clamp(-st.turn, st.turn));
            let step = (st.speed * if off.abs() > 1.0 { 0.5 } else { 1.0 }).min(d);
            let (du, dv) = fmath::step(yaw, step);
            let me = &mut self.ents[k];
            (me.u, me.v) = ((e.u + du).clamp(1.0, 2046.0), (e.v + dv).clamp(1.0, 2046.0));
            (me.yaw, me.course, me.moved, me.still) = (yaw, yaw, step, self.now);
            return;
        }
        // The flow field leads to the site's centre: follow it only while well outside the site (the point
        // may be a place round it), then go straight.
        let (wu, wv) = match site {
            Some(s) => {
                let c = (self.sites[s].u, self.sites[s].v);
                // (A ship keeps to the field all the way to its dock: straight on from 40 texels out could
                // be across the shore, where it stopped for good.)
                if mv == Move::Boat || dist((e.u, e.v), c) > dist((u, v), c) + 40.0 { nav.way(s, mv, e.u, e.v).unwrap_or((u, v)) } else { (u, v) }
            }
            None => (u, v),
        };
        let want = fmath::heading(wu - e.u, wv - e.v);
        let off = fmath::wrap(want - e.yaw);
        // Wet and snow: wheels turn less sharply and everything is slower, wheels most.
        let limit = st.turn * self.weather.turn(mv, e.u, e.v);
        let turn = off.clamp(-limit, limit);
        let yaw = fmath::wrap(e.yaw + turn);
        let cost = nav.cost[mv as usize][nav.cell_of(e.u, e.v)] as f32;
        let ground = if cost <= 2.0 {
            1.0
        } else {
            (match mv {
                Move::Wheeled => 2.4,
                _ => 3.4,
            } / cost)
                .clamp(0.3, 1.0)
        };
        let mut speed = st.speed * ground * self.weather.grip(mv, cost <= 2.0, e.u, e.v);
        if e.suppressed(self.now) {
            speed *= 0.5;
        }
        // Vehicles slow to turn sharply.
        if e.kind != Kind::Infantry && off.abs() > 1.0 {
            speed *= 0.3;
        }
        let step = speed.min(d);
        // Sliding: on snow and mud a vehicle with way on goes on the way it was going while its nose
        // comes round (wheels most, tracks less, either less on a road), up to `SLIDE` off its heading.
        // None of it on dry ground, on foot or afloat: the course is then the heading.
        let slide = if e.kind == Kind::Infantry || mv == Move::Boat || self.weather.climate == super::weather::Climate::Clear {
            0.0
        } else {
            self.weather.slip(e.u, e.v)
                * match (mv, cost <= 2.0) {
                    (Move::Wheeled, false) => 1.0,
                    (Move::Wheeled, true) => 0.7,
                    (_, false) => 0.5,
                    (_, true) => 0.3,
                }
        };
        let course = if slide > 0.0 && self.now.wrapping_sub(e.still) <= 1 {
            const SLIDE: f32 = 0.6;
            let rate = st.turn * (1.0 - 0.85 * slide);
            let round = fmath::wrap(e.course + fmath::wrap(yaw - e.course).clamp(-rate, rate));
            fmath::wrap(yaw - fmath::wrap(yaw - round).clamp(-SLIDE, SLIDE))
        } else {
            yaw
        };
        let (du, dv) = fmath::step(course, step);
        let (nu, nv) = ((e.u + du).clamp(1.0, 2046.0), (e.v + dv).clamp(1.0, 2046.0));
        let me = &mut self.ents[k];
        (me.yaw, me.course) = (yaw, course);
        if nav.passable(mv, nu, nv) || !nav.passable(mv, e.u, e.v) {
            (me.u, me.v) = (nu, nv);
            me.moved = step;
            me.still = self.now;
        }
    }

    // ---- Fire ----

    fn fire(&mut self, k: usize) {
        let e = self.ents[k];
        if e.mounted() || e.cool > 0 || !e.armed() {
            return;
        }
        let Some(w) = e.kind.stats().weapon else { return };
        if e.target == Vid::PLAYER {
            let Some(p) = self.pilot else { return };
            if dist((p.u, p.v), (e.u, e.v)) > w.range || !self.shoots_at(e.kind, &p) {
                return;
            }
            if !self.sees_pilot(k) {
                self.ents[k].target = Vid::NONE;
                self.ents[k].brain.dirty = true;
                return;
            }
            let reload = w.reload as u32;
            self.ents[k].cool = (reload + self.rng.below(reload / 4 + 1)) as u16;
            self.spend(k);
            self.shoot_pilot(k, w.damage[super::bridge::PILOT_ARMOUR as usize] as u16);
            return;
        }
        let Some(t) = self.live(e.target) else { return };
        let tgt = self.ents[t];
        let d = dist((tgt.u, tgt.v), (e.u, e.v));
        if d > w.range {
            return;
        }
        if !self.sight(k, t) {
            self.ents[k].target = Vid::NONE;
            self.ents[k].brain.dirty = true;
            return;
        }
        let mut p = w.hit * (1.0 - 0.5 * d / w.range);
        p *= self.cover(t, k);
        p *= self.weather.aim(e.u, e.v);
        if e.moved > 0.01 {
            p *= 0.6;
        }
        if e.suppressed(self.now) {
            p *= 0.6;
        }
        if e.kind == Kind::Infantry {
            p *= e.hp as f32 / e.kind.stats().hp as f32;
        }
        self.tally.shots += 1;
        let reload = w.reload as u32;
        self.ents[k].cool = (reload + self.rng.below(reload / 4 + 1)) as u16;
        self.spend(k);
        // The shot arrives a little later, hit or miss (and then the target knows it is under fire: not
        // before, or whoever comes first in the tick would pin the other down before it fired).
        let now = self.now;
        let damage = if self.rng.chance(p) {
            self.tally.hits += 1;
            w.damage[tgt.kind.stats().armour as usize] as u16
        } else {
            0
        };
        self.hits.push(Hit { due: now + 4 + (d / 10.0) as u32, target: tgt.vid(t), damage, by: e.vid(k) });
    }

    /// A shot's ammunition spent (a bunker's is endless); out of it, it thinks again.
    fn spend(&mut self, k: usize) {
        let e = &mut self.ents[k];
        if e.kind.stats().ammo > 0 {
            e.ammo = e.ammo.saturating_sub(1);
            if e.short() {
                e.brain.dirty = true;
            }
        }
    }

    /// How hard t is to hit by k: infantry in woods, dug in where they have stood a while, or in a site
    /// of theirs; a vehicle stopped on ground above the one shooting (hull down); anything on the move.
    fn cover(&self, t: usize, k: usize) -> f32 {
        let e = &self.ents[t];
        let mut c = if e.moved > 0.01 { 0.85 } else { 1.0 };
        let stood = self.now.wrapping_sub(e.still);
        if e.kind == Kind::Infantry && stood >= DIG_IN {
            c *= 0.85;
        }
        if matches!(e.kind, Kind::Tank | Kind::Apc | Kind::Aa) && stood >= 120 {
            let (t, by) = (&self.map.terrain, &self.ents[k]);
            if t.surface(e.u, e.v) > t.surface(by.u, by.v) + HULL_DOWN {
                c *= 0.7;
            }
        }
        if e.kind == Kind::Infantry {
            if self.map.terrain.class_at(e.u, e.v) == class::FOREST {
                c *= 0.6;
            }
            if let Order::Hold { site, .. } = e.order {
                let s = &self.sites[site as usize];
                if s.owner == Some(e.side) && dist((s.u, s.v), (e.u, e.v)) < s.radius {
                    c *= 0.5;
                }
            }
        }
        if e.kind.stats().armour == Armour::Structure {
            c *= 0.8;
        }
        c
    }

    fn land_hits(&mut self) {
        let now = self.now;
        if !self.hits.iter().any(|h| h.due <= now) {
            return;
        }
        let due: Vec<Hit> = self.hits.iter().filter(|h| h.due <= now).copied().collect();
        self.hits.retain(|h| h.due > now);
        for h in due {
            let Some(t) = self.live(h.target) else { continue };
            let e = &mut self.ents[t];
            // Shot at, hit or not: it knows it (and infantry keep their heads down).
            if e.hit_at == 0 || now.wrapping_sub(e.hit_at) > 30 || h.damage > 0 {
                e.brain.dirty = true;
            }
            e.hit_at = now.max(1);
            if h.damage == 0 {
                continue;
            }
            let before = e.hp;
            e.hp = e.hp.saturating_sub(h.damage);
            let dead = e.hp == 0;
            // (For the lessons: what it took, and what the one who fired did.)
            let lost = before - e.hp;
            e.taken += lost;
            if let Some(b) = self.live(h.by) {
                self.ents[b].dealt += lost;
            }
            self.casualties(t, before);
            if dead {
                self.kill(t, h.by);
            }
        }
    }

    pub(crate) fn kill(&mut self, k: usize, by: Vid) {
        let e = self.ents[k];
        if !e.alive {
            return;
        }
        if e.mounted() {
            if let Some(c) = self.live(e.carrier) {
                self.ents[c].aboard = self.ents[c].aboard.saturating_sub(1);
            }
        }
        {
            let me = &mut self.ents[k];
            me.alive = false;
            me.died = self.now;
            me.carrier = Vid::NONE;
        }
        // Its last lesson: what it was doing got it killed.
        self.doctrine.learn(e.side, e.kind as usize, e.tried, e.nerve, e.dealt as i32 - e.taken as i32);
        self.tally.lost[e.side as usize][e.kind as usize] += 1;
        if let Some(b) = self.live(by) {
            self.ents[b].kills += 1;
        }
        if by == Vid::PLAYER {
            self.tally.player_kills += 1;
        }
        self.events.push(Event::Destroyed { vid: e.vid(k), kind: e.kind, side: e.side, by, u: e.u, v: e.v });
        self.free.push_back((k as u16, self.now + WRECK_TICKS));
        // Its load goes with it.
        let (c, n) = e.cargo;
        if n > 0 {
            if c != super::entity::what::WOUNDED {
                self.tally.ledger.destroyed[c as usize] += n as u64;
            }
            self.events.push(Event::CargoLost { side: e.side, what: c, amount: n as u32, u: e.u, v: e.v });
        }
        let me = &mut self.ents[k];
        me.cargo = (super::entity::what::NONE, 0);
        me.job = super::entity::Job::None;
        // Those aboard get out, shaken and hurt.
        if e.aboard > 0 {
            let me = e.vid(k);
            for p in 0..self.ents.len() {
                if self.ents[p].alive && self.ents[p].carrier == me {
                    self.ents[p].carrier = Vid::NONE;
                    self.ents[p].hit_at = self.now.max(1);
                    let hp = self.ents[p].hp;
                    self.ents[p].hp = hp - hp / 2;
                    self.ents[p].brain.dirty = true;
                    self.casualties(p, hp);
                }
            }
        }
    }

    // ---- Sites ----

    /// Infantry on foot and not pinned down, inside the site, move its control a point a second per squad
    /// more than the other side has there (at most three); a live bunker of the holder's stops the other
    /// side gaining. Empty, it drifts back to its holder.
    fn capture(&mut self, s: usize) {
        let site = self.sites[s].clone();
        let now = self.now;
        let mut count = [0i16; 2];
        let mut bunker = [false; 2];
        let ents = &self.ents;
        self.grid.near(site.u, site.v, site.radius + 12.0, |id| {
            let e = &ents[id as usize];
            let d = dist((e.u, e.v), (site.u, site.v));
            match e.kind {
                Kind::Infantry if d < site.radius && !e.suppressed(now) => count[e.side as usize] += 1,
                Kind::Bunker => bunker[e.side as usize] = true,
                _ => {}
            }
        });
        let lim = site.limit();
        let mut net = (count[1] - count[0]).clamp(-3, 3);
        if (net > 0 && bunker[0] && site.owner == Some(ENEMY)) || (net < 0 && bunker[1] && site.owner == Some(ALLIED)) {
            net = 0;
        }
        let mut control = site.control;
        if count == [0, 0] {
            let home = match site.owner {
                Some(ALLIED) => lim,
                Some(_) => -lim,
                None => 0,
            };
            control += (home - control).signum();
        } else {
            control = (control + net).clamp(-lim, lim);
        }
        let owner = match site.owner {
            Some(ALLIED) if control <= 0 => None,
            Some(ENEMY) if control >= 0 => None,
            None if control >= lim => Some(ALLIED),
            None if control <= -lim => Some(ENEMY),
            o => o,
        };
        self.sites[s].control = control;
        if owner != site.owner {
            let st = &mut self.sites[s];
            st.owner = owner;
            st.flipped = now;
            st.build_at = now + 60 * 60;
            // Taken: half its stores are destroyed in the fighting, its wounded lost.
            for c in 0..2 {
                let lost = st.stock[c] / 2;
                st.stock[c] -= lost;
                self.tally.ledger.destroyed[c] += lost as u64;
            }
            st.wounded = 0;
            self.tally.flips += 1;
            if let Some(o) = owner {
                self.tally.taken[o as usize] += 1;
            }
            self.last_flip = now;
            self.events.push(Event::Captured { site: s as u8, side: owner, from: site.owner });
        }
    }

    /// Sites that build, build: faster for a side holding fewer sites than its enemy.
    fn produce(&mut self) {
        let now = self.now;
        for s in 0..self.sites.len() {
            let site = &self.sites[s];
            let (Some(side), Some((kind, period))) = (site.owner, site.production()) else { continue };
            if now < site.build_at {
                continue;
            }
            let held = self.held();
            let behind = held[1 - side as usize].saturating_sub(held[side as usize]) as f32;
            let pace = (1.0 + 0.25 * behind).min(2.0);
            let (u, v) = (site.u, site.v);
            // (A larger war's sites build as many times faster.)
            let period = period / self.scale;
            if self.alive(side) >= self.cap() {
                self.sites[s].build_at = now + (period as f32 / pace) as u32;
                continue;
            }
            // Trucks first, while the side is short of them (from the HQ and the factories).
            // (Not at a site under attack: a truck built into a siege is shot as it leaves, and what it
            // cost would have been a fighter. W9.)
            let besieged = self.commanders[side as usize].ops.iter().any(|o| o.closed.is_none() && o.kind == super::ops::OpKind::Defence && o.site as usize == s);
            let kind = if matches!(site.kind, super::site::SiteKind::Hq | super::site::SiteKind::Factory) && self.trucks_short(side) && !besieged { Kind::Truck } else { kind };
            // A larger war's HQ builds a gunship for every five other things.
            let kind = if self.fleet && kind != Kind::Truck && site.kind == super::site::SiteKind::Hq && self.sites[s].build % 6 == 5 { Kind::Gunship } else { kind };
            // Built from the site's supply (and, infantry, the side's men): without, it waits a little.
            let cost = kind.stats().cost as u32;
            let men = if kind == Kind::Infantry { super::economy::SQUAD_MEN } else { 0 };
            if self.sites[s].stock[super::entity::what::SUPPLY as usize] < cost || self.manpower[side as usize] < men {
                self.sites[s].build_at = now + 10 * 60;
                self.tally.starved[side as usize] += 1;
                continue;
            }
            self.sites[s].stock[super::entity::what::SUPPLY as usize] -= cost;
            self.tally.ledger.consumed[super::entity::what::SUPPLY as usize] += cost as u64;
            self.manpower[side as usize] -= men;
            self.sites[s].build_at = now + (period as f32 / pace) as u32;
            if kind != Kind::Truck {
                self.sites[s].build += 1;
            }
            let a = self.rng.unit() * core::f32::consts::TAU;
            let (du, dv) = fmath::step(a, 10.0 + self.rng.unit() * 10.0);
            let (mut pu, mut pv) = (u + du, v + dv);
            if !self.map.nav.passable(Move::Tracked, pu, pv) {
                (pu, pv) = (u, v);
            }
            if self.spawn(kind, side, pu, pv, a).is_some() {
                self.events.push(Event::Produced { site: s as u8, kind });
            }
        }
    }

    fn check_over(&mut self) {
        for side in [ENEMY, ALLIED] {
            // (A bare war may have no HQs: then it ends only on time.)
            let Some(hq) = self.sites.get(self.hq[side as usize]).filter(|s| s.kind == super::site::SiteKind::Hq) else { continue };
            if hq.owner != Some(side) {
                self.over(1 - side, false);
                return;
            }
        }
        if self.now >= TIMEOUT {
            let h = self.held();
            let value = |side: u8| self.ents.iter().filter(|e| e.alive && e.side == side).map(|e| e.value()).sum::<f32>();
            let winner = if h[1] != h[0] { (h[1] > h[0]) as u8 } else { (value(ALLIED) >= value(ENEMY)) as u8 };
            self.over(winner, true);
        }
    }

    fn over(&mut self, winner: u8, timeout: bool) {
        self.outcome = Some((winner, self.now, timeout));
        self.events.push(Event::Over { winner, timeout });
    }

    /// Puts k in group g (or none), with an order; a squad leaves a carrier not in its new group.
    pub(crate) fn assign(&mut self, k: usize, g: u16, order: Order) {
        let e = self.ents[k];
        if e.group != g && e.mounted() {
            let keep = g != NO_GROUP && self.live(e.carrier).is_some_and(|c| self.ents[c].group == g);
            if !keep {
                self.get_out(k);
            }
        }
        let me = &mut self.ents[k];
        if me.order != order || me.group != g {
            me.brain.dirty = true;
        }
        me.group = g;
        me.order = order;
        if g == NO_GROUP {
            me.ride = Vid::NONE;
        }
    }
}

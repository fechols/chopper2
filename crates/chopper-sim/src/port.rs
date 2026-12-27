//! The DE25-Nano port's frame loop (added for the port; not in the C64 build).
//!
//! The helicopter's simulation runs on an in-process machine ([`Machine`]: the C64's 64 KB of RAM and a
//! 16 MB REU with the REU's DMA rules), stepped in the C64 main loop's order; the war is `warsim`
//! (docs/war.md), put in play with [`Game::set_war`]. Only what the helicopter's simulation reads is baked
//! into the REU: the pilot's decision tree, the hazard map, the vehicles' mesh table, the HUD's shapes and
//! targets, the effects' and clouds' records; not the floor, the cockpit art or the audio.
//!
//! With a heightmap installed (`ground::install`), everything stands on it.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_text::{Key as K, Lang, Phrase as P};
use crate::agent::Agent;
use crate::combat::{PLAYER, player};
use crate::format::{AI_TREES, HAZARD, HUD_SHAPES, HUD_TARGETS, VEHICLES};
use crate::hw::Hw;
use crate::model::Machine;

/// The REU image the simulation needs, for `world`.
pub fn image(world: &crate::world::World) -> Vec<u8> {
    let mut reu = vec![0u8; crate::format::REU_SIZE as usize];
    let mut put = |at: u32, bytes: &[u8]| reu[at as usize..][..bytes.len()].copy_from_slice(bytes);
    put(AI_TREES, &crate::goap::compile());
    put(HAZARD, &crate::goap::hazard_map(world));
    put(VEHICLES, &crate::scene::vehicle_bank());
    for (k, b) in crate::hud::art::shapes().iter().enumerate() {
        put(HUD_SHAPES + k as u32 * 64, b);
    }
    put(HUD_TARGETS, &crate::hud::art::targets(world));
    crate::effects_bake::install(&mut reu);
    crate::clouds::bake::install(&mut reu);
    reu
}

/// Something to draw this frame: a mesh in the vehicles' table (`actors::mesh_of`, `wreck_of`, `DECK`),
/// its heading (radians, 0 along +v, increasing towards +u) and its position (texels; `h` over sea
/// level).
pub use crate::state::Object;

/// An effect playing (`combat::FX`): its kind (`effects::effect`), how long it has played (ticks) and
/// where (texels; `h` over sea level). Wreck smoke (`combat::WRECKS`) has kind [`WRECK_SMOKE`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub kind: u8,
    pub age: u16,
    pub u: f32,
    pub v: f32,
    pub h: f32,
}

/// The kind of a wreck's smoke column (after `effects::effect`'s).
pub const WRECK_SMOKE: u8 = crate::effects::EFFECTS as u8;

/// The player's combat state (`combat::PLAYER`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    pub damage: u8,
    pub missiles: u8,
    pub kills: u16,
    pub flash: u8,
}

/// A target the HUD marks: position (texels; `h` over sea level) and the unit it is.
pub use crate::state::Target;

/// The seeker: the unit it is on, and how far its lock has got (locked at `hud::LOCK_TICKS`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Seeker {
    pub vid: u16,
    pub ticks: u8,
}

impl Seeker {
    pub fn locked(&self) -> bool {
        self.ticks >= crate::hud::LOCK_TICKS
    }
}

/// A write to one of the eight SIDs: when (raster lines into the frame, 262 a tick), which chip (0-3 the
/// left ear's, `$D400 + $20 p`; 4-7 the right's, `$D480 + $20 p`), which register, what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidWrite {
    pub line: u32,
    pub chip: u8,
    pub reg: u8,
    pub value: u8,
}

/// Raster lines in a tick (an NTSC frame).
pub const LINES: u32 = 262;

/// The machine with the SIDs' writes logged: each `$D012` read moves the raster on a line, so the effects'
/// waits (`sfx::wait`, the ears' lag) become times.
struct SidTap<'a> {
    m: &'a mut Machine,
    line: u32,
    log: &'a mut Vec<SidWrite>,
}

impl Hw for SidTap<'_> {
    fn peek(&mut self, addr: u16) -> u8 {
        if addr == 0xD012 {
            self.line += 1;
            return self.line as u8;
        }
        self.m.peek(addr)
    }
    fn poke(&mut self, addr: u16, value: u8) {
        if (0xD400..0xD500).contains(&addr) {
            let a = addr - 0xD400;
            self.log.push(SidWrite { line: self.line, chip: (a >> 5) as u8, reg: (a & 0x1F) as u8, value });
        }
        self.m.poke(addr, value);
    }
    fn reu_exec(&mut self, command: u8) {
        self.m.reu_exec(command);
    }
    fn state(&mut self) -> &mut crate::state::State {
        &mut self.m.state
    }
}

/// The C64's 60 Hz interrupt's pitch sweeps (`target-c64/asm/hud.S`, row 0): per pair with frames left
/// (`sfx::SWEEP`), each voice's frequency high byte moved by its delta, onto both ears' chips.
fn sweep<H: Hw + ?Sized>(hw: &mut H) {
    use crate::sfx::{SWEEP, SWEEP_PAIR};
    for p in 0..4u16 {
        let x = SWEEP + p * SWEEP_PAIR;
        let left = hw.peek(x);
        if left == 0 {
            continue;
        }
        hw.poke(x, left - 1);
        for v in 0..3u16 {
            let f = hw.peek(x + 1 + v).wrapping_add(hw.peek(x + 4 + v));
            hw.poke(x + 1 + v, f);
            hw.poke(0xD401 + 7 * v + 0x20 * p, f);
            hw.poke(0xD481 + 7 * v + 0x20 * p, f);
        }
    }
}

pub struct Game {
    pub m: Machine,
    pub agent: Agent,
    /// The SIDs' writes since [`Game::take_sid`] (the sound effects, on the port's emulated chips).
    sid: Vec<SidWrite>,
    /// This frame's targets (`hud::S_TARGETS`, copied before later stages reuse its scratch).
    pub targets: Vec<Target>,
    pub seeker: Seeker,
    /// The new war (docs/war.md), when in play (`set_war`): stepped with the helicopter, its units listed
    /// near it in place of the old war's, shooting at it and shot by it.
    pub war: Option<Box<crate::warsim::War>>,
    /// Its events since `take_war_events`.
    war_events: Vec<crate::warsim::Event>,
    frame_event_start: usize,
    /// The wrecks smoking, remembered here for `WRECK_SMOKE_TICKS` (longer than the war keeps a wreck's
    /// slot, `entity::WRECK_TICKS`, which is the war's and stays as it is): the slot, when it died (war
    /// ticks) and where.
    smoking: Vec<(usize, u32, crate::state::Wreck)>,
    /// The helicopter's tick when the war began: the war's clock runs from 0 then.
    war_epoch: u32,
    /// What the HUD tells the player of it (`brief`).
    pub radio: crate::radio::Radio,
    /// The war's weather is the helicopter's air (its wind and gusts); false keeps the air as `set_air`
    /// left it.
    pub weather_air: bool,
    /// The player handed the helicopter back (`command::AUTO`) with a control still held: it is not
    /// taken over again until every control has been let go.
    pub yielded: bool,
    /// What it asks of the player.
    pub missions: crate::mission::Missions,
    /// It has been off the ground this session (the computer says so once: `radio::nod`).
    lifted: bool,
}

/// The player's commands (`Game::command`): accept a mission, skip it, hear the last message again;
/// hold the speed now with the stick let go (and let it go again); hand the helicopter to the autopilot.
pub mod command {
    pub const ACCEPT: u8 = 1;
    pub const SKIP: u8 = 2;
    pub const REPEAT: u8 = 4;
    pub const CRUISE: u8 = 8;
    pub const AUTO: u8 = 16;
}

/// The war's units listed near the helicopter within this many texels (the C64's near range).
const WAR_NEAR: f32 = 320.0;
/// Its fights this near the helicopter make effects (kills, flak, muzzle flashes), texels.
const WAR_SEEN: f32 = 400.0;
/// A wreck smokes this long (ticks; decided with the user: at least 30 s, for the feel of the place).
/// Chopper 2 draws the column whole for the first half and thinning away over the second.
pub const WRECK_SMOKE_TICKS: u32 = 60 * 60;

impl Game {
    /// A new game on `world`, the helicopter on the carrier (as the C64 boots).
    pub fn new(world: &crate::world::World) -> Self {
        Self::from_image(image(world))
    }

    /// Boot from the same immutable REU data generated by `image`.
    /// No RAM, pilot state or simulation clock is restored from disk.
    pub fn from_image(reu: Vec<u8>) -> Self {
        let mut m = Machine::from_reu(reu);
        crate::combat::init(&mut m);
        crate::hud::init(&mut m);
        let mut agent = Agent::boot();
        agent.body = crate::flight::Body::with_air(crate::flight::Air::LIGHT, 1983);
        Self {
            m,
            agent,
            sid: Vec::new(),
            targets: Vec::new(),
            seeker: Seeker::default(),
            war: None,
            war_events: Vec::new(),
            frame_event_start: 0,
            smoking: Vec::new(),
            war_epoch: 0,
            radio: Default::default(),
            weather_air: true,
            yielded: false,
            missions: Default::default(),
            lifted: false,
        }
    }

    /// The player's commands this frame (`command` bits; edges, not held buttons). They never take the
    /// helicopter from the autopilot.
    pub fn command(&mut self, cmd: u8) {
        if cmd & command::REPEAT != 0 {
            self.radio.repeat();
        }
        let a = &mut self.agent;
        if cmd & command::CRUISE != 0 {
            a.hold_speed();
        }
        if cmd & command::AUTO != 0 {
            a.hand_back();
            self.yielded = true;
        }
        if let Some(w) = self.war.as_deref_mut() {
            if cmd & command::ACCEPT != 0 {
                // An offer is taken; with none, landed, the hold is loaded or unloaded.
                if self.missions.offer.is_some() {
                    self.missions.accept(w, &mut self.radio);
                } else if self.agent.grounded != 0 {
                    Self::handle(w, &self.missions, &mut self.radio, (self.agent.u, self.agent.v), true);
                }
            }
            if cmd & command::SKIP != 0 {
                self.missions.skip(w, &mut self.radio);
            }
        }
    }

    /// The landed helicopter's hold, handled at (u, v): unloaded if it carries anything that can be put
    /// down here; else loaded, with what the mission in hand wants from this site, or (`any`: the player
    /// asked) what the site would be rid of. Whether anything moved.
    fn handle(w: &mut crate::warsim::War, missions: &crate::mission::Missions, radio: &mut crate::radio::Radio, (u, v): (f32, f32), any: bool) -> bool {
        use crate::radio::Tone;
        use crate::warsim::transport::{Want, caption};
        let goal = missions.active.as_ref().and_then(|_| missions.goal(w));
        // (The autopilot puts down only where the mission's delivery is for.)
        let here = w.site_at(u, v);
        let deliver = matches!(goal, Some(crate::mission::Goal::Deliver { site, .. }) if here == Some(site as usize));
        let down = if any || deliver { w.helo_unload(u, v) } else { Vec::new() };
        if !down.is_empty() {
            for (c, n) in down {
                radio.broadcast(P::new(K::Unloaded, [P::Number(n as u32), caption(c)]), Tone::News);
            }
            return true;
        }
        let Some(s) = here else {
            if any {
                radio.broadcast(K::Idle, Tone::News);
            }
            return false;
        };
        // The mission's load, if this is where it is.
        let wanted = goal.and_then(|g| match g {
            crate::mission::Goal::Load { site, .. } if site as usize == s => g.lands().flatten(),
            _ => None,
        });
        let Some(want) = wanted.or(any.then_some(Want::Any)) else { return false };
        match w.helo_load(s, want) {
            Some((c, n)) => {
                radio.broadcast(P::new(K::Aboard, [P::Number(n as u32), caption(c)]), Tone::News);
                true
            }
            None => {
                if any {
                    radio.broadcast(K::Empty, Tone::News);
                }
                false
            }
        }
    }

    /// What the HUD shows: the radio's ticker, the score, the threat, the war's end, where to go.
    pub fn brief(&mut self) -> crate::radio::Brief { self.brief_in(Lang::EN) }
    pub fn brief_in(&mut self, lang: Lang) -> crate::radio::Brief {
        let p = self.player();
        let need_base = p.damage >= crate::combat::HURT || p.missiles == 0;
        let mut b = self.radio.brief_in(self.war.as_deref(), self.agent.t, need_base, (self.agent.u, self.agent.v), lang);
        if let Some(w) = self.war.as_deref() {
            b.mission = self.missions.line_in(w, lang);
            // (Pinned for as long as the war's end is.)
            b.debrief = b.over.map(|_| self.missions.summary(w).show(lang));
            b.cargo = (!w.helo.is_empty()).then(|| {
                use crate::warsim::transport::{SQUADS, caption};
                let h = &w.helo;
                let freight = |count: u32, kind| P::new(K::Freight, [P::Number(count), kind]).show(lang);
                let mut parts = Vec::new();
                if h.stock.1 > 0 {
                    parts.push(freight(h.stock.1 as u32, caption(h.stock.0)));
                }
                if h.wounded > 0 {
                    parts.push(freight(h.wounded as u32, K::Wounded.into()));
                }
                if !h.squads.is_empty() {
                    parts.push(freight(h.squads.len() as u32, caption(SQUADS)));
                }
                parts.join(", ")
            });
            // The mission's goal is where to go, unless the helicopter must rearm first.
            if !need_base
                && let Some(goal) = self.missions.goal(w)
                && let Some((u, v)) = goal.place(w)
            {
                b.waypoint = Some((u, v, w.map.terrain.surface(u, v) + 6.0, goal.caption(w).show(lang)));
            }
        }
        b
    }

    /// Puts the new war in play (or takes it out): it is stepped to the helicopter's clock from here.
    pub fn set_war(&mut self, war: Option<crate::warsim::War>) {
        if war.is_some() {
            use crate::radio::nod;
            self.radio.broadcast(if self.war.is_some() { K::NextWar } else { K::StartWar }, crate::radio::Tone::News);
            if war.as_ref().is_some_and(|w| w.seed() == nod::YEAR) {
                self.radio.broadcast(K::Greeting, crate::radio::Tone::Good);
            }
        }
        self.war = war.map(Box::new);
        self.smoking.clear();
        self.missions = Default::default();
        self.war_epoch = self.agent.t;
        let s = &mut self.m.state;
        s.near.clear();
        s.war_hp.clear();
        s.war_hits.clear();
        s.bases.clear();
    }

    /// Observe this step without consuming the radio and mission event log.
    pub fn frame_events(&self) -> &[crate::warsim::Event] {
        self.war_events.get(self.frame_event_start..).unwrap_or_default()
    }

    /// Explosions born on this clock tick. Includes non-lethal missile hits.
    pub fn blasts(&self) -> impl Iterator<Item = (f32, f32, f32)> + '_ {
        self.m
            .state
            .fx
            .iter()
            .filter(|e| e.id == crate::effects::effect::EXPLOSION + 1 && e.start == self.agent.t as u16)
            .map(|e| (e.u, e.v, e.h))
    }

    /// The new war's events since the last call.
    pub fn take_war_events(&mut self) -> Vec<crate::warsim::Event> {
        core::mem::take(&mut self.war_events)
    }

    /// The new war up to the helicopter's clock: told where the helicopter is, its fire at it applied,
    /// effects for the fighting near it, its units near listed for the frame's fight (`combat::update`).
    fn war_step(&mut self) {
        use crate::effects::effect;
        use crate::warsim::Event;
        use crate::warsim::bridge::Pilot;
        let weather_air = self.weather_air;
        let (m, a) = (&mut self.m, &mut self.agent);
        // The carrier group is always near enough to list (it is far off, or the deck under the helicopter).
        let (u, v, h) = a.pos();
        m.state.near = crate::deck::Fleet::get().members(a.t, u, v);
        m.state.war_hp.clear();
        m.state.wrecks.clear();
        let Some(w) = self.war.as_mut() else { return };
        let (s, c) = a.heading().sin_cos();
        let speed = a.airspeed();
        let (vu, vv) = if a.body.solved { (a.body.vel[0], a.body.vel[1]) } else { (s * speed, c * speed) };
        w.pilot =
            Some(Pilot { u, v, h: h - crate::agent::EYE * 0.5, vu, vv, vh: a.body.vel[2], flying: a.grounded == 0 });
        // (Its own clock, from when it began: a new war does not race to catch the helicopter's.)
        let until = a.t.saturating_sub(self.war_epoch);
        while w.now < until {
            w.step();
        }
        // The war's weather is the air the helicopter flies in.
        if let Some(air) = w.weather.air_at(u, v).filter(|_| weather_air) {
            a.body.air = air;
        }
        // The seeker sees less far through rain and snow, and not down through cloud.
        m.state.seeker_range = if w.weather.hides(u, v, h) { 0.0 } else { w.weather.sight(u, v) };
        // Its fire at the helicopter.
        let dmg = w.take_pilot_damage().min(255) as u8;
        if dmg > 0 {
            let d = m.peek(PLAYER + player::DAMAGE).saturating_add(dmg);
            m.poke(PLAYER + player::DAMAGE, d);
            let t = m.peek(PLAYER + player::TAKEN).wrapping_add(dmg);
            m.poke(PLAYER + player::TAKEN, t);
            m.poke(PLAYER + player::FLASH, 12);
        }
        // The fighting near the helicopter, seen.
        let now = a.t as u16;
        let near = |x: f32, y: f32| (x - u).abs() < WAR_SEEN && (y - v).abs() < WAR_SEEN;
        let map = w.map.clone();
        let ground = |x: f32, y: f32| map.terrain.surface(x, y);
        let events = w.take_events();
        for &ev in &events {
            match ev {
                Event::Destroyed { u: x, v: y, by, .. } if near(x, y) && by != crate::warsim::entity::Vid::PLAYER => {
                    let g = ground(x, y) + 0.5;
                    crate::combat::spawn(m, effect::EXPLOSION, x, y, g, now);
                    crate::combat::spawn(m, effect::WRECK_FIRE, x, y, g, now.wrapping_add(crate::combat::FIRE_AFTER));
                }
                Event::AtPilot { from, at, hit, kind } if near(from.0, from.1) => {
                    crate::combat::spawn(m, effect::MUZZLE, from.0, from.1, from.2, now);
                    // A miss from an AA gun bursts where the helicopter was expected: flak.
                    if !hit && kind == crate::warsim::kinds::Kind::Aa {
                        crate::combat::spawn(m, effect::SMOKE, at.0, at.1, at.2, now);
                    }
                }
                _ => {}
            }
            self.radio.hear(w, &ev, a.t);
            self.war_events.push(ev);
        }
        self.radio.weather(&w.weather, (u, v));
        // The missions: the autopilot takes what is offered; a player decides (`command`).
        self.missions.tick(w, &events, &mut self.radio, a.mode != crate::agent::MODE_PLAYER);
        // The war's end: a line of debrief (W11), after the missions have had the last events (the one
        // that ended the war may have been a mission's). The score is the radio's, and goes on into the
        // next war.
        if events.iter().any(|e| matches!(e, Event::Over { .. })) {
            let line = self.missions.summary(w);
            self.radio.broadcast(line, crate::radio::Tone::News);
        }
        // The allies' commander backs the operation of the mission in hand (a force multiplier: where
        // the pilot chooses to fight is where they push).
        w.back(crate::warsim::entity::ALLIED, self.missions.backing());
        self.radio.tick(a.t);
        m.state.cues |= core::mem::take(&mut self.radio.cues);
        // Its units near, for the HUD, the gun, the missiles and the engines; its recent wrecks near smoke.
        let st = &mut m.state;
        for (k, d) in w.near(u, v, WAR_NEAR) {
            let e = &w.ents[k];
            let mesh = match e.kind.stats().mesh {
                Some(mk) => crate::actors::mesh_of(mk, e.side),
                None => crate::actors::SQUAD + e.side,
            };
            let vid = w.vid(k).0;
            st.near.push(crate::state::Member { vid, mesh, yaw: e.yaw, u: e.u, v: e.v, h: w.map.terrain.surface(e.u, e.v) + e.kind.altitude(), d: (d / 2.0).min(255.0) as u8 });
            st.war_hp.push((vid, e.hp));
        }
        // The wrecks: each remembered from when the war shows it (its slot kept `WRECK_TICKS`) until its
        // smoke is gone.
        let smoking = &mut self.smoking;
        for (k, e) in w.ents.iter().enumerate().filter(|(_, e)| !e.alive && e.kind.stats().mesh.is_some()) {
            if w.now.wrapping_sub(e.died) < crate::warsim::entity::WRECK_TICKS && !smoking.iter().any(|s| s.0 == k && s.1 == e.died) {
                smoking.push((k, e.died, crate::state::Wreck { u: e.u, v: e.v, h: w.map.terrain.surface(e.u, e.v), age: 0 }));
            }
        }
        smoking.retain(|s| w.now.wrapping_sub(s.1) < WRECK_SMOKE_TICKS);
        for (_, died, wreck) in smoking.iter() {
            if (wreck.u - u).abs() < WAR_SEEN && (wreck.v - v).abs() < WAR_SEEN {
                st.wrecks.push(crate::state::Wreck { age: w.now.wrapping_sub(*died) as u16, ..*wreck });
            }
        }
        st.wrecks.sort_by_key(|k| k.age);
        st.bases = w.bases();
        // The autopilot's errand: the mission's goal (landing there for a load or a delivery, and handling
        // the hold once down), else a fight at the front.
        let goal = self.missions.active.as_ref().and_then(|_| self.missions.goal(w));
        let errand = goal.and_then(|g| g.place(w));
        let auto = a.mode != crate::agent::MODE_PLAYER;
        a.land = auto && goal.is_some_and(|g| g.lands().is_some());
        if a.land && a.grounded != 0 && a.t % 30 == 0 {
            Self::handle(w, &self.missions, &mut self.radio, (u, v), false);
        }
        a.roam = errand.or_else(|| w.front(crate::warsim::entity::ALLIED, u, v)).map(|(x, y)| (x as i16, y as i16));
    }

    /// The player's hits on the new war's units in the frame's fight, passed on.
    fn war_hits(&mut self) {
        let Some(w) = self.war.as_mut() else { return };
        for (vid, dmg) in core::mem::take(&mut self.m.state.war_hits) {
            w.hurt(crate::warsim::entity::Vid(vid), dmg as u16);
        }
    }

    /// The weather (`flight::Air`: a light breeze unless set), its randomness seeded with `seed`.
    pub fn set_air(&mut self, air: crate::flight::Air, seed: u32) {
        let b = crate::flight::Body::with_air(air, seed);
        (self.agent.body.air, self.agent.body.rng) = (b.air, b.rng);
    }

    /// One frame, with the clock at `clock` ticks (60 a second) and the controls (`agent::input` bits;
    /// any of them takes the helicopter over from the autopilot).
    pub fn frame(&mut self, clock: u32, input: u8) {
        self.frame_with(clock, input, None);
    }

    fn controls(&mut self, input: u8, stick: Option<crate::agent::Stick>) {
        let a = &mut self.agent;
        (a.input, a.stick) = (input, stick);
        if input == 0 && !stick.is_some_and(|s| s.moved()) {
            self.yielded = false;
        } else if !self.yielded {
            a.take_over();
        }
    }

    /// Only the player moves here. The next frame_with completes the tick
    /// with its own, newer input before processing collisions and weapons.
    pub fn player_half(&mut self, input: u8, stick: crate::agent::Stick) {
        self.controls(input, Some(stick));
        self.agent.player_half(&mut &self.m.reu[..]);
    }

    /// As `frame`, with the analog sticks (`agent::Stick`: they fly instead of `input`'s directions,
    /// and any of them moved takes the helicopter over too); None, the digital stick. Handed back
    /// (`command::AUTO`), the autopilot keeps it until the controls have all been let go.
    pub fn frame_with(&mut self, clock: u32, input: u8, stick: Option<crate::agent::Stick>) {
        self.controls(input, stick);
        let (m, a) = (&mut self.m, &mut self.agent);
        let before = a.t;
        a.fly(&mut &m.reu[..], clock);
        self.after_flight(before);
    }

    /// Sample both the human pilot and the automatic pilot before a physics substep.
    pub fn pilot_sample(&mut self, input: u8, stick: Option<crate::agent::Stick>) -> crate::flight::Forces {
        self.controls(input, stick);
        self.agent.pilot(&mut &self.m.reu[..])
    }

    /// Apply collision damage before combat decides whether to repair or respawn.
    pub fn impact(&mut self, damage: u8) {
        if damage != 0 {
            let m = &mut self.m;
            let d = m.peek(PLAYER + player::DAMAGE).saturating_add(damage);
            m.poke(PLAYER + player::DAMAGE, d);
            m.poke(PLAYER + player::FLASH, 12);
            if d >= crate::combat::DOWN {
                let a = &self.agent;
                crate::combat::spawn(m, crate::effects::effect::EXPLOSION, a.u, a.v, a.h, a.t as u16);
            }
        }
    }

    /// Commit a solved flight interval exactly once before the war and weapons.
    pub fn after_flight(&mut self, before: u32) {
        self.frame_event_start = self.war_events.len();
        let a = &self.agent;
        let ticks = a.t.wrapping_sub(before).min(8);
        if !self.lifted && a.grounded == 0 {
            self.lifted = true;
            self.radio.broadcast(K::Computer, crate::radio::Tone::News);
        }
        self.m.state.player_speed = a.airspeed();
        self.war_step();
        let (m, a) = (&mut self.m, &mut self.agent);
        let cam = a.camera().0;
        let down = crate::combat::update(m, a, &cam);
        self.war_hits();
        let (m, a) = (&mut self.m, &mut self.agent);
        if down {
            a.reset();
            // What it carried went down with it.
            if let Some(w) = self.war.as_mut() {
                w.helo_lost();
            }
        }
        self.targets.clear();
        for t in m.state.targets.iter().take(crate::hud::TARGETS) {
            self.targets.push(*t);
        }
        let cam = a.camera().0;
        crate::combat::fx(m, a, &cam);
        // The seeker's lock is the HUD's to advance.
        crate::hud::update(m, a, &cam);
        let l = crate::hud::LOCK_STATE;
        self.seeker = Seeker { vid: u16::from_le_bytes([m.peek(l), m.peek(l + 1)]), ticks: m.peek(l + 2) };
        // The sound effects (after the HUD, as on the C64), then the interrupt's sweeps and slews once a
        // tick, logged with their times.
        let mut tap = SidTap { m, line: 0, log: &mut self.sid };
        crate::sfx::update(&mut tap, a);
        for k in 0..ticks {
            tap.line = tap.line.max(k * LINES);
            sweep(&mut tap);
            crate::sfx::slew(&mut tap);
        }
    }

    /// The effects playing, and the wrecks' smoke.
    pub fn effects(&mut self) -> Vec<Effect> {
        let s = &self.m.state;
        let now = self.agent.t as u16;
        let mut out = Vec::new();
        for e in &s.fx {
            if e.id == 0 {
                continue;
            }
            let age = now.wrapping_sub(e.start);
            // (A wreck's fire is put in ahead of its start: an age "before" it reads huge.)
            if age < 0x8000 {
                out.push(Effect { kind: e.id - 1, age, u: e.u, v: e.v, h: e.h });
            }
        }
        for w in s.wrecks.iter().take(crate::combat::WRECK_MAX as usize) {
            out.push(Effect { kind: WRECK_SMOKE, age: w.age, u: w.u, v: w.v, h: w.h });
        }
        out
    }

    /// The SIDs' writes since the last call, oldest first.
    pub fn take_sid(&mut self) -> Vec<SidWrite> {
        core::mem::take(&mut self.sid)
    }

    /// The near units, wrecks and projectiles to draw.
    pub fn objects(&mut self) -> Vec<Object> {
        self.m.state.objlist.iter().take(crate::combat::OBJLIST_MAX as usize).copied().collect()
    }

    pub fn player(&mut self) -> Player {
        let p = |m: &mut Machine, o: u16| m.peek(PLAYER + o);
        Player {
            damage: p(&mut self.m, player::DAMAGE),
            missiles: p(&mut self.m, player::MISSILES),
            kills: u16::from_le_bytes([p(&mut self.m, player::KILLS), p(&mut self.m, player::KILLS + 1)]),
            flash: p(&mut self.m, player::FLASH),
        }
    }
}

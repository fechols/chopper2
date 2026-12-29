//! The game: the helicopter in the war, seen from its cockpit. What every platform's game does each
//! frame, between its controls and its screen and sound: the simulation and the war stepped, the war's
//! weather seen and heard, and the frame's draw list with the HUD. The platform brings the clock, what
//! the player holds (`controls`), where the list is drawn and where the sound goes, and the radio's
//! voice and the music where it has them (`chopper2-app`'s `play.rs`, `chopper2-zeus`).
//!
//! The simulation (`chopper-sim`) runs on the war's island and heightmap: the helicopter, the carrier
//! group, and the war (`warsim`, docs/war.md: a new one half a minute after one ends).
use core::fmt::Write;

#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use chopper::agent::Stick;
use chopper::port::{Game, Object, SidWrite};
use chopper::radio::Message;
use chopper_audio::Ambience;
use chopper_world::World;
use chopper_world::island::TEXEL_M;
use chopper_world::math::Vec3;
use chopper2_render::cockpit::CockpitRenderer;
use chopper2_render::effects::Fx;
use chopper2_render::hud::{Hud, Mark};
use chopper2_render::{Bolt, Camera, Contents, DrawList, Gauges, Instance, Mover, Own, SceneRenderer, Sky, Tread};

use crate::controls::{Feel, Input};
use crate::dashboard::Dashboard;
use crate::show::{ROTOR_RATE, instance, metres, rotor_angle};
use crate::weather::Lightning;

/// The pilot's head turns this far with the stick (degrees up or down, and to a side); in full focus
/// the view is this much of its angle.
const LOOK: (f32, f32) = (45.0, 110.0);
const FOCUS_FOV: f32 = 0.5;

/// A full wind (`flight::Air::strength` 1) on the HUD, knots (the gauge's: `flight`'s `WIND_MAX`).
const WIND_KT: f32 = 19.0;

/// How a game is set up (the native game's options).
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    /// The frame's size.
    pub size: (u32, u32),
    /// The first war's seed (the island is always 1983's).
    pub seed: u32,
    /// Force and logistics multiplier, either 1 or 2.
    pub scale: u32,
    /// Ticks played without drawing before the game begins (the helicopter waits on the deck until the
    /// rotor is up to speed, 80 s in).
    pub start: u32,
    pub shadows: bool,
    pub cockpit: bool,
    /// The shadow atlas's width.
    pub atlas: u32,
    /// Turns the drawn view by (pitch, heading) degrees from the helicopter's; the helicopter and its
    /// shadow keep the helicopter's attitude.
    pub look: (f32, f32),
    /// Turns the pilot's head by `look` inside the cabin instead: the cockpit stays where the cabin is.
    pub head: bool,
    /// The wind, and whether it was given (it is then not the weather's).
    pub wind: chopper::flight::Air,
    pub wind_given: bool,
    pub weather: chopper::warsim::Climate,
    /// The view follows the nearest moving unit of this kind from behind it instead (to see what it
    /// leaves: ruts, a wake).
    pub watch: Option<Tread>,
    /// Night vision: on, off, or by itself in the dark and in fog (None).
    pub nv: Option<bool>,
    /// How much of night it is, 0 to 1 (the renderer's sky only: the war has no clock yet).
    pub night: f32,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            // 540 lines through the monitor (the user tried 360 with FXAA too: too coarse for a flight sim).
            size: (960, 540),
            seed: 1983,
            scale: crate::war::GAME_SCALE,
            start: 75 * 60,
            shadows: true,
            cockpit: true,
            atlas: chopper2_render::shadow::BOARD_ATLAS as u32,
            look: (0.0, 0.0),
            head: false,
            // A quarter of a gale from the south-west (a compass bearing of 225 degrees, as the
            // simulation's heading: 0 along +v, south; towards +u).
            wind: chopper::flight::Air::wind(0.25, core::f32::consts::PI - 225f32.to_radians()),
            wind_given: false,
            weather: chopper::warsim::Climate::Changing,
            watch: None,
            nv: None,
            night: 0.0,
        }
    }
}

/// What a step of the game leaves for the platform's sound.
pub struct Step {
    /// Ticks the game moved on.
    pub ticks: u32,
    /// The SID's writes of them (none while the game is paused).
    pub sid: Option<Vec<SidWrite>>,
    /// The weather's sound.
    pub heard: Ambience,
    pub drive: chopper_audio::turbine::Drive,
    /// What the music is about: under fire, a target in the seeker, or firing; the war over (whether
    /// the allies won); the sites the allies hold, and those anyone holds.
    pub fight: bool,
    pub over: Option<bool>,
    pub sites: (usize, usize),
}

pub struct Play<'w> {
    pub menu: chopper2_render::text::menu::Menu,
    /// The controller in use: the hints name its buttons.
    pub pad: chopper2_render::text::pad::Pad,
    pub world: &'w World,
    pub game: Game,
    pub life: crate::life::Life,
    pub setup: Setup,
    dashboard: Dashboard,
    renderer: Option<Renderer>,
    sky: Sky,
    precip_speed: f32,
    base: Camera,
    /// Wars begun after the first.
    wars: u32,
    lightning: Lightning,
    movers: Vec<Mover>,
    /// Where each kind of unit's wheels or tracks run, from its model.
    ruts: Vec<Option<[f32; 2]>>,
    /// `Setup::watch`: the unit watched, and where from (the eye, the unit, its place in texels).
    watching: Option<usize>,
    watched: Option<(Vec3, Vec3, (f32, f32))>,
    nv: Option<bool>,
    nv_changed: bool,
    /// Thunder on its way to the helicopter: (the tick it arrives, how loud).
    claps: Vec<(u32, f32)>,
    /// What is near the helicopter, from the last step.
    objects: Vec<Object>,
}

/// The same head pose steers the eyes and ears, even on ticks with no picture.
fn head_view(cam: Camera, game: &Game, a: Setup, input: &Input, watched: Option<(Vec3, Vec3, (f32, f32))>) -> Camera {
    // (The rotor's beat shakes the view only: `flight::Body::shake`.)
    let shake = game.agent.body.shake;
    // The pilot's head (LB and the right stick), on top of `Setup::look`'s.
    let look = (a.look.0 + input.look.0 * LOOK.0, a.look.1 + input.look.1 * LOOK.1);
    let view = Camera {
        pitch: cam.pitch + shake[1] + look.0.to_radians(),
        yaw: cam.yaw + look.1.to_radians(),
        roll: cam.roll - shake[0],
        ..cam
    };
    // `watch`: from behind and beside the unit watched.
    match watched {
        Some((eye, at, _)) => {
            let d = at - eye;
            Camera { eye, yaw: d.x.atan2(-d.z), pitch: d.y.atan2(d.x.hypot(d.z)), roll: 0.0, ..cam }
        }
        None => view,
    }
}

impl<'w> Play<'w> {
    #[cfg(feature = "std")]
    pub fn set_scene(&mut self, name: &str) -> Result<(), String> {
        self.life.set_scene(name, &self.world.heightfield, self.game.war.as_deref(), self.base)
    }

    #[cfg(feature = "std")]
    pub fn life_report(&self) -> String {
        self.life.report()
    }

    pub fn island_statistics(&self) -> [u32; 8] {
        self.life.statistics()
    }

    pub fn new(world: &'w World, setup: Setup) -> Self {
        Self::with_prepared(world, setup, None)
    }

    pub fn with_prepared(world: &'w World, setup: Setup, prepared: Option<crate::Prepared>) -> Self {
        Self::begin(world, setup, prepared, 0, true)
    }

    /// Start the demo's war just as the rotor reaches flight RPM. Only advance
    /// the aircraft and instruments through the cold part of the start.
    pub fn demo(world: &'w World, setup: Setup, prepared: crate::Prepared) -> Self {
        Self::start_demo(world, setup, prepared, true)
    }

    /// The console keeps its existing GPU and scene alive during a retry.
    pub fn restart_demo(&mut self, setup: Setup, prepared: crate::Prepared) {
        let mut next = Self::start_demo(self.world, setup, prepared, false);
        next.menu = self.menu;
        next.pad = self.pad;
        next.renderer = self.renderer.take();
        *self = next;
    }

    fn start_demo(world: &'w World, setup: Setup, prepared: crate::Prepared, draw: bool) -> Self {
        let epoch = if setup.start >= chopper::agent::LIFT { chopper::agent::LIFT - 6 } else { 0 };
        Self::begin(world, setup, Some(prepared), epoch, draw)
    }

    fn begin(world: &'w World, setup: Setup, prepared: Option<crate::Prepared>, epoch: u32, draw: bool) -> Self {
        let (mut game, nav) = crate::boot(world, prepared);
        game.set_air(setup.wind, 1983);
        game.weather_air = !setup.wind_given;
        // The war: the game steps it with the helicopter. Over, another begins half a minute later.
        let mut war = crate::war::start_with_nav(world, setup.seed, setup.scale, nav);
        war.set_climate(setup.weather);
        let mut life = crate::life::Life::new(world, &war);
        if epoch != 0 {
            game.frame(epoch, 0);
            life.start_at(epoch);
        }
        game.set_war(Some(war));
        let ruts = world.models.unit.iter().map(|m| chopper2_render::trails::ruts_of(&m[0])).collect();
        let (w, h) = setup.size;
        let renderer = (draw && !world.terrain.nodes.is_empty()).then(|| Renderer::new(world, setup));
        let base = Camera { eye: Vec3::default(), yaw: 0.0, pitch: 0.0, roll: 0.0, fov: crate::show::COCKPIT_FOV, aspect: w as f32 / h as f32, near: 4.0, far: 9500.0 };
        Self {
            world,
            game,
            menu: Default::default(),
            pad: Default::default(),
            life,
            setup,
            dashboard: Dashboard::new(setup.start),
            sky: Sky::default(),
            precip_speed: 0.,
            renderer,
            base,
            wars: 0,
            lightning: Lightning::default(),
            movers: Vec::new(),
            ruts,
            watching: None,
            watched: None,
            nv: setup.nv,
            nv_changed: false,
            claps: Vec::new(),
            objects: Vec::new(),
        }
    }

    /// Plays `Setup::start` ticks without drawing, in frames of two ticks (the war advances by frames).
    /// The clock is then there.
    pub fn fast_forward(&mut self) -> u32 {
        self.fast_forward_with(|_| {})
    }
    pub fn fast_forward_with(&mut self, mut after: impl FnMut(&mut Self)) -> u32 {
        self.fast_forward_using(&mut (), |_, g, tick| g.frame(tick, 0), |_, p| after(p))
    }

    pub fn fast_forward_using<T>(
        &mut self,
        ctx: &mut T,
        mut fly: impl FnMut(&mut T, &mut Game, u32),
        mut after: impl FnMut(&mut T, &mut Self),
    ) -> u32 {
        let mut tick = self.game.agent.t;
        while tick < self.setup.start {
            tick = (tick + 2).min(self.setup.start);
            fly(ctx, &mut self.game, tick);
            self.life.advance(&self.world.heightfield, &self.game, self.setup.night, false, self.dashboard.gauges(&self.base).rotor);
            self.dashboard.update(&mut self.game, self.nv.unwrap_or(self.setup.night > 0.5));
            after(ctx, self);
        }
        self.life.aim_military(self.game.war.as_deref());
        self.game.take_sid();
        self.setup.start
    }

    /// What the helicopter feels, for the gamepad's rumble (before the controls are read, each frame).
    pub fn feel(&mut self, firing: bool, paused: bool) -> Feel {
        use chopper::agent::{MODE_PLAYER, PLACE_CARRIER, PLACE_HOME};
        let now = self.game.agent.t;
        let thunder = self.claps.iter().filter(|c| c.0 <= now).map(|c| c.1).fold(0.0, f32::max);
        self.claps.retain(|c| c.0 > now);
        let p = self.game.player();
        let a = &self.game.agent;
        let flying = a.grounded == 0;
        Feel {
            damage: p.damage,
            missiles: p.missiles,
            lock: self.game.seeker.ticks as f32 / chopper::hud::LOCK_TICKS as f32,
            gun: firing && flying && a.mode == MODE_PLAYER,
            grounded: !flying,
            sink: -a.body.vel[2],
            // (The view's shake, less the rotor's steady beat: translational lift's shudder and the gusts.)
            air: if flying { ((a.body.shake[0].abs().max(a.body.shake[1].abs()) - 0.0012) / 0.006).clamp(0.0, 1.0) } else { 0.0 },
            down: a.deck == PLACE_CARRIER || a.deck == PLACE_HOME,
            still: paused,
            thunder,
        }
    }

    /// One frame of the game, with the clock at `clock` ticks (60 a second): the controls (`input.bits`,
    /// `agent::input`'s; `input.cmd`, `port::command`'s, pressed this frame; the sticks, or none for the
    /// digital stick at rest, the autopilot's), unless `paused`. `between` is called once the
    /// helicopter and the war have moved (the radio's voice asks for its words there); `log` takes
    /// lines about the war for whoever runs the game.
    pub fn step(&mut self, clock: u32, input: &Input, stick: Option<Stick>, paused: bool, between: &mut dyn FnMut(&mut Game), log: &mut dyn Write) -> Step {
        self.step_using(clock, input, stick, paused, between, log, Game::frame_with)
    }

    /// The cartridge supplies its own flight solver. Everything from combat
    /// through cockpit telemetry still sees one coherent, completed tick.
    pub fn step_using(
        &mut self,
        clock: u32,
        input: &Input,
        stick: Option<Stick>,
        paused: bool,
        between: &mut dyn FnMut(&mut Game),
        log: &mut dyn Write,
        fly: impl FnOnce(&mut Game, u32, u8, Option<Stick>),
    ) -> Step {
        let (bits, cmd) = (input.bits, input.cmd);
        let (world, a) = (self.world, self.setup);
        let hf = &world.heightfield;
        let game = &mut self.game;
        let before = game.agent.t;
        let fired = bits & chopper::agent::input::FIRE != 0;
        if !paused {
            game.command(cmd);
            fly(game, clock, bits, stick);
            self.life.advance(hf, game, a.night, fired, self.dashboard.gauges(&self.base).rotor);
        }
        for ev in game.take_war_events() {
            crate::war::tell(game, &ev, log);
        }
        between(game);
        if let Some(next) = crate::war::next(game, &mut self.wars, log) {
            self.life.military.observe(&next);
            game.set_war(Some(next));
            // (The unit watched was the last war's.)
            self.watching = None;
        }
        // The war's weather, seen and heard.
        if let Some(war) = &game.war {
            self.lightning.update(&war.weather, hf, game.agent.t.wrapping_sub(before) as f32);
        }
        // `watch`: the nearest unit of that kind that is moving, for as long as it lives, seen from
        // behind and beside it (the eye, and the unit).
        if let (Some(want), Some(war)) = (a.watch, &game.war) {
            let is = |k: usize| war.ents.get(k).is_some_and(|e| crate::war::tread(e) == Some(want));
            if !self.watching.is_some_and(is) {
                let near = |k: &usize| (war.ents[*k].u - game.agent.u).hypot(war.ents[*k].v - game.agent.v);
                self.watching = (0..war.ents.len()).filter(|&k| is(k) && war.ents[k].moved > 0.0).min_by(|p, q| near(p).total_cmp(&near(q)));
            }
        }
        self.watched = self.watching.zip(game.war.as_ref()).and_then(|(k, war)| war.ents.get(k)).map(|e| {
            let at = Vec3::new(e.u * TEXEL_M, hf.surface(e.u * TEXEL_M, e.v * TEXEL_M), e.v * TEXEL_M);
            let (dir, side) = (Vec3::new(e.yaw.sin(), 0.0, e.yaw.cos()), Vec3::new(e.yaw.cos(), 0.0, -e.yaw.sin()));
            let back = if a.watch == Some(Tread::Ship) { 3.0 } else { 1.0 };
            let eye = at - dir * (26.0 * back) + side * (9.0 * back);
            (Vec3::new(eye.x, (at.y + 11.0 * back).max(hf.surface(eye.x, eye.z) + 3.0), eye.z), at, (e.u, e.v))
        });
        let watched = self.watched;
        // (The sky where the view is from: the helicopter's place, or the unit's watched.)
        if let Some(war) = &game.war {
            let (u, v) = watched.map_or((game.agent.u, game.agent.v), |w| w.2);
            self.sky = chopper2_render::Sky { night: a.night, ..crate::weather::sky_at(&war.weather, u, v) };
            if !game.weather_air {
                self.sky.wind = crate::weather::wind_override(game.agent.body.air);
            }
        }
        if !paused {
            self.dashboard.update(game, self.nv.unwrap_or(self.sky.night > 0.5 || self.sky.fog > 0.5));
        }
        // (Heard where the view is from.)
        let head = head_view(crate::camera(&game.agent, self.base), game, a, input, watched);
        let fixture = self.life.camera(hf, head);
        let listener = fixture.unwrap_or(head);
        let cockpit = a.cockpit && watched.is_none() && fixture.is_none();
        let mut heard =
            crate::weather::ambience(&self.sky, listener.eye, self.precip_speed, cockpit, self.lightning.struck);
        if !self.life.delegated() {
            heard.island = self.life.listen(hf, game.agent.t, listener, cockpit);
        }
        if let Some(t) = heard.thunder {
            self.claps.push((game.agent.t + t.delay, t.gain));
        }
        // What the music is about: the fight (under fire, a target in the seeker, firing), the war
        // going badly, its end.
        let threat = game.radio.indicators(game.agent.t).0;
        let over = game.war.as_ref().and_then(|w| w.outcome).map(|(side, _, _)| side == chopper::warsim::entity::ALLIED);
        let sites = game.war.as_ref().map_or((0, 0), |w| {
            let held = |side: Option<u8>| w.sites.iter().filter(|s| s.owner.is_some() && (side.is_none() || s.owner == side)).count();
            (held(Some(chopper::warsim::entity::ALLIED)), held(None))
        });
        let fight = threat || game.seeker.ticks > 0 || fired;
        let sid = (!paused).then(|| game.take_sid());
        self.objects = game.objects();
        self.movers.clear();
        if let Some(war) = &game.war {
            self.objects.retain(crate::war::keeps);
            // What is drawn of the war is what is round the helicopter, or round the unit watched.
            let centre = watched.map_or((game.agent.u, game.agent.v), |w| w.2);
            let centre = fixture.map_or(centre, |c| (c.eye.x / TEXEL_M, c.eye.z / TEXEL_M));
            crate::war::objects(war, centre, &|u, v| hf.surface(u * TEXEL_M, v * TEXEL_M) / TEXEL_M, &mut self.objects);
            self.life.military.remains(war, hf, centre, &mut self.objects);
            crate::war::movers(war, centre, hf, &self.ruts, &mut self.movers);
        }
        Step { ticks: game.agent.t.wrapping_sub(before), sid, heard, drive: self.dashboard.drive(game.agent.roll), fight, over, sites }
    }

    /// The frame after `step`, as a draw list with the HUD's lines; gives the radio's message on the
    /// HUD and how long it has shown (for its voice).
    pub fn draw(&mut self, list: &mut DrawList, clock: u32, input: &Input, paused: bool, quality: Option<chopper2_render::quality::Quality>) -> Option<(Message, u32)> {
        let (mut picture, ticker) = self.picture(clock, input, paused);
        // The console adds this to its own flight hints in the cartridge.
        if !paused && clock.saturating_sub(self.setup.start) < 300 {
            use chopper2_render::{hud::{Align, Text, AMBER}, text::Key};
            let text = self.menu.lang().hint(Key::PauseHint, self.pad).into_owned();
            picture.overlay.texts.push(Text { text, x: 0.5, y: 0.385, align: Align::Centre, colour: AMBER });
        }
        let renderer = self.renderer.as_mut().expect("renderer moved to another CPU");
        self.life.update_panel(&mut renderer.scene.cockpit.display);
        if let Some(q) = quality {
            renderer.draw_adaptive(list, picture, q);
        } else {
            renderer.draw(list, picture);
        }
        self.precip_speed = renderer.precip_speed();
        ticker
    }

    /// Move rendering to another CPU, leaving the simulation on this one.
    pub fn take_renderer(&mut self) -> Renderer {
        self.renderer.take().expect("renderer already taken")
    }

    pub fn set_precip_speed(&mut self, speed: f32) {
        self.precip_speed = speed;
    }

    /// Sample the switch even when this tick will not produce a picture.
    pub fn toggle_night_vision(&mut self) {
        self.nv = match self.nv {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
        self.nv_changed = true;
    }

    /// Only the immutable world is shared. The renderer can hold a picture
    /// for as long as it needs without locking the simulation.
    pub fn picture(&mut self, clock: u32, input: &Input, paused: bool) -> (Picture<'w>, Option<(Message, u32)>) {
        let (world, a) = (self.world, self.setup);
        let game = &mut self.game;
        let watched = self.watched;
        let unit_rotor = rotor_angle(ROTOR_RATE * clock as f64 / 60.0);
        let units: Vec<Instance> = if world.terrain.nodes.is_empty() {
            Vec::new()
        } else {
            self.objects.iter().filter_map(|o| instance(&world.models, o, unit_rotor).map(|u| crate::show::grounded(&world.heightfield, o, u))).collect()
        };
        // The focus narrows the view (the seeker's own view, the simulation's, does not change).
        let cam = crate::camera(&game.agent, Camera { fov: self.base.fov * (1.0 - (1.0 - FOCUS_FOV) * input.focus), ..self.base });
        // The player's own helicopter, seen only by its shadow.
        let own = self.dashboard.own(&world.models.player, &cam);
        use chopper2_render::text::Key as K;
        let lang = self.menu.lang();
        let brief = game.brief_in(lang);
        let mut overlay = if game.war.is_some() {
            crate::war::overlay(&brief, &game.player(), lang)
        } else {
            Default::default()
        };
        overlay.lang = lang.index();
        overlay.pad = self.pad.index();
        overlay.menu = paused.then(|| self.menu.view());
        let ticker = brief.ticker;
        // Night vision: by its switch (auto, on, off in turn), or by itself in the dark and in fog.
        let night_vision = self.nv.unwrap_or(self.sky.night > 0.5 || self.sky.fog > 0.5);
        let changed = core::mem::take(&mut self.nv_changed);
        if night_vision || changed {
            use chopper2_render::hud::{Align, GREEN, Text};
            let text = match (self.nv, night_vision) {
                (None, _) => lang.get(K::NvAuto),
                (Some(true), _) => lang.get(K::Nv),
                _ => lang.get(K::NvOff),
            };
            overlay.texts.push(Text { text: text.into(), x: 0.87, y: 0.15, align: Align::Right, colour: GREEN });
        }
        let g = self.dashboard.gauges(&cam);
        // The height over the ground in figures, for those who do not read the dial: amber when low, red
        // when very low.
        {
            use chopper2_render::hud::{AMBER, Align, GREEN, RED, Text};
            let feet = g.altitude.max(0.0);
            let colour = if feet < 40.0 {
                RED
            } else if feet < 150.0 {
                AMBER
            } else {
                GREEN
            };
            overlay.texts.push(Text { text: lang.fmt(K::Height, &[&format!("{:.0}", (feet / 5.0).round() * 5.0)]), x: 0.87, y: 0.19, align: Align::Right, colour });
            // The wind the helicopter flies in: where from (a compass bearing) and how hard (the gauge's
            // knots); amber under a storm's cell.
            let air = game.agent.body.air;
            let from = ((180.0 - air.from.to_degrees()) / 5.0).round() * 5.0;
            let colour = if air.storm > 0.5 { AMBER } else { GREEN };
            overlay.texts.push(Text { text: lang.fmt(K::Wind, &[&format!("{:03.0}", from.rem_euclid(360.0)), &format!("{:.0}", air.strength * WIND_KT)]), x: 0.87, y: 0.23, align: Align::Right, colour });
        }
        let mut marks = Vec::with_capacity(game.targets.len());
        let seeker = game.seeker;
        for t in &game.targets {
            let lock = if t.vid == seeker.vid { seeker.ticks as f32 / chopper::hud::LOCK_TICKS as f32 } else { 0.0 };
            marks.push(Mark { pos: Vec3::new(t.u as f32 * TEXEL_M, t.h as f32 * TEXEL_M, t.v as f32 * TEXEL_M), lock });
        }
        // The simulation's smoke in a slot is only ever flak (`chopper::effects::effect::FLAK`, an AA gun's
        // miss in the air): drawn as a burst, as long as the simulation keeps it.
        const _: () = assert!(chopper::effects::effect::FLAK == chopper2_render::effects::kind::SMOKE);
        const _: () = assert!(chopper::combat::FLAK_LIFE as f32 == chopper2_render::effects::FLAK_TICKS);
        let kind = |k: u8| if k == chopper2_render::effects::kind::SMOKE { chopper2_render::effects::kind::FLAK } else { k };
        let mut fxs: Vec<Fx> = game.effects().iter().map(|e| Fx { kind: kind(e.kind), age: e.age as f32, pos: Vec3::new(metres(e.u), metres(e.h), metres(e.v)) }).collect();
        let view = head_view(cam, game, a, input, watched);
        let fixture = self.life.camera(&world.heightfield, view);
        let view = fixture.unwrap_or(view);
        let mut living = chopper2_render::life::Living::default();
        if self.life.delegated() {
            self.life.battle_effects(&world.heightfield, game.agent.t, view.eye, &mut fxs);
        } else {
            self.life.present(&world.heightfield, game.agent.t, view.eye, &mut living, &mut fxs);
        }
        if let Some(war) = &game.war {
            self.life.military.show(war, &world.heightfield, view.eye, &mut living);
        }
        // Civilian hulls use the same interpolated position as their meshes.
        // Their IDs live outside the war's slot/generation range. Give boats
        // priority in the renderer's small history of nearby movers.
        let mut movers = Vec::with_capacity(self.movers.len() + 6);
        movers.extend(living.poses.iter().filter(|a| a.form == chopper2_render::life::Form::Trawler).map(|a| Mover {
            id: 0x8000_0000 | a.variant,
            pos: Vec3::new(a.p.x, 0., a.p.z),
            tread: Tread::Boat,
            ruts: None,
        }));
        movers.extend_from_slice(&self.movers);
        let picture = Picture {
            rate: self.menu.rate,
            living, fixture: fixture.is_some(),
            world, units, own, view, marks, overlay, night_vision, sky: self.sky,
            gauges: (fixture.is_none() && a.cockpit).then_some(g), effects: fxs, time: game.agent.t as f32 / 60.0,
            cabin: (a.head || input.look != (0.0, 0.0)).then_some(cam),
            bolts: self.lightning.bolts.clone(), movers,
        };
        (picture, ticker)
    }
}

pub struct Picture<'w> {
    pub rate: chopper2_render::text::menu::FrameRate,
    fixture: bool,
    living: chopper2_render::life::Living,
    world: &'w World,
    units: Vec<Instance<'w>>,
    own: Own<'w>,
    gauges: Option<Gauges>,
    effects: Vec<Fx>,
    time: f32,
    cabin: Option<Camera>,
    bolts: Vec<Bolt>,
    movers: Vec<Mover>,
    view: Camera,
    marks: Vec<Mark>,
    pub overlay: chopper2_render::hud::Overlay,
    night_vision: bool,
    sky: Sky,
}

pub struct Renderer {
    scene: SceneRenderer,
    hud: Hud,
    settled: bool,
}

impl Renderer {
    pub fn new(world: &World, setup: Setup) -> Self {
        let (w, h) = setup.size;
        let mut scene = SceneRenderer::new(world, setup.atlas as i32);
        scene.glass = chopper2_render::glass::Glass::new(w, h);
        scene.shadows = setup.shadows;
        Self { scene, hud: Hud::new(w as i32, h as i32), settled: false }
    }

    pub fn precip_speed(&self) -> f32 {
        self.scene.precip.speed
    }

    /// Apply the rendering CPU's budget after any civilian snapshot was merged.
    pub fn draw_adaptive(&mut self, list: &mut DrawList, mut p: Picture<'_>, q: chopper2_render::quality::Quality) {
        self.scene.terrain.set_split(q.split);
        self.scene.terrain.set_texture(q.texture());
        // (What time the frame has to spare goes on distance: `Quality::reach`.)
        use chopper2_render::quality::reach;
        self.scene.objects.near_range = q.near * q.reach.min(reach::NEAR);
        self.scene.objects.scenery_range = (q.scenery * q.reach).min(reach::FOG);
        self.scene.objects.unit_range = (4000.0 * q.reach).min(reach::FOG);
        p.living.environment.detail = q;
        self.draw(list, p);
    }

    pub fn draw(&mut self, list: &mut DrawList, p: Picture<'_>) {
        self.scene.sky = p.sky;
        self.scene.night_vision = p.night_vision;
        if !self.settled {
            self.scene.settle(p.world);
            self.settled = true;
        }
        let contents = Contents {
            units: &p.units, own: Some(&p.own), gauges: p.gauges.as_ref(),
            effects: &p.effects, time: p.time, cabin: p.cabin.as_ref(),
            bolts: &p.bolts, movers: &p.movers,
        };
        self.scene.living = p.living;
        self.scene.cockpit.display.language = p.overlay.lang;
        self.scene.cockpit.display.pad = p.overlay.pad;
        self.scene.draw(list, p.world, &p.view, &contents);
        if p.fixture {
            return;
        }
        let floor = if p.gauges.is_some() { CockpitRenderer::view_floor(&p.view) } else { 0.0 };
        let (pos, col) = self.hud.build(&p.view, &p.marks, floor, &p.overlay);
        list.line_pos.extend_from_slice(pos);
        list.line_col.extend_from_slice(col);
        list.letters.extend_from_slice(&self.hud.letters);
    }
}

/// Wire representation has no guest addresses. Mesh IDs resolve on the GPU owner.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Flight {
    pub fps: u8,
    pub epoch: u32,
    pub tick: u32,
    fixture: bool,
    living: chopper2_render::life::Living,
    objects: Vec<Object>,
    transform: chopper_world::math::Mat4,
    rotor: f32,
    blur: bool,
    gauges: Option<Gauges>,
    effects: Vec<Fx>,
    time: f32,
    cabin: Option<Camera>,
    bolts: Vec<Bolt>,
    movers: Vec<Mover>,
    view: Camera,
    marks: Vec<Mark>,
    pub overlay: chopper2_render::hud::Overlay,
    night_vision: bool,
    sky: Sky,
    pub panel: chopper2_render::panel::Selection,
}

impl Play<'_> {
    pub fn flight(&self, p: Picture<'_>, epoch: u32, tick: u32, panel: chopper2_render::panel::Selection) -> Flight {
        Flight {
            fps: p.rate as u8,
            epoch,
            tick,
            fixture: p.fixture,
            living: p.living,
            objects: self.objects.clone(),
            transform: p.own.to_world,
            rotor: p.own.rotor,
            blur: p.own.blur,
            gauges: p.gauges,
            effects: p.effects,
            time: p.time,
            cabin: p.cabin,
            bolts: p.bolts,
            movers: p.movers,
            view: p.view,
            marks: p.marks,
            overlay: p.overlay,
            night_vision: p.night_vision,
            sky: p.sky,
            panel,
        }
    }
}
impl Flight {
    pub fn picture(self, world: &World) -> Picture<'_> {
        let angle = rotor_angle(ROTOR_RATE * self.tick as f64 / 60.);
        let units = self.objects.iter().filter_map(|o| instance(&world.models, o, angle).map(|u| crate::show::grounded(&world.heightfield, o, u))).collect();
        let own = Own { model: &world.models.player, to_world: self.transform, rotor: self.rotor, blur: self.blur };
        Picture {
            rate: chopper2_render::text::menu::FrameRate::from_fps(self.fps),
            fixture: self.fixture,
            living: self.living,
            world,
            units,
            own,
            gauges: self.gauges,
            effects: self.effects,
            time: self.time,
            cabin: self.cabin,
            bolts: self.bolts,
            movers: self.movers,
            view: self.view,
            marks: self.marks,
            overlay: self.overlay,
            night_vision: self.night_vision,
            sky: self.sky,
        }
    }
}

impl Play<'_> {
    pub fn observe(&mut self, input: &Input) -> Option<crate::life::turbo::Observation> {
        let cam = head_view(crate::camera(&self.game.agent, self.base), &self.game, self.setup, input, self.watched);
        self.life.observe_island(
            &self.game,
            self.setup.night,
            self.dashboard.gauges(&cam).rotor,
            cam,
            self.setup.cockpit,
        )
    }
}
impl Renderer {
    pub fn draw_flight(
        &mut self,
        world: &World,
        list: &mut DrawList,
        flight: Flight,
        snapshot: Option<&crate::life::turbo::Snapshot>,
        quality: chopper2_render::quality::Quality,
    ) {
        let (tick, epoch, panel) = (flight.tick, flight.epoch, flight.panel);
        let mut p = flight.picture(world);
        self.scene.cockpit.display.select(epoch, panel);
        if let Some(s) = snapshot.filter(|s| s.epoch == epoch && s.tick <= tick) {
            let mut live = s.living.clone();
            let f = (tick - s.tick).min(6) as f32 / 6.;
            for (a, d) in live.poses.iter_mut().zip(&s.delta) {
                d.sample(a, f);
            }
            p.movers.extend(live.poses.iter().filter(|a| a.form == chopper2_render::life::Form::Trawler).map(|a| {
                Mover { id: 0x80000000 | a.variant, pos: Vec3::new(a.p.x, 0., a.p.z), tread: Tread::Boat, ruts: None }
            }));
            live.poses.append(&mut p.living.poses);
            live.clearings.append(&mut p.living.clearings);
            live.roads.append(&mut p.living.roads);
            live.footpaths.append(&mut p.living.footpaths);
            p.living = live;
            if let Some(v) = s.fixture {
                p.view = v;
                p.gauges = None;
                p.fixture = true;
            }
            self.scene.cockpit.display.update(s.tick, &s.supply);
        }
        chopper2_render::probe::lap(0);
        self.draw_adaptive(list, p, quality);
        chopper2_render::probe::lap(13);
    }
}

#[cfg(all(test, feature = "std"))]
mod cadence_tests {
    use super::*;
    use chopper2_render::text::menu::FrameRate;

    #[test]
    fn skipped_pictures_preserve_flight_war_sound_and_night_vision() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let fly = |rate: FrameRate| {
            let mut play = Play::new(&world, Setup { start: 86 * 60, ..Setup::default() });
            play.menu.rate = rate;
            let start = play.fast_forward();
            let mut log = String::new();
            let mut writes = Vec::new();
            let mut pictures = 0;
            for tick in 1..=120 {
                let input = Input {
                    nv: tick == 17,
                    stick: Stick { bank: 0.25, height: 1., ..Default::default() },
                    bits: if tick == 47 { chopper::agent::input::FIRE } else { 0 },
                    ..Default::default()
                };
                if input.nv {
                    play.toggle_night_vision();
                }
                let step = play.step(start + tick, &input, Some(input.stick), false, &mut |_| {}, &mut log);
                assert_eq!(step.ticks, 1);
                writes.push(step.sid.unwrap());
                if rate.due(tick, 60) {
                    let (view, _) = play.picture(start + tick, &input, false);
                    assert_eq!(view.rate, rate);
                    if tick >= 17 {
                        assert!(view.night_vision);
                    }
                    pictures += 1;
                }
            }
            assert_eq!(pictures, 2 * rate as u32);
            let a = &play.game.agent;
            let war = play.game.war.as_ref().unwrap();
            ((a.t, a.u, a.v, a.h, a.yaw), war.checksum(), writes)
        };
        assert_eq!(fly(FrameRate::Thirty), fly(FrameRate::Sixty));
    }
}

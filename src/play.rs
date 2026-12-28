//! Flight, controls, preferences and distribution of work across Zeus 2 ranks.
#[path = "course.rs"]
pub(crate) mod course;
use crate::messages::*;
use chopper_world::World;
use chopper2_game::Prepared;
use chopper2_game::controls::button;
use chopper2_game::life::turbo::Snapshot;
use chopper2_game::play::Flight;
use chopper2_render::hud::{AMBER, Align, Text};
use chopper2_render::panel::Selection;
use core::fmt::Write;

use chopper_audio::{Frame, SidWrite};
use chopper2_game::controls::{Controls, Input, Keys, Options, Pad};
use chopper2_game::play::{Play, Renderer, Setup};
use chopper2_render::DrawList;

use crate::frame::Screen;
use crate::sound;

#[path = "display.rs"]
pub(crate) mod display;

/// Four gamepads and one pointer flying as a pad.
const PORTS: usize = 4 + 1;
/// The bit of `zp_poll`'s keys after `Keys`' fields: Escape.
const ESCAPE: u32 = 1 << 18;

/// Matches the pad layout in host.c.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ZpPad {
    left: [i16; 2],
    right: [i16; 2],
    triggers: [i16; 2],
    buttons: u16,
}

use chopper2_render::text::{menu::{Menu, Preference}, pad::Pad as Make, Lang, Key as K};

fn preferences() -> Menu {
    let mut tag = [0; 8];
    let mut fps = [0; 8];
    let mut voice = [0; 8];
    // SAFETY: zp_load writes at most eight bytes and the SDK language list lives for the run.
    unsafe {
        let n = zp_load(Preference::Language as u32, tag.as_mut_ptr()) as usize;
        let k = zp_load(Preference::FrameRate as u32, fps.as_mut_ptr()) as usize;
        let v = zp_load(Preference::RadioVoice as u32, voice.as_mut_ptr()) as usize;
        let system = core::ffi::CStr::from_ptr(game_languages()).to_str().unwrap_or("");
        Menu::new(
            system,
            core::str::from_utf8(&tag[..n]).unwrap_or(""),
            core::str::from_utf8(&fps[..k]).unwrap_or(""),
            core::str::from_utf8(&voice[..v]).unwrap_or(""),
        )
    }
}

fn choose(key: Preference, value: &str) -> bool {
    if key == Preference::FrameRate {
        crate::println!("target {} FPS", value);
    }
    // SAFETY: the bytes live for the duration of the synchronous save.
    unsafe { zp_choose(key as u32, value.as_ptr(), value.len() as u32) != 0 }
}

unsafe extern "C" {
    fn game_languages() -> *const core::ffi::c_char;
    fn zp_load(key: u32, value: *mut u8) -> u32;
    fn zp_choose(key: u32, value: *const u8, len: u32) -> i32;
    fn zp_init();
    fn sample_ms() -> f64;
    fn sample_number() -> u64;
    fn sample_gaps() -> u64;
    fn zp_poll(pads: *mut ZpPad, keys: *mut u32) -> u32;
    fn zp_pad_name(to: *mut u8, room: u32) -> u32;
    fn zp_rumble(low: u32, high: u32, ms: u32);
}

struct Gpu {
    renderer: Renderer,
    screen: Screen,
    list: DrawList,
    budget: chopper2_render::quality::FrameBudget,
}
impl Gpu {
    fn new(renderer: Renderer) -> Self {
        use chopper2_render::quality::{Detail, FrameBudget};
        let budget = FrameBudget::default().with_render_height(crate::frame::render_height());
        let budget = match option_env!("CHOPPER_FIXED_QUALITY") {
            Some("standard") => budget.with_fixed_detail(Detail::Standard),
            Some("reduced") => budget.with_fixed_detail(Detail::Reduced),
            // (A fixed scene keeps the plain draw distance too: it must repeat.)
            None | Some("") => budget.with_reach(reach_most().0).reaching(reach_most().1),
            _ => panic!("invalid CHOPPER_FIXED_QUALITY"),
        };
        if let Some(mode) = option_env!("CHOPPER_FIXED_QUALITY").filter(|s| !s.is_empty()) {
            crate::println!("fixed quality {} height {} {:?}", mode, budget.render_height(), budget.scaler());
        }
        Self {
            renderer,
            screen: Screen::new(Setup::default().atlas),
            list: DrawList::default(),
            budget,
        }
    }
    fn draw(&mut self, world: &World, view: Flight, life: Option<&Snapshot>) {
        let rate = chopper2_render::text::menu::FrameRate::from_fps(view.fps);
        let paused = view.overlay.menu.is_some();
        let quality = self.budget.begin(rate, paused);
        let start = crate::time_us();
        if option_env!("CHOPPER_PROFILE").is_some() {
            chopper2_render::probe::start(crate::time_us);
        }
        self.renderer.draw_flight(world, &mut self.list, view, life, quality);
        let listed = crate::stage(1, start);
        self.screen.show_play(&mut self.list, start, &mut self.budget, paused);
        // (What `show` counted of it is taken off below.)
        crate::stage(5, listed);
    }
}
struct Video {
    gpu: Option<Gpu>,
    remote: Option<(Tx, Tx, Rx)>,
    drawn: u32,
    last: u32,
    view_tick: Option<(u32, u32)>,
    pending: Option<Flight>,
}
impl Video {
    fn new(play: &mut Play) -> Self {
        let remote = (crate::cpu_count() > 1).then(|| {
            Rx::acknowledge(1);
            (Tx::new(1, FRAME, VIEW), Tx::new(1, DISTRICT, VIEW), Rx::new(1, DISPLAY, 64))
        });
        let gpu = remote.is_none().then(|| {
            let mut gpu = Gpu::new(play.take_renderer());
            gpu.budget.use_frame_intervals(true);
            gpu
        });
        Self { gpu, remote, drawn: 0, last: 0, view_tick: None, pending: None }
    }
    fn pump(&mut self, play: &mut Play) {
        if let Some((_, _, rx)) = &mut self.remote {
            if let Some((n, speed)) = rx.poll::<(u32, f32)>() {
                self.drawn = n;
                play.set_precip_speed(speed);
            }
        }
    }
    fn ready(&mut self) -> bool {
        self.remote.as_mut().is_none_or(|(tx, _, _)| tx.ready())
    }
    fn show(&mut self, view: Flight, life: Option<&Snapshot>) {
        if self.gpu.is_some() {
            self.pending = Some(view);
            return;
        }
        if let Some((tx, live, _)) = &mut self.remote {
            if let Some(s) = life {
                if self.view_tick != Some((s.epoch, s.tick)) && live.offer(s) {
                    self.view_tick = Some((s.epoch, s.tick))
                }
            }
            tx.offer(&Some(view));
        }
    }
    fn frames(&mut self) -> u32 {
        let n = self.drawn - self.last;
        self.last = self.drawn;
        n
    }
}

#[derive(Default)]
struct PanelKeys {
    selected: Selection,
    previous: u16,
    block_b: bool,
    consumed: u16,
}
impl PanelKeys {
    fn poll(&mut self, held: &mut u32, pads: &mut [ZpPad]) {
        let chord = pads.iter().any(|p| p.buttons & (button::LB | button::B) == button::LB | button::B);
        let all = pads.iter().fold(0, |v, p| v | p.buttons);
        let arrows = (*held >> 22) as u16 & 31;
        let buttons = arrows | (all & 31) | if chord || *held & (1 << 21) != 0 { 32 } else { 0 };
        let pressed = buttons & !self.previous;
        self.previous = buttons;
        self.block_b = chord || self.block_b && all & button::B != 0;
        if pressed & 32 != 0 {
            self.selected.active = !self.selected.active;
        }
        self.consumed &= buttons;
        if self.selected.active {
            self.consumed |= buttons & 31;
            let step = |pos, neg| i32::from(pressed & pos != 0) - i32::from(pressed & neg != 0);
            let town = step(button::RIGHT, button::LEFT);
            self.selected.town = self.selected.town.wrapping_add(town);
            if town != 0 {
                self.selected.delivery = 0;
            }
            self.selected.delivery = self.selected.delivery.wrapping_add(step(button::DOWN, button::UP));
            if pressed & button::A != 0 {
                self.selected.follow = self.selected.follow.wrapping_add(1);
            }
        }
        let pass = arrows & !self.consumed;
        *held |= (pass & 15) as u32 | (((pass & 16) as u32) << 7);
        for p in pads {
            p.buttons &= !self.consumed;
            if self.block_b {
                p.buttons &= !button::B
            }
        }
    }
}

pub fn run(out: &mut dyn Write) {
    match crate::cpu_id() {
        0 => (),
        1 => unreachable!("the presenter runs in the animation callback"),
        2 => return sound::worker(),
        3 => return crate::island::manager(),
        _ => return crate::island::actor(),
    }
    let t = crate::time_us();
    let (world, prepared) = crate::baked::load(&crate::time_us, out);
    if crate::cpu_count() == 1 {
        // The immutable world lives for the lifetime of this WASM instance.
        let world = Box::leak(Box::new(world));
        display::install(Box::new(flight(world, prepared, t, out)));
        return;
    }
    let mut tick = flight(&world, prepared, t, out);
    while tick(out) {}
}

fn flight<'w>(
    world: &'w World, prepared: Option<Prepared>, t: u64, out: &mut dyn Write,
) -> impl FnMut(&mut dyn Write) -> bool + use<'w> {
    let mut setup = match option_env!("CHOPPER_SCENARIO") {
        Some(
            s @ ("fire" | "plumes" | "canopy" | "wake" | "wash" | "wind" | "evacuation" | "waterhole" | "regrowth"),
        ) => Setup {
            weather: chopper::warsim::Climate::Clear,
            start: (match s {
                "evacuation" => 15,
                "wake" => 16,
                _ => 32,
            }) * 60,
            cockpit: false,
            ..Setup::default()
        },
        Some(s @ ("market" | "school" | "work" | "commute" | "delivery")) => Setup {
            weather: chopper::warsim::Climate::Clear,
            start: (if s == "commute" || s == "delivery" { 120 } else { 175 }) * 60,
            cockpit: false,
            ..Setup::default()
        },
        Some(s @ ("camp" | "patrol" | "logistics")) => Setup {
            weather: chopper::warsim::Climate::Clear,
            start: (match s {
                "camp" => 30,
                "patrol" => 40,
                _ => 45,
            }) * 60,
            cockpit: false,
            ..Setup::default()
        },
        Some("approach") => Setup { start: 335 * 60, ..Setup::default() },
        Some("supply") => Setup { weather: chopper::warsim::Climate::Clear, start: 86 * 60, ..Setup::default() },
        Some("soak") => Setup::default(),
        _ => Setup { start: 86 * 60, ..Setup::default() },
    };
    setup.size = crate::frame::logical_size();
    // Preserve just the mutable boot images for replays. The quantized ground
    // is installed once. No reloading terrain, shaders, or sound on retry.
    let prepared = prepared.expect("prepared island");
    let restart = Prepared { ground: alloc::vec::Vec::new(), reu: prepared.reu.clone(), nav: prepared.nav.clone() };
    let mut course: Option<course::Course> = None;
    let mut last_mode = 0;
    let mut hint = 0u32;
    // The flight CPU keeps its immutable terrain across retries.
    // Keep the approach comparable to the 75 s soak and the native
    // seeded flight. The regular demo starts the war at rotor spin-up.
    let mut play = if matches!(
        option_env!("CHOPPER_SCENARIO"),
        Some("approach" | "camp" | "patrol" | "logistics" | "market" | "work" | "school" | "commute" | "delivery")
    ) {
        Play::with_prepared(world, setup, Some(prepared))
    } else {
        Play::demo(world, setup, prepared)
    };
    let _ = writeln!(out, "the world and the game ready in {} ms", (crate::time_us() - t) / 1000);
    crate::loaded("ready");
    let t = crate::time_us();
    if option_env!("CHOPPER_SCENARIO") == Some("physics") {
        crate::aircraft::checks::run(world, &mut play.game);
        crate::power_off(0);
    }
    let mut link = crate::island::Link::new();
    let (start, mut aircraft) = link.reset(&mut play);
    let mut video = Video::new(&mut play);
    let mut panel = PanelKeys::default();
    let mut pad_name = [0u8; 64];
    crate::println!(
        "Chopper 2 | {} CPUs | population {}%",
        crate::cpu_count(),
        chopper2_game::life::turbo::population(crate::cpu_count())
    );
    let _ = writeln!(out, "flight clock at {} s, preflight in {} ms", start / 60, (crate::time_us() - t) / 1000);
    crate::loaded("preflight");

    let mut audio = sound::Sound::new();
    // The tick the message the radio's voice last said came at (shown again, as by Repeat, it is said
    // again).
    let mut spoke = None;
    // SAFETY: once, on the CPU that reads the controls.
    unsafe { zp_init() };
    let mut controls = Controls::new(Options::default());
    let mut clock = start;
    play.menu = preferences();
    let mut release = false;
    let (mut paused, mut fired, mut whole) = (false, false, false);
    let (mut commands, mut weapons) = (0u8, 0u8);
    let (mut since, mut samples, mut ticks) = (crate::time_us(), 0u32, 0u32);
    let mut manual = 0u32;
    let mut solved = 0u32;
    let mut solve_us = 0u64;
    let mut reset_input = false;
    if crate::cpu_count() > 1 {
        Tx::new(1, READY, 8).send(&true);
    }
    move |out: &mut dyn Write| {
        let feel = play.feel(fired, paused);
        let (mut pads, mut held) = ([ZpPad::default(); PORTS], 0u32);
        if reset_input {
            // Keep the restart button's own sample and timestamp together.
            // Discard controls from the intervening loading screen only.
            unsafe { zp_init() };
            reset_input = false;
        }
        // SAFETY: room for every port's pad.
        let n = unsafe { zp_poll(pads.as_mut_ptr(), &mut held) } as usize;
        if n == u32::MAX as usize {
            if let Some(view) = video.pending.take() {
                video.gpu.as_mut().unwrap().draw(world, view, link.view());
                video.drawn += 1;
            }
            return false;
        }
        // The hints name the buttons of the controller last used.
        let mut name = [0u8; 64];
        // SAFETY: room for a controller's name.
        let k = unsafe { zp_pad_name(name.as_mut_ptr(), name.len() as u32) } as usize;
        if name != pad_name {
            pad_name = name;
            play.pad = Make::from_name(core::str::from_utf8(&name[..k.min(64)]).unwrap_or(""));
        }
        // (A test cartridge is built for one make: a headless console has no controller's name.)
        match option_env!("CHOPPER_PAD") {
            Some("playstation") => play.pad = Make::PlayStation,
            Some("nintendo") => play.pad = Make::Nintendo,
            _ => {}
        }
        if !paused && !release { panel.poll(&mut held, &mut pads[..n.min(PORTS)]); }
        let on = |k: u32| held >> k & 1 != 0;
        let chord = |key| pads[..n.min(PORTS)].iter().any(|p| p.buttons & (button::LB | key) == button::LB | key);
        let mode = if on(19) || chord(button::X) {
            1
        } else if on(20) || chord(button::Y) {
            2
        } else if course.is_some() && (on(15) || pads[..n.min(PORTS)].iter().any(|p| p.buttons & button::Y != 0)) {
            3
        } else {
            0
        };
        if !paused && !release && mode != 0 && mode != last_mode {
            let mut fresh = setup;
            let reload = crate::time_us();
            // On one or two CPUs the mixer lives here. Freeze its sample
            // clock while starting the next flight so the stream cannot drain.
            if !paused {
                audio.pause(true);
            }
            if mode == 2 {
                fresh.start = 0;
            }
            if mode == 1 {
                fresh.weather = chopper::warsim::Climate::Clear;
                fresh.wind = chopper::flight::Air::CALM;
                fresh.wind_given = true;
            }
            let data = Prepared { ground: alloc::vec::Vec::new(), reu: restart.reu.clone(), nav: restart.nav.clone() };
            play.restart_demo(fresh, data);
            (clock, aircraft) = link.reset(&mut play);
            panel.selected = Selection::default();
            course = (mode == 1).then(|| {
                let course = course::Course::start(&mut play.game.agent);
                aircraft.place(&mut play.game.agent);
                course
            });
            controls = Controls::new(Options::default());
            (whole, paused, fired, commands, weapons, hint) = (false, false, false, 0, 0, 0);
            video.pending = None;
            reset_input = true;
            spoke = None;
            audio.restart();
            audio.pause(false);
            crate::println!("flight mode {} at tick {} in {} ms", mode, clock, (crate::time_us() - reload) / 1000);
        }
        last_mode = mode;
        let keys = Keys {
            forward: on(0),
            back: on(1),
            left: on(2),
            right: on(3),
            pedal_left: on(4),
            pedal_right: on(5),
            up: on(6),
            down: on(7),
            gun: on(8),
            missile: on(9),
            focus: on(10),
            accept: on(11),
            skip: on(12),
            repeat: on(13),
            cruise: on(14),
            auto: on(15),
            nv: on(16),
            pause: on(17),
        };
        let pads = pads.map(|p| Pad {
            left: (p.left[0], p.left[1]),
            right: (p.right[0], p.right[1]),
            triggers: (p.triggers[0], p.triggers[1]),
            buttons: p.buttons,
        });
        let now = crate::time_us();
        let stamp = unsafe { sample_ms() as u64 };
        let (mut input, shake) = controls.poll_120(&keys, &pads[..n.min(PORTS)], &feel, stamp, whole);
        if paused || release { input.menu_keys |= ((held>>22)&31) as u16; }
        if mode != 0 {
            input.cmd = 0;
        }
        input.quit |= held & ESCAPE != 0;
        if let Some(((low, high), ms)) = shake.motors {
            // SAFETY: the pads' motors.
            unsafe { zp_rumble(low as u32, high as u32, ms) };
        }
        let speech_was_on = play.menu.voice();
        let resume = paused && play.menu.update(input.menu_keys, choose);
        if speech_was_on && !play.menu.voice() {
            audio.stop_speech();
        }
        if paused || release || input.pause {
            release = input.menu_keys != 0;
            input = Input { pause: input.pause, quit: input.quit, menu_keys: input.menu_keys, ..Default::default() };
            commands = 0;
            weapons = 0;
        }
        if input.pause || resume {
            paused = !paused;
            if paused {play.menu.open(input.menu_keys)}
            audio.pause(paused);
        }
        if input.quit {
            crate::power_off(0);
        }
        if input.nv {
            play.toggle_night_vision();
        }
        samples += 1;
        video.pump(&mut play);
        audio.pump();
        link.pump();
        if !paused {
            commands |= input.cmd;
            weapons |= input.bits;
            let before = aircraft.completed_steps();
            let mut cost = 0;
            if whole {
                clock = clock.wrapping_add(1);
                ticks += 1;
                fired = weapons & chopper::agent::input::FIRE != 0;
                let controls = Input { bits: weapons, cmd: commands, ..input };
                let mut step = play.step_using(
                    clock,
                    &controls,
                    Some(input.stick),
                    false,
                    &mut |_| {},
                    out,
                    |g, tick, bits, stick| {
                        let t = crate::time_us();
                        aircraft.fly(g, tick, bits, stick);
                        cost = crate::time_us() - t;
                    },
                );
                link.update(&mut play, &controls, &mut aircraft);
                step.heard.island = link.report.sound;
                hint = hint.saturating_add(1);
                if let Some(run) = &mut course {
                    let playing = !run.done;
                    run.tick(&play.game.agent);
                    if playing && run.done {
                        run.report();
                    }
                }
                if let Some((message, at)) = play.game.radio.shown()
                    && spoke != Some(at)
                {
                    spoke = Some(at);
                    audio.say(message, play.menu.voice());
                }
                if let Some(sid) = step.sid {
                    let writes = sid
                        .iter()
                        .map(|w| SidWrite { chip: w.chip, reg: w.reg, value: w.value, line: w.line })
                        .collect();
                    let mood = chopper_audio::score::Mood::for_war(step.over, step.sites);
                    audio.send(Frame { writes, clock, drive: step.drive, ambience: step.heard }, mood);
                }
                (commands, weapons) = (0, 0);
            } else {
                let t = crate::time_us();
                aircraft.begin(&mut play.game, input.bits, Some(input.stick));
                cost = crate::time_us() - t;
            }
            assert_eq!(aircraft.completed_steps() - before, 1);
            solved += 1;
            solve_us += cost;
            if option_env!("CHOPPER_SCENARIO") == Some("integration")
                && matches!(samples, 1 | 2 | 60 | 120)
            {
                let a = &play.game.agent;
                crate::println!("sample {} sequence {} solved {} world {} pose {:?} velocity {:?} rate {:?}",
                    samples, unsafe { sample_number() }, solved, ticks,
                    [a.u, a.v, a.h, a.yaw, a.pitch, a.roll], a.body.vel, aircraft.angular_velocity());
            }
            if play.game.agent.mode == chopper::agent::MODE_PLAYER {
                manual += 1;
            }
            whole = !whole;
        }
        // Keep the simulation, input and sound clocks running even between pictures.
        if play.menu.rate.due(samples, 120) && video.ready() {
            let mut p = play.picture(clock, &input, paused).0;
            if let Some(run) = &course {
                if !paused {
                    run.hud(&mut p.overlay);
                }
            } else if hint < 900 && !paused {
                let lang = Lang::at(p.overlay.lang as usize);
                let hint=match hint {0..300=>K::FlightHint, 300..600=>K::TrialHint, 600..750=>K::SupplyHint, _=>K::ColdHint};
                for (key, y) in [(hint, 0.35), (K::PauseHint, 0.395)] {
                    p.overlay.texts.push(Text { text: lang.hint(key, Make::at(p.overlay.pad)).into_owned(), x: 0.5, y, align: Align::Centre, colour: AMBER });
                }
            }
            let flight = play.flight(p, link.epoch, clock, panel.selected);
            video.show(flight, link.view());
        }
        if samples == 600 {
            let (mean, silent) = audio.period();
            let seconds = (now - since).max(1) as f64 / 1_000_000.0;
            let drawn = video.frames();
            let _ = writeln!(
                out,
                "controls {:.2} Hz ({} manual), world {:.2} Hz, rendering {:.2} fps, SID {} us/tick, {} PCM frames missed",
                samples as f64 / seconds,
                manual,
                ticks as f64 / seconds,
                drawn as f64 / seconds,
                mean,
                silent
            );
            crate::println!("flight: {} solves, {:.2} Hz, {} us/solve, input sequence {}, {} gaps",
                solved, solved as f64 / seconds, solve_us / u64::from(solved.max(1)),
                unsafe { sample_number() }, unsafe { sample_gaps() });
            (solved, solve_us) = (0, 0);
            if option_env!("CHOPPER_PROFILE").is_some() {
                aircraft.profile(&play.game.agent);
                crate::println!("flight: {} bytes/second", (tx_bytes() as f64 / seconds) as u64);
            }
            let r = &link.report;
            let _ = writeln!(
                out,
                "{} residents, {} homes, {} animals in {} groups, {} shipments, {} purchases, {} meals, {} hungry, {} recoveries, lag {} ticks",
                r.residents,
                r.homes,
                r.animals,
                r.groups,
                r.trips,
                r.sales,
                r.meals,
                r.hungry,
                r.recovered,
                clock.saturating_sub(r.tick)
            );
            if option_env!("CHOPPER_SCENARIO").is_some() {
                let [live, area, closed, diverted, boarded, arrived, returned, trips] = link.report.stats;
                let _ = writeln!(
                    out,
                    "island fire {live}/{area}, closures {closed}, detours {diverted}, boardings {boarded}, sheltered {arrived}, home {returned}, trips {trips}"
                );
            }
            (since, samples, ticks, manual) = (now, 0, 0, 0);
        }
        true
    }
}

/// The most the draw distance may grow to, in times the usual (`quality::reach`), and what it starts
/// at. Zeus has no process environment, so `CHOPPER_REACH` is read when the cartridge is built: 1 keeps
/// the usual distance (a run to be timed against another draws the same things), and `=3` starts at 3
/// times it (a still of the far distance). A scenario's pictures are compared, so it keeps the usual
/// distance too.
fn reach_most() -> (f32, f32) {
    let most = chopper2_render::quality::reach::MAX;
    match option_env!("CHOPPER_REACH") {
        Some(text) if text.starts_with('=') => (most, text[1..].parse().unwrap_or(1.0)),
        Some(text) => (text.parse().map_or(most, |x: f32| x.clamp(1.0, most)), 1.0),
        None if option_env!("CHOPPER_SCENARIO").is_some() => (1.0, 1.0),
        None => (most, 1.0),
    }
}

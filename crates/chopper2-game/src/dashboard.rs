//! The same instruments for play and the camera circuit. This is a read-only model of the
//! airframe's systems. All lags, including the bulbs' afterglow, run on the 60 Hz game clock.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use core::f32::consts::TAU;

use chopper::agent::{self, Agent, LIFT};
use chopper::port::Game;
use chopper::warsim::transport::{HELO_LOAD, HELO_SQUADS, HELO_WOUNDED};
use chopper_world::island::TEXEL_M;
use chopper_world::models::Model;
use chopper2_render::{Camera, Gauges, Own};

use crate::show::{BLUR_FROM, ROTOR_RATE, own_placement, rotor_angle};
use chopper_audio::turbine::run_up;

const LOW_M: f32 = chopper::cockpit::LOW_ALT as f32 / 256.0 * TEXEL_M;
const COLD: f32 = 20.0;

#[derive(Clone, Copy, Default)]
struct Sample {
    knots: f32,
    agl_m: f32,
    climb_fpm: f32,
    bank: f32,
    collective: f32,
    pedal: f32,
    acceleration: f32,
    controls: f32,
    payload: f32,
    damage: f32,
    airborne: bool,
    auto: bool,
    sea: bool,
    cruise: bool,
    lock: bool,
    nv: bool,
    threat: bool,
    message_at: Option<u32>,
}

impl Sample {
    fn flight(a: &Agent) -> Self {
        let floor = if a.deck == agent::ON_DECK {
            chopper::deck::DECK_TOP + if a.body.solved { agent::EYE } else { agent::DECK_EYE }
        } else {
            agent::EYE + agent::ground_under(a.u, a.v)
        };
        let agl_m = (a.h - floor).max(0.0) * TEXEL_M;
        // The pilot stays in the grounded mode for the straight-up part of takeoff.
        // On land settle() clears velocity during that time, even as the collective lifts us.
        let climb = if !a.body.solved && a.grounded != 0 { a.climb.max(0.0) } else { a.body.vel[2] };
        // The flight controller commands climb rate. Estimate the pitch change
        // about hover trim, easing back towards hover as the landing is cushioned.
        let mut collective = (a.climb / (40.0 / 256.0)).clamp(-1.0, 1.0);
        if collective < 0.0 && climb < 0.0 {
            collective *= (agl_m / 15.0).min(1.0);
        }
        let rates = a.body.rate[0].abs() + a.body.rate[1].abs() + a.pedal.abs();
        Self {
            knots: a.speed.max(0.0) * 160.0, // The game's cruise of half a texel a tick is 80 knots.
            agl_m,
            climb_fpm: climb * TEXEL_M * 60.0 * 196.85,
            bank: a.roll,
            collective,
            pedal: (a.pedal / agent::PEDAL_RATE).clamp(-1.0, 1.0),
            // The pitch-driven airspeed lag in flight::integrate.
            acceleration: ((-a.pitch * chopper::flight::SPEED_PER_PITCH - a.speed) / 0.20).clamp(0.0, 1.0),
            controls: (rates / agent::PEDAL_RATE + 0.5 * collective.abs()).min(1.0),
            airborne: a.grounded == 0 || agl_m > 0.01,
            auto: a.mode == agent::MODE_AUTO,
            sea: a.off_map() > agent::SEA_WARN,
            cruise: a.cruise,
            ..Self::default()
        }
    }

    /// Fraction of rated torque. Hover is expensive, then translational lift helps until
    /// drag takes over. Pulling collective, banking and carrying a load all cost power.
    fn demand(self) -> f32 {
        if !self.airborne {
            return 0.21;
        }
        let speed = (self.knots / 80.0).min(1.5);
        let bank = (self.bank.abs() / agent::PLAYER_BANK_MAX).min(1.4);
        (0.66 - 0.19 * (self.knots / 26.0).min(1.0) + 0.12 * speed * speed
            + 0.32 * self.collective + 0.16 * bank * bank + 0.12 * self.acceleration
            + 0.14 * self.payload + 0.08 * self.damage).clamp(0.15, 1.18)
    }
}

/// Keep the incandescent filament's temperature across changes of direction. Reach 90% in
/// three ticks on the way up, 10% in five on the way down, and settle below an RGB step.
fn filament(level: f32, on: bool) -> f32 {
    let aim = if on { 1.0 } else { 0.0 };
    let next = level + (aim - level) * if on { 0.536 } else { 0.369 };
    if (next - aim).abs() < 1.0 / 255.0 { aim } else { next }
}

pub struct Dashboard {
    g: Gauges,
    collective: f32,
    pedal: f32,
    tick: u32,
    lamp_test: Option<u32>,
    governor: f32,
    turns: f64,
    respawn: bool,
    preview_height: Option<f32>,
}

impl Dashboard {
    /// The initial second *seen* on the deck is the bulb check. A start in flight skips it.
    pub fn new(start: u32) -> Self {
        Self {
            g: Gauges { turbine_temp: COLD, oil_temp: COLD, transmission_temp: COLD, ..Gauges::default() },
            collective: 0.0, pedal: 0.0,
            tick: 0, lamp_test: (start < LIFT).then_some(start),
            governor: 0.0, turns: 0.0, respawn: false, preview_height: None,
        }
    }

    /// Sample a completed simulation frame, including frames played without drawing.
    pub fn update(&mut self, game: &mut Game, nv: bool) {
        if game.agent.t == self.tick {
            return;
        }
        let damage = game.player().damage;
        let a = &game.agent;
        let mut s = Sample::flight(a);
        s.damage = (damage as f32 / chopper::combat::DOWN as f32).min(1.0);
        s.lock = game.seeker.locked();
        s.nv = nv;
        if let Some(w) = game.war.as_ref() {
            let h = &w.helo;
            s.payload = (h.stock.1 as f32 / HELO_LOAD as f32 + h.wounded as f32 / HELO_WOUNDED as f32
                + h.squads.len() as f32 / HELO_SQUADS as f32).min(1.0);
            (s.threat, s.message_at) = game.radio.indicators(a.t);
        }
        self.advance(a.t, s);
        // The crash is shown for one frame. The replacement is already running at the
        // next tick, with the same game clock, even if a half-stick sample placed it.
        self.respawn = matches!(a.deck, agent::PLACE_HOME | agent::PLACE_CARRIER);
    }

    /// The fly camera has no war or engine startup. Begin in trim and measure climb from
    /// height above sea level, so passing over a hill doesn't deflect the VSI.
    pub fn preview(&mut self, tick: u32, cam: &Camera, speed_m_s: f32, agl_m: f32, nv: bool) -> Gauges {
        let now = LIFT + tick;
        if self.preview_height.is_none() {
            self.tick = now - 1;
            self.respawn = true;
            self.lamp_test = None;
        }
        if now > self.tick {
            let dy = cam.eye.y - self.preview_height.replace(cam.eye.y).unwrap_or(cam.eye.y);
            let climb_fpm = dy * 60.0 * 196.85 / (now - self.tick) as f32;
            self.advance(now, Sample {
                knots: speed_m_s * 1.944, agl_m: agl_m.max(0.0), climb_fpm, bank: cam.roll,
                collective: (climb_fpm / 15000.0).clamp(-1.0, 1.0),
                airborne: agl_m > 0.0, auto: speed_m_s > 0.0, nv, ..Sample::default()
            });
        }
        self.gauges(cam)
    }

    /// The same completed instrument tick drives both the needles and the audio.
    pub fn drive(&self, bank: f32) -> chopper_audio::turbine::Drive {
        let g = &self.g;
        chopper_audio::turbine::Drive {
            engine: g.engine, rotor: g.rotor, torque: g.torque, knots: g.airspeed,
            agl: g.altitude, sink: -g.climb, bank,
            collective: self.collective, pedal: self.pedal,
        }
    }

    /// The head can move between whole ticks. Read attitude from the airframe camera.
    pub fn gauges(&self, cam: &Camera) -> Gauges {
        Gauges { heading: cam.yaw.rem_euclid(TAU), pitch: cam.pitch, roll: cam.roll, ..self.g }
    }

    pub fn own<'a>(&self, model: &'a Model, cam: &Camera) -> Own<'a> {
        Own { model, to_world: own_placement(cam), rotor: rotor_angle(self.turns), blur: self.g.rotor as f64 >= BLUR_FROM }
    }

    fn advance(&mut self, now: u32, s: Sample) {
        let demand = s.demand();
        while self.tick < now {
            self.tick += 1;
            let t = self.tick;
            let g = &mut self.g;
            let warm = core::mem::take(&mut self.respawn);
            let lag = |x: f32, target: f32, ticks: f32| if warm { target } else { x + (target - x) / ticks };

            g.airspeed = s.knots;
            g.altitude = s.agl_m * 3.281;
            g.climb = s.climb_fpm;
            self.collective = if s.airborne { s.collective } else { 0.0 };
            self.pedal = s.pedal;

            // During the 80 s run-up the engine leads as it
            // spins up the rotor. Once coupled, inertia carries the rotor through changes
            // of demand while the governor catches up. Damage reduces the power reserve.
            if t <= LIFT {
                let start = run_up(t as f64 / 60.0);
                g.rotor = start.rotor as f32;
                g.engine = start.engine;
                self.turns = ROTOR_RATE * start.full_speed_seconds;
                self.governor = demand;
            } else {
                self.governor = lag(self.governor, demand, 38.0);
                let deficit = (demand - (1.03 - 0.42 * s.damage)).max(0.0);
                let transient = demand - self.governor;
                let engine = 1.0 + 0.045 * transient - 0.20 * deficit;
                let rotor = 1.0 - 0.115 * transient - 0.28 * deficit;
                g.engine = lag(g.engine, engine.clamp(0.80, 1.03), 5.0);
                g.rotor = lag(g.rotor, rotor.clamp(0.78, 1.035), 9.0);
                self.turns += ROTOR_RATE * g.rotor as f64 / 60.0;
            }

            // Shaft power and fuel change first. The turbine, oil and gearbox each
            // store progressively more heat and cool in the slipstream.
            g.torque = lag(g.torque, demand * g.engine, 7.0);
            g.fuel_flow = lag(g.fuel_flow, 0.18 * g.engine + 0.80 * g.torque + 0.12 * s.damage, 11.0);
            let cooling = (s.knots / 80.0).min(1.5);
            let exhaust = COLD + 310.0 * g.engine + 465.0 * g.fuel_flow + 75.0 * s.damage;
            g.turbine_temp = lag(g.turbine_temp, exhaust, 72.0);
            let oil = COLD + (g.turbine_temp - COLD) * 0.11 + 28.0 * s.damage - 6.0 * cooling;
            let gearbox = COLD + 25.0 * g.rotor + 55.0 * g.torque + 32.0 * s.damage - 8.0 * cooling;
            g.oil_temp = lag(g.oil_temp, oil, 12.0 * 60.0);
            g.transmission_temp = lag(g.transmission_temp, gearbox, 23.0 * 60.0);
            let pressure = 1.0 - 0.0025 * (g.oil_temp - 80.0) - 0.39 * s.damage;
            g.oil_pressure = lag(g.oil_pressure, g.engine * pressure, 15.0);
            let hydraulic = 1.01 - 0.16 * s.controls - 0.35 * s.damage;
            g.hydraulic_pressure = lag(g.hydraulic_pressure, g.rotor * hydraulic, 9.0);

            let starter = t < LIFT;
            let generator = g.engine >= 0.60;
            let ap = s.airborne && s.auto;
            let switches = [starter, generator, ap, s.cruise, s.lock, s.nv];
            for (lever, up) in g.switches.iter_mut().zip(switches) {
                let target = up as u8 as f32;
                *lever = if warm { target } else { *lever + (target - *lever).clamp(-0.2, 0.2) };
            }

            let age = s.message_at.and_then(|at| t.checked_sub(at));
            let radio = age.is_some_and(|age| age >= 60 || age % 16 < 8);
            let threat = s.threat && t % 12 < 6;
            let lamps = [g.rotor < 0.95, s.airborne && s.agl_m < LOW_M, ap, s.sea, s.payload > 0.0, threat, radio];
            // Keep every filament cold during a skipped deck run-up. Otherwise the
            // low-RPM warning would already be glowing when the other six light up.
            let test = self.lamp_test.filter(|&start| t <= start + 60).map(|start| t > start);
            for (level, active) in g.lamps.iter_mut().zip(lamps) {
                let on = test.unwrap_or(active);
                *level = if warm { on as u8 as f32 } else { filament(*level, on) };
            }
            let draw = |active, fraction| if active { fraction } else { 0.0 };
            let load = 0.29 + draw(starter, 0.13) + draw(ap, 0.10) + draw(age.is_some(), 0.16)
                + draw(s.lock, 0.10) + draw(s.nv, 0.14) + 0.015 * g.lamps.iter().sum::<f32>();
            g.generator_load = lag(g.generator_load, if generator { load } else { 0.0 }, 9.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show::{rotor_speed, rotor_turns};

    fn cruise() -> Sample {
        Sample { knots: 80.0, agl_m: 120.0, airborne: true, auto: true, ..Sample::default() }
    }

    #[test]
    fn the_bulbs_warm_cool_and_reverse_without_a_jump() {
        let mut x = 0.0;
        for _ in 0..3 {
            let next = filament(x, true);
            assert!(next > x && next < 1.0);
            x = next;
        }
        assert!((x - 0.9).abs() < 0.002);
        let cooling = filament(x, false);
        let warming = filament(cooling, true);
        assert!(cooling < warming && warming < x && warming > filament(0.0, true));
        x = 1.0;
        for _ in 0..5 {
            x = filament(x, false);
        }
        assert!((x - 0.1).abs() < 0.002);
    }

    #[test]
    fn bulb_check_runs_for_the_first_visible_second_of_a_deck_start_only() {
        for start in [0, 75 * 60] {
            let mut d = Dashboard::new(start);
            let deck = Sample::default();
            d.advance(start, deck);
            assert_eq!(d.g.lamps, [0.0; 7]);
            d.advance(start + 1, deck);
            assert_eq!(d.g.lamps, [filament(0.0, true); 7]);
            d.advance(start + 60, deck);
            assert_eq!(d.g.lamps, [1.0; 7]);
            d.advance(start + 61, deck);
            assert_eq!(d.g.lamps[4], filament(1.0, false));
            d.advance(start + 80, deck);
            assert_eq!(d.g.lamps[4], 0.0);
        }
        let mut d = Dashboard::new(6000);
        d.advance(6001, cruise());
        assert_eq!(d.g.lamps, [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn simultaneous_warnings_and_the_radio_keep_their_own_cadence() {
        let mut d = Dashboard::new(6000);
        d.advance(6000, cruise());
        let s = Sample { sea: true, agl_m: 22.0, payload: 0.5, threat: true, message_at: Some(6001), ..cruise() };
        d.advance(6005, s);
        assert!(d.g.lamps[1..].iter().all(|x| *x > 0.97));
        d.advance(6008, s);
        assert!(d.g.lamps[5] < 0.3 && d.g.lamps[6] > 0.99);
        d.advance(6013, s);
        assert!(d.g.lamps[5] > 0.7 && d.g.lamps[6] < 0.12);
        d.advance(6080, s);
        assert_eq!(d.g.lamps[6], 1.0);
        d.advance(6100, Sample::default());
        assert_eq!(d.g.lamps, [0.0; 7]);
    }

    #[test]
    fn engine_leads_then_the_governor_recovers_under_load() {
        let mut d = Dashboard::new(0);
        for (second, rpm) in [(45, 0.50), (60, 0.78), (75, 0.96)] {
            d.advance(second * 60, Sample::default());
            assert_eq!(d.drive(0.).rotor, rpm);
            assert_eq!(d.g.rotor, rotor_speed(second * 60) as f32);
            assert_eq!(d.turns, rotor_turns(second * 60));
            assert!(d.g.engine > d.g.rotor);
        }
        assert!(d.g.lamps[0] < 0.01);
        assert_eq!(d.g.switches, [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        d.advance(LIFT, Sample::default());
        assert_eq!((d.g.engine, d.g.rotor, d.turns), (1.0, 1.0, rotor_turns(LIFT)));
        let before = d.g;
        let lift = Sample { knots: 0.0, collective: 0.6, controls: 1.0, pedal: -0.4, ..cruise() };
        d.advance(LIFT + 16, lift);
        assert_eq!((d.drive(0.).collective, d.drive(0.).pedal), (0.6, -0.4));
        assert!(d.g.engine > 1.0 && d.g.rotor < 0.97);
        assert!(d.turns < rotor_turns(LIFT + 16) && d.turns > rotor_turns(LIFT));
        assert!(d.g.torque > before.torque && d.g.fuel_flow > before.fuel_flow);
        assert!(d.g.hydraulic_pressure < before.hydraulic_pressure);
        assert!(d.g.turbine_temp > before.turbine_temp + 10.0);
        assert!(d.g.oil_temp - before.oil_temp < 1.0 && d.g.transmission_temp - before.transmission_temp < 1.0);
        d.advance(LIFT + 600, lift);
        assert!((d.g.rotor - 1.0).abs() < 0.001 && (d.g.engine - 1.0).abs() < 0.001);
        assert!(d.g.oil_temp > before.oil_temp + 5.0 && d.g.transmission_temp > before.transmission_temp + 5.0);
        assert_eq!(d.g.switches, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn approach_cushion_and_touchdown_change_blade_load() {
        let floor = agent::DECK_EYE + chopper::deck::DECK_TOP;
        let mut a = Agent { t: LIFT + 60, deck: agent::ON_DECK, grounded: 0,
            h: floor + 20. / TEXEL_M, climb: -24. / 256., pedal: agent::PEDAL_RATE, ..Agent::new() };
        a.body.vel[2] = -0.02;
        let descent = Sample::flight(&a);
        a.h = floor + 2. / TEXEL_M;
        let cushion = Sample::flight(&a);
        assert!(cushion.collective > descent.collective && cushion.demand() > descent.demand());
        let mut d = Dashboard::new(LIFT);
        d.advance(LIFT + 60, descent);
        assert_eq!(d.drive(0.).pedal, 1.);
        d.advance(LIFT + 75, cushion);
        let flare = d.drive(0.);
        assert!(flare.rotor < 1. && flare.collective > descent.collective);
        a.grounded = 1;
        a.h = floor;
        a.climb = 0.;
        d.advance(LIFT + 120, Sample::flight(&a));
        let deck = d.drive(0.);
        assert_eq!(deck.collective, 0.);
        assert!(deck.torque < flare.torque && deck.rotor > flare.rotor);
    }

    #[test]
    fn payload_damage_and_repair_change_indications() {
        let mut d = Dashboard::new(6000);
        d.advance(6000, cruise());
        let healthy = d.g;
        let heavy = Sample { payload: 1.0, collective: 0.8, bank: 0.4, ..cruise() };
        assert!(heavy.demand() > Sample { payload: 0.0, ..heavy }.demand());
        d.advance(6600, Sample { damage: 0.95, ..heavy });
        assert!(d.g.oil_pressure < healthy.oil_pressure && d.g.hydraulic_pressure < healthy.hydraulic_pressure);
        assert_eq!((d.g.lamps[0], d.g.lamps[4]), (1.0, 1.0));
        let hot = d.g;
        d.advance(7800, Sample::default());
        assert!(d.g.oil_temp < hot.oil_temp && d.g.transmission_temp < hot.transmission_temp);
        assert!(d.g.oil_pressure > hot.oil_pressure && d.g.hydraulic_pressure > hot.hydraulic_pressure);
        assert_eq!(d.g.lamps, [0.0; 7]);
    }

    #[test]
    fn batching_ticks_and_redrawing_do_not_change_the_readings() {
        let mut single = Dashboard::new(4500);
        let mut batched = Dashboard::new(4500);
        for (now, s) in [(LIFT, Sample::default()), (5100, cruise()),
            (5123, Sample { auto: false, cruise: true, lock: true, nv: true, message_at: Some(5103), ..cruise() })] {
            while single.tick < now {
                single.advance(single.tick + 1, s);
            }
            batched.advance(now, s);
            batched.advance(now, Sample::default());
            assert_eq!(batched.g, single.g);
            assert_eq!(batched.turns, single.turns);
        }
        assert_eq!(single.g.switches, [0.0, 1.0, 0.0, 1.0, 1.0, 1.0]);
        assert!(single.g.generator_load > 0.60);
    }

    #[test]
    fn the_panel_reads_the_hold_incoming_fire_and_received_radio() {
        use alloc::sync::Arc;
        use chopper::warsim::{Event, Map, Setup, War, kinds::Kind};
        let island = chopper_world::island::generate_war(1983);
        let terrain = crate::war::terrain(&chopper_world::Heightfield::build(&island));
        let map = Map::new(terrain, crate::war::layout(&island));
        let mut game = Game::from_image(vec![0; chopper::format::REU_SIZE as usize]);
        game.agent = Agent { t: 6000, h: agent::EYE + 2.0, u: -160.0, grounded: 0, ..Agent::new() };
        game.set_war(Some(War::new(Arc::new(map), Setup { seed: 1983, swap: false })));
        let war = game.war.as_mut().unwrap();
        war.helo.wounded = 2;
        let shot = Event::AtPilot { from: (0.0, 0.0, 0.0), at: game.agent.pos(), hit: false, kind: Kind::Aa };
        game.radio.hear(war, &shot, 6000);
        game.radio.voiced = true;
        game.radio.tick(6000);
        let mut d = Dashboard::new(6000);
        d.advance(6000, cruise());
        game.agent.t += 1;
        d.update(&mut game, false);
        assert!(d.g.lamps[1..6].iter().all(|x| *x > 0.0));
        assert_eq!(d.g.lamps[6], 0.0); // Waiting for the voice.
        let message = game.radio.waiting().next().unwrap().clone();
        game.radio.ready(message);
        game.agent.t += 1;
        game.radio.tick(game.agent.t);
        d.update(&mut game, false);
        assert!(d.g.lamps[6] > 0.0);
        game.war.as_mut().unwrap().helo.wounded = 0;
        game.agent.t += chopper::radio::SHOW + 20;
        game.radio.tick(game.agent.t);
        d.update(&mut game, false);
        assert_eq!(d.g.lamps[4..], [0.0; 3]);
    }

    #[test]
    fn a_preview_measures_climb_without_inventing_combat() {
        let mut d = Dashboard::new(0);
        let mut cam = Camera { eye: chopper_world::math::Vec3::new(0.0, 120.0, 0.0),
            yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 1.0, aspect: 1.6, near: 1.0, far: 1000.0 };
        let initial = d.preview(0, &cam, 60.0, 100.0, false);
        assert_eq!(initial.lamps, [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        let over_hill = d.preview(60, &cam, 60.0, 30.0, false);
        assert_eq!(over_hill.climb, 0.0);
        assert!(over_hill.altitude < initial.altitude);
        cam.eye.y += 2.0;
        let up = d.preview(120, &cam, 60.0, 32.0, false);
        assert!((up.climb - 393.7).abs() < 0.01);
        assert_eq!(up, d.preview(120, &cam, 60.0, 32.0, false));
    }

    #[test]
    fn deck_clearance_half_ticks_and_replacement_aircraft() {
        let mut game = Game::from_image(vec![0; chopper::format::REU_SIZE as usize]);
        let mut d = Dashboard::new(6000);
        game.agent = Agent { t: LIFT, deck: agent::ON_DECK, h: agent::DECK_EYE + chopper::deck::DECK_TOP, ..Agent::new() };
        d.update(&mut game, false);
        assert_eq!(d.g.altitude, 0.0);
        let before = d.g;
        game.agent.h += 0.04;
        d.update(&mut game, false);
        assert_eq!(d.g, before);
        game.agent.t += 1;
        game.agent.climb = 0.08;
        d.update(&mut game, false);
        assert!(d.g.altitude > 0.0 && d.g.climb > 0.0 && d.g.lamps[1] > 0.0);
        game.agent.t += 1;
        game.agent.reset();
        d.update(&mut game, false);
        game.agent = Agent { t: LIFT + 3, ..Agent::new() };
        d.update(&mut game, false);
        assert_eq!(d.g.lamps, [0.0; 7]);
        assert_eq!(d.g.rotor, 1.0);
        assert_eq!(d.g.torque, Sample::default().demand());
    }
}

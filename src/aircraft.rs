//! The pilot requests motion. Only Rapier advances position, attitude and
//! momentum. The game clock still counts 60 Hz ticks of two rotor samples.
use crate::physics::{Batch, dimensions, xyz};
use alloc::vec::Vec;
use chopper::{
    agent::{self, Agent, Stick},
    deck::{DECK_HALF, DECK_TOP, Fleet},
    flight,
    port::Game,
};
use chopper_world::{island::TEXEL_M as M, math::Vec3 as V};
use chopper2_game::life::turbo::{Impact, RoadFrame, RoadScene, Vehicle};
use crate::rapier3d::*;
#[path = "checks.rs"]
pub mod checks;
#[path = "surfaces.rs"]
mod surfaces;

const UP: V = V::new(0., 1., 0.);
const DT: f32 = 1. / 120.;
const SPEED: f32 = M * 60.;
const HEIGHT: f32 = 2.15;
const GRAVITY: f32 = 32.;
const MASS: f32 = 8. * 1.45 * 1.1 * 3.45 * 60.;
const HULL: u32 = 1;
const FUSELAGE: u32 = 2;
const LEFT: u32 = 3;
const RIGHT: u32 = 4;
const TAIL: u32 = 5;
const ROTOR: u32 = 6;
const SHIP: u32 = 7;
const DECK: u32 = 8;

fn ground(x: f32, z: f32) -> f32 {
    agent::ground_under(x / M, z / M) * M
}
fn yaw_q(y: f32) -> [f32; 4] {
    [0., (y * 0.5).sin(), 0., (y * 0.5).cos()]
}
fn attitude(yaw: f32, pitch: f32, roll: f32) -> [f32; 4] {
    let (y, w) = (yaw * 0.5).sin_cos();
    let (x, u) = (-pitch * 0.5).sin_cos();
    let (z, v) = (roll * 0.5).sin_cos();
    [w * x * v + y * u * z, y * u * v - w * x * z, w * u * z - y * x * v, w * u * v + y * x * z]
}
fn rotate(q: [f32; 4], v: V) -> V {
    let u = V::new(q[0], q[1], q[2]);
    v + u.cross(v * q[3] + u.cross(v)) * 2.
}
fn vector(v: [f32; 4]) -> V {
    V::new(v[0], v[1], v[2])
}
fn centre(a: &Agent) -> V {
    V::new(a.u * M, (a.h - agent::EYE) * M + HEIGHT, a.v * M)
}
fn deck_at(t: u32, half: bool) -> (V, f32) {
    let d = Fleet::get().deck(t);
    let mut p = V::new(d.u * M, DECK_TOP * M - 1., d.v * M);
    let mut y = d.yaw;
    if half {
        let next = Fleet::get().deck(t + 1);
        p.x = (p.x + next.u * M) * 0.5;
        p.z = (p.z + next.v * M) * 0.5;
        y += chopper::math::wrap(next.yaw - y) * 0.5;
    }
    (p, y)
}

struct Proxy {
    car: Vehicle,
    id: u32,
    start: V,
    yaw: f32,
    turn: f32,
}

impl Proxy {
    fn end(&self) -> V {
        self.car.p + self.car.velocity * 0.1
    }
    fn position(&self, fraction: f32) -> V {
        let mut q = self.start + (self.end() - self.start) * fraction;
        q.y = ground(q.x, q.z) + dimensions(self.car.form)[1];
        q
    }
}

pub struct Aircraft<'w> {
    b: Batch<3>,
    land: surfaces::Surfaces<'w>,
    id: u32,
    live: bool,
    half: bool,
    omega: V,
    deck_velocity: V,
    settled: u32,
    debounce: u32,
    blades: u32,
    jolt: f32,
    proxies: Vec<Proxy>,
    traffic_age: u32,
    pub hits: Vec<Impact>,
    strikes: u32,
    impacts: u32,
}

impl<'w> Aircraft<'w> {
    pub fn new(world: &'w chopper_world::World, scene: RoadScene) -> Self {
        let mut b = Batch::new(120);
        b.push(Command { op: op::GRAVITY, p: xyz(UP * (-GRAVITY)), ..Default::default() });
        b.push(Command { op: op::TUNE, a: 6, b: 4, ..Default::default() });
        Self {
            b,
            land: surfaces::Surfaces::new(world, scene),
            id: DECK,
            live: false,
            half: false,
            omega: V::default(),
            deck_velocity: V::default(),
            settled: 0,
            debounce: 0,
            blades: 0,
            jolt: 0.,
            proxies: Vec::new(),
            traffic_age: 0,
            hits: Vec::new(),
            strikes: 0,
            impacts: 0,
        }
    }

    pub fn completed_steps(&self) -> u64 {
        assert!(!self.b.in_flight());
        self.b.steps()
    }

    pub fn angular_velocity(&self) -> [f32; 3] {
        [self.omega.x, self.omega.y, self.omega.z]
    }

    pub fn place(&mut self, a: &mut Agent) {
        a.body.solved = true;
        self.omega = V::default();
        self.settled = 0;
        self.debounce = 0;
        self.blades = 0;
        self.jolt = 0.;
        let (deck, yaw) = deck_at(a.t, false);
        let next = deck_at(a.t + 1, false).0;
        let v = if a.deck == agent::ON_DECK {
            a.h = DECK_TOP + agent::EYE;
            (next - deck) * 60.
        } else {
            a.h = a.h.max(agent::ground_under(a.u, a.v) + agent::EYE);
            V::new(a.body.vel[0], a.body.vel[2], a.body.vel[1]) * SPEED
        };
        a.body.vel = [v.x / SPEED, v.z / SPEED, v.y / SPEED];
        a.body.hold = a.h;
        let p = xyz(centre(a) + UP * 0.005);
        let q = attitude(a.yaw, a.pitch, a.roll);
        let b = &mut self.b;
        if self.live {
            b.push(Command { op: op::POSE, id: HULL, p, q, ..Default::default() });
            b.push(Command { op: op::VELOCITY, id: HULL, v: xyz(v), ..Default::default() });
            b.push(Command { op: op::POSE, id: SHIP, p: xyz(deck), q: yaw_q(yaw), ..Default::default() });
            return;
        }
        self.live = true;
        b.push(Command {
            op: op::BODY,
            id: HULL,
            p,
            q,
            v: xyz(v),
            flags: flag::CCD | flag::NO_SLEEP,
            ..Default::default()
        });
        // Low-density accessories leave the main box in charge of inertia.
        for (id, p, ext, density) in [
            (FUSELAGE, V::default(), [1.45, 1.1, 3.45], 60.),
            (LEFT, V::new(-2.25, 0.14 - HEIGHT, 0.), [0.14, 0.14, 2.58], 1.),
            (RIGHT, V::new(2.25, 0.14 - HEIGHT, 0.), [0.14, 0.14, 2.58], 1.),
            (TAIL, V::new(0., 0.96, -6.25), [0.34, 0.46, 3.24], 0.1),
        ] {
            b.push(Command {
                op: op::COLLIDER,
                id,
                a: HULL,
                kind: kind::BOX,
                p: xyz(p),
                flags: flag::EVENTS | flag::FORCES,
                params: [ext[0], ext[1], ext[2], 0.75, 0.20, density, 0., 0.],
                ..Default::default()
            });
        }
        // The swept disc detects blade clips without wedging a solid rotor
        // in the canopy or adding a sixteen metre flywheel to the body.
        b.push(Command {
            op: op::COLLIDER,
            id: ROTOR,
            a: HULL,
            kind: kind::CYLINDER,
            p: [0., 5.2 - HEIGHT, -0.6, 0.],
            flags: flag::SENSOR | flag::EVENTS,
            params: [0.16, 8., 0., 0., 0., 0.0001, 0., 0.],
            ..Default::default()
        });
        b.push(Command {
            op: op::BODY,
            id: SHIP,
            kind: kind::POSITION,
            p: xyz(deck),
            q: yaw_q(yaw),
            ..Default::default()
        });
        b.push(Command {
            op: op::COLLIDER,
            id: DECK,
            a: SHIP,
            kind: kind::BOX,
            params: [DECK_HALF.0 * M, 1., DECK_HALF.1 * M, 0.95, 0.08, 0., 0., 0.],
            ..Default::default()
        });
    }
    pub fn traffic(&mut self, frame: RoadFrame) {
        self.land.roads(frame);
        self.traffic_age = 0;
    }
    fn vehicles(&mut self, p: V) {
        let cars = &self.land.frame.vehicles;
        let b = &mut self.b;
        if self.traffic_age == 0 {
            self.proxies.retain(|proxy| {
                if cars.iter().any(|c| c.id == proxy.car.id && (c.p.x - p.x).abs() < 180. && (c.p.z - p.z).abs() < 180.)
                {
                    true
                } else {
                    b.push(Command { op: op::REMOVE, id: proxy.id, ..Default::default() });
                    false
                }
            });
            for &car in cars {
                if (car.p.x - p.x).abs() >= 180. || (car.p.z - p.z).abs() >= 180. {
                    continue;
                }
                let yaw = car.dir.x.atan2(car.dir.z);
                if let Some(proxy) = self.proxies.iter_mut().find(|u| u.car.id == car.id) {
                    // Distribute prediction error over all twelve samples.
                    // A tow (or reset) must never sweep through the aircraft.
                    proxy.start = proxy.end();
                    proxy.yaw += proxy.turn;
                    proxy.turn = chopper::math::wrap(yaw - proxy.yaw);
                    proxy.car = car;
                    if (car.p - proxy.start).length() > 5. {
                        proxy.start = car.p;
                        proxy.yaw = yaw;
                        proxy.turn = 0.;
                        b.push(Command {
                            op: op::POSE,
                            id: proxy.id,
                            p: xyz(proxy.position(0.)),
                            q: yaw_q(yaw),
                            ..Default::default()
                        });
                    }
                    continue;
                }
                let [w, h, l] = dimensions(car.form);
                let id = self.id + 1;
                self.id += 2;
                let proxy = Proxy { car, id, start: car.p, yaw, turn: 0. };
                b.push(Command {
                    op: op::BODY,
                    id,
                    kind: kind::POSITION,
                    p: xyz(proxy.position(0.)),
                    q: yaw_q(yaw),
                    ..Default::default()
                });
                b.push(Command {
                    op: op::COLLIDER,
                    id: id + 1,
                    a: id,
                    kind: kind::BOX,
                    params: [w, h, l, 0.5, 0.2, 0., 0., 0.],
                    ..Default::default()
                });
                self.proxies.push(proxy);
            }
        }
        self.traffic_age = (self.traffic_age + 1).min(12);
        let fraction = self.traffic_age as f32 / 12.;
        for proxy in &self.proxies {
            let p = xyz(proxy.position(fraction));
            let q = yaw_q(proxy.yaw + proxy.turn * fraction);
            b.push(Command { op: op::KINEMATIC, id: proxy.id, p, q, ..Default::default() });
        }
    }
    /// The in-cart solver
    /// advances on finish(), so complete it before waiting for more input.
    pub fn begin(&mut self, g: &mut Game, bits: u8, stick: Option<Stick>) {
        assert!(!self.half);
        self.submit(g, bits, stick);
        self.resolve(g);
        self.half = true;
    }
    pub fn fly(&mut self, g: &mut Game, clock: u32, bits: u8, stick: Option<Stick>) {
        let before = g.agent.t;
        while g.agent.t < clock {
            if !self.half {
                self.begin(g, bits, stick);
            }
            if self.b.in_flight() {
                self.resolve(g);
            }
            self.submit(g, bits, stick);
            self.resolve(g);
            self.half = false;
            g.agent.t += 1;
        }
        g.after_flight(before);
    }

    fn submit(&mut self, g: &mut Game, bits: u8, stick: Option<Stick>) {
        let spawn = !self.live || g.agent.deck >= agent::PLACE_CARRIER;
        let f = g.pilot_sample(bits, stick);
        let a = &mut g.agent;
        if spawn {
            self.place(a);
        }
        let p = centre(a);
        self.land.update(&mut self.b, &mut self.id, p);
        self.vehicles(p);
        let (deck, yaw) = deck_at(a.t + u32::from(self.half), !self.half);
        let old = deck_at(a.t, self.half).0;
        self.deck_velocity = (deck - old) * (1. / DT);
        self.b.push(Command { op: op::KINEMATIC, id: SHIP, p: xyz(deck), q: yaw_q(yaw), ..Default::default() });
        self.controls(a, f, p, deck, yaw);
        self.b.submit(1);
    }

    fn controls(&mut self, a: &mut Agent, f: flight::Forces, p: V, deck: V, yaw: f32) {
        let (sn, cs) = a.yaw.sin_cos();
        let forward = V::new(sn, 0., cs);
        let side = V::new(cs, 0., -sn);
        let angle = attitude(a.yaw, a.pitch, a.roll);
        let on_deck = a.deck == agent::ON_DECK;
        let on_ground = a.grounded != 0;
        let offset = rotate(yaw_q(-yaw), p - deck);
        let over_deck =
            on_deck || (offset.x.abs() < DECK_HALF.0 * M && offset.z.abs() < DECK_HALF.1 * M && offset.y >= 1.);
        let surface = if over_deck { deck.y + 1. } else { ground(p.x, p.z) };
        let agl = (p.y - HEIGHT - surface).max(0.);
        let v = V::new(a.body.vel[0], a.body.vel[2], a.body.vel[1]) * SPEED;
        let wind = V::new(f.push[0], 0., f.push[1]) * SPEED;
        let landing = a.action == agent::action::LAND;
        let mut acc;
        if on_ground {
            let mut aim = V::default();
            if on_deck {
                let (s, c) = yaw.sin_cos();
                let desired = deck + V::new(a.du * c + a.dv * s, 0., a.dv * c - a.du * s) * M;
                aim = self.deck_velocity + (desired - p) * 4.;
            }
            acc = (aim - v) * 12.;
            a.body.hold = a.h;
            acc.y = if a.climb > 0. && a.t >= agent::LIFT { GRAVITY + (a.climb * SPEED - v.y) * 12. } else { 0. };
        } else {
            // Turbo's cyclic response is scaled to 240 m/s at cruise. Use
            // actual pitch and relative velocity for lift and body-axis drag.
            // A level disc holds a hover. Rectifying the tiny signed attitude
            // noise into forward-only thrust would create a permanent creep.
            let cruise = if a.body.cmd[1].abs() < 0.001 && a.pitch.abs() < 0.025 {
                0.
            } else {
                (-a.pitch * flight::SPEED_PER_PITCH * SPEED).clamp(0., 288.)
            };
            let air = v - wind;
            acc = forward * ((cruise - air.dot(forward)) * 1.85) - side * (air.dot(side) * 6.);
            let climb = if landing {
                // Brake for the surface before the normal collective could
                // punch through it. A hover descent reaches the skids gently.
                a.climb.max(-(1.6 + 1.15 * agl) / SPEED)
            } else {
                a.climb
            };
            a.body.hold += climb * 0.5;
            let err = (a.body.hold - a.h) * M;
            let mut lift = 9. * err + 4.8 * (climb * SPEED - v.y) + SPEED * 60. * (f.push[2] * 0.06 + f.lift);
            let cushion = (1. - agl / 12.).clamp(0., 1.);
            lift += cushion * (1.5 * f.wash - 4.8 * v.y.min(0.));
            if landing && agl < 28. {
                // During the flare wash out lateral drift. On final approach
                // match the velocity of the moving deck.
                let relative = if over_deck { self.deck_velocity - v } else { V::default() - v };
                let brake = relative * 6.;
                let blend = 1. - agl / 28.;
                acc = acc * (1. - blend) + brake * (blend * (50. / brake.length().max(50.)));
                lift = (climb * SPEED - v.y) * 9.;
                a.body.hold = a.h;
            }
            acc.y = GRAVITY + lift.clamp(-160., 240.);
        }
        let omega = V::new(
            self.omega.dot(rotate(angle, V::new(1., 0., 0.))),
            self.omega.dot(rotate(angle, UP)),
            self.omega.dot(rotate(angle, V::new(0., 0., 1.))),
        );
        let yaw_rate = if on_deck {
            chopper::math::wrap(yaw + a.dyaw - a.yaw) * 7.
        } else {
            (a.roll / flight::TURN + f.kick[2] + a.pedal) * 60.
        };
        let target = (
            if on_ground { 0. } else { a.body.cmd[0] + f.kick[0] },
            if on_ground { 0. } else { a.body.cmd[1] + f.kick[1] },
        );
        // Principal inertias of the cabin box, plus the yaw/roll coupling
        // of a banked turn. Torques are submitted in world coordinates.
        let tx = 16. * (a.pitch - target.1) - 5.6 * (omega.x - yaw_rate * a.roll.sin());
        let ty = (yaw_rate * a.roll.cos() - omega.y) * 12.;
        let tz = 36. * (target.0 - a.roll) - 8.4 * omega.z;
        let torque = rotate(angle, V::new(tx * 4.38, ty * 4.67, tz * 1.11) * MASS);
        let b = &mut self.b;
        b.push(Command { op: op::RESET, id: HULL, ..Default::default() });
        b.push(Command { op: op::FORCE, id: HULL, v: xyz(acc * MASS), ..Default::default() });
        b.push(Command { op: op::TORQUE, id: HULL, w: xyz(torque), ..Default::default() });
        if self.jolt != 0. {
            b.push(Command {
                op: op::TORQUE,
                id: HULL,
                a: 1,
                w: xyz(forward * (self.jolt * MASS)),
                ..Default::default()
            });
            self.jolt = 0.;
        }
    }

    fn resolve(&mut self, g: &mut Game) {
        self.b.finish();
        let s = *self.b.bodies.iter().find(|s| s.id == HULL).unwrap();
        let a = &mut g.agent;
        let p = vector(s.p);
        let v = vector(s.v);
        let old = V::new(a.body.vel[0], a.body.vel[2], a.body.vel[1]) * SPEED;
        let front = rotate(s.q, V::new(0., 0., 1.));
        let left = rotate(s.q, V::new(1., 0., 0.));
        let up = rotate(s.q, UP);
        self.omega = vector(s.w);
        a.yaw = chopper::math::norm(front.x.atan2(front.z));
        a.pitch = front.y.clamp(-1., 1.).asin();
        a.roll = left.y.atan2(up.y);
        a.body.rate = [self.omega.dot(front) / 60., -self.omega.dot(left) / 60.];
        a.u = p.x / M;
        a.v = p.z / M;
        a.h = (p.y - HEIGHT) / M + agent::EYE;
        a.body.vel = [v.x / SPEED, v.z / SPEED, v.y / SPEED];
        a.speed = if a.grounded != 0 { 0. } else { (v.x * a.yaw.sin() + v.z * a.yaw.cos()).max(0.) / SPEED };
        if a.mode == agent::MODE_PLAYER && a.pedal != 0. && a.deck != agent::ON_DECK {
            a.dyaw = a.yaw;
        }
        let mut events = [Event::default(); 32];
        let mut damage = 0u8;
        let mut impact = 0f32;
        let mut skids = 0;
        let mut deck = false;
        self.debounce = self.debounce.saturating_sub(1);
        self.blades = self.blades.saturating_sub(1);
        loop {
            let n = self.b.world.events(&mut events).unwrap();
            for e in &events[..n] {
                let (part, other) = if (FUSELAGE..=ROTOR).contains(&e.a) { (e.a, e.b) } else { (e.b, e.a) };
                if part == ROTOR && e.kind == kind::START && self.blades == 0 && a.t >= agent::LIFT {
                    damage = 10;
                    self.jolt = if a.roll >= 0. { -0.42 } else { 0.42 };
                    self.strikes += 1;
                    self.blades = 90;
                }
                if e.kind != kind::FORCE || other == 0 {
                    continue;
                }
                let impulse = vector(e.value);
                if part == LEFT || part == RIGHT {
                    if impulse.y.abs() > 0.1 && (other == DECK || self.land.terrain(other)) {
                        skids |= if part == LEFT { 1 } else { 2 };
                        deck |= other == DECK;
                    }
                }
                if impulse.length() > 0.01 {
                    let mut relative = old;
                    if other == DECK {
                        relative = relative - self.deck_velocity;
                    }
                    if let Some(proxy) = self.proxies.iter().find(|u| u.id + 1 == other) {
                        relative = relative - proxy.car.velocity;
                        let mut planar = V::new(impulse.x, 0., impulse.z);
                        if planar.dot(relative) < 0. {
                            planar = planar * (-1.);
                        }
                        let cap = dimensions(proxy.car.form);
                        let max = 400. * cap[0] * cap[2] * 14.;
                        planar = planar * (max / planar.length().max(max));
                        if planar.length() > 1. {
                            if let Some(h) = self.hits.iter_mut().find(|h| h.id == proxy.car.id) {
                                h.impulse = h.impulse + planar;
                                h.impulse = h.impulse * (max / h.impulse.length().max(max));
                            } else {
                                self.hits.push(Impact { id: proxy.car.id, impulse: planar });
                            }
                        }
                    }
                    let closing = relative.dot(impulse.normalized()).abs();
                    impact = impact.max(closing);
                }
            }
            if n < events.len() {
                break;
            }
        }
        if impact > 6. && (self.debounce == 0 || impact >= 24.) {
            damage = damage.saturating_add((((impact - 6.) / 18. * 100.).ceil().clamp(1., 100.)) as u8);
            self.debounce = 60;
            self.impacts += 1;
            if option_env!("CHOPPER_PROFILE").is_some() {
                crate::println!("impact at tick {} speed {:.1} m/s, damage {}, skids {}", a.t, impact, damage, skids);
            }
        }
        let surface = if deck || a.deck == agent::ON_DECK { DECK_TOP * M } else { ground(p.x, p.z) };
        let gap = p.y - HEIGHT - surface;
        let speed = if deck { (v - self.deck_velocity).length() } else { v.length() };
        if skids != 0 && !deck && ground(p.x, p.z) <= 0. && a.grounded == 0 {
            a.deck = agent::DITCHED;
        } else if a.grounded == 0 {
            self.settled = if skids == 3 && speed < 4. && a.roll.abs() < 0.38 && a.pitch.abs() < 0.38 {
                self.settled + 1
            } else {
                0
            };
            if self.settled >= 3 {
                if option_env!("CHOPPER_PROFILE").is_some() {
                    crate::println!("touchdown at tick {}, deck {}, speed {:.1} m/s", a.t, deck, speed);
                }
                a.grounded = 1;
                a.speed = 0.;
                a.body.hold = a.h;
                a.climb = 0.;
                if deck {
                    // Either substep can complete the landing. Anchor the
                    // skids to the deck pose from this exact publication.
                    let ship = self.b.bodies.iter().find(|body| body.id == SHIP).unwrap();
                    let q = vector(ship.p);
                    let bow = rotate(ship.q, V::new(0., 0., 1.));
                    let (s, c) = (bow.x, bow.z);
                    a.du = ((p.x - q.x) * c - (p.z - q.z) * s) / M;
                    a.dv = ((p.x - q.x) * s + (p.z - q.z) * c) / M;
                    a.dyaw = chopper::math::wrap(a.yaw - s.atan2(c));
                    a.deck = agent::ON_DECK;
                }
            }
        } else if gap >= (agent::LIFTED - agent::EYE) * M {
            a.grounded = 0;
            a.deck = 0;
            a.body.hold = a.h;
        }
        flight::vibration(a, 0.5);
        g.impact(damage);
    }

    pub fn profile(&self, a: &Agent) {
        let b = &self.b;
        crate::println!(
            "Rapier3D {} samples, mean {} us peak {} us, hits {} rotor {}, t {} ({:.2},{:.2},{:.2}) {:.1} kt {:.1} agl action {} ground {} deck {}",
            b.batches,
            b.total_us / b.batches.max(1),
            b.peak_us,
            self.impacts,
            self.strikes,
            a.t,
            a.u,
            a.v,
            a.h,
            a.speed * 160.,
            (a.h - agent::EYE - agent::ground_under(a.u, a.v)) * M,
            a.action,
            a.grounded,
            a.deck
        );
    }
}

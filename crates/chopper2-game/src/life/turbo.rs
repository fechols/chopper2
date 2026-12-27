//! The civilian clock is a fixed series of 100 ms observations. Only rank 3
//! commits stock and vehicle changes. Sector numbers never depend on CPU count.
pub use super::traffic::check_driver;
use super::*;
use chopper::warsim::{Weather, site::SiteKind};
use chopper_world::layout::Layout;
use chopper2_render::{Camera, panel::Supply};
use serde::{Deserialize, Serialize};

const SECTORS: usize = 16;
pub fn population(count: u32) -> u32 {
    let auto = match count {
        0..=3 => 100,
        4..=7 => 150,
        8..=15 => 200,
        _ => 400,
    };
    match option_env!("POPULATION") {
        None | Some("auto") => auto,
        Some("100") => 100,
        Some("150") => 150,
        Some("200") => 200,
        Some("400") => 400,
        _ => panic!("invalid POPULATION"),
    }
}
pub(super) struct Home {
    pub town: usize,
    pub carried: bool,
    pub assigned: bool,
    pub need: bool,
    pub short: bool,
}
impl Home {
    pub(super) fn new(town: usize) -> Self {
        Self { town, carried: false, assigned: false, need: true, short: false }
    }
}
#[derive(Serialize, Deserialize)]
pub struct Start {
    pub epoch: u32,
    pub seed: u32,
    pub tick: u32,
    pub sites: Vec<SiteKind>,
    pub percent: u32,
    pub scenario: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Observation {
    pub tick: u32,
    pub pilot: V,
    night: f32,
    rpm: f32,
    weather: Weather,
    seed: u32,
    obstacles: Vec<V>,
    battle: battle::Battle,
    ignitions: Vec<V>,
    wind: Option<V>,
    listener: Camera,
    cockpit: bool,
}
pub(super) fn moving(war: &War) -> Vec<V> {
    war.ents
        .iter()
        .filter(|e| e.alive && !e.mounted() && !e.kind.flies() && e.moved > 0.)
        .map(|e| xz(e.u, e.v) * TEXEL_M)
        .collect()
}
impl Life {
    pub fn delegate(&mut self, war: &War, epoch: u32, percent: u32) -> Start {
        self.env.remote = true;
        self.wild = wild::Wild::empty(1);
        self.traffic = traffic::Traffic::empty();
        if !self.scene.as_deref().is_some_and(military::scene) {
            self.scene = None;
        }
        Start {
            epoch,
            seed: war.seed(),
            tick: self.tick,
            percent,
            sites: war.sites.iter().map(|s| s.kind).collect(),
            scenario: option_env!("CHOPPER_SCENARIO") == Some("supply"),
        }
    }
    pub fn observe_island(
        &mut self,
        game: &Game,
        night: f32,
        rpm: f32,
        listener: Camera,
        cockpit: bool,
    ) -> Option<Observation> {
        let war = game.war.as_deref()?;
        if game.agent.t.saturating_sub(self.tick) < 6 {
            return None;
        }
        self.tick += 6;
        let (x, z, y) = game.agent.pos();
        Some(Observation {
            tick: self.tick,
            pilot: V::new(x, y, z) * TEXEL_M,
            night,
            rpm,
            weather: war.weather,
            seed: war.seed(),
            obstacles: moving(war),
            battle: self.env.battle.clone(),
            ignitions: core::mem::take(&mut self.env.ignitions),
            wind: self.env.override_wind,
            listener,
            cockpit,
        })
    }
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Assignment {
    seed: u32,
    centres: Vec<V>,
    roster: Vec<community::Resident>,
    homes: usize,
    extra: usize,
    density: f32,
    tick: u32,
    scenario: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Task {
    t: u32,
    pilot: V,
    listener: Camera,
    cockpit: bool,
    vehicles: Vec<V>,
    fires: Vec<V>,
    wake: chopper2_render::environment::Wake,
    returned: Vec<usize>,
    weather: Weather,
}
/// A visible pose at the end of the 100 ms step carries enough history
/// for the renderer to reconstruct the six intermediate flight pictures.
/// Ground animals add four bytes for their previous facing and stride.
#[derive(Default, Serialize, Deserialize)]
pub struct Movement {
    displacement: V,
    stride: Option<([i8; 3], u8)>,
}

impl Movement {
    fn between(p: &Pose, q: &Pose) -> Self {
        if p.variant != q.variant || p.form != q.form || dist2(p.p, q.p) >= 100. {
            return Self::default();
        }
        let ground = matches!(p.form, Form::Wolf | Form::Bison | Form::Antelope | Form::Cow | Form::Rabbit);
        let stride = (ground && p.dir.dot(q.dir) > 0.).then(|| {
            let heading = [q.dir.x, q.dir.y, q.dir.z].map(|x| (x * 127.).round() as i8);
            // Wild::show already unwraps the phase across the end of a stride.
            let phase = ((p.phase - q.phase) * (255. / core::f32::consts::TAU)).round() as u8;
            (heading, phase)
        });
        Self { displacement: p.p - q.p, stride }
    }

    pub(crate) fn sample(&self, p: &mut Pose, fraction: f32) {
        let back = 1. - fraction;
        p.p = p.p - self.displacement * back;
        if let Some((heading, phase)) = self.stride {
            let [x, y, z] = heading.map(|n| n as f32 / 127.);
            p.dir = unit(p.dir * fraction + V::new(x, y, z) * back);
            p.phase -= phase as f32 * (core::f32::consts::TAU / 255.) * back;
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct ResultBatch {
    sectors: Vec<(usize, Vec<Pose>, Vec<V>, Vec<Movement>, chopper_audio::island::Island)>,
    requests: Vec<(usize, bool, bool)>,
    intentions: Vec<community::Intention>,
    pub meals: u32,
    pub recovered: u32,
    pub groups: u32,
    pub animals: u32,
}
struct Pantry {
    id: usize,
    stock: u8,
    meal: u32,
    hungry: bool,
}
impl Pantry {
    fn advance(&mut self, t: u32, returned: usize) -> (bool, bool, u32, u32) {
        self.stock += returned as u8;
        let recovered = u32::from(self.hungry && self.stock > 0);
        if self.stock > 0 {
            self.hungry = false;
        }
        let mut meals = 0;
        while self.meal <= t {
            if self.stock > 0 {
                self.stock -= 1;
                meals += 1;
            } else {
                self.hungry = true;
            }
            self.meal += 6000;
        }
        (self.stock < 2, self.hungry, meals, recovered)
    }
}
pub struct Worker {
    residents: Vec<community::Resident>,
    districts: Vec<(usize, wild::Wild)>,
    pantries: Vec<Pantry>,
    env: Conditions,
    traffic: traffic::Traffic,
}
impl Worker {
    pub fn new(h: &Heightfield, a: &Assignment, index: usize, total: usize) -> Self {
        let mut traffic = traffic::Traffic::empty();
        traffic.proxy_towns(&a.centres);
        let districts = (index..SECTORS)
            .step_by(total)
            .filter_map(|id| {
                let n = a.extra / SECTORS + usize::from(id < a.extra % SECTORS);
                (n > 0).then(|| (id, wild::Wild::seed_sector(h, &traffic, a.seed, id, n, a.density)))
            })
            .collect();
        let pantries = (index..a.homes)
            .step_by(total)
            .map(|id| Pantry {
                id,
                stock: if a.scenario { 0 } else { 1 },
                meal: a.tick / 6
                    + if a.scenario { 60 + (id * 11 % 150) as u32 } else { 360 + (id * 113 % 1200) as u32 },
                hungry: false,
            })
            .collect();
        let residents = a.roster.iter().filter(|r| r.home % total == index).copied().collect();
        Self { residents, districts, pantries, env: Conditions::default(), traffic }
    }
    pub fn step(&mut self, h: &Heightfield, input: &Task) -> ResultBatch {
        let mut out = ResultBatch::default();
        self.traffic.vehicle_proxies.clone_from(&input.vehicles);
        self.env.fires.observations(&input.fires);
        self.env.wake = input.wake;
        for (id, w) in &mut self.districts {
            w.weather(input.t, &input.weather);
            w.step(h, input.t, input.pilot, input.listener.eye, V::default(), &self.env, &self.traffic);
            let mut list = Living::default();
            let mut prev = Living::default();
            w.show(h, 0., input.listener.eye, &mut prev);
            w.show(h, 1., input.listener.eye, &mut list);
            let delta = list.poses.iter().zip(&prev.poses).map(|(p, q)| Movement::between(p, q)).collect();
            let mut listener = sound::Listener::new(input.listener, input.cockpit);
            w.sounds(h, &mut listener);
            for p in &mut list.poses {
                p.variant |= ((*id + 1) as u32) << 24;
            }
            out.sectors.push((*id, list.poses, w.road_users(h).collect(), delta, listener.mix));
            let (n, m) = w.size();
            out.groups += n as u32;
            out.animals += m as u32;
        }
        if input.t == 1 || input.t.is_multiple_of(10) {
            out.intentions = self.residents.iter().map(|r| r.intention(input.t)).collect();
        }
        for p in &mut self.pantries {
            let (need, hungry, eaten, recovered) =
                p.advance(input.t, input.returned.iter().filter(|&&id| id == p.id).count());
            out.requests.push((p.id, need, hungry));
            out.meals += eaten;
            out.recovered += recovered;
        }
        out
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Report {
    pub epoch: u32,
    pub tick: u32,
    pub sound: chopper_audio::island::Island,
    pub stats: [u32; 8],
    pub residents: u32,
    pub groups: u32,
    pub animals: u32,
    pub homes: u32,
    pub hungry: u32,
    pub recovered: u32,
    pub trips: u32,
    pub sales: u32,
    pub meals: u32,
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub epoch: u32,
    pub tick: u32,
    pub living: Living,
    pub delta: Vec<Movement>,
    pub supply: Supply,
    pub fixture: Option<Camera>,
}
/// Vehicle units are metres and seconds in the island's XZ plane.
pub struct Driver {
    pub form: Form,
    pub p: V,
    pub dir: V,
    pub velocity: V,
    pub target: V,
    pub reset: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Impact {
    pub id: u32,
    pub impulse: V,
}

pub trait RoadSolver: Send + Sync {
    fn drive(&mut self, cars: &mut [Driver]);
    fn impact(&mut self, hit: Impact);
}

#[derive(Serialize, Deserialize, Default)]
pub struct RoadScene {
    pub towns: Vec<(V, f32)>,
    pub buildings: Vec<Pose>,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Vehicle {
    pub id: u32,
    pub form: Form,
    pub p: V,
    pub dir: V,
    pub velocity: V,
}

#[derive(Serialize, Deserialize, Default)]
pub struct RoadFrame {
    pub epoch: u32,
    pub tick: u32,
    pub vehicles: Vec<Vehicle>,
    pub scars: Vec<chopper2_render::environment::BurnTile>,
    pub pools: Vec<V>,
}

impl District {
    pub fn install_solver(&mut self, solver: alloc::boxed::Box<dyn RoadSolver>) -> RoadScene {
        self.life.traffic.solver = Some(solver);
        self.life.traffic.road_scene()
    }

    pub fn impacts(&mut self, hits: Vec<Impact>) {
        for hit in hits {
            self.life.traffic.solver.as_mut().unwrap().impact(hit);
        }
    }

    pub fn roads(&self, pilot: V, view: &Snapshot) -> RoadFrame {
        let env = &view.living.environment;
        RoadFrame {
            epoch: self.epoch,
            tick: self.life.tick,
            vehicles: self.life.traffic.vehicles(pilot),
            scars: self.life.env.fires.nearby_scars(pilot),
            pools: env.pastures.iter().filter(|p| p.pool_radius > 0.).map(|p| p.at).collect(),
        }
    }
}

pub struct District {
    life: Life,
    epoch: u32,
    demo: bool,
    incident: Option<(usize, u32)>,
    first: u32,
    meals: u32,
    recovered: u32,
}
impl District {
    pub fn new(h: &Heightfield, layout: &Layout, s: Start) -> (Self, Assignment) {
        let density = chopper2_render::life::Density::default();
        let mut traffic = traffic::Traffic::build(h, layout, s.seed, &s.sites, density, s.percent);
        if s.scenario {
            traffic.locals.lean_morning();
        }
        let wild = wild::Wild::new(h, s.seed, density, &traffic);
        let mut env = Conditions::default();
        traffic.firebreaks(&mut env.fires);
        wild.protect_pools(&mut env.fires);
        let scenario = scenario::Scenario::new(h, &traffic, &wild);
        let scene = scenario.name.clone().filter(|_| scenario.anchor.is_some());
        let a = Assignment {
            seed: s.seed,
            centres: traffic.town_centres(),
            roster: traffic.locals.roster(),
            homes: traffic.locals.homes.len(),
            extra: wild.size().0 * (s.percent as usize - 100) / 100,
            density: density.wildlife,
            tick: s.tick,
            scenario: s.scenario,
        };
        let life = Life { scene, scenario, tick: s.tick, wild, traffic, env, military: Default::default(), density };
        (Self { life, epoch: s.epoch, demo: s.scenario, incident: None, first: s.tick / 6, meals: 0, recovered: 0 }, a)
    }
    pub fn step(
        &mut self,
        h: &Heightfield,
        input: Observation,
        process: impl FnOnce(Task, &mut dyn FnMut()) -> Vec<ResultBatch>,
    ) -> (Snapshot, Report) {
        let l = &mut self.life;
        assert_eq!(input.tick, l.tick + 6);
        l.tick = input.tick;
        let t = l.tick / 6;
        // Everyone uses the same viewpoint for culling and directional audio,
        // including the external fire and wildlife development cameras.
        let fixture = l.camera(h, input.listener);
        let view = fixture.unwrap_or(input.listener);
        let focus = fixture.map_or(input.pilot, |camera| camera.eye);
        let env = &mut l.env;
        env.battle = input.battle;
        env.override_wind = input.wind;
        let weather = &input.weather;
        for p in input.ignitions {
            env.fires.ignite(h, p, &fire::sky(weather, p, env.override_wind));
        }
        let (pilot, rpm) = l.scenario.step(h, env, weather, t, l.density.fire).unwrap_or((input.pilot, input.rpm));
        if self.demo && self.incident.is_none() && t > self.first + 10 && t.is_multiple_of(10) {
            self.incident = l.traffic.ignite_route(h, env, weather);
        }
        if t.is_multiple_of(10) {
            let wind = env.override_wind;
            env.fires.step(h, t / 10, input.seed, l.density.fire, |p| fire::sky(weather, p, wind));
        }
        let wind = fire::sky(weather, pilot, env.override_wind).wind;
        env.wash(h, pilot, rpm, xz(wind[0], wind[1]), l.density.wash);
        let task = Task {
            t,
            pilot,
            listener: view,
            cockpit: input.cockpit && fixture.is_none(),
            vehicles: l.traffic.vehicle_positions(),
            fires: env.fires.live_points(),
            returned: core::mem::take(&mut l.traffic.locals.returned_food),
            wake: env.wake,
            weather: input.weather,
        };
        let mut sectors = Vec::new();
        let (mut groups, mut animals) = l.wild.size();
        let live = task.fires.clone();
        let mut local_step = || {
            l.wild.weather(t, weather);
            let carrier = chopper::deck::Fleet::get().deck(l.tick);
            l.wild.step(h, t, pilot, focus, xz(carrier.u, carrier.v) * TEXEL_M, env, &l.traffic);
        };
        let batches = process(task, &mut local_step);
        if t == 1 || t.is_multiple_of(10) {
            let n = l.traffic.locals.residents();
            l.traffic.locals.intentions.resize(n, Default::default());
        }
        for result in batches {
            for plan in result.intentions {
                let locals = &mut l.traffic.locals;
                locals.intentions[plan.id] = plan;
            }
            for (id, need, hungry) in result.requests {
                let home = &mut l.traffic.locals.homes[id];
                home.need = need;
                home.short = hungry;
            }
            groups += result.groups as usize;
            animals += result.animals as usize;
            self.meals += result.meals;
            self.recovered += result.recovered;
            sectors.extend(result.sectors);
        }
        sectors.sort_unstable_by_key(|x| x.0);
        let crossing = sectors.iter().flat_map(|s| s.2.iter().copied()).collect::<Vec<_>>();
        l.traffic.move_traffic(h, t, input.night, pilot, env, &l.wild, &input.obstacles, &crossing);
        let mut living = Living::default();
        let mut prev = Living::default();
        l.wild.show(h, 0., view.eye, &mut prev);
        l.traffic.show(h, 0., view.eye, &mut prev);
        l.present(h, l.tick + 6, view.eye, &mut living, &mut Vec::new());
        let mut delta: Vec<_> =
            living.poses.iter().zip(&prev.poses).map(|(p, q)| Movement::between(p, q)).collect();
        let mut sound = l.listen(h, l.tick, view, input.cockpit && fixture.is_none());
        for (_, poses, _, movement, sources) in sectors {
            living.poses.extend(poses);
            delta.extend(movement);
            use chopper_audio::island::Source::*;
            for source in [Hooves, Birds, Gulls] {
                let loud = |ears: [f32; 2]| ears[0] * ears[0] + ears[1] * ears[1];
                let level = sources.level(source);
                if loud(level.ears) > loud(sound.level(source).ears) {
                    sound.set(source, level);
                }
            }
        }
        let mut supply = l.traffic.supply(t);
        supply.incident = self.incident;
        supply.fires = live;
        supply.meals = self.meals;
        supply.recovered = self.recovered;
        let report = Report {
            epoch: self.epoch,
            tick: l.tick,
            sound,
            stats: l.statistics(),
            residents: l.traffic.locals.residents() as u32,
            groups: groups as u32,
            animals: animals as u32,
            homes: l.traffic.locals.homes.len() as u32,
            hungry: supply.towns.iter().map(|v| v.hungry as u32).sum(),
            trips: supply.trips,
            sales: supply.sales,
            meals: self.meals,
            recovered: self.recovered,
        };
        (Snapshot { epoch: self.epoch, tick: l.tick, living, delta, supply, fixture }, report)
    }
}

impl Life {
    /// Native harness and non-Turbo frame capture use the local road graph.
    pub(crate) fn update_panel(&mut self, display: &mut chopper2_render::panel::Display) {
        if !self.delegated() && display.needs_update(self.tick) {
            let mut supply = self.traffic.supply(self.tick / 6);
            supply.fires = self.env.fires.live_points();
            display.update(self.tick, &supply);
        }
    }

    pub(crate) fn delegated(&self) -> bool {
        self.env.remote
    }
    pub(crate) fn battle_effects(&self, h: &Heightfield, tick: u32, eye: V, out: &mut Vec<Fx>) {
        self.env.battle.effects(h, tick, eye, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_shelves_do_not_feed_the_household() {
        let mut p = Pantry { id: 0, stock: 1, meal: 42, hungry: false };
        assert_eq!(p.advance(41, 0), (true, false, 0, 0));
        assert_eq!(p.advance(42, 0), (true, false, 1, 0));
        assert_eq!(p.advance(6042, 0), (true, true, 0, 0));
        assert_eq!(p.advance(6043, 0), (true, true, 0, 0));
        assert_eq!(p.advance(6050, 1), (true, false, 0, 1));
        assert_eq!(p.advance(6051, 0), (true, false, 0, 0));
    }

    fn observation(tick: u32, war: &War) -> Observation {
        let pilot = V::new(8000., 190., 8000.);
        let listener =
            Camera { eye: pilot, yaw: 0., pitch: 0., roll: 0., fov: 1., aspect: 1.77, near: 1., far: 9500. };
        Observation {
            tick,
            pilot,
            night: 0.,
            rpm: 1.,
            weather: war.weather,
            seed: 1983,
            obstacles: Vec::new(),
            battle: Default::default(),
            ignitions: Vec::new(),
            wind: None,
            listener,
            cockpit: true,
        }
    }

    #[test]
    fn movement_interpolates_across_a_stride_boundary() {
        let mut q = Pose::new(Form::Wolf, V::default(), xz(1., 0.), 5);
        q.phase = 6.1;
        let mut p = q;
        p.p = xz(1., 0.);
        p.phase = 6.7;
        p.dir = dir(0.4);
        let motion = Movement::between(&p, &q);
        let mut sample = p;
        motion.sample(&mut sample, 0.5);
        assert_eq!(sample.p, xz(0.5, 0.));
        assert!(sample.dir.dot(dir(0.2)) > 0.999);
        assert!((sample.phase - 6.4).abs() < 0.01);
        p.variant += 1;
        let mut changed = p;
        Movement::between(&p, &q).sample(&mut changed, 0.);
        assert_eq!(changed.p, p.p);
        assert_eq!(changed.dir, p.dir);
    }

    // The pack beside the coach stop used to turn through 90 degrees
    // on almost every update. Check the actual poses received by the pilot.
    #[test]
    fn evacuation_animals_make_progress() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let mut war = crate::war::start(&world, 1983);
        war.set_climate(chopper::warsim::Climate::Clear);
        let start = Start {
            epoch: 1,
            tick: 0,
            seed: 1983,
            sites: war.sites.iter().map(|s| s.kind).collect(),
            percent: 150,
            scenario: false,
        };
        let (mut district, a) = District::new(h, world.island.layout.as_ref().unwrap(), start);
        let mut worker = Worker::new(h, &a, 0, 1);
        let l = &mut district.life;
        l.scene = Some("evacuation".into());
        l.scenario.name = l.scene.clone();
        let at = l.scenario.stop.unwrap();
        l.scenario.anchor = Some(at);

        struct Track {
            form: Form,
            start: V,
            last: V,
            heading: V,
            travelled: f32,
            samples: u32,
        }
        let mut tracks = std::collections::BTreeMap::new();
        for step in 1..=160 {
            let (s, _) = district.step(h, observation(step * 6, &war), |task, own| {
                own();
                vec![worker.step(h, &task)]
            });
            for (index, p) in s.living.poses.iter().enumerate() {
                if !matches!(p.form, Form::Wolf | Form::Bison) {
                    continue;
                }
                if step == 1 && dist2(p.p, at) < 80. * 80. {
                    tracks.insert(p.variant, Track {
                        form: p.form, start: p.p, last: p.p, heading: p.dir, travelled: 0., samples: 0,
                    });
                }
                let Some(t) = tracks.get_mut(&p.variant) else { continue };
                assert!(p.dir.dot(t.heading) > 0.5, "{:?} {} spun at step {step}", p.form, p.variant);
                let mut previous = if step == 1 {
                    let mut start = *p;
                    s.delta[index].sample(&mut start, 0.);
                    start.dir
                } else {
                    t.heading
                };
                for frame in 0..=6 {
                    let mut picture = *p;
                    s.delta[index].sample(&mut picture, frame as f32 / 6.);
                    assert!(picture.dir.dot(previous) > 0.98, "heading jumped in frame {frame}, step {step}");
                    previous = picture.dir;
                }
                t.travelled += (p.p - t.last).length();
                t.last = p.p;
                t.heading = p.dir;
                t.samples += 1;
            }
        }
        assert_eq!(tracks.values().filter(|t| t.form == Form::Wolf).count(), 6);
        assert!(tracks.values().any(|t| t.form == Form::Bison));
        for (id, t) in tracks {
            let net = dist2(t.start, t.last).sqrt();
            eprintln!("{:?} {id} travelled {:.1} m, displacement {net:.1} m", t.form, t.travelled);
            assert_eq!(t.samples, 160);
            assert!(net > 30. && net > 0.4 * t.travelled, "{id} circled or stalled");
            assert!(!district.life.traffic.in_town(t.last), "{id} never made it out");
        }
    }

    #[test]
    fn fixed_population_and_deliveries_are_independent_of_partition() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let mut war = crate::war::start(&world, 1983);
        war.set_climate(chopper::warsim::Climate::Clear);
        let run = |workers: usize, steps: u32, percent: u32| {
            // Mirror the regular demo, which begins six ticks before liftoff.
            let offset = chopper::agent::LIFT - 6;
            let start = Start {
                epoch: 1,
                tick: offset,
                seed: 1983,
                sites: war.sites.iter().map(|s| s.kind).collect(),
                percent,
                scenario: true,
            };
            let (mut district, a) = District::new(h, world.island.layout.as_ref().unwrap(), start);
            let mut agents: Vec<_> = (0..workers).map(|i| Worker::new(h, &a, i, workers)).collect();
            let (initial, _) = district.life.traffic.locals.food_balance();
            let mut result = Vec::new();
            let mut saw_closure = false;
            let mut saw_shortage = false;
            let trace=std::env::var_os("ISLAND_TRACE").is_some();
            let mut status=None;
            let mut order_delivered = false;
            let mut peak_need = 0;
            let mut recovered_after_load = false;
            let mut first_delivery = None;
            let mut first_recovery = None;
            let mut last = Report::default();
            for step in 1..=steps {
                let input = observation(offset + step * 6, &war);
                let (s, r) = district.step(h, input, |task, own| {
                    own();
                    agents.iter_mut().map(|w| w.step(h, &task)).collect()
                });
                if step % 10 == 0 {
                    let (inventory, produced) = district.life.traffic.locals.food_balance();
                    assert_eq!(initial + produced, inventory + r.sales);
                    let pantries = agents.iter().flat_map(|w| &w.pantries).map(|p| p.stock as u32).sum::<u32>();
                    let homes = &district.life.traffic.locals;
                    let bags = homes.homes.iter().filter(|f| f.carried).count() + homes.returned_food.len();
                    assert_eq!(r.sales, pantries + r.meals + bags as u32, "food in transit at step {step}");
                    for (i, town) in s.supply.towns.iter().enumerate() {
                        for k in 0..2 {
                            let aboard = s
                                .supply
                                .trucks
                                .iter()
                                .filter(|d| d.to == i && d.kind as usize == k && !d.delivered)
                                .map(|d| d.units as u32)
                                .sum::<u32>();
                            assert_eq!(aboard, town.incoming[k] as u32);
                        }
                    }
                    let hash = s.living.poses.iter().fold(1u64, |v, p| {
                        v.wrapping_mul(31).wrapping_add((p.p.x.to_bits() ^ p.p.z.to_bits() ^ p.variant) as u64)
                    });
                    result.push((r.stats, r.hungry, r.recovered, r.trips, r.meals, r.sales, hash));
                }
                if let Some((target, id)) = s.supply.incident {
                    let town = &s.supply.towns[target];
                    order_delivered |= s.supply.trucks.iter().any(|d| d.id == id && d.delivered);
                    let change=(target,id,town.open,town.hungry,town.stock,town.incoming,order_delivered);
                    if trace && status!=Some(change) {
                        println!("t={} settlement {} {} load {} (delivered {}) open {} need {}/{} stock {:?} incoming {:?}", step, target, town.name, id, order_delivered, town.open, town.hungry, town.homes, town.stock, town.incoming);
                        status=Some(change);
                    }
                    if !order_delivered {
                        peak_need = peak_need.max(town.hungry);
                    }
                    recovered_after_load |= order_delivered && town.hungry < peak_need;
                }
                saw_closure |= !s.supply.closed.is_empty();
                saw_shortage |= r.hungry > 0;
                if r.trips > 0 {
                    first_delivery.get_or_insert(step);
                }
                if r.recovered > 0 {
                    first_recovery.get_or_insert(step);
                }
                last = r;
            }
            println!(
                "workers {workers}, population {percent}%, residents {}, homes {}, wildlife {}, groups {}, closures {}, first delivery {first_delivery:?}, first recovery {first_recovery:?}, shipments {}, sales {}, meals {}, recovered {}",
                last.residents,
                last.homes,
                last.animals,
                last.groups,
                last.stats[2],
                last.trips,
                last.sales,
                last.meals,
                last.recovered
            );
            if steps >= 6000 {
                assert!(saw_closure && saw_shortage && last.trips > 0 && last.recovered > 0);
            }
            if steps >= 18000 {
                assert!(
                    recovered_after_load,
                    "incident {:?} delivered {order_delivered} peak need {peak_need}",
                    district.incident
                );
            }
            result
        };
        let steps = std::env::var("ISLAND_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(160);
        let percent = std::env::var("ISLAND_POPULATION").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
        assert!(matches!(percent, 100 | 150 | 200 | 400));
        assert_eq!(run(1, steps, percent), run(12, steps, percent));
    }
}

//! Streets and two-way inter-village routes. Every journey uses a shortest
//! path through the original road graph. Bypass the landing pads at the nodes.
use super::*;
use chopper::warsim::site::SiteKind;
use core::f32::consts::{PI, TAU};

#[path = "evacuation.rs"]
mod evacuation;
#[path = "network.rs"]
mod network;
#[path = "supply.rs"]
mod supply;
use evacuation::{Safety, Shuttle};
use network::{Gate, Network};
use chopper2_render::quality::reach;

/// How far from the eye buildings and cars are handed to the renderer: as far as it ever draws them
/// (`quality::reach`; it draws what the frame has time for).
const BUILDINGS: f32 = reach::FOG;
const CARS: f32 = reach::FOG;

pub(super) const TOWN_RADIUS: f32 = 111.;

struct Village {
    site: usize,
    centre: V,
    street: Vec<V>,
}
impl Village {
    // Departures on the west half, arrivals on the east half of the same
    // straight street. Both turns use the existing right-hand lane.
    fn bay(&self, b: usize) -> V {
        let axis = unit(self.street[4] - self.street[3]);
        self.street[4] + axis * ((12. + 10. * (b % 4) as f32) * if b < 4 { -1. } else { 1. })
    }
}
struct Route {
    gates: Vec<Gate>,
    pts: Vec<V>,
    along: Vec<f32>,
    stops: [f32; 2],
}
impl Route {
    fn new(h: &Heightfield, pts: Vec<V>, stop: usize, mut gates: Vec<Gate>) -> Option<Self> {
        if stop == 0
            || pts
                .windows(2)
                .any(|w| !inside(h, w[0]) || h.grid_ground(w[0].x, w[0].z) <= 0.1 || dist2(w[0], w[1]) > 150. * 150.)
        {
            return None;
        }
        // A road junction can share its endpoint with the bypass arc.
        // Keep the stop index in sync while removing zero-length segments.
        let mut along = vec![0.];
        let mut first = 0.;
        let mut clean = vec![pts[0]];
        for (i, &p) in pts.iter().enumerate().skip(1) {
            let distance = (p - *clean.last().unwrap()).length();
            if distance > 0.02 {
                clean.push(p);
                along.push(along.last().unwrap() + distance);
            }
            for g in &mut gates {
                if g.point == i {
                    g.point = clean.len() - 1;
                }
            }
            if i == stop {
                first = *along.last().unwrap();
            }
        }
        let pts = clean;
        let stops = [first, *along.last().unwrap()];
        (first > 0.).then_some(Self { pts, along, stops, gates })
    }
    fn at(&self, d: f32) -> (V, V) {
        let s = if self.stops[0] == self.stops[1] { d.clamp(0., self.stops[1]) } else { d.rem_euclid(self.stops[1]) };
        let k = self.along.partition_point(|v| *v <= s).min(self.pts.len() - 1);
        let axis = unit(self.pts[k] - self.pts[k - 1]);
        (self.pts[k - 1] + axis * (s - self.along[k - 1]), axis)
    }
    fn lane(&self, d: f32) -> (V, V) {
        // Look through each bend, so the right-hand offset also turns smoothly.
        let (p, _) = self.at(d);
        let v = unit(self.at(d + 3.).0 - self.at(d - 3.).0);
        (p + right(v) * 1.8, v)
    }
}

struct Car {
    detour: Option<Route>,
    hold: Option<f32>,
    shuttle: Option<Shuttle>,
    cargo: Option<community::Cargo>,
    loading: Option<usize>,
    route: usize,
    form: Form,
    cruise: f32,
    s: f32,
    stop: usize,
    wait: u32,
    p: V,
    last: V,
    dir: V,
    speed: f32,
}

impl Car {
    fn parked(&self) -> bool {
        self.shuttle.is_some() && self.detour.is_none()
    }
    fn leg_start(&self, route: &Route) -> f32 {
        if self.detour.is_none() && self.stop == 1 { route.stops[0] } else { 0. }
    }
    fn path<'a>(&'a self, routes: &'a [Route]) -> (&'a Route, f32) {
        if let Some(ref r) = self.detour {
            (r, r.stops[1])
        } else {
            let r = &routes[self.route];
            (r, r.stops[self.stop])
        }
    }
}

#[derive(Default, Clone)]
struct Recovery {
    stalled: u16,
    bay: Option<V>,
}

pub(super) struct Traffic {
    pub(super) freight_log: FreightLog,
    pub(super) vehicle_proxies: Vec<V>,
    pairs: Vec<[usize; 2]>,
    network: Network,
    safety: Vec<Safety>,
    routes: Vec<Route>,
    cars: Vec<Car>,
    pub(super) solver: Option<alloc::boxed::Box<dyn turbo::RoadSolver>>,
    drivers: Vec<turbo::Driver>,
    recovery: Vec<Recovery>,
    grid: Grid,
    villages: Vec<Village>,
    parked: Vec<Pose>,
    roads: Vec<[V; 2]>,
    pub(super) arrivals: u32,
    pub(super) locals: community::Community,
}
pub(super) fn ground(h: &Heightfield, p: V) -> V {
    V::new(p.x, h.surface(p.x, p.z), p.z)
}
pub(super) fn safe(h: &Heightfield, p: V) -> bool {
    inside(h, p)
        && h.grid_ground(p.x, p.z) > 0.7
        && !matches!(class(h, p), Class::Pad | Class::PadMark | Class::Forest | Class::Rock | Class::Scree)
}
fn arc(points: &mut Vec<V>, centre: V, to: V) {
    let Some(&p) = points.last() else { return };
    let (a, b) = (p - centre, to - centre);
    let angle = |v: V| v.z.atan2(v.x);
    let turn = (angle(b) - angle(a) + PI).rem_euclid(TAU) - PI;
    let n = (turn.abs() * 7.).ceil().max(1.) as usize;
    for i in 1..n {
        let f = i as f32 / n as f32;
        points.push(centre + dir(angle(a) + turn * f) * (a.length() * (1. - f) + b.length() * f));
    }
    points.push(to);
}

impl Traffic {
    pub(super) fn empty() -> Self {
        Self {
            freight_log: Default::default(),
            vehicle_proxies: Vec::new(),
            pairs: Vec::new(),
            network: Network::default(),
            safety: Vec::new(),
            routes: Vec::new(),
            cars: Vec::new(),
            solver: None,
            drivers: Vec::new(),
            recovery: Vec::new(),
            grid: Grid::new(),
            villages: Vec::new(),
            parked: Vec::new(),
            roads: Vec::new(),
            arrivals: 0,
            locals: Default::default(),
        }
    }
    fn street(&mut self, h: &Heightfield, line: &[V]) {
        for w in line.windows(2) {
            let n = ((w[0] - w[1]).length() / 6.).ceil() as usize;
            let mut a = ground(h, w[0]);
            for i in 1..=n {
                let b = ground(h, w[0] + (w[1] - w[0]) * (i as f32 / n as f32));
                self.roads.push([a, b]);
                a = b;
            }
        }
    }

    // Two blocks of houses set back from the airstrip. The highest-scoring
    // direction has dry open lots, no through road and little relief.
    fn village(&mut self, h: &Heightfield, site: usize, p: V, apron: f32, dice: &mut Dice) {
        let mut best = None;
        let mut high = 0;
        for i in 0..32 {
            let f = dir(TAU * i as f32 / 32.);
            let q = right(f);
            let c = p + f * (apron + 128.);
            let y = h.grid_ground(c.x, c.z);
            let good = |x: V| safe(h, x) && (h.grid_ground(x.x, x.z) - y).abs() < 9.;
            if !(0..=24).all(|k| good(c - f * (128. - k as f32 * 8.))) {
                continue;
            }
            let mut score = 0;
            for j in -4..=4 {
                for k in -4..=4 {
                    let t = c + q * (j as f32 * 18.) + f * (k as f32 * 18.);
                    if good(t) && class(h, t) != Class::Road {
                        score += 1;
                    }
                }
            }
            if score > high {
                high = score;
                best = Some((c, f, q));
            }
        }
        let Some((c, f, q)) = best else { return };
        let at = |x: f32, z: f32| c + q * x + f * z;
        let line = vec![
            at(0., -128.),
            at(0., -54.),
            at(-54., -54.),
            at(-54., 54.),
            at(0., 54.),
            at(54., 54.),
            at(54., -54.),
            at(0., -54.),
            at(0., -128.),
        ];
        if line.windows(2).any(|w| (0..=24).any(|i| !safe(h, w[0] + (w[1] - w[0]) * (i as f32 / 24.)))) {
            return;
        }
        self.street(h, &line[..8]);
        self.street(h, &[at(-54., 0.), at(54., 0.)]);
        self.street(h, &[at(0., -54.), at(0., 54.)]);
        for j in -4i32..=4 {
            for k in -4i32..=4 {
                if j % 3 == 0 || k % 3 == 0 {
                    continue;
                }
                let lot = at(j as f32 * 18., k as f32 * 18.);
                if !safe(h, lot) || class(h, lot) == Class::Road || dice.roll() < 0.13 {
                    continue;
                }
                let variant = (dice.roll() * 10000.) as u32;
                let form = if j.abs() == 4 && k.abs() == 4 { Form::Barn } else { Form::House };
                let facing = if j.abs() == 4 || (k.abs() != 4 && j.abs() == 2) {
                    q * if j.abs() == 4 { -j.signum() as f32 } else { j.signum() as f32 }
                } else {
                    f * if k.abs() == 1 || k.abs() == 4 { -k.signum() as f32 } else { k.signum() as f32 }
                };
                self.parked.push(Pose::new(form, ground(h, lot), facing, variant));
                if form == Form::House && dice.roll() < 0.54 {
                    let car = lot + facing * 10.;
                    self.parked.push(Pose::new(
                        if variant.is_multiple_of(4) { Form::Pickup } else { Form::Car },
                        ground(h, car),
                        right(facing),
                        variant,
                    ));
                }
            }
        }
        self.villages.push(Village { site, centre: c, street: line });
    }

    pub(super) fn new(world: &World, war: &War, settings: chopper2_render::life::Density) -> Self {
        let Some(layout) = &world.island.layout else { return Self::empty() };
        Self::build(
            &world.heightfield,
            layout,
            war.seed(),
            &war.sites.iter().map(|s| s.kind).collect::<Vec<_>>(),
            settings,
            100,
        )
    }
    pub(super) fn build(
        h: &Heightfield,
        layout: &chopper_world::layout::Layout,
        seed: u32,
        sites: &[SiteKind],
        settings: chopper2_render::life::Density,
        population: u32,
    ) -> Self {
        let density = settings.traffic;
        let mut out = Self::empty();
        out.locals.population = population;
        let centre = |i: usize| xz(layout.slots[i].u as f32, layout.slots[i].v as f32) * TEXEL_M;
        let radius = |i: usize| (layout.slots[i].half as f32 + 2.) * TEXEL_M * 1.5;
        let mut dice = Dice(0x79f842cd);
        let n = layout.slots.len();
        let mut roads = vec![Vec::new(); n * n];
        let mut cost = vec![f32::INFINITY; n * n];
        for r in &layout.roads {
            let (a, b) = (r.a, r.b);
            let mut path: Vec<_> = r
                .path
                .iter()
                .map(|&(x, z)| xz(x, z) * TEXEL_M)
                .filter(|p| dist2(*p, centre(a)) >= radius(a).powi(2) && dist2(*p, centre(b)) >= radius(b).powi(2))
                .collect();
            if path.len() < 2 {
                continue;
            }
            let length = path.windows(2).map(|w| (w[0] - w[1]).length()).sum::<f32>() + radius(a) + radius(b);
            cost[a * n + b] = length;
            cost[b * n + a] = length;
            roads[a * n + b] = path.clone();
            path.reverse();
            roads[b * n + a] = path;
        }
        for (k, &site) in sites.iter().take(n).enumerate() {
            if matches!(site, SiteKind::Village | SiteKind::Port | SiteKind::Depot) || k == 0 {
                out.village(h, k, centre(k), radius(k), &mut dice);
            }
        }
        // Connect busy approaches around the pad rim. Keep these additions out of
        // the height and navigation maps used by both replays and the helicopter.
        for k in 0..n {
            let mut ends: Vec<V> = (0..n).filter_map(|j| roads[k * n + j].first().copied()).collect();
            ends.extend(out.villages.iter().filter(|v| v.site == k).map(|v| v.street[0]));
            for (i, &a) in ends.iter().enumerate() {
                for &b in &ends[..i] {
                    let mut points = vec![a];
                    arc(&mut points, centre(k), b);
                    out.street(h, &points);
                }
            }
        }
        out.network = Network::new((0..n).map(centre).collect(), roads, cost);
        for (i, a) in out.villages.iter().enumerate() {
            for (j, b) in out.villages[..i].iter().enumerate() {
                if let Some(r) = out.network.route(h, a, b, None) {
                    out.routes.push(r);
                    out.pairs.push([j, i]);
                }
            }
        }
        // Populate each pair with traffic already in progress. Stagger the
        // starting positions on shared roads, including the two opposing lanes.
        for (i, r) in out.routes.iter().enumerate() {
            for k in 0..(3 * population as usize).div_ceil(100) {
                if chopper2_render::weather::hash((3 * i + k) as u32, 191) >= density {
                    continue;
                }
                let (form, speed) = match (3 * i + k) % 11 {
                    0 => (Form::Bus, 12.),
                    1 | 2 => (Form::Pickup, 15.),
                    3 => (Form::Tractor, 6.),
                    4 | 5 => (Form::Van, 13.),
                    6 => (Form::Bike, 5.),
                    _ => (Form::Car, 16.),
                };
                for _ in 0..10 {
                    let s = dice.roll() * r.stops[1];
                    let (p, v) = r.lane(s);
                    if out.cars.iter().any(|c| dist2(c.p, p) < 20. * 20.) {
                        continue;
                    }
                    let cruise = speed * (0.88 + dice.roll() * 0.24);
                    out.cars.push(Car {
                        route: i,
                        detour: None,
                        shuttle: None,
                        cargo: None,
                        loading: None,
                        hold: None,
                        form,
                        cruise,
                        s,
                        stop: usize::from(s >= r.stops[0]),
                        wait: 0,
                        p,
                        last: p,
                        dir: v,
                        speed: cruise,
                    });
                    break;
                }
            }
        }
        out.parked.retain(|p| {
            matches!(p.form, Form::House | Form::Barn) || chopper2_render::weather::hash(p.variant, 190) < density
        });
        let mut residents = Dice((seed ^ 0x6137bc96).max(1));
        for v in &out.villages {
            let forward = unit(v.street[1] - v.street[0]);
            out.locals.village(h, v.centre, forward, settings.pedestrians, &mut residents);
        }
        out.districts(h);
        if settings.pedestrians > 0. && density > 0. && settings.evacuations > 0. {
            out.stations(h, (4. * settings.evacuations * density).ceil() as usize);
        }
        let mut fishing = Dice((seed ^ 0x92e5620f).max(1));
        for (k, &site) in sites.iter().take(n).enumerate() {
            if site == SiteKind::Port {
                out.locals.port(h, centre(k), settings.boats, &mut fishing);
                if settings.boats > 0. {
                    out.locals.landing_site(centre(k), out.villages.iter().position(|v| v.site == k));
                }
            }
        }
        out.services();
        out
    }

    pub(super) fn firebreaks(&self, fires: &mut fire::Fires) {
        for &[a, b] in &self.roads {
            // Street segments are at most six metres long. Rasterise the
            // centre and both shoulders to keep diagonal roads continuous.
            let side = right(unit(flat(b - a))) * 3.8;
            for p in [a, (a + b) * 0.5, b] {
                for q in [p - side, p, p + side] {
                    fires.protect(q);
                }
            }
        }
        for a in &self.parked {
            if matches!(a.form, Form::House | Form::Barn | Form::Market | Form::School) {
                for dx in [-4., 0., 4.] {
                    for dz in [-4., 0., 4.] {
                        fires.protect(a.p + xz(dx, dz));
                    }
                }
            }
        }
    }

    pub(super) fn barns(&self) -> impl Iterator<Item = (V, V)> + '_ {
        self.parked.iter().filter(|a| a.form == Form::Barn).map(|a| (flat(a.p), a.dir * -1.))
    }

    pub(super) fn in_town(&self, p: V) -> bool {
        self.near_town(p, TOWN_RADIUS).is_some()
    }

    pub(super) fn near_town(&self, p: V, radius: f32) -> Option<V> {
        self.villages.iter().find(|v| dist2(p, v.centre) < radius * radius).map(|v| v.centre)
    }

    pub(super) fn scares(&self, p: V) -> Option<V> {
        if let Some(&q) = self.vehicle_proxies.iter().find(|&&q| dist2(p, q) < 35. * 35.) {
            return Some(q);
        }
        let mut near = None;
        self.grid.near(p, 35., |j| {
            let c = &self.cars[j];
            if c.speed > 2. && dist2(c.p, p) < 35. * 35. {
                near = Some(c.p);
            }
        });
        near
    }

    pub(super) fn step(
        &mut self,
        h: &Heightfield,
        t: u32,
        night: f32,
        pilot: V,
        battle: &Conditions,
        wild: &wild::Wild,
        war: &War,
    ) {
        self.move_traffic(h, t, night, pilot, battle, wild, &turbo::moving(war), &[]);
    }
    pub(super) fn move_traffic(
        &mut self,
        h: &Heightfield,
        t: u32,
        night: f32,
        pilot: V,
        battle: &Conditions,
        wild: &wild::Wild,
        military: &[V],
        animals: &[V],
    ) {
        if t.is_multiple_of(10) || t == 1 {
            self.freight_log.loads.retain(|(_, d, until)| !d.delivered || *until >= t);
            self.review(h, t, battle);
            self.locals.plan(t, night, |i| {
                self.safety
                    .get(i)
                    .map_or_else(|| battle.threat(self.villages[i].centre, 290.).is_some(), Safety::closed)
            });
            self.freight(t);
        }
        if t.is_multiple_of(4) {
            self.dispatch(h, t);
        }
        let physical = self.solver.is_some();
        self.drivers.clear();
        if physical {
            self.recovery.resize_with(self.cars.len(), Recovery::default);
            self.drivers.extend(self.cars.iter().map(|c| turbo::Driver {
                form: c.form,
                p: c.p,
                dir: c.dir,
                velocity: c.dir * c.speed,
                target: V::default(),
                reset: false,
            }));
        }
        self.grid.reset(self.cars.len());
        for (i, c) in self.cars.iter().enumerate() {
            if !c.parked() && c.loading.is_none() {
                self.grid.add(i, c.p);
            }
        }
        self.locals.step(h, t, pilot, night, battle, |kerb| {
            let mut approaching = false;
            self.grid.near(kerb, 35., |j| {
                let c = &self.cars[j];
                let d = kerb - c.p;
                approaching |= dist2(c.p, kerb) < 5. * 5.
                    || (c.speed > 0.5 && (0.0..34.0).contains(&d.dot(c.dir)) && d.dot(right(c.dir)).abs() < 4.);
            });
            approaching
        });
        for i in 0..self.cars.len() {
            let c = &self.cars[i];
            let p = c.p;
            let v = c.dir;
            if c.parked() || c.loading.is_some() || c.wait > t {
                if physical {
                    let recovery = &mut self.recovery[i];
                    recovery.stalled = 0;
                    let offset = *recovery.bay.get_or_insert(p) - p;
                    if offset.length() > 0.75 {
                        self.drivers[i].target = unit(offset) * offset.length().min(3.);
                    }
                }
                self.cars[i].last = p;
                continue;
            }
            let (r, end) = c.path(&self.routes);
            let remaining = end - c.s;
            let mut speed = c.cruise.min((remaining * 6.).sqrt().max(1.));
            if remaining < 145. || (v.dot(r.at(c.s + 16.).1) < 0.9) {
                speed = speed.min(6.);
            }
            if let Some(at) = c.hold {
                speed = speed.min(((at - c.s - 9.) * 0.8).max(0.));
            }
            let ahead = p + v * 34.;
            // Hold outside the danger area. If it catches a car inside, let it leave.
            let clearance = if c.shuttle.is_some() {
                75.
            } else if self
                .safety
                .iter()
                .enumerate()
                .any(|(j, s)| s.alarm() && dist2(self.villages[j].centre, p) < 160. * 160.)
            {
                110.
            } else {
                275.
            };
            if battle.battle.threat(ahead, clearance).is_some_and(|d| dist2(p, d) > dist2(ahead, d))
                || (battle.fires.nearby(p, 60.)
                    && battle.fires.threat(r.at(c.s + 28.).0, 25.).is_some_and(|d| dist2(p, d) > 25. * 25.))
                || (dist2(pilot, p) < 60. * 60. && pilot.y - h.surface(p.x, p.z) < 35.)
                || self.locals.yield_to_walker(p, v)
                || wild.crossing(p, v)
                || animals.iter().any(|&q| (0.0..26.).contains(&(q - p).dot(v)) && (q - p).dot(right(v)).abs() < 3.)
            {
                speed = 0.;
            }
            self.grid.near(p, 32., |j| {
                if j == i {
                    return;
                }
                let other = &self.cars[j];
                let d = other.p - p;
                let lead = d.dot(v);
                if lead > 0. && lead < 30. && d.dot(right(v)).abs() < 2.6 {
                    let gap = if matches!(other.form, Form::Bus) || matches!(c.form, Form::Bus) { 10. } else { 6. };
                    if v.dot(other.dir) > 0.6 {
                        speed = speed.min(((lead - gap) * 0.9).max(0.));
                    } else if j < i && lead < 15. && other.speed > 0.2 {
                        speed = 0.;
                    }
                }
            });
            // The military always has right of way.
            if military.iter().any(|&q| {
                let d = q - p;
                d.dot(v) > 1. && d.dot(v) < 19. && d.dot(right(v)).abs() < 3.8
            }) {
                speed = 0.;
            }
            if physical {
                // Steer towards the lane, including the lateral pull-in at a stop.
                // Sample only the current leg so a crossing cannot skip a delivery.
                let limit = c.hold.unwrap_or(end).min(end);
                let look = (3. + c.speed * 0.45).min(11.);
                let at = (c.s + look).min(limit);
                let (mut aim, axis) = r.lane(at);
                let bay = if c.shuttle.is_some() {
                    2.45
                } else if matches!(c.form, Form::Van | Form::Tractor | Form::Pickup) {
                    1.6
                } else {
                    0.
                };
                aim = aim + right(axis) * (bay * (1. - (end - at) / 12.).max(0.));
                self.drivers[i].target = unit(aim - p) * speed.min((aim - p).length() * 2.);
                let wrong = dist2(r.lane(c.s).0, p) > 14. * 14.;
                let stuck = speed > 2. && c.speed < 0.35;
                self.recovery[i].bay = None;
                let count = &mut self.recovery[i].stalled;
                *count = if wrong || stuck { count.saturating_add(1) } else { 0 };
                if *count >= 80 {
                    // A tow never changes the journey or completes a stop.
                    for back in [0., 12., 24., 36.] {
                        let at = (c.s - back).max(c.leg_start(r));
                        let (q, heading) = r.lane(at);
                        if self.drivers.iter().enumerate().all(|(j, d)| j == i || dist2(q, d.p) > 12. * 12.) {
                            let d = &mut self.drivers[i];
                            (d.p, d.dir, d.velocity, d.reset) = (q, heading, V::default(), true);
                            self.cars[i].s = at;
                            *count = 0;
                            break;
                        }
                    }
                }
                continue;
            }
            let c = &mut self.cars[i];
            c.last = c.p;
            c.wait = 0;
            c.speed += (speed - c.speed).clamp(-1.2, 0.28);
            c.s += c.speed * 0.1;
            if let Some(at) = c.hold
                && c.s >= at
            {
                c.s = at;
                c.speed = 0.;
            }
            self.arrive(i, end, t, night, false);
        }
        if let Some(solver) = &mut self.solver {
            solver.drive(&mut self.drivers);
            for i in 0..self.cars.len() {
                let d = &self.drivers[i];
                let c = &mut self.cars[i];
                c.last = if d.reset { d.p } else { c.p };
                (c.p, c.dir, c.speed) = (d.p, d.dir, d.velocity.length());
                if c.parked() || c.loading.is_some() || c.wait > t {
                    continue;
                }
                c.wait = 0;
                let (r, end) = c.path(&self.routes);
                let limit = c.hold.unwrap_or(end).min(end);
                // Project onto a short interval of this lane. The same road
                // can occur again in the opposite direction later on.
                let (q, axis) = r.lane(c.s);
                let next = (c.s + (c.p - q).dot(axis).clamp(-2., 4.)).clamp(c.leg_start(r), limit);
                let stop = r.lane(end).0;
                let arrived = next >= end - 1.2 && dist2(c.p, stop) < 16. && c.speed < 2.5;
                c.s = if arrived { end } else { next };
                if arrived {
                    self.arrive(i, end, t, night, true);
                }
            }
        }
    }

    fn arrive(&mut self, i: usize, end: f32, t: u32, night: f32, physical: bool) {
        let c = &mut self.cars[i];
        if c.s >= end {
            c.hold = None;
            c.speed = 0.;
            if let Some(s) = &mut c.shuttle {
                s.at = s.to;
                c.s = end;
                let path = c.detour.take().unwrap();
                if !physical {
                    (c.p, c.dir) = path.lane(end);
                    c.p = c.p + right(c.dir) * 2.45;
                    c.last = c.p;
                }
                c.wait = t + 50;
                return;
            }
            self.arrivals += 1;
            if matches!(c.form, Form::Van | Form::Pickup | Form::Tractor) {
                c.loading = Some(self.pairs[c.route][c.stop]);
            }
            c.detour = None;
            c.s = if c.stop == 1 { 0. } else { self.routes[c.route].stops[0] };
            c.stop = 1 - c.stop;
            c.wait = t + if c.form == Form::Bus || (night > 0.5 && i % 4 != 0) { 100 } else { 35 };
        }
        if physical {
            return;
        }
        let (r, _) = c.path(&self.routes);
        let (mut p, dir) = r.lane(c.s);
        if c.shuttle.is_some() {
            let distance = c.s.min(end - c.s);
            p = p + right(dir) * (2.45 * (1. - distance / 12.).clamp(0., 1.));
        }
        if c.loading.is_some() {
            p = p + right(dir) * 1.6;
        }
        (c.p, c.dir) = (p, dir);
    }

    pub(super) fn road_scene(&self) -> turbo::RoadScene {
        turbo::RoadScene {
            towns: self.villages.iter().map(|v| (v.centre, TOWN_RADIUS)).collect(),
            buildings: self
                .parked
                .iter()
                .filter(|a| matches!(a.form, Form::House | Form::Barn | Form::Market | Form::School))
                .copied()
                .collect(),
        }
    }

    pub(super) fn vehicles(&self, pilot: V) -> Vec<turbo::Vehicle> {
        self.cars
            .iter()
            .enumerate()
            .filter(|(_, c)| dist2(c.p, pilot) < 320. * 320.)
            .map(|(i, c)| turbo::Vehicle {
                id: i as u32,
                form: c.form,
                p: c.p,
                dir: c.dir,
                velocity: self.drivers.get(i).map_or(c.dir * c.speed, |d| d.velocity),
            })
            .collect()
    }

    pub(super) fn sounds(&self, h: &Heightfield, ear: &mut sound::Listener) {
        self.locals.sounds(ear);
        for c in &self.cars {
            if c.parked() || c.wait > 0 || c.form == Form::Bike || dist2(ear.eye, c.p) > 245. * 245. {
                continue;
            }
            let velocity = (c.p - c.last).length() * 10.;
            let weight = if matches!(c.form, Form::Bus | Form::Tractor) { 1. } else { 0.72 };
            ear.hear(
                chopper_audio::island::Source::Road,
                ground(h, c.p),
                weight * (velocity * 0.5).min(1.),
                velocity / 18.,
            );
        }
    }

    pub(super) fn show(&self, h: &Heightfield, t: f32, eye: V, out: &mut Living) {
        self.locals.show(h, t, eye, out);
        out.clearings.extend(self.villages.iter().map(|v| (v.centre, TOWN_RADIUS)));
        out.roads.extend(self.roads.iter().filter(|r| dist2(eye, r[0]) < 1300. * 1300.).copied());
        for mut pose in self.parked.iter().filter(|o| dist2(eye, o.p) < BUILDINGS * BUILDINGS).copied() {
            if pose.form == Form::Market {
                let at = pose.variant as usize;
                pose.stock = [
                    self.locals.stock(at, community::Goods::Produce).shelf,
                    self.locals.stock(at, community::Goods::Fish).shelf,
                ];
                pose.action = if self.locals.open(at) { 1. } else { 0. };
            }
            out.poses.push(pose);
        }
        for (i, c) in self.cars.iter().enumerate() {
            if dist2(eye, c.p) > CARS * CARS {
                continue;
            }
            let p = ground(h, c.last + (c.p - c.last) * t);
            let forward = unit(ground(h, p + c.dir * 1.6) - ground(h, p - c.dir * 1.6));
            let mut a = Pose::new(c.form, p, forward, i as u32);
            a.action = if c.parked() || c.wait > 0 { 0. } else { 1. };
            a.phase = c.s;
            if let Some(cargo) = c.cargo {
                a.stock[cargo.kind as usize] = cargo.units;
            }
            if let Some(s) = &c.shuttle {
                a.passengers = s.load as u8;
            }
            out.poses.push(a);
        }
    }
}

#[cfg(feature = "std")]
impl Traffic {
    pub(super) fn counts(&self) -> (usize, usize, usize) {
        (self.villages.len(), self.routes.len(), self.cars.iter().filter(|c| c.shuttle.is_none()).count())
    }
    pub(super) fn centre(&self) -> Option<V> {
        self.villages
            .iter()
            .max_by_key(|v| self.cars.iter().filter(|c| dist2(v.centre, c.p) < 120. * 120.).count())
            .map(|v| v.centre)
    }
    pub(super) fn moving(&self) -> Option<V> {
        self.cars.iter().find(|c| c.form == Form::Car && c.speed > 1.).map(|c| c.p)
    }
}

/// The physics cartridge runs an isolated bus on a real route. Keep
/// the same stop, passenger logic and 10 Hz decisions as ordinary traffic.
pub fn check_driver(world: &World, war: &War, solver: alloc::boxed::Box<dyn turbo::RoadSolver>) {
    let h = &world.heightfield;
    let density = chopper2_render::life::Density { traffic: 1., pedestrians: 0., ..Default::default() };
    let mut roads = Traffic::new(world, war, density);
    roads.cars.truncate(1);
    roads.solver = Some(solver);
    let c = &mut roads.cars[0];
    assert!(c.form == Form::Bus);
    let route = &roads.routes[c.route];
    c.stop = 0;
    c.s = route.stops[0] - 85.;
    (c.p, c.dir) = route.lane(c.s);
    c.last = c.p;
    c.speed = 5.;
    let quiet = Conditions::default();
    let wild = wild::Wild::empty(1983);
    let mut worst = 0f32;
    let mut stopped = None;
    for t in 1..=500 {
        if t == 5 {
            let impulse = right(roads.cars[0].dir) * 36000.;
            roads.solver.as_mut().unwrap().impact(turbo::Impact { id: 0, impulse });
        }
        roads.move_traffic(h, t, 0., V::default(), &quiet, &wild, &[], &[]);
        let c = &roads.cars[0];
        let lane = roads.routes[c.route].lane(c.s).0;
        let error = (lane - c.p).length();
        worst = worst.max(error);
        assert!(!roads.drivers[0].reset, "ordinary shove needed a tow");
        if roads.arrivals == 1 && stopped.is_none() {
            assert!(worst > 2.5 && error < 2. && c.wait > t && c.stop == 1);
            stopped = Some(c.wait);
        }
        if stopped.is_some_and(|wait| t > wait + 15) {
            assert!(c.speed > 1. && roads.arrivals == 1);
            return;
        }
    }
    panic!("bus failed to return to service, worst lane error {worst} m");
}

#[cfg(test)]
mod tests {
    use super::*;
    use Form::*;

    #[test]
    fn journeys_join_different_villages_stop_then_resume_and_yield() {
        let w = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &w.heightfield;
        let war = crate::war::start(&w, 1983);
        let checksum = war.checksum();
        let mut t = Traffic::new(
            &w,
            &war,
            chopper2_render::life::Density { traffic: 1., pedestrians: 0., boats: 0., ..Default::default() },
        );
        let wild = wild::Wild::empty(1983);
        let quiet = Conditions::default();
        assert!(t.villages.len() >= 6);
        assert_eq!(t.routes.len(), t.villages.len() * (t.villages.len() - 1) / 2);
        for kind in [Car, Pickup, Van, Bus, Tractor, Bike] {
            assert!(t.cars.iter().any(|c| c.form == kind));
        }
        for r in &t.routes {
            assert!(dist2(r.at(0.).0, r.at(r.stops[0]).0) > 250. * 250.);
            assert_eq!(r.at(0.).0, r.at(r.stops[1]).0);
            assert!(r.pts.iter().all(|p| inside(h, *p) && h.grid_ground(p.x, p.z) > 0.));
            assert!(r.along.windows(2).all(|p| p[1] > p[0]));
        }
        // An isolated bus comes to a halt under a low helicopter.
        t.cars.truncate(1);
        let c = &t.cars[0];
        let pilot = ground(h, c.p + c.dir * 14.) + V::new(0., 18., 0.);
        for i in 1..25 {
            t.step(h, i, 0., pilot, &quiet, &wild, &war);
        }
        assert_eq!(t.cars[0].speed, 0.);
        let expected = t.cars[0].stop;
        for i in 25..40000 {
            t.step(h, i, 0., V::default(), &quiet, &wild, &war);
            if t.arrivals == 1 {
                assert_eq!(t.cars[0].stop, 1 - expected);
                assert_eq!(t.cars[0].speed, 0.);
                assert!(t.cars[0].wait > i);
                let wait = t.cars[0].wait;
                t.step(h, wait, 0., V::default(), &quiet, &wild, &war);
                assert!(t.cars[0].speed > 0.);
                break;
            }
        }
        assert_eq!(t.arrivals, 1);
        assert_eq!(war.checksum(), checksum);
    }
}

use chopper2_render::panel::{Delivery, Supply};
#[derive(Default)]
pub(super) struct FreightLog {
    serial: u32,
    loads: Vec<(usize, Delivery, u32)>,
    pub(super) delivered: u32,
}
impl FreightLog {
    fn loaded(&mut self, id: usize, from: usize, to: usize, load: community::Cargo, p: V) {
        self.serial += 1;
        self.loads.push((
            id,
            Delivery { id: self.serial, from, to, kind: load.kind as u8, units: load.units, p, ..Default::default() },
            0,
        ));
    }
    fn arrived(&mut self, id: usize, p: V, t: u32) {
        if let Some((_, load, until)) = self.loads.iter_mut().find(|(k, d, _)| *k == id && !d.delivered) {
            load.delivered = true;
            load.waiting = false;
            load.p = p;
            *until = t + 150;
            self.delivered += 1;
        }
    }
}
impl Traffic {
    pub(super) fn town_centres(&self) -> Vec<V> {
        self.villages.iter().map(|v| v.centre).collect()
    }
    pub(super) fn proxy_towns(&mut self, centres: &[V]) {
        self.villages = centres.iter().map(|&centre| Village { centre, site: 0, street: Vec::new() }).collect();
    }
    pub(super) fn vehicle_positions(&self) -> Vec<V> {
        self.cars.iter().filter(|c| c.speed > 2. && !c.parked()).map(|c| c.p).collect()
    }
    pub(super) fn supply(&mut self, t: u32) -> Supply {
        use community::Goods;
        let towns = self
            .villages
            .iter()
            .enumerate()
            .map(|(k, v)| {
                let items = [Goods::Produce, Goods::Fish].map(|kind| self.locals.stock(k, kind));
                let homes = self.locals.homes.iter().filter(|f| f.town == k);
                chopper2_render::panel::Village {
                    name: chopper::warsim::site::NAMES.get(v.site).copied().unwrap_or("PORT").into(),
                    p: v.centre,
                    stock: items.map(|s| s.shelf),
                    incoming: items.map(|s| s.incoming),
                    stores: items.map(|s| s.store),
                    open: self.locals.open(k),
                    homes: homes.clone().count() as u16,
                    hungry: homes.filter(|f| f.short).count() as u16,
                }
            })
            .collect();
        self.freight_log.loads.retain(|(_, d, until)| !d.delivered || *until >= t);
        let trucks = self
            .freight_log
            .loads
            .iter_mut()
            .map(|(k, d, _)| {
                if !d.delivered {
                    let car = &self.cars[*k];
                    d.p = car.p;
                    d.waiting = car.speed < 0.2;
                    d.diverted |= car.detour.is_some();
                }
                *d
            })
            .collect();
        let n = self.network.centres.len();
        let closed = self
            .network
            .open
            .iter()
            .enumerate()
            .filter_map(|(k, &ok)| (!ok && !self.network.links[k].is_empty() && k / n < k % n).then_some(k))
            .collect();
        Supply {
            towns,
            trucks,
            closed,
            trips: self.freight_log.delivered,
            sales: self.locals.totals.sales,
            ..Default::default()
        }
    }
    /// Light actual fuel next to a link used by an outbound consignment.
    pub(super) fn ignite_route(
        &self,
        h: &Heightfield,
        env: &mut Conditions,
        weather: &chopper::warsim::Weather,
    ) -> Option<(usize, u32)> {
        for (id, d, _) in &self.freight_log.loads {
            if d.delivered || self.locals.producer(d.to) {
                continue;
            }
            let c = &self.cars[*id];
            let (r, end) = c.path(&self.routes);
            for gate in r.gates.iter().filter(|g| r.along[g.point] >= c.s && r.along[g.point] < end) {
                let link = &self.network.links[gate.edge];
                // The approach around an airfield is outside the road graph.
                // Pick a real segment whose sampled points are within 24 m.
                for w in link.windows(2).skip(link.len() / 3) {
                    let side = right(unit(w[1] - w[0]));
                    for offset in [10., -10., 16., -16.] {
                        let p = w[0] + side * offset;
                        if env.fires.ignite(h, p, &fire::sky(weather, p, env.override_wind)) {
                            return Some((d.to, d.id));
                        }
                    }
                }
            }
        }
        None
    }
}

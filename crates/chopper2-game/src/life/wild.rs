//! Boids and herds share one neighbourhood index. Every steering decision
//! reads the previous step, including alarms spreading through a flock.
use super::*;
use Form::*;
use core::f32::consts::TAU;

#[derive(Clone, Copy)]
struct Animal {
    form: Form,
    p: V,
    last: V,
    velocity: V,
    heading: V,
    alarm: f32,
    stamina: f32,
    phase: f32,
    previous_phase: f32,
    hidden_until: u32,
    guards: u16,
    pursuit: f32,
    pursued: bool,
    decision: steering::Decision,
}
#[path = "ecology.rs"]
mod ecology;
#[path = "steering.rs"]
mod steering;
use ecology::{Habitat, Migration};

fn corridor(h: &Heightfield, roads: &traffic::Traffic, home: V, angle: f32) -> Option<V> {
    let mut best = None;
    let mut length = 35;
    for n in 0..16 {
        let d = dir(angle + n as f32 * TAU / 16.);
        let across = right(d) * 12.;
        for step in 1..=90 {
            let p = home + d * (step as f32 * 8.);
            if roads.in_town(p) || ![p, p + across, p - across].iter().all(|&q| suitable(h, Bison, q)) {
                break;
            }
            if step > length && matches!(class(h, p), Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB) {
                best = Some(p);
                length = step;
            }
        }
        if length == 90 {
            break;
        }
    }
    best
}

struct Group {
    form: Form,
    members: core::ops::Range<usize>,
    centre: V,
    home: V,
    goal: V,
    next: u32,
    last: u32,
    prey: Option<usize>,
    since: u32,
    rest: u32,
    perch: bool,
    carrier: bool,
    migration: Option<Migration>,
    tracking: bool,
    last_sign: u32,
    sniff: u32,
}
pub(super) struct Wild {
    density: f32,
    groups: Vec<Group>,
    habitat: Habitat,
    animals: Vec<Animal>,
    next: Vec<Animal>,
    grid: Grid,
    dice: Dice,
    tick: u32,
    pub(super) caught: u32,
    pub(super) escaped: u32,
    pub(super) migrations: u32,
    pub(super) dives: u32,
}

fn air(k: Form) -> bool {
    matches!(k, Bird | Gull | Hawk)
}
fn sea(k: Form) -> bool {
    matches!(k, Fish | Dolphin | Whale)
}
fn suitable(h: &Heightfield, k: Form, p: V) -> bool {
    if !inside(h, p) {
        return false;
    }
    if air(k) {
        return true;
    }
    if sea(k) {
        return h.grid_ground(p.x, p.z) < if k == Whale { -4. } else { -0.7 };
    }
    matches!(class(h, p), Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB | Class::Road | Class::Sand)
        && h.grid_ground(p.x, p.z) > 0.4
}
fn spacing(k: Form) -> f32 {
    match k {
        Bird => 2.6,
        Gull => 4.5,
        Hawk => 3.,
        Cow => 4.,
        Fish => 1.2,
        Rabbit => 2.,
        Wolf => 3.,
        Antelope => 4.,
        Bison => 5.,
        Dolphin => 5.,
        _ => 12.,
    }
}
fn speed(k: Form) -> (f32, f32) {
    match k {
        Bird => (10., 18.),
        Gull => (12., 20.),
        Hawk => (10., 24.),
        Cow => (0.95, 7.),
        Fish => (2., 7.),
        Rabbit => (0.9, 9.),
        Wolf => (2.4, 14.),
        Antelope => (1.6, 19.),
        Bison => (1.2, 12.),
        Dolphin => (6., 11.),
        Whale => (3., 5.),
        _ => unreachable!(),
    }
}
impl Wild {
    pub(super) fn empty(seed: u32) -> Self {
        Self {
            density: 1.,
            groups: Vec::new(),
            habitat: Habitat::default(),
            animals: Vec::new(),
            next: Vec::new(),
            grid: Grid::new(),
            dice: Dice((seed ^ 0x569b1531).max(1)),
            tick: 0,
            caught: 0,
            escaped: 0,
            migrations: 0,
            dives: 0,
        }
    }
    fn spawn(&mut self, h: &Heightfield, form: Form, c: V, n: usize) {
        if !suitable(h, form, c) || self.density == 0. {
            return;
        }
        let n = (n as f32 * self.density).ceil() as usize;
        let first = self.animals.len();
        let d = self.dice.angle();
        let height = match form {
            Gull => 32.,
            Hawk => 49.,
            Bird => 24. + self.dice.roll() * 55.,
            _ => 0.,
        };
        for _ in 0..n * 5 {
            if self.animals.len() == first + n {
                break;
            }
            let mut p = c + self.dice.angle() * (self.dice.roll().sqrt() * spacing(form) * (n as f32).sqrt());
            if !suitable(h, form, p)
                || self.animals[first..].iter().any(|a| dist2(a.p, p) < (spacing(form) * 0.7).powi(2))
            {
                continue;
            }
            if air(form) {
                p.y = height + self.dice.roll() * 8.;
            }
            let heading = unit(d + self.dice.angle() * 0.4);
            let velocity = heading * speed(form).0;
            self.animals.push(Animal {
                p,
                last: p,
                form,
                velocity,
                heading,
                alarm: 0.,
                phase: self.dice.roll() * TAU,
                previous_phase: 0.,
                stamina: 0.55 + 0.45 * self.dice.roll(),
                hidden_until: 0,
                guards: 0,
                pursuit: 0.,
                pursued: false,
                decision: Default::default(),
            });
        }
        let end = self.animals.len();
        if end == first {
            return;
        }
        self.groups.push(Group {
            form,
            members: first..end,
            centre: c,
            home: c,
            goal: c + d * 80.,
            last: 0,
            next: 0,
            prey: None,
            since: 0,
            rest: 0,
            perch: false,
            carrier: false,
            migration: None,
            tracking: false,
            last_sign: 0,
            sniff: 0,
        });
    }
    pub(super) fn new(
        h: &Heightfield,
        seed: u32,
        density: chopper2_render::life::Density,
        traffic: &traffic::Traffic,
    ) -> Self {
        let mut w = Self::empty(seed);
        w.density = density.wildlife;
        // Birds following the carrier, and a feeding ground off the departure lane.
        let deck = chopper::deck::Fleet::get().deck(90 * 60);
        let here = xz(deck.u, deck.v) * TEXEL_M;
        w.spawn(h, Gull, here, 26);
        if let Some(g) = w.groups.first_mut() {
            g.carrier = true;
        }
        w.spawn(h, Fish, here + xz(200., 80.), 42);
        w.spawn(h, Dolphin, here + xz(175., 100.), 8);
        w.spawn(h, Whale, here + xz(380., 100.), 2);
        // Stratified sampling keeps an even distribution without following the pilot.
        for j in 0..14 {
            for i in 0..14 {
                let mut land = None;
                let mut water = None;
                for _ in 0..12 {
                    let x = (i as f32 + 0.1 + w.dice.roll() * 0.8) * 1150.;
                    let z = (j as f32 + 0.1 + w.dice.roll() * 0.8) * 1150.;
                    let p = xz(x, z);
                    if matches!(class(h, p), Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB)
                        && [xz(36., 0.), xz(-36., 0.), xz(0., 36.), xz(0., -36.)]
                            .iter()
                            .all(|d| suitable(h, Bison, p + *d))
                    {
                        land = Some(p);
                        break;
                    }
                    if suitable(h, Whale, p) {
                        water = Some(p);
                    }
                }
                if let Some(p) = land {
                    match (i + 3 * j) % 5 {
                        0 | 1 => {
                            w.spawn(h, Bison, p, 14);
                            if (i + j) % 3 != 1 {
                                let start = (0..10)
                                    .map(|a| p + dir(a as f32 * 0.628) * 92.)
                                    .find(|x| suitable(h, Wolf, *x))
                                    .unwrap_or(p + xz(30., 0.));
                                w.spawn(h, Wolf, start, 6);
                            }
                        }
                        2 => w.spawn(h, Rabbit, p, 8),
                        _ => w.spawn(h, Antelope, p, 23),
                    }
                    if (2 * i + j) % 3 == 0 {
                        w.spawn(h, Bird, p + xz(100., 50.), 64);
                    }
                } else if let Some(p) = water {
                    if (i + j) % 3 == 0 {
                        w.spawn(h, Fish, p, 28);
                        w.spawn(h, Gull, p, 14);
                    }
                    if (i + 2 * j) % 5 == 0 {
                        w.spawn(h, Dolphin, p, 7);
                    }
                    if (i * 5 + j) % 9 == 0 {
                        w.spawn(h, Whale, p, 2);
                    }
                }
            }
        }
        // Append new populations after seeding the original habitats.
        let mut sites = Dice((seed ^ 0x4117a5e3).max(1));
        for k in 0..w.groups.len() {
            let g = &mut w.groups[k];
            let home = g.home;
            if matches!(g.form, Bison | Antelope) && sites.roll() < 0.72 {
                g.migration = corridor(h, traffic, home, sites.roll() * TAU)
                    .map(|other| w.habitat.survey(h, traffic, home, other, sites.roll()));
            } else if g.form == Rabbit && sites.roll() < 0.8 {
                w.spawn(h, Hawk, home, 1);
            }
        }
        w.density = density.livestock;
        for (barn, away) in traffic.barns() {
            let side = right(away);
            for i in 0..12 {
                let p = barn + away * (62. + 9. * i as f32) + side * ((sites.roll() - 0.5) * 90.);
                if !traffic.in_town(p)
                    && (0..8).all(|k| {
                        let at = p + dir(k as f32 * TAU / 8.) * 30.;
                        suitable(h, Cow, at) && class(h, at) != Class::Road && !traffic.in_town(at)
                    })
                    && suitable(h, Cow, p)
                {
                    w.spawn(h, Cow, p, 7);
                    break;
                }
            }
        }
        w.next = w.animals.clone();
        w
    }

    pub(super) fn protect_pools(&self, fires: &mut fire::Fires) {
        self.habitat.protect_pools(fires);
    }

    pub(super) fn weather(&mut self, t: u32, weather: &chopper::warsim::Weather) {
        self.habitat.weather(t, weather);
    }

    pub(super) fn spring(&self) -> Option<V> {
        self.habitat.spring(&self.groups)
    }

    fn index(&mut self) {
        self.grid.reset(self.animals.len());
        for (i, a) in self.animals.iter().enumerate() {
            if a.hidden_until == 0 {
                self.grid.add(i, a.p);
            }
        }
    }

    pub(super) fn crossing(&self, p: V, v: V) -> bool {
        let mut brake = false;
        self.grid.near(p, 27., |i| {
            let a = &self.animals[i];
            if air(a.form) || sea(a.form) {
                return;
            }
            let d = a.p - p;
            let side = right(v);
            let ahead = d.dot(v);
            if (0.0..26.0).contains(&ahead) && (d.dot(side).abs() < 3. || (d + a.velocity * 0.65).dot(side).abs() < 3.)
            {
                brake = true;
            }
        });
        brake
    }

    // Packs converge on one vulnerable straggler. A close group of adults
    // makes a catch difficult. Pursuit drains stamina and has a time limit.
    fn hunt(&mut self, k: usize, t: u32, dt: f32) {
        let g = &mut self.groups[k];
        if t < g.rest {
            return;
        }
        if let Some(id) = g.prey {
            let victim = self.animals[id];
            let p = victim.p;
            let wolves = g.members.clone().filter(|&i| dist2(self.animals[i].p, p) < 4.8 * 4.8).count();
            let escape = dist2(g.centre, p) > 280. * 280.
                || t - g.since > 450
                || g.members.clone().all(|i| self.animals[i].stamina < 0.15 || self.animals[i].alarm > 0.75);
            let a = &mut self.animals[id];
            if wolves >= 2 && a.guards < 3 {
                a.pursuit += dt * (wolves - 1) as f32;
            } else {
                a.pursuit = (a.pursuit - dt).max(0.);
            }
            if a.hidden_until != 0 || escape || a.pursuit > 3. + a.stamina * 2. {
                if !escape && a.hidden_until == 0 {
                    a.hidden_until = t + 3000;
                    g.goal = flat(p);
                    g.rest = t + 1100;
                    self.caught += 1;
                } else {
                    self.escaped += 1;
                    g.rest = t + 240;
                    g.goal = g.centre;
                }
                a.pursuit = 0.;
                a.pursued = false;
                g.prey = None;
            }
        } else {
            // A lone or exhausted wolf won't start a hunt it can't finish.
            if g.members
                .clone()
                .filter(|&i| {
                    let a = self.animals[i];
                    a.stamina >= 0.48 && a.alarm < 0.4
                })
                .take(2)
                .count()
                < 2
            {
                return;
            }
            let mut best = 600.;
            self.grid.near(g.centre, 245., |i| {
                let a = self.animals[i];
                if a.form != Bison || a.pursued || a.hidden_until != 0 {
                    return;
                }
                let d = dist2(g.centre, a.p).sqrt();
                let score = d + a.stamina * 55. + a.guards as f32 * 16.;
                if d < 245. && score < best {
                    g.prey = Some(i);
                    g.since = t;
                    best = score;
                }
            });
            if let Some(id) = g.prey {
                self.animals[id].pursued = true;
            }
        }
    }

    pub(super) fn step(
        &mut self,
        h: &Heightfield,
        t: u32,
        pilot: V,
        focus: V,
        ship: V,
        battle: &Conditions,
        traffic: &traffic::Traffic,
    ) {
        self.tick = t;
        self.habitat.step(t, &battle.fires);
        self.index();
        // Resolve pursuits before taking the next snapshot, including
        // when the targeted herd is on a different distant tick.
        for k in 0..self.groups.len() {
            let g = &self.groups[k];
            if g.form == Bison && t % 120 == k as u32 % 120 {
                self.habitat.mark(g, &self.animals, t);
            }
            if g.form == Wolf
                && (g.prey.is_some() && t.is_multiple_of(2)
                    || dist2(g.centre, focus) < 1300. * 1300.
                    || t % 10 == k as u32 % 10)
            {
                self.hunt(k, t, (t - g.last).min(10) as f32 * 0.1);
            }
        }
        self.next.clone_from(&self.animals);
        for k in 0..self.groups.len() {
            let g = &self.groups[k];
            let near = dist2(g.centre, focus) < 1300. * 1300.;
            // A one-second step can skip the entire contact zone.
            // Couple both sides of a distant chase at 5 Hz, without waking the island.
            let chasing = g.prey.is_some() || g.form == Bison && g.members.clone().any(|i| self.animals[i].pursued);
            if !(near || chasing && t.is_multiple_of(2) || t % 10 == k as u32 % 10) {
                continue;
            }
            let dt = (t - g.last).min(10) as f32 * 0.1;
            let g = &mut self.groups[k];
            g.last = t;
            let form = g.form;
            let bird = air(form);
            let wet = sea(form);
            if g.migration.is_some() && self.habitat.navigate(h, traffic, &battle.fires, t, g) {
                self.migrations += 1;
            }
            let migrating = g.migration.as_ref().is_some_and(Migration::moving);
            let drinking = self.habitat.graze(g, &self.animals, dt);
            let pool = self.habitat.pool(g);
            let tracking = form == Wolf && self.habitat.track(g, &battle.fires, t);
            if g.carrier {
                g.goal = ship + dir(t as f32 * 0.009) * 55.;
            } else if form == Hawk {
                // Circle the warren. Wait for enough height before committing to
                // a stoop. The rabbit can still dodge, or the pilot can scare us off.
                let hawk = self.animals[g.members.start];
                if let Some(j) = g.prey {
                    let target = self.animals[j];
                    g.goal = target.p + target.velocity * 0.4;
                    if t - g.since > 55 || hawk.alarm > 0.4 || (hawk.p.y < 6. && dist2(target.p, hawk.p) < 36.) {
                        g.prey = None;
                        g.rest = t + 185;
                    }
                } else {
                    g.goal = g.home + dir(t as f32 * 0.015 + k as f32) * 69.;
                    if t > g.rest && hawk.p.y >= 39. && hawk.alarm < 0.1 {
                        let mut best = 85. * 85.;
                        self.grid.near(g.centre, 85., |j| {
                            let a = self.animals[j];
                            let d = dist2(g.centre, a.p);
                            if a.form == Rabbit && d > 32. * 32. && d < best && !traffic.in_town(a.p) {
                                best = d;
                                g.prey = Some(j);
                            }
                        });
                        if g.prey.is_some() {
                            g.since = t;
                            self.dives += 1;
                        }
                    }
                }
            } else if !migrating
                && !g.migration.as_ref().is_some_and(|r| r.waiting)
                && drinking.is_none()
                && !tracking
                && !(form == Wolf && (g.prey.is_some() || t < g.rest))
                && (t >= g.next || dist2(g.goal, g.centre) < 12. * 12.)
            {
                g.next = t + 100 + (self.dice.roll() * 160.) as u32;
                g.perch = form == Bird && self.dice.roll() < 0.22 && !class(h, g.centre).is_water();
                // A pack born in a clearing can start inside a village. Adopt
                // the first safe patch outside instead of patrolling the houses.
                if !bird && !wet && g.migration.is_none() && traffic.in_town(g.home) && !traffic.in_town(g.centre) {
                    g.home = g.centre;
                }
                for _ in 0..6 {
                    let radius = if bird {
                        440.
                    } else if matches!(form, Rabbit | Cow) || g.migration.is_some() {
                        30.
                    } else {
                        150.
                    };
                    let p = g.home + self.dice.angle() * (self.dice.roll() * radius);
                    if suitable(h, form, p) && (bird || wet || !traffic.in_town(p)) {
                        g.goal = p;
                        break;
                    }
                }
            }
            if matches!(form, Dolphin | Gull) && !g.carrier {
                let mut best = 370. * 370.;
                self.grid.near(g.centre, 370., |i| {
                    let a = self.animals[i];
                    let d = dist2(a.p, g.centre);
                    if a.form == Fish && d < best {
                        best = d;
                        g.goal = flat(a.p);
                    }
                });
            }
            // A working boat attracts gulls and scatters nearby shoals.
            if form == Gull
                && !g.carrier
                && let Some(p) = traffic.locals.boat_near(g.centre, 480.)
            {
                g.goal = p;
            }
            let boat = if form == Fish { traffic.locals.boat_near(g.centre, 44.) } else { None };
            let mut mean = V::default();
            let mut count = 0.;
            let (walk, run) = speed(form);
            let space = spacing(form);
            let range = if form == Bison {
                85.
            } else if bird {
                42.
            } else {
                50.
            };
            let noise = battle.threat(g.centre, 320.);
            let near_fire = !wet && battle.fires.nearby(g.centre, 240.);
            let pilot_low = pilot.y - h.grid_ground(g.centre.x, g.centre.z).max(0.) < 105.;
            for i in g.members.clone() {
                let a = self.animals[i];
                let b = &mut self.next[i];
                b.last = a.p;
                b.previous_phase = a.phase;
                if a.hidden_until > 0 {
                    // Rejoin a travelling herd out of sight, even after
                    // it has moved to a different pasture since the catch.
                    if !near && t >= a.hidden_until {
                        let at = g
                            .members
                            .clone()
                            .map(|j| self.animals[j])
                            .find(|m| m.hidden_until == 0)
                            .map_or(g.home, |m| m.p);
                        if dist2(at, focus) < 1300. * 1300. || battle.fires.threat(at, 90.).is_some() {
                            continue;
                        }
                        b.p = at;
                        b.last = b.p;
                        b.hidden_until = 0;
                        b.decision = Default::default();
                        b.alarm = 0.;
                        b.stamina = 1.;
                    }
                    continue;
                }
                let mut repel = V::default();
                let mut align = V::default();
                let mut pull = V::default();
                let mut crowd = 0.;
                let mut guards = 0;
                let mut alarm = (a.alarm - dt * 0.24).max(0.);
                let mut danger = boat.filter(|&p| dist2(p, a.p) < 30. * 30.);
                let mut closest = range * range;
                self.grid.near(a.p, range, |j| {
                    if j == i {
                        return;
                    }
                    let o = self.animals[j];
                    let d = o.p - a.p;
                    let d2 = d.dot(d);
                    if d2 >= range * range {
                        return;
                    }
                    if o.form == form {
                        if d2 < space * space * 3. {
                            repel = repel - d * (space / (d2 + 0.1));
                        }
                        if d2 < 14. * 14. {
                            guards += 1;
                        }
                        if d2 < (space * 8.).powi(2) {
                            crowd += 1.;
                            align = align + o.heading;
                            pull = pull + d;
                            if o.alarm > 0.65 {
                                alarm = alarm.max(o.alarm - 0.12);
                            }
                        }
                    } else if matches!(
                        (form, o.form),
                        (Bison | Antelope | Rabbit | Cow, Wolf) | (Rabbit | Bird, Hawk) | (Fish, Dolphin)
                    ) && d2 < closest
                    {
                        closest = d2;
                        danger = Some(o.p);
                    }
                });
                b.guards = guards;
                let mut aim = unit(flat(g.goal - a.p));
                let turn = t as f32 * 0.025 + k as f32;
                if bird && form != Hawk {
                    aim = unit(aim + right(aim) * (turn.sin() * 0.9));
                } else if !wet && !bird && !migrating && form != Wolf && (turn * 0.3 + i as f32 * 0.03).sin() > 0.45 {
                    // Grazing.
                    aim = aim * 0.08;
                }
                let mut pace = walk * aim.length();
                if let Some(radius) = drinking {
                    // Settle at the bank facing the pool. Local separation
                    // fans the herd out along the shoreline.
                    let to = flat(g.home - a.p);
                    let shore = chopper2_render::environment::bank(g.home, unit(to) * -1., radius);
                    let gap = to.length() - shore - if form == Bison { 1.7 } else { 1.2 };
                    aim = unit(to) * gap.clamp(-1., 1.);
                    pace = (gap.abs() * 0.9).min(3.);
                } else if migrating {
                    pace = if form == Bison { 3.2 } else { 4.8 };
                } else if form == Hawk && g.prey.is_some() {
                    pace = run.min((g.goal - flat(a.p)).length() * 1.6);
                }
                if g.perch && bird {
                    pace = 0.;
                }
                if form == Wolf {
                    if let Some(j) = g.prey {
                        let target = self.animals[j];
                        let to = flat(target.p - a.p);
                        let forward = unit(flat(target.p - g.centre));
                        // Spread out while stalking. Start the sprint just before
                        // the herd's 85 m lookout radius, then cut across its turn.
                        let range = to.length();
                        let wing = (i % 3) as f32 - 1.;
                        let flank = right(forward) * wing * ((range - 4.).max(0.) * 0.32).min(18.);
                        let lead = (range / run).min(if wing == 0. { 1.1 } else { 2.6 });
                        aim = unit(to + flank + target.velocity * lead);
                        let sprint = range < 101. || (target.alarm > 0.6 && range < 136.);
                        pace = if sprint { run * (0.78 + 0.22 * a.stamina) } else { 5.5 };
                        if range < 7. {
                            pace = pace.min(target.velocity.length() + range * 1.5);
                        }
                    } else if tracking {
                        pace = 5.4;
                    } else if t < g.rest {
                        pace = if dist2(a.p, g.goal) > 14. * 14. { 1.8 } else { 0. };
                    }
                }
                let mut avoid = V::default();
                if let Some(p) = danger {
                    let defence = form == Bison && guards >= 3 && closest < 23. * 23. && a.stamina > 0.45;
                    avoid = unit(flat(a.p - p)) * if defence { -1. } else { 1. };
                    alarm = 1.;
                }
                if !wet && let Some(c) = traffic.scares(a.p) {
                    avoid = unit(flat(a.p - c));
                    alarm = 1.;
                }
                // A herd can straddle a fire line. Each animal close to
                // the flames chooses its own escape side.
                let fire = if near_fire { battle.fires.threat(a.p, 65.) } else { None };
                if let Some(p) = fire.or(noise) {
                    avoid = unit(flat(a.p - p));
                    alarm = 1.;
                }
                if pilot_low && dist2(a.p, pilot) < (if wet { 82.0f32 } else { 162. }).powi(2) {
                    avoid = unit(flat(a.p - pilot));
                    alarm = 1.;
                }
                if pilot_low && dist2(a.p, pilot) < 110. * 110. {
                    let push = battle.wake.push(a.p);
                    if push.dot(push) > 0.002 {
                        avoid = unit(avoid + push * 4.);
                        alarm = alarm.max((push.length() * 2.).min(1.));
                    }
                }
                b.alarm = alarm;
                if alarm > 0.05 {
                    pace = pace.max(run * alarm * (0.55 + 0.45 * a.stamina));
                    aim = aim * (1. - alarm) + a.heading * alarm + avoid * (alarm * 2.5);
                }
                if crowd > 0. && drinking.is_none() {
                    let social = unit(align) * 0.8 + unit(pull) * 0.5;
                    aim = aim + social * if form == Wolf { 0.24 } else { 0.76 };
                }
                let homeward = flat(g.centre - a.p);
                if !(form == Wolf && g.prey.is_some()) && homeward.length() > space * 9. {
                    aim = aim + unit(homeward) * 1.4;
                }
                aim = aim + repel * 1.8;
                if repel.length() > 0.3 {
                    pace = pace.max(walk * 0.7);
                }
                let desired = unit(flat(aim)) * pace;
                let mut v = a.velocity + (desired - a.velocity) * (dt * if bird { 2.3 } else { 3.5 }).min(1.);
                if let Some(pool) = pool
                    && alarm < 0.1
                {
                    v = ecology::skirt_pool(pool, a.p, v, dt, walk);
                }
                if !bird && !wet {
                    (v, b.decision, b.heading) = steering::decide(
                        h, traffic, g, &a, t, dt, v, alarm, avoid, drinking.is_some() || migrating || tracking,
                    );
                    pace = v.length();
                } else {
                    let limit = if bird { 100. } else { 12. };
                    if !suitable(h, form, a.p + unit(v) * limit) {
                        let left = right(unit(v));
                        v = if suitable(h, form, a.p + left * limit) {
                            left * pace
                        } else {
                            unit(flat(g.home - a.p)) * pace
                        };
                    }
                }
                let mut p = a.p + v * dt;
                if (bird || wet) && !suitable(h, form, p) {
                    p = a.p;
                    v = unit(flat(g.home - a.p)) * walk;
                }
                if bird {
                    let floor = h.grid_ground(p.x, p.z).max(0.);
                    let woods = class(h, p) == Class::Forest;
                    let perch = g.perch && alarm < 0.1 && !woods && !class(h, p).is_water();
                    let up = if form == Hawk {
                        if g.prey.is_some() { 2. } else { 48. + turn.sin() * 6. }
                    } else if perch {
                        0.35
                    } else if g.carrier {
                        37.
                    } else {
                        29. + (turn + a.phase * 0.1).sin() * 12. + alarm * 27.
                    };
                    let desired = up.max(if woods || traffic.in_town(p) { 22. } else { 0. });
                    let descent = if form == Hawk { 19. } else { 8. };
                    let change = (desired - a.p.y + aim.y * 3.).clamp(-descent * dt, 16. * dt);
                    p.y = (a.p.y + change).max(if woods { 18. } else { 0.35 });
                    // Anticipate a steep uphill turn; never dive into a ridge.
                    let ahead = p + v;
                    if !perch {
                        p.y = p.y.max(h.grid_ground(ahead.x, ahead.z) - floor + 3.);
                    }
                }
                b.p = p;
                b.velocity = v;
                if drinking.is_some() && alarm < 0.1 && v.length() < 0.6 {
                    b.heading = steering::turn(a.heading, unit(flat(g.home - p)), dt);
                } else if (bird || wet) && v.length() > 0.05 {
                    b.heading = unit(v);
                }
                let fast = (alarm > 0.05 || !migrating) && pace > walk * 1.8 && (form != Wolf || pace > 6.);
                b.stamina = (a.stamina
                    + dt * if !fast {
                        0.017
                    } else if form == Wolf {
                        -0.042
                    } else {
                        -0.024
                    })
                .clamp(0., 1.);
                let rate = if bird {
                    if pace > 1. { 21. } else { 1. }
                } else if wet {
                    if form == Whale { 0.38 } else { 1.6 }
                } else {
                    v.length() * 3.
                };
                b.phase = (a.phase + dt * rate).rem_euclid(TAU);
                mean = mean + flat(p);
                count += 1.;
            }
            if count > 0. {
                g.centre = mean * (1. / count);
            }
        }
        core::mem::swap(&mut self.animals, &mut self.next);
    }

    pub(super) fn sounds(&self, h: &Heightfield, ear: &mut sound::Listener) {
        use chopper_audio::island::Source;
        for g in &self.groups {
            if dist2(g.centre, ear.eye) > 370. * 370. {
                continue;
            }
            let source = match g.form {
                Bird => Source::Birds,
                Gull => Source::Gulls,
                Bison | Antelope | Cow => Source::Hooves,
                _ => continue,
            };
            let mut height = 0.;
            let mut pace = 0.;
            let mut n = 0.;
            for i in g.members.clone() {
                let a = &self.animals[i];
                if a.hidden_until != 0 {
                    continue;
                }
                height += a.p.y;
                pace += a.velocity.length();
                n += 1.;
            }
            if n == 0. {
                continue;
            }
            let activity = pace / n;
            let running = ((activity - 2.) / 7.).clamp(0., 1.);
            let level = (n / 10.).min(1.).sqrt() * if air(g.form) { 1. } else { running };
            let at = traffic::ground(h, g.centre) + V::new(0., height / n, 0.);
            ear.hear(source, at, level, activity / speed(g.form).1);
        }
    }

    pub(super) fn show(&self, h: &Heightfield, alpha: f32, eye: V, frame: &mut Living) {
        self.habitat.show(eye, &mut frame.environment);
        for g in &self.groups {
            if dist2(eye, g.centre) > 1300. * 1300. {
                continue;
            }
            let f = if self.tick == g.last { alpha } else { ((self.tick - g.last) as f32 + alpha) * 0.1 };
            for i in g.members.clone() {
                let a = self.animals[i];
                if a.hidden_until != 0 || dist2(a.p, eye) > 1100. * 1100. {
                    continue;
                }
                let mut p = a.last + (a.p - a.last) * f;
                let mut v = a.heading;
                // After step swaps the buffers, next holds the previous
                // headings. Interpolate only continuous local ground turns.
                if !air(a.form) && !sea(a.form) && f < 1.
                    && let Some(last) = self.next.get(i)
                    && last.heading.dot(a.heading) > 0.
                {
                    v = unit(last.heading + (a.heading - last.heading) * f);
                }
                let mut activity = a.velocity.length() / speed(a.form).1;
                let prev = a.previous_phase;
                let phase = prev + (a.phase - prev).rem_euclid(TAU) * f;
                if sea(a.form) {
                    p.y = match a.form {
                        Dolphin => (phase.sin() * 2.7 - 1.1).max(-1.),
                        Whale => (phase.sin() * 3. - 1.4).max(-2.8),
                        _ => 0.08 + phase.sin() * 0.08,
                    };
                    if a.form != Fish {
                        v.y = phase.cos() * 0.55;
                    }
                } else {
                    p.y += h.surface(p.x, p.z);
                    if air(a.form) {
                        v.y = ((a.p.y - a.last.y) * 0.4).clamp(-0.5, 0.5);
                    } else {
                        let slope = |q: V| h.surface(q.x, q.z);
                        v.y = ((slope(p + v) - slope(p - v)) * 0.5).clamp(-0.45, 0.45);
                    }
                    activity = activity.max(a.alarm);
                }
                frame.poses.push(Pose {
                    form: a.form,
                    p,
                    dir: unit(v),
                    phase,
                    action: activity,
                    variant: i as u32,
                    passengers: 0,
                    stock: [0, 0],
                });
            }
        }
    }
}

#[cfg(feature = "std")]
impl Wild {
    pub(super) fn report(&self) -> String {
        self.habitat.report()
    }

    pub(super) fn counts(&self) -> (usize, usize) {
        (self.groups.len(), self.animals.len())
    }
    pub(super) fn focus(&self, name: &str) -> Option<(V, f32, f32)> {
        match name {
            "graze" => return Some((self.habitat.grazing(&self.groups)?, 38., 16.)),
            "tracking" => {
                let pack = self.groups.iter().filter(|g| g.last_sign > 0).max_by_key(|g| (g.tracking, g.last_sign))?;
                return Some((pack.centre, 24., 10.));
            }
            _ => {}
        }
        let (kind, back, up): (Form, f32, f32) = match name {
            "hunt" => (Wolf, 25., 13.),
            "pasture" => (Cow, 21., 7.),
            "hawk" => (Hawk, 8., 3.),
            "migration" => (Antelope, 46., 23.),
            "herd" => (Antelope, 25., 9.),
            "bison" => (Bison, 23., 9.),
            "flock" => (Bird, 39., 9.),
            "pod" => (Dolphin, 24., 10.),
            "whale" => (Whale, 32., 16.),
            "gulls" => (Gull, 48., 9.),
            _ => return None,
        };
        let mut groups = self.groups.iter().filter(|g| g.form == kind);
        let g = if name == "migration" {
            groups.find(|g| g.migration.as_ref().is_some_and(Migration::moving))?
        } else if kind == Wolf {
            groups.min_by_key(|g| g.prey.map_or(u32::MAX, |i| dist2(g.centre, self.animals[i].p) as u32))?
        } else if kind == Bison {
            // A pack can split the herd. Aim at a compact group whose
            // centre is still occupied, instead of the gap between runners.
            groups.max_by_key(|g| {
                g.members
                    .clone()
                    .filter(|&i| {
                        let a = self.animals[i];
                        a.hidden_until == 0 && dist2(a.p, g.centre) < 13. * 13.
                    })
                    .count()
            })?
        } else {
            groups.next()?
        };
        if kind == Wolf
            && let Some(i) = g.prey
        {
            let target = self.animals[i].p;
            return Some(((target + g.centre) * 0.5, back.max((target - g.centre).length() * 0.75), up));
        }
        let mut at = g.centre;
        if air(kind) {
            at.y = g.members.clone().map(|i| self.animals[i].p.y).sum::<f32>() / g.members.len() as f32;
        }
        Some((at, back, up))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pack_can_intercept_a_moving_target_locally_and_beyond_view() {
        let h = field();
        let c = xz(790., 840.);
        let traffic = traffic::Traffic::empty();
        let quiet = Conditions::default();
        for eye in [c, xz(4000., 4000.)] {
            let mut w = Wild::empty(77);
            w.spawn(&h, Bison, c, 1);
            w.spawn(&h, Wolf, c - xz(58., 0.), 6);
            w.animals[0].stamina = 0.28;
            for a in &mut w.animals[1..] {
                a.stamina = 1.;
            }
            for t in 1..250 {
                w.step(&h, t, V::default(), eye, c, &quiet, &traffic);
                if w.caught > 0 {
                    break;
                }
            }
            assert_eq!(w.caught, 1);
            assert!(dist2(w.animals[0].p, c) > 10. * 10.);
            assert!(!w.animals[0].pursued);
        }
    }

    #[test]
    fn herds_move_to_a_second_pasture_and_return_without_crossing_water() {
        let mut h = field();
        let c = xz(975., 840.);
        let traffic = traffic::Traffic::empty();
        let quiet = Conditions::default();
        for row in h.height.chunks_mut(h.grid) {
            row[140..145].fill(-5.);
        }
        let other = corridor(&h, &traffic, c, 0.).unwrap();
        assert!(other.x < 140. * h.cell_m);
        let mut w = Wild::empty(4);
        w.spawn(&h, Antelope, c, 15);
        let a = w.habitat.add(&h, c);
        let b = w.habitat.add(&h, other);
        w.groups[0].migration = Some(Migration::new(vec![a, b], 0.));
        for t in 1..8500 {
            w.step(&h, t, V::default(), xz(4000., 4000.), c, &quiet, &traffic);
            if w.migrations == 2 {
                break;
            }
        }
        assert_eq!(w.migrations, 2);
        assert_eq!(w.groups[0].home, c);
        assert!(dist2(w.groups[0].centre, c) < 32. * 32.);
    }

    #[test]
    fn a_hawk_swoops_scattering_rabbits_then_climbs_away() {
        let h = field();
        let c = xz(900., 800.);
        let traffic = traffic::Traffic::empty();
        let quiet = Conditions::default();
        let mut w = Wild::empty(76);
        w.spawn(&h, Hawk, c, 1);
        w.spawn(&h, Rabbit, c + xz(58., 0.), 6);
        let mut alarm = false;
        let mut low = false;
        for t in 1..130 {
            w.step(&h, t, V::default(), c, c, &quiet, &traffic);
            alarm |= w.animals[1..].iter().any(|a| a.alarm > 0.7);
            low |= w.animals[0].p.y < 8.;
        }
        assert_eq!(w.dives, 1);
        assert!(low && alarm && w.animals[0].p.y > 30.);
        assert!(w.groups[0].prey.is_none());
    }

    #[test]
    fn pack_needs_cooperation_and_exhaustion_gives_the_prey_an_escape() {
        let h = field();
        let traffic = traffic::Traffic::empty();
        let quiet = Conditions::default();
        let c = xz(890., 770.);
        let mut w = Wild::empty(1983);
        w.spawn(&h, Bison, c, 1);
        w.spawn(&h, Wolf, c, 5);
        assert_eq!(w.groups.len(), 2);
        let prey = w.animals[0].p;
        let pack = w.groups[1].members.clone();
        w.groups[1].prey = Some(0);
        for i in pack.clone() {
            w.animals[i].p = prey + xz(30., 0.);
        }
        w.animals[1].p = prey;
        w.hunt(1, 1, 1.);
        assert_eq!(w.animals[0].pursuit, 0.);
        for i in pack.clone() {
            w.animals[i].stamina = 0.;
        }
        w.hunt(1, 2, 1.);
        assert_eq!(w.escaped, 1);
        assert_eq!(w.animals[0].hidden_until, 0);
        w.groups[1].rest = 0;
        w.groups[1].prey = Some(0);
        for i in pack {
            w.animals[i].p = prey + xz(i as f32, 0.);
            w.animals[i].stamina = 1.;
        }
        for i in 3..150 {
            w.step(&h, i, V::default(), c, c, &quiet, &traffic);
            if w.caught > 0 {
                break;
            }
        }
        assert_eq!(w.caught, 1);
        let mut view = Living::default();
        w.show(&h, 1., c, &mut view);
        assert!(view.poses.iter().all(|a| a.form == Wolf));
        assert!(w.animals[0].hidden_until > w.tick);
    }

    #[test]
    fn a_grazing_herd_runs_from_an_active_fire() {
        let h = field();
        let traffic = traffic::Traffic::empty();
        let mut env = Conditions::default();
        let c = xz(804., 900.);
        let mut w = Wild::empty(19);
        w.spawn(&h, Antelope, c, 22);
        let front = c - xz(50., 0.);
        assert!(env.fires.ignite(&h, front, &chopper2_render::Sky::default()));
        w.step(&h, 1, V::default(), c, c, &env, &traffic);
        assert!(w.animals.iter().all(|a| a.alarm >= 0.95));
        let before = dist2(w.groups[0].centre, front);
        for t in 2..45 {
            w.step(&h, t, V::default(), c, c, &env, &traffic);
        }
        assert!(dist2(w.groups[0].centre, front) > before);
    }

    #[test]
    fn a_flock_separates_aligns_and_reacts_to_flight() {
        let h = field();
        let traffic = traffic::Traffic::empty();
        let quiet = Conditions::default();
        let c = xz(800., 900.);
        let mut w = Wild::empty(13);
        w.spawn(&h, Bird, c, 44);
        let n = w.animals.len() as f32;
        assert!(n > 35.);
        let p = w.animals[0].p;
        w.animals[1].p = p + xz(0.12, 0.);
        for t in 1..100 {
            w.step(&h, t, V::default(), c, c, &quiet, &traffic);
        }
        let centre = w.groups[0].centre;
        let mean = w.animals.iter().fold(V::default(), |v, a| v + a.heading) * (1. / n);
        assert!(mean.length() > 0.52);
        assert!(dist2(w.animals[0].p, w.animals[1].p) > 1.);
        assert!(w.animals.iter().all(|a| a.alarm == 0. && dist2(centre, a.p) < 110. * 110.));
        w.step(&h, 100, centre + V::new(0., 37., 0.), c, c, &quiet, &traffic);
        assert!(w.animals.iter().all(|a| a.alarm > 0.9 && a.p.y >= a.last.y));
        // Complete the same integration step in the distance only once a second.
        let far = xz(4000., 4000.);
        let pos = w.animals[0].p;
        for t in 101..110 {
            w.step(&h, t, far, far, c, &quiet, &traffic);
        }
        assert_eq!(pos, w.animals[0].p);
        w.step(&h, 110, far, far, c, &quiet, &traffic);
        assert_ne!(pos, w.animals[0].p);
    }
}

impl Wild {
    pub(super) fn size(&self) -> (usize, usize) {
        (self.groups.len(), self.animals.len())
    }
    pub(super) fn seed_sector(
        h: &Heightfield,
        traffic: &traffic::Traffic,
        seed: u32,
        id: usize,
        n: usize,
        scale: f32,
    ) -> Self {
        let mut w = Self::empty((seed ^ (id as u32 + 1).wrapping_mul(0x9e3779b9)).max(1));
        w.density = scale;
        for k in 0..n {
            let species = match (k + id) % 7 {
                0 => Bison,
                1 => Bird,
                2 => Rabbit,
                3 => Gull,
                4 => Fish,
                _ => Antelope,
            };
            for _ in 0..160 {
                let p = xz(
                    ((id % 4) as f32 + w.dice.roll()) * 4064. + 40.,
                    ((id / 4) as f32 + w.dice.roll()) * 4064. + 40.,
                );
                if !suitable(h, species, p)
                    || traffic.in_town(p)
                    || w.groups.iter().any(|g| dist2(g.home, p) < 100. * 100.)
                {
                    continue;
                }
                let before = w.groups.len();
                w.spawn(
                    h,
                    species,
                    p,
                    match species {
                        Bison => 14,
                        Bird => 45,
                        Rabbit => 9,
                        Fish => 28,
                        Gull => 16,
                        _ => 21,
                    },
                );
                if w.groups.len() > before {
                    break;
                }
            }
        }
        w.next = w.animals.clone();
        w
    }
    pub(super) fn road_users<'a>(&'a self, h: &'a Heightfield) -> impl Iterator<Item = V> + 'a {
        self.animals
            .iter()
            .filter(move |a| {
                !air(a.form) && !sea(a.form) && a.hidden_until == 0 && inside(h, a.p) && class(h, a.p) == Class::Road
            })
            .map(|a| a.p)
    }
}

//! Foot traffic on the edges of the village streets and small fishing boats
//! working the water off each port. Positions are in metres, times in 10 Hz steps.
use super::*;
use chopper2_render::life::Footpath;
use core::f32::consts::TAU;

#[path = "routines.rs"]
mod routines;
pub(super) use routines::{Cargo, Goods, Intention, Resident, morning};
use routines::{Routine, Totals, Town};
use chopper2_render::quality::reach;

/// How far from the eye people and boats are handed to the renderer: as far as it ever draws them
/// (`quality::reach`; it draws what the frame has time for).
const PEOPLE: f32 = reach::PERSON;
const BOATS: f32 = reach::FOG;

// The centre lines of the three streets on each axis are -54, 0 and 54 m.
// Each curb is 1.6 m beyond the edge of the 8 m road. Short edges cross it.
const AXIS: [f32; 6] = [-59.6, -48.4, -5.6, 5.6, 48.4, 59.6];
struct Corner {
    p: V,
    links: Vec<usize>,
    next: [usize; 36],
}
struct Walker {
    plan: Routine,
    household: usize,
    home: usize,
    village: usize,
    bay: usize,
    riding: Option<usize>,
    gather: bool,
    from: usize,
    to: usize,
    p: V,
    last: V,
    heading: V,
    gait: f32,
    speed: f32,
    wait: u32,
    crossing: bool,
}
struct Boat {
    port: V,
    berth: V,
    course: V,
    length: f32,
    along: f32,
    last: f32,
    sign: f32,
    turn: f32,
    speed: f32,
    wait: u32,
}
impl Boat {
    fn pos(&self) -> V {
        self.berth + self.course * self.along
    }
    fn step(&mut self, t: u32, hazard: Option<V>) -> bool {
        self.last = self.along;
        // Swing round at anchor. Don't snap the bow through 180 degrees
        // when a boat finishes fishing or reverses to avoid a threat.
        let previous = self.sign;
        let mut speed = 5.4;
        if let Some(danger) = hazard {
            // Each safe channel has two exits. Leave by the one away from
            // the disturbance, or hold at its end until the water clears.
            self.sign = if (self.pos() - danger).dot(self.course) >= 0. { 1. } else { -1. };
            self.wait = t;
            speed = 8.;
        }
        if previous != self.sign {
            self.turn = 1. - self.turn;
        }
        self.turn = (self.turn - 0.04).max(0.);
        if t < self.wait || self.turn > 0. {
            self.speed = 0.;
            return false;
        }
        let left = if self.sign > 0. { self.length - self.along } else { self.along };
        self.speed = (self.speed + 0.12).min(speed).min((left * 2.).sqrt().max(0.4));
        self.along = (self.along + self.speed * self.sign * 0.1).clamp(0., self.length);
        if self.along > 0. && self.along < self.length {
            return false;
        }
        self.speed = 0.;
        if hazard.is_some() {
            return false;
        }
        self.sign = -self.sign;
        self.turn = 1.;
        self.wait = t + if self.along == 0. { 240 } else { 530 };
        self.along == 0.
    }
}

#[derive(Default)]
pub(super) struct Community {
    pub(super) population: u32,
    pub(super) intentions: Vec<Intention>,
    pub(super) homes: Vec<turbo::Home>,
    pub(super) returned_food: Vec<usize>,
    towns: Vec<Town>,
    pub(super) totals: Totals,
    corners: Vec<Corner>,
    paths: Vec<Footpath>,
    people: Vec<Walker>,
    pedestrians_in_road: Vec<V>,
    boats: Vec<Boat>,
    tick: u32,
    pub(super) boardings: u32,
    pub(super) sheltered: u32,
    pub(super) returned: u32,
    pub(super) landings: u32,
    pub(super) crossings: u32,
}
impl Community {
    pub(super) fn village(&mut self, h: &Heightfield, centre: V, forward: V, density: f32, dice: &mut Dice) {
        let first = self.corners.len();
        for (row, z) in AXIS.iter().enumerate() {
            for (column, x) in AXIS.iter().enumerate() {
                let p = centre + forward * *z + right(forward) * *x;
                let i = self.corners.len();
                self.corners.push(Corner { p, links: Vec::new(), next: [EMPTY; 36] });
                for (ok, offset) in [(row > 0, 6), (column > 0, 1)] {
                    if !ok {
                        continue;
                    }
                    let j = i - offset;
                    let delta = self.corners[j].p - p;
                    if (0..=12).all(|k| traffic::safe(h, p + delta * (k as f32 / 12.))) {
                        if delta.dot(delta) > 400. || dist2(p, centre) < 10. * 10. {
                            self.paths.push(Footpath { ends: [p, p + delta], crossing: delta.dot(delta) < 400. });
                        }
                        self.corners[i].links.push(j);
                        self.corners[j].links.push(i);
                    }
                }
            }
        }
        // One small table per village. Each column gives the next corner
        // along the footways to that destination, including both bus stops.
        for side in 0..36 {
            let stop = first + side;
            let mut queue = vec![stop];
            self.corners[stop].next[side] = stop;
            let mut k = 0;
            while k < queue.len() {
                let j = queue[k];
                k += 1;
                for idx in 0..self.corners[j].links.len() {
                    let i = self.corners[j].links[idx];
                    if self.corners[i].next[side] == EMPTY {
                        self.corners[i].next[side] = j;
                        queue.push(i);
                    }
                }
            }
        }
        let before = self.people.len();
        for i in first..self.corners.len() {
            let node = &self.corners[i];
            if dice.roll() >= 0.62 * density {
                continue;
            }
            let Some(&to) = node.links.iter().find(|&&j| dist2(node.p, self.corners[j].p) > 400.) else { continue };
            let d = self.corners[to].p - node.p;
            let p = node.p + d * dice.roll();
            self.people.push(Walker {
                plan: Routine::default(),
                household: 0,
                home: first / 36,
                village: first / 36,
                bay: 0,
                riding: None,
                gather: false,
                from: i,
                to,
                p,
                last: p,
                heading: unit(d),
                speed: 1.1 + dice.roll() * 0.65,
                wait: 0,
                crossing: false,
                gait: dice.roll() * TAU,
            });
        }
        // Repeat the original distribution across additional occupants. Give
        // each walker a separate position on the pavement, gait and pace.
        let n = self.people.len() - before;
        for k in n..n * self.population.max(100) as usize / 100 {
            let w = &self.people[before + k % n];
            let from = w.from;
            let to = w.to;
            let a = self.corners[from].p;
            let d = self.corners[to].p - a;
            let mut rng = Dice((k as u32 + 1).wrapping_mul(7727) ^ first as u32);
            let p = a + d * rng.roll();
            self.people.push(Walker {
                plan: Routine::default(),
                household: 0,
                home: first / 36,
                village: first / 36,
                bay: 0,
                riding: None,
                gather: false,
                from,
                to,
                p,
                last: p,
                heading: unit(d),
                speed: 1.1 + 0.65 * rng.roll(),
                wait: 0,
                crossing: false,
                gait: rng.roll() * TAU,
            });
        }
    }

    pub(super) fn port(&mut self, h: &Heightfield, centre: V, density: f32, dice: &mut Dice) {
        // Find navigable channels from the actual shore. Check both sides of
        // the hull, including enough room at the ends to turn around.
        let base = dice.roll() * TAU;
        let mut needed = (density * 3. + dice.roll()) as usize;
        for ray in 0..48 {
            if needed == 0 {
                break;
            }
            let course = dir(base + ((ray * 17) % 48) as f32 * TAU / 48.);
            let side = right(course) * 5.;
            let wet = |p: V| inside(h, p) && h.grid_ground(p.x, p.z) < -1.6;
            let mut run = 0;
            let mut berth = centre;
            let target = 72 + (dice.roll() * 94.) as usize;
            for i in 1..=300 {
                let p = centre + course * (i as f32 * 4.);
                if wet(p) && wet(p + side) && wet(p - side) {
                    if run == 0 {
                        berth = p + course * 12.;
                    }
                    run += 1;
                    if run >= target {
                        break;
                    }
                } else if run >= 68 || i >= 135 {
                    break;
                } else {
                    run = 0;
                }
            }
            if run < 68 || self.boats.iter().any(|b| dist2(berth, b.berth) < 65. * 65.) {
                continue;
            }
            let length = (run - 7) as f32 * 4.;
            let along = dice.roll() * length;
            self.boats.push(Boat {
                port: centre,
                berth,
                course,
                length,
                along,
                last: along,
                sign: if dice.roll() < 0.5 { 1. } else { -1. },
                speed: 5.4,
                turn: 0.,
                wait: 0,
            });
            needed -= 1;
        }
    }

    pub(super) fn assign(&mut self, home: usize, seats: &[usize]) {
        let capacity = seats.iter().sum::<usize>();
        for (rank, w) in self.people.iter_mut().filter(|w| w.home == home).enumerate() {
            // Interleave seat assignments so a small village uses cars as
            // well as the bus and late arrivals can leave in smaller groups.
            let mut index = (rank * 11) % capacity;
            w.bay = 0;
            while index >= seats[w.bay] {
                index -= seats[w.bay];
                w.bay += 1;
            }
        }
    }
    pub(super) fn order(&mut self, home: usize, outbound: bool, returning: bool) {
        for w in self.people.iter_mut().filter(|w| w.home == home && w.riding.is_none()) {
            w.gather = if w.village == home { outbound } else { returning };
            if w.gather {
                w.wait = 0;
            }
        }
    }
    #[cfg(test)]
    pub(super) fn passengers(&self, id: usize) -> usize {
        self.people.iter().filter(|w| w.riding == Some(id)).count()
    }
    pub(super) fn away(&self, home: usize, bay: Option<usize>) -> Option<usize> {
        self.people
            .iter()
            .find(|w| w.home == home && w.village != home && w.riding.is_none() && bay.is_none_or(|b| w.bay == b))
            .map(|w| w.village)
    }
    pub(super) fn waiting(&self, home: usize, at: usize, bay: Option<usize>) -> usize {
        self.people
            .iter()
            .filter(|w| w.home == home && w.village == at && w.riding.is_none() && bay.is_none_or(|b| b == w.bay))
            .count()
    }
    fn kerb(corners: &[Corner], at: usize, home: usize, bay: usize, id: usize) -> V {
        let side = usize::from(at != home);
        let start = at * 36 + 26 + side;
        let axis = unit(corners[at * 36 + 27].p - corners[at * 36 + 26].p);
        let distance = 6.4 + 10. * bay as f32 + (id % 5) as f32 * 0.7 - 1.4;
        corners[start].p + axis * (if side == 0 { -distance } else { distance }) + right(axis) * (id % 3) as f32 * 0.42
    }
    pub(super) fn board(&mut self, id: usize, home: usize, at: usize, bay: usize, car: V, daily: bool) -> bool {
        for w in &mut self.people {
            if w.riding.is_none()
                && (if daily { w.plan.bus() && !w.gather } else { w.gather })
                && !w.crossing
                && w.home == home
                && w.village == at
                && w.bay == bay
                && dist2(w.p, car) < 4. * 4.
            {
                w.riding = Some(id);
                w.gather = false;
                w.plan.commuting = daily;
                if !daily {
                    self.boardings += 1;
                }
                return true;
            }
        }
        false
    }
    pub(super) fn alight(&mut self, id: usize, at: usize) -> bool {
        for (i, w) in self.people.iter_mut().enumerate() {
            if w.riding != Some(id) {
                continue;
            }
            w.riding = None;
            let travelled = w.village != at;
            w.village = at;
            w.from = at * 36 + 26 + usize::from(at != w.home);
            w.to = w.from;
            w.p = Self::kerb(&self.corners, at, w.home, w.bay, i);
            w.last = w.p;
            w.wait = 0;
            if travelled {
                if at == w.home {
                    if w.plan.displaced {
                        self.returned += 1;
                    } else {
                        self.totals.homecomings += 1;
                    }
                    w.plan.displaced = false;
                } else if w.plan.commuting {
                    self.totals.commuters += 1;
                } else {
                    w.plan.displaced = true;
                    self.sheltered += 1;
                }
            }
            w.plan.commuting = false;
            w.gather = false;
            return true;
        }
        false
    }

    pub(super) fn step(
        &mut self,
        h: &Heightfield,
        t: u32,
        pilot: V,
        night: f32,
        battle: &Conditions,
        car_coming: impl Fn(V) -> bool,
    ) {
        self.tick = t;
        self.pedestrians_in_road.clear();
        for (id, w) in self.people.iter_mut().enumerate() {
            if w.riding.is_some() {
                continue;
            }
            w.last = w.p;
            let low = dist2(pilot, w.p) < 90. * 90. && pilot.y - h.grid_ground(w.p.x, w.p.z) < 45.;
            let gust = battle.wake.push(w.p);
            let danger = if gust.dot(gust) > 0.02 {
                Some(w.p - gust * 25.)
            } else if low {
                Some(pilot)
            } else {
                battle.threat(w.p, 190.)
            };
            if danger.is_some() {
                w.plan.present = false;
            }
            if t < w.wait && danger.is_none() {
                continue;
            }
            let goal = &self.corners[w.to];
            let ride = w.gather || w.plan.bus();
            let target = if ride {
                Some(w.village * 36 + 26 + usize::from(w.home != w.village))
            } else if danger.is_none() {
                w.plan.goal()
            } else {
                None
            };
            let reached = target == Some(w.to) && w.from == w.to;
            let d = if reached && ride {
                Self::kerb(&self.corners, w.village, w.home, w.bay, id)
            } else if reached {
                w.plan.destination(t, id)
            } else {
                goal.p
            } - w.p;
            let distance = d.length();
            if distance < 0.01 {
                if w.crossing {
                    w.crossing = false;
                    self.crossings += 1;
                }
                let mut dice = Dice((t.wrapping_mul(0x97a2bfc1) ^ id as u32).max(1));
                if reached {
                    if !ride {
                        w.heading = w.plan.facing();
                        let bag = w.plan.bag;
                        w.plan.arrive(t, &mut self.towns[w.village], &mut self.totals);
                        if !bag && w.plan.bag {
                            let home = &mut self.homes[w.household];
                            #[cfg(test)]
                            assert!(!home.carried, "two shoppers for home {} at {}", w.household, t);
                            home.carried = true;
                        }
                        if bag && !w.plan.bag && !self.homes.is_empty() {
                            if !self.intentions.is_empty() {
                                self.returned_food.push(w.household);
                            }
                            self.homes[w.household].carried = false;
                        }
                    }
                    continue;
                }
                if target == Some(w.to) {
                    w.from = w.to;
                    continue;
                }
                let next = if let Some(dest) = target {
                    let j = goal.next[dest % 36];
                    if j == EMPTY {
                        continue;
                    }
                    j
                } else {
                    let Some(next) = goal
                        .links
                        .iter()
                        .copied()
                        .filter(|&j| goal.links.len() == 1 || j != w.from || danger.is_some())
                        .max_by_key(|&j| {
                            let at = self.corners[j].p;
                            if let Some(p) = danger { dist2(at, p) as i32 } else { (dice.roll() * 1000.) as i32 }
                        })
                    else {
                        continue;
                    };
                    next
                };
                let end = self.corners[next].p;
                let crossing = dist2(goal.p, end) < 400.;
                if crossing && car_coming((goal.p + end) * 0.5) {
                    w.wait = t + 8;
                    continue;
                }
                w.from = w.to;
                w.to = next;
                w.crossing = crossing;
                if target.is_none() && !crossing && danger.is_none() && dice.roll() < 0.18 + night * 0.56 {
                    w.wait = t + 20 + (dice.roll() * (60. + night * 400.)) as u32;
                }
                continue;
            }
            if let Some(p) = danger
                && !ride
                && !w.crossing
                && w.from != w.to
                && (p - w.p).dot(d) > 0.
            {
                core::mem::swap(&mut w.from, &mut w.to);
                w.wait = 0;
                continue;
            }
            let speed = if w.gather {
                3.2
            } else if danger.is_some() {
                4.3
            } else if w.plan.playing() {
                2.95
            } else if ride || w.crossing {
                2.2
            } else {
                w.speed
            };
            let step = distance.min(speed * 0.1);
            w.heading = unit(d);
            w.p = w.p + w.heading * step;
            w.gait = (w.gait + step * 4.6).rem_euclid(TAU);
            if w.crossing {
                self.pedestrians_in_road.push(w.p);
            }
        }
        for b in &mut self.boats {
            let p = b.pos();
            let hazard = if battle.threat(b.port, 300.).is_some() || battle.fires.threat(b.port, 320.).is_some() {
                Some(b.berth - b.course * 10.)
            } else if pilot.y < 60. && dist2(pilot, p) < 130. * 130. {
                Some(pilot)
            } else {
                battle.threat(p, 285.)
            };
            if b.step(t, hazard) {
                self.landings += 1;
                if let Some(town) = self.towns.iter_mut().find(|v| v.port == Some(b.port)) {
                    let catch = &mut town.stock[Goods::Fish as usize];
                    let old = catch.store;
                    catch.store = (old + 4).min(catch.capacity.max(6) * 4);
                    self.totals.catch += (catch.store - old) as u32;
                }
            }
        }
    }

    pub(super) fn yield_to_walker(&self, p: V, forward: V) -> bool {
        self.pedestrians_in_road.iter().any(|&w| {
            let d = w - p;
            (0.0..22.0).contains(&d.dot(forward)) && d.dot(right(forward)).abs() < 3.5
        })
    }
    pub(super) fn wake_view(&self) -> Option<(V, V)> {
        let boat = self.boats.first()?;
        Some((boat.pos(), boat.course * boat.sign))
    }
    pub(super) fn boat_near(&self, p: V, radius: f32) -> Option<V> {
        self.boats.iter().map(Boat::pos).filter(|&a| dist2(a, p) < radius * radius).min_by_key(|&a| dist2(a, p) as u32)
    }
    pub(super) fn sounds(&self, ear: &mut sound::Listener) {
        for b in &self.boats {
            ear.hear(chopper_audio::island::Source::Boat, b.pos(), (b.speed / 3.).min(1.), b.speed / 8.);
        }
    }
    pub(super) fn show(&self, h: &Heightfield, alpha: f32, eye: V, out: &mut Living) {
        out.footpaths.extend(self.paths.iter().filter(|edge| dist2(eye, edge.ends[0]) < 440. * 440.).copied());
        for (i, w) in self.people.iter().enumerate() {
            if w.riding.is_some() || dist2(w.p, eye) > PEOPLE * PEOPLE {
                continue;
            }
            let p = traffic::ground(h, w.last + (w.p - w.last) * alpha) + V::new(0., 0.14, 0.);
            let p = self.towns[w.village].pavement(p);
            let stride = (w.p - w.last).length();
            let mut pose = Pose::new(w.plan.appearance(), p, w.heading, i as u32);
            pose.phase = w.gait - stride * (1. - alpha) * 4.6;
            pose.action = (stride * 4.).min(1.);
            out.poses.push(pose);
        }
        for (i, b) in self.boats.iter().enumerate() {
            if dist2(b.pos(), eye) > BOATS * BOATS {
                continue;
            }
            let mut p = b.berth + b.course * (b.last + alpha * (b.along - b.last));
            let phase = (self.tick as f32 + alpha) * 0.17 + i as f32;
            p.y = 0.15 + phase.sin() * 0.12;
            let (s, c) = (b.turn * core::f32::consts::PI).sin_cos();
            let bow = b.course * (b.sign * c) + right(b.course) * s;
            let mut pose = Pose::new(Form::Trawler, p, bow, i as u32);
            pose.action = (b.speed / 6.).min(1.);
            pose.phase = phase;
            out.poses.push(pose);
        }
    }
    #[cfg(feature = "std")]
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.people.len(), self.boats.len())
    }
    #[cfg(feature = "std")]
    pub(super) fn walk(&self) -> Option<V> {
        self.people.first().map(|w| w.p)
    }
    #[cfg(feature = "std")]
    pub(super) fn fishing(&self) -> Option<V> {
        self.boats.first().map(Boat::pos)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fishing_channels_are_deep_and_boats_wait_fish_and_return() {
        let mut h = field();
        for row in h.height.chunks_mut(h.grid) {
            row[125..].fill(-8.);
        }
        let mut locals = Community::default();
        locals.port(&h, xz(900., 850.), 1., &mut Dice(42));
        assert!(!locals.boats.is_empty());
        let b = &mut locals.boats[0];
        let mut offshore = false;
        let mut landed = false;
        let mut gone = false;
        for t in 1..4800 {
            let arrived = b.step(t, None);
            assert!(h.grid_ground(b.pos().x, b.pos().z) < -1.6);
            if b.along == b.length && b.speed == 0. {
                offshore = true;
            }
            if offshore && arrived {
                landed = true;
            }
            if landed && b.speed > 0. {
                gone = true;
                break;
            }
        }
        assert!(gone);
        b.along = b.length * 0.5;
        let start = b.pos();
        for t in 4801..4841 {
            b.step(t, Some(start + b.course * 20.));
        }
        assert!((b.pos() - start).dot(b.course) < 0.);
        let mut danger = Conditions::default();
        danger.battle.noise(b.port, 1);
        let at = b.along;
        for t in 4841..5041 {
            locals.step(&h, t, V::default(), 0., &danger, |_| false);
        }
        assert!(locals.boats[0].along > at);
        assert!(locals.boats[0].sign > 0.);
    }

    #[test]
    fn walkers_wait_at_the_curb_then_cars_yield_until_clear() {
        let h = field();
        let c = xz(750., 750.);
        let mut locals = Community::default();
        let battle = Conditions::default();
        locals.village(&h, c, xz(1., 0.), 1., &mut Dice(3));
        // The outside corner has just two exits, both short crossings.
        locals.people.truncate(1);
        let p = locals.corners[0].p;
        let w = &mut locals.people[0];
        w.p = p;
        w.from = 6;
        w.to = 0;
        for t in 1..20 {
            locals.step(&h, t, V::default(), 0., &battle, |_| true);
        }
        assert_eq!(locals.people[0].p, p);
        assert!(locals.pedestrians_in_road.is_empty());
        for t in 20..52 {
            locals.step(&h, t, V::default(), 0., &battle, |_| false);
        }
        let d = xz(1., 0.);
        let road = (p + locals.corners[1].p) * 0.5 - d * 12.;
        assert!(locals.yield_to_walker(road, d));
        for t in 52..85 {
            locals.step(&h, t, V::default(), 0., &battle, |_| false);
        }
        assert_eq!(locals.crossings, 1);
        assert!(!locals.yield_to_walker(road, d));
    }
}

impl Community {
    pub(super) fn residents(&self) -> usize {
        self.people.len()
    }
    #[cfg(test)]
    pub(super) fn food_balance(&self) -> (u32, u32) {
        let inventory =
            self.towns.iter().flat_map(|t| &t.stock).map(|s| s.store as u32 + s.shelf as u32 + s.incoming as u32).sum();
        (inventory, self.totals.harvest + self.totals.catch)
    }
}

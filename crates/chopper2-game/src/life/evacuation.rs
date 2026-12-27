//! Passenger transfers use the ordinary car and pedestrian simulations. All
//! clocks are 10 Hz steps. A village can shelter in place until a route opens.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum State {
    #[default]
    Normal,
    Alert,
    Evacuating,
    Displaced,
    Recovering,
}
#[derive(Default)]
pub(super) struct Safety {
    mode: State,
    since: u32,
    danger: u32,
    refuge: Option<usize>,
}
impl Safety {
    pub(super) fn closed(&self) -> bool {
        self.mode != State::Normal
    }
    pub(super) fn alarm(&self) -> bool {
        matches!(self.mode, State::Evacuating | State::Displaced)
    }
}
pub(super) struct Shuttle {
    home: usize,
    pub at: usize,
    pub to: usize,
    bay: usize,
    capacity: usize,
    pub load: usize,
    unloading: bool,
    daily: bool,
    depart: u32,
}

impl Traffic {
    pub(super) fn stations(&mut self, h: &Heightfield, n: usize) {
        let seats = &[14, 7, 4, 4][..n.min(4)];
        for (home, v) in self.villages.iter().enumerate() {
            self.safety.push(Safety::default());
            self.locals.assign(home, seats);
            let dir = unit(v.street[4] - v.street[3]);
            for bay in [1, 5] {
                let at = v.bay(bay) + right(dir) * 8.;
                self.parked.push(Pose::new(Form::Stop, ground(h, at), dir, bay as u32));
            }
            for (bay, &capacity) in seats.iter().enumerate() {
                let p = v.bay(bay) + right(dir) * 4.25;
                let form = [Form::Bus, Form::Van, Form::Car, Form::Pickup][bay];
                self.cars.push(Car {
                    route: 0,
                    cargo: None,
                    loading: None,
                    form,
                    cruise: if bay == 0 { 13. } else { 16. },
                    s: 0.,
                    stop: 0,
                    wait: 0,
                    p,
                    last: p,
                    dir,
                    speed: 0.,
                    detour: None,
                    hold: None,
                    shuttle: Some(Shuttle {
                        home,
                        at: home,
                        to: home,
                        bay,
                        capacity,
                        load: 0,
                        unloading: false,
                        daily: false,
                        depart: 0,
                    }),
                });
            }
        }
    }
    fn safe_destination(&self, home: usize) -> Option<usize> {
        let site = self.villages[home].site;
        (0..self.safety.len())
            .filter(|&j| {
                j != home
                    && self.safety[j].mode == State::Normal
                    && self.network.cost(site, self.villages[j].site).is_finite()
                    && self.pairs.iter().any(|p| p.contains(&home) && p.contains(&j))
            })
            .min_by_key(|&j| self.network.cost(site, self.villages[j].site) as u32)
    }

    pub(super) fn review(&mut self, h: &Heightfield, t: u32, env: &Conditions) {
        self.network.inspect(&env.fires);
        // Sample all threats before choosing shelters. Do not send neighbours
        // towards a village that happens to be later in the iteration order.
        for (i, s) in self.safety.iter_mut().enumerate() {
            let p = self.villages[i].centre;
            let flames = env.fires.threat(p, 320.).is_some();
            if flames || env.battle.threat(p, 335.).is_some() {
                s.danger = t;
                if matches!(s.mode, State::Normal | State::Recovering) {
                    s.mode = State::Alert;
                    s.since = t;
                }
                if s.mode == State::Alert && (flames || t - s.since >= 40) {
                    s.mode = State::Evacuating;
                }
            } else if t - s.danger >= 900 && s.mode != State::Normal {
                s.mode = State::Recovering;
            } else if s.mode == State::Alert {
                s.since = t;
            }
        }
        for home in 0..self.safety.len() {
            let mode = self.safety[home].mode;
            if mode == State::Normal {
                continue;
            }
            let outbound = matches!(mode, State::Evacuating | State::Displaced);
            let refuge = if outbound { self.safe_destination(home) } else { None };
            let s = &mut self.safety[home];
            s.refuge = refuge;
            let all_back = self
                .cars
                .iter()
                .filter_map(|c| c.shuttle.as_ref())
                .filter(|v| v.home == home)
                .all(|v| v.at == home && v.to == home && v.load == 0);
            if mode == State::Recovering && all_back && self.locals.away(home, None).is_none() {
                s.mode = State::Normal;
            }
            if outbound {
                s.mode = if self.locals.waiting(home, home, None) == 0 { State::Displaced } else { State::Evacuating };
            }
            self.locals.order(home, refuge.is_some(), s.mode == State::Recovering);
        }
        if !self.network.blocked() {
            for c in &mut self.cars {
                c.hold = None;
            }
            return;
        }
        for c in &mut self.cars {
            if c.parked() || c.loading.is_some() {
                continue;
            }
            let (r, end) = c.path(&self.routes);
            let (to, bay) = if let Some(s) = &c.shuttle {
                (s.to, Some(s.bay + if s.to == s.home { 0 } else { 4 }))
            } else {
                (self.pairs[c.route][c.stop], None)
            };
            if let Some(path) = self.network.detour(h, r, c.s, end, &self.villages[to], bay) {
                c.detour = Some(path);
                c.hold = None;
            } else {
                c.hold = self.network.hold(r, c.s, end);
            }
        }
    }
    pub(super) fn dispatch(&mut self, h: &Heightfield, t: u32) {
        for (id, c) in self.cars.iter_mut().enumerate() {
            if !c.parked() {
                continue;
            }
            c.last = c.p;
            let s = c.shuttle.as_mut().unwrap();
            let (home, at) = (s.home, s.at);
            let state = &self.safety[home];
            let away = at != home;
            let returning = state.mode == State::Recovering;
            // One person at the door at a time. Stop boarding when a road
            // closes. If the alarm expires during loading, let them off here.
            let daily = state.mode == State::Normal;
            let host = self.locals.shift_to(home);
            let shift = daily && s.bay == 0 && host.is_some();
            let assigned = if away { Some(home) } else { host };
            let ready = shift && self.locals.queue(home, at) > 0;
            let wants_ride = if daily {
                shift
                    && (ready || s.load > 0)
                    && (away || (community::morning(t) && assigned.is_some_and(|d| self.locals.open(d))))
            } else if away {
                returning
            } else {
                state.refuge.is_some()
            };
            // If a warning interrupts boarding, let the passengers step
            // back to the kerb before assigning the bus to an evacuation.
            if s.unloading || (s.load > 0 && (!wants_ride || daily != s.daily)) {
                if s.load > 0 && self.locals.alight(id, at) {
                    s.load -= 1;
                }
                s.unloading = s.load > 0;
                s.depart = 0;
                c.wait = t + 30;
                continue;
            }
            if t < c.wait || (daily && !shift) {
                continue;
            }
            // A shuttle can reach home before the last residents reach a
            // shelter stop. Run another trip for them, even if every seat
            // is empty on the way out. A resident always owns one bay.
            let pickup = if !away && (returning || (shift && host.is_some_and(|j| self.locals.queue(home, j) > 0))) {
                self.locals.away(home, Some(s.bay))
            } else {
                None
            };
            let to = if daily {
                if !wants_ride && pickup.is_none() {
                    continue;
                }
                assigned.unwrap()
            } else if away {
                home
            } else if let Some(j) = pickup.or(state.refuge) {
                j
            } else {
                continue;
            };
            let path_open = self.network.cost(self.villages[at].site, self.villages[to].site).is_finite();
            if !path_open {
                continue;
            }
            if wants_ride {
                if s.load < s.capacity && self.locals.board(id, home, at, s.bay, c.p, daily) {
                    if s.load == 0 {
                        s.daily = daily;
                        s.depart = t + if daily { 650 } else { 1100 };
                    }
                    s.load += 1;
                    c.wait = t + 7;
                    continue;
                }
                let waiting = if daily && !away {
                    self.locals.queue(home, at)
                } else {
                    self.locals.waiting(home, at, Some(s.bay))
                };
                if s.load == 0 && (daily || !away || waiting > 0) {
                    continue;
                }
                if s.load < s.capacity && waiting > 0 && t < s.depart {
                    continue;
                }
            } else if pickup.is_none()
                && (!away || self.locals.waiting(home, home, Some(s.bay)) == 0 || state.refuge.is_none())
            {
                continue;
            }
            let bay = s.bay + if to == home { 0 } else { 4 };
            if let Some(path) = self.network.route(h, &self.villages[at], &self.villages[to], Some(bay)) {
                c.detour = Some(path);
                c.s = 0.;
                c.wait = t + 10 + 15 * s.bay as u32;
                s.to = to;
                s.unloading = s.load > 0;
            }
        }
    }

    pub(in crate::life) fn stop(&self) -> Option<V> {
        let home = (0..self.safety.len())
            .filter_map(|i| self.safe_destination(i).map(|j| (i, j)))
            .min_by_key(|&(i, j)| self.network.cost(self.villages[i].site, self.villages[j].site) as u32)?
            .0;
        Some(self.villages[home].bay(1))
    }
    pub(in crate::life) fn commute(&self) -> Option<V> {
        self.cars
            .iter()
            .filter(|c| c.shuttle.as_ref().is_some_and(|s| s.daily && s.load > 0))
            .max_by_key(|c| (c.speed * 100.) as u32)
            .map(|c| c.p)
    }
    pub(in crate::life) fn convoy(&self, returning: bool) -> Option<V> {
        self.cars
            .iter()
            .find(|c| {
                c.detour.is_some()
                    && c.shuttle.as_ref().is_some_and(|s| !s.daily && s.load > 0 && (!returning || s.to == s.home))
            })
            .map(|c| c.p)
    }
    pub(in crate::life) fn diversions(&self) -> (u32, u32) {
        (self.network.closures, self.network.reroutes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper2_render::life::Density;

    #[test]
    fn the_coach_releases_a_delayed_shift_at_the_home_stop() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let war = crate::war::start(&world, 1983);
        let mut tr =
            Traffic::new(&world, &war, Density { pedestrians: 1., traffic: 1., evacuations: 1., ..Default::default() });
        let wild = wild::Wild::empty(1983);
        let quiet = Conditions::default();
        for t in 1..1500 {
            tr.step(h, t, 0., V::default(), &quiet, &wild, &war);
            if let Some(i) = tr.cars.iter().position(|c| c.parked() && c.shuttle.as_ref().unwrap().load > 0) {
                let home = tr.cars[i].shuttle.as_ref().unwrap().home;
                let local_before = tr.locals.waiting(home, home, None);
                let seated = tr.locals.passengers(i);
                // Hold departure until after the outbound service window.
                tr.locals.plan(1550, 0., |_| false);
                for tick in (1552..1650).step_by(4) {
                    tr.dispatch(h, tick);
                }
                assert_eq!(tr.locals.passengers(i), 0);
                assert_eq!(tr.locals.waiting(home, home, None), local_before + seated);
                assert!(tr.cars[i].parked());
                return;
            }
        }
        panic!("no morning coach boarded");
    }

    #[test]
    fn an_evacuation_during_a_shift_recovers_both_workers_and_evacuees() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let war = crate::war::start(&world, 1983);
        let mut tr =
            Traffic::new(&world, &war, Density { pedestrians: 1., traffic: 1., evacuations: 1., ..Default::default() });
        let population = tr.locals.counts();
        let wild = wild::Wild::empty(1983);
        let mut env = Conditions::default();
        let mut incident = None;
        let mut borrowed = false;
        for tick in 1..=35000 {
            tr.step(h, tick, 0., V::default(), &env, &wild, &war);
            if incident.is_none() {
                if let Some(home) = (0..tr.villages.len()).find(|&i| tr.locals.away(i, Some(0)).is_some()) {
                    incident = Some((home, tick));
                    env.battle.noise(tr.villages[home].centre, 1);
                }
                continue;
            }
            let (home, start) = incident.unwrap();
            if tick > start + 2400 {
                env = Conditions::default();
            }
            for (i, c) in tr.cars.iter().enumerate() {
                if let Some(s) = &c.shuttle {
                    assert_eq!(s.load, tr.locals.passengers(i));
                    assert!(s.load <= s.capacity);
                    borrowed |= s.home == home && s.bay == 0 && !s.daily && s.load > 0;
                }
            }
            if tick > start + 3400 && tr.safety[home].mode == State::Normal {
                assert!(borrowed);
                assert!(tr.locals.away(home, None).is_none());
                assert_eq!(tr.locals.counts(), population);
                assert_eq!(tr.locals.returned, tr.locals.sheltered);
                return;
            }
        }
        panic!("worker recovery did not finish: {}", tr.locals.report());
    }

    #[test]
    fn no_refuge_means_shelter_in_place_until_the_roads_are_safe() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let war = crate::war::start(&world, 1983);
        let mut tr =
            Traffic::new(&world, &war, Density { traffic: 1., pedestrians: 1., evacuations: 1., ..Default::default() });
        let before = tr.locals.counts();
        let mut env = Conditions::default();
        for village in &tr.villages {
            env.battle.noise(village.centre, 1);
        }
        tr.review(h, 10, &env);
        assert!(tr.safety.iter().all(|s| s.mode == State::Alert));
        tr.review(h, 60, &env);
        assert!(tr.safety.iter().all(|s| s.mode == State::Evacuating && s.refuge.is_none()));
        for t in 60..600 {
            tr.dispatch(h, t);
        }
        assert_eq!(tr.locals.boardings, 0);
        assert!(tr.cars.iter().filter(|c| c.shuttle.is_some()).all(Car::parked));
        env = Conditions::default();
        tr.review(h, 950, &env);
        assert!(tr.safety.iter().all(|s| s.mode == State::Evacuating));
        tr.review(h, 960, &env);
        assert!(tr.safety.iter().all(|s| s.mode == State::Normal));
        assert_eq!(tr.locals.counts(), before);
    }

    #[test]
    fn real_stop_roundtrip_preserves_residents_and_the_war() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let h = &world.heightfield;
        let war = crate::war::start(&world, 1983);
        let checksum = war.checksum();
        let mut tr =
            Traffic::new(&world, &war, Density { pedestrians: 1., traffic: 1., evacuations: 1., ..Default::default() });
        let wild = wild::Wild::empty(1983);
        let mut conditions = Conditions::default();
        let stop = tr.stop().unwrap();
        let home = tr.villages.iter().position(|v| dist2(v.bay(1), stop) < 1.).unwrap();
        let count = tr.locals.waiting(home, home, None);
        let (people, _) = tr.locals.counts();
        assert!(count > 10);
        let from = tr.villages[home].centre;
        let away = tr.safe_destination(home).unwrap();
        conditions.battle.noise(from + unit(from - tr.villages[away].centre) * 322., 1);
        let mut return_at = 0;
        for tick in 1..26001 {
            tr.step(h, tick, 0., V::default(), &conditions, &wild, &war);
            for (i, c) in tr.cars.iter().enumerate() {
                if let Some(s) = &c.shuttle {
                    assert!(dist2(c.p, c.last) < 4., "jump on trip {i} at {tick}");
                    assert!(s.load <= s.capacity);
                    assert_eq!(s.load, tr.locals.passengers(i));
                }
            }
            if return_at == 0 && tr.locals.waiting(home, away, None) == count {
                return_at = tick;
                conditions = Conditions::default();
                assert_eq!(tr.locals.sheltered, count as u32);
            }
            if return_at != 0 && tick >= return_at + 910 && tr.safety[home].mode == State::Normal {
                break;
            }
        }
        assert_ne!(return_at, 0);
        assert_eq!(tr.safety[home].mode, State::Normal);
        assert_eq!(tr.locals.returned, count as u32);
        assert_eq!(tr.locals.boardings, count as u32 * 2);
        assert_eq!(tr.locals.counts().0, people);
        assert_eq!(tr.locals.waiting(home, home, None), count);
        assert_eq!(war.checksum(), checksum);
    }
}

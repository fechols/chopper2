//! Markets request food from real farm stores and fishing ports. Only
//! a free vehicle at the supplying village can accept a consignment.
use super::*;
use Form::*;
use community::Goods;

impl Traffic {
    // Reuse two built lots close to each town centre, leaving streets,
    // the layout RNG and all the surrounding houses in place.
    pub(super) fn districts(&mut self, h: &Heightfield) {
        let mut farms = Vec::new();
        for (k, v) in self.villages.iter().enumerate() {
            let barns = self.parked.iter().filter(|p| p.form == Barn && dist2(p.p, v.centre) < 110. * 110.).count();
            if barns > 0 {
                farms.push((barns, k));
            }
            let f = unit(v.street[1] - v.street[0]);
            for (kind, side) in [(Market, 1.), (School, -1.)] {
                let ideal = v.centre + right(f) * (18. * side) + f * 18.;
                if let Some(lot) = self
                    .parked
                    .iter_mut()
                    .filter(|p| p.form == House && dist2(p.p, v.centre) < 105. * 105.)
                    .min_by_key(|p| dist2(p.p, ideal) as usize)
                {
                    // The counter and its vendors share a level floor, even
                    // when the lot slopes across the two stalls.
                    if kind == Market {
                        for x in [-5., 5.] {
                            for z in [-3., 3.] {
                                let p = lot.p + right(lot.dir) * x + lot.dir * z;
                                lot.p.y = lot.p.y.max(h.surface(p.x, p.z));
                            }
                        }
                    }
                    lot.form = kind;
                    lot.variant = k as u32;
                    let p = lot.p;
                    self.parked.retain(|a| !matches!(a.form, Car | Pickup) || dist2(p, a.p) > 11. * 11.);
                }
            }
        }
        // The villages with the most barns grow a surplus for export.
        farms.sort_unstable_by(|a, b| b.cmp(a));
        farms.truncate(self.villages.len().div_ceil(3));
        for (i, v) in self.villages.iter().enumerate() {
            self.locals.district(h, v.centre, &self.parked, farms.iter().any(|&(_, j)| i == j));
        }
    }

    pub(super) fn services(&mut self) {
        // A shared bay at the far end serves one regular coach. Keep
        // commuting distances short enough for a return trip in the day.
        let mut used = vec![false; self.villages.len()];
        for home in 0..self.safety.len() {
            let cost = |j: usize| self.network.cost(self.villages[home].site, self.villages[j].site);
            let host = (0..self.villages.len())
                .filter(|&j| {
                    j != home
                        && !used[j]
                        && cost(j) < 5000.
                        && self.pairs.iter().any(|p| p.contains(&home) && p.contains(&j))
                })
                .min_by_key(|&j| cost(j) as u32);
            if let Some(j) = host {
                self.locals.link_shift(home, j);
                used[j] = true;
            }
        }
        // A few of the usual vans and pickups begin the day at their
        // loading bays. They wait for the first catch if needed.
        for (i, v) in self.villages.iter().enumerate() {
            if !self.locals.producer(i) {
                continue;
            }
            let Some(c) = self
                .cars
                .iter_mut()
                .filter(|c| {
                    c.shuttle.is_none()
                        && c.loading.is_none()
                        && self.pairs[c.route].contains(&i)
                        && matches!(c.form, Pickup | Van | Tractor)
                })
                .min_by_key(|c| match c.form {
                    Pickup => 0,
                    Van => 1,
                    _ => 2,
                })
            else {
                continue;
            };
            c.stop = usize::from(self.pairs[c.route][0] == i);
            c.s = if c.stop == 1 { self.routes[c.route].stops[0] } else { 0. };
            c.dir = unit(v.street[4] - v.street[3]);
            c.p = v.street[4] + right(c.dir) * 3.4;
            c.last = c.p;
            c.speed = 0.;
            c.loading = Some(i);
            c.wait = 1800;
        }
    }

    // The car is physically at the common stop of all routes starting
    // here. Switch to a new route only after reserving its cargo.
    pub(super) fn freight(&mut self, t: u32) {
        for (id, car) in self.cars.iter_mut().enumerate() {
            let Some(at) = car.loading else { continue };
            if let Some(load) = car.cargo {
                if !self.locals.open(at) {
                    continue;
                }
                self.locals.unload(at, load);
                self.freight_log.arrived(id, car.p, t);
                car.cargo = None;
                car.wait = t + 55;
                continue;
            }
            if !self.locals.open(at) && t < car.wait {
                continue;
            }
            let mut best = None;
            let mut value = 0.;
            if self.locals.open(at) {
                for kind in [Goods::Fish, Goods::Produce] {
                    let available = self.locals.stock(at, kind).store;
                    if available == 0 {
                        continue;
                    }
                    for (route, pair) in self.pairs.iter().enumerate() {
                        if !pair.contains(&at) {
                            continue;
                        }
                        let stop = usize::from(pair[0] == at);
                        let to = pair[stop];
                        if !self.locals.open(to) {
                            continue;
                        }
                        let want = self.locals.stock(to, kind).needed();
                        let cost = self.network.cost(self.villages[at].site, self.villages[to].site);
                        let hungry = self.locals.homes.iter().filter(|h| h.town == to && h.short).count();
                        let score = want as f32 * (1. + hungry as f32) / (800. + cost);
                        if score > value {
                            best = Some((route, stop, to, kind));
                            value = score;
                        }
                    }
                }
            }
            if let Some((route, stop, to, kind)) = best {
                let capacity = if car.form == Van { 6 } else { 4 };
                car.cargo = self.locals.load(at, to, kind, capacity);
                if let Some(load) = car.cargo {
                    self.freight_log.loaded(id, at, to, load, car.p);
                }
                car.route = route;
                car.stop = stop;
                car.s = if stop == 1 { self.routes[route].stops[0] } else { 0. };
                car.wait = t + 55;
                car.loading = None;
            } else if t >= car.wait {
                car.loading = None;
            }
        }
    }

    pub(in crate::life) fn delivery(&self) -> Option<V> {
        self.cars.iter().filter(|c| c.cargo.is_some()).max_by_key(|c| (c.speed * 100.) as u32).map(|c| c.p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper2_render::life::Density;

    fn town_traffic(world: &World, war: &War) -> Traffic {
        Traffic::new(
            world,
            war,
            Density { traffic: 1., pedestrians: 1., evacuations: 1., boats: 1., ..Default::default() },
        )
    }

    #[test]
    fn a_workday_uses_real_seats_and_delivers_only_the_crates_reserved() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let war = crate::war::start(&world, 1983);
        let original = war.checksum();
        let mut tr = town_traffic(&world, &war);
        let pop = tr.locals.counts();
        let wild = wild::Wild::empty(1983);
        let quiet = Conditions::default();
        let mut saw_bus = false;
        let mut saw_load = false;
        for t in 1..=17100 {
            tr.step(&world.heightfield, t, 0., V::default(), &quiet, &wild, &war);
            if !t.is_multiple_of(10) {
                continue;
            }
            let mut in_transit = vec![[0usize; 2]; tr.villages.len()];
            for (i, c) in tr.cars.iter().enumerate() {
                if let Some(s) = &c.shuttle {
                    assert_eq!(s.load, tr.locals.passengers(i));
                    saw_bus |= s.load > 0 && c.speed > 1.;
                }
                if let Some(load) = c.cargo {
                    let to = c.loading.unwrap_or(tr.pairs[c.route][c.stop]);
                    in_transit[to][load.kind as usize] += load.units as usize;
                    saw_load |= c.speed > 1.;
                }
            }
            for (i, reserved) in in_transit.iter().enumerate() {
                for k in [Goods::Produce, Goods::Fish] {
                    let stock = tr.locals.stock(i, k);
                    assert_eq!(stock.incoming as usize, reserved[k as usize]);
                    assert!(stock.shelf + stock.incoming <= 6);
                }
            }
        }
        let a = &tr.locals.totals;
        assert!(saw_bus && saw_load, "{}", tr.locals.report());
        assert!(a.school > 0 && a.work > 0 && a.market > 0 && a.sales > 0 && a.harvest > 0);
        assert!(a.delivered[0] > 0 && a.delivered[1] > 0, "{}", tr.locals.report());
        assert!(a.commuters > 0);
        assert_eq!(a.commuters, a.homecomings, "{}", tr.locals.report());
        for i in 0..tr.villages.len() {
            assert!(tr.locals.away(i, None).is_none());
        }
        assert_eq!((tr.locals.boardings, tr.locals.sheltered, tr.locals.returned), (0, 0, 0));
        assert_eq!(tr.locals.counts(), pop);
        assert_eq!(war.checksum(), original);
    }

    #[test]
    fn a_load_waits_at_a_closed_market_and_unloads_once_when_it_reopens() {
        let world = World::build_war(1983, chopper_world::Look::default(), false);
        let war = crate::war::start(&world, 1983);
        let mut tr = town_traffic(&world, &war);
        let wild = wild::Wild::empty(1983);
        let quiet = Conditions::default();
        for t in 1..=13000 {
            tr.step(&world.heightfield, t, 0., V::default(), &quiet, &wild, &war);
            if let Some(i) = tr.cars.iter().position(|c| c.loading.is_some() && c.cargo.is_some()) {
                let at = tr.cars[i].loading.unwrap();
                let load = tr.cars[i].cargo.unwrap();
                let before = tr.locals.stock(at, load.kind);
                let sent = tr.locals.totals.delivered[load.kind as usize];
                tr.locals.plan(t, 0., |v| v == at);
                tr.freight(t + 10);
                assert!(tr.cars[i].cargo.is_some());
                assert_eq!(tr.locals.stock(at, load.kind).incoming, before.incoming);
                tr.locals.plan(1, 0., |_| false);
                tr.freight(t + 20);
                tr.freight(t + 30);
                assert_eq!(tr.locals.totals.delivered[load.kind as usize], sent + load.units as u32);
                assert_eq!(tr.locals.stock(at, load.kind).incoming, before.incoming - load.units);
                return;
            }
        }
        panic!("no deliveries reached the market");
    }
}

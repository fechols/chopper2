//! Pastures and tracks are properties of the island. Herds remember a small
//! set of surveyed grazing sites. Their choices never depend on a camera.
use super::*;
use chopper2_render::environment::{Environment, Pasture, bank};

struct Site {
    at: V,
    fertility: f32,
    grass: f32,
    moisture: f32,
    spring: bool,
    water: f32,
}

impl Site {
    fn radius(&self) -> f32 {
        if self.water > 0.04 { 4. + 9. * self.water.sqrt() } else { 0. }
    }

    fn grow(&mut self, fires: &fire::Fires) {
        // A moving fire can clip part of a pasture. Retain the unburnt
        // forage around the edge. Charred ground slowly becomes usable.
        let mut cover = 1.;
        if fires.area > 0 {
            cover = fires.cover(self.at) * 4.;
            for d in [xz(24., 0.), xz(0., 24.), xz(-24., 0.), xz(0., -24.)] {
                cover += fires.cover(self.at + d);
            }
            cover /= 8.;
        }
        self.grass = (self.grass + self.fertility * (0.0022 + self.moisture * 0.004)).min(cover * self.fertility);
        if self.spring {
            // Seepage keeps a pool viable between rains. Drawdown can
            // temporarily leave a much smaller pool or a dry bed.
            self.water = (self.water + 0.0009 + self.moisture * 0.006).min(1.);
        }
    }
}

#[derive(Default)]
pub(super) struct Habitat {
    sites: Vec<Site>,
    signs: Vec<Sign>,
    pub(super) drinks: u32,
    pub(super) diversions: u32,
    pub(super) tracks: u32,
}

pub(super) struct Migration {
    sites: Vec<usize>,
    here: usize,
    to: Option<usize>,
    via_home: bool,
    reconsider: u32,
    thirst: f32,
    drinking: bool,
    pub(super) waiting: bool,
}

impl Migration {
    pub(super) fn new(sites: Vec<usize>, thirst: f32) -> Self {
        Self {
            here: sites[0],
            sites,
            to: None,
            via_home: false,
            reconsider: 0,
            thirst,
            drinking: false,
            waiting: false,
        }
    }

    pub(super) fn moving(&self) -> bool {
        self.to.is_some()
    }
}

fn pasture(h: &Heightfield, p: V) -> bool {
    matches!(class(h, p), Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB)
}

// No river or lake metadata exists. Only put a spring on a broad,
// nearly level grassy patch away from salt water, roads and crops.
fn basin(h: &Heightfield, p: V) -> bool {
    let y = h.surface(p.x, p.z);
    y > 1.5
        && (-2..=2).all(|x| {
            (-2..=2).all(|z| {
                let q = p + xz(x as f32, z as f32) * 8.;
                inside(h, q)
                    && matches!(class(h, q), Class::Grass | Class::Meadow)
                    && (h.surface(q.x, q.z) - y).abs() < 0.85
            })
        })
}

fn passable(h: &Heightfield, roads: &traffic::Traffic, a: V, b: V) -> bool {
    let n = ((b - a).length() / 8.).ceil().max(1.) as u32;
    let step = (b - a) * (1. / n as f32);
    let side = right(unit(step)) * 12.;
    (1..=n).all(|i| {
        let p = a + step * i as f32;
        !roads.in_town(p) && [p, p + side, p - side].into_iter().all(|q| suitable(h, Bison, q))
    })
}

impl Habitat {
    pub(super) fn add(&mut self, h: &Heightfield, p: V) -> usize {
        if let Some(i) = self.sites.iter().position(|s| dist2(p, s.at) < 24. * 24.) {
            return i;
        }
        let fertility = match class(h, p) {
            Class::Meadow => 1.,
            Class::FieldA | Class::FieldB => 0.87,
            _ => 0.78,
        };
        let i = self.sites.len();
        self.sites.push(Site { at: p, fertility, grass: fertility, moisture: 0., spring: false, water: 0. });
        i
    }

    // Keep the original migration strip and survey shorter alternatives
    // in other directions. The first site is the junction between strips.
    pub(super) fn survey(
        &mut self,
        h: &Heightfield,
        roads: &traffic::Traffic,
        home: V,
        other: V,
        phase: f32,
    ) -> Migration {
        let mut sites = vec![self.add(h, home), self.add(h, other)];
        let mut spring = None;
        for i in 0..12 {
            let heading = dir((phase + i as f32 * 0.382) * TAU);
            let mut choice = None;
            for length in [224., 328., 448.] {
                let p = home + heading * length;
                if !inside(h, p) || !pasture(h, p) || sites.iter().any(|&j| dist2(p, self.sites[j].at) < 150. * 150.) {
                    continue;
                }
                if !passable(h, roads, home, p) {
                    break;
                }
                let water = spring.is_none() && basin(h, p);
                choice = Some((p, water));
                if water {
                    break;
                }
            }
            if let Some((p, water)) = choice {
                if water || sites.len() < 4 {
                    let k = self.add(h, p);
                    if water && basin(h, self.sites[k].at) {
                        spring = Some(k);
                    }
                    sites.push(k);
                }
                if sites.len() >= 4 && spring.is_some() {
                    break;
                }
            }
        }
        if let Some(k) = spring.or_else(|| sites.iter().copied().find(|&k| basin(h, self.sites[k].at))) {
            self.sites[k].spring = true;
            self.sites[k].water = 0.75;
        }
        self.sites[sites[0]].grass *= 0.6 + phase * 0.4;
        Migration::new(sites, 0.16 + phase * 0.48)
    }

    pub(super) fn protect_pools(&self, fires: &mut fire::Fires) {
        for site in self.sites.iter().filter(|s| s.spring) {
            for x in -1..=1 {
                for z in -1..=1 {
                    fires.protect(site.at + xz(x as f32, z as f32) * 8.);
                }
            }
        }
    }

    pub(super) fn weather(&mut self, t: u32, weather: &chopper::warsim::Weather) {
        // Sample the existing local weather over eight seconds.
        for site in self.sites.iter_mut().skip((t % 80) as usize).step_by(80) {
            let sky = fire::sky(weather, site.at, None);
            site.moisture = (sky.rain + sky.wet).min(1.);
        }
    }

    pub(super) fn step(&mut self, t: u32, fires: &fire::Fires) {
        if t.is_multiple_of(10) {
            self.signs.retain(|s| t - s.tick < TRAIL_LIFE);
        }
        for site in self.sites.iter_mut().skip((t % 10) as usize).step_by(10) {
            site.grow(fires);
        }
    }

    pub(super) fn show(&self, eye: V, out: &mut Environment) {
        out.pastures.clear();
        for site in &self.sites {
            let range = if site.spring { 900. } else { 180. };
            if dist2(eye, site.at) < range * range {
                out.pastures.push(Pasture {
                    at: site.at,
                    grass: site.grass / site.fertility,
                    pool_radius: site.radius(),
                });
            }
        }
    }

    // A herd often browses at the same site after drinking. Give it
    // the shoreline of that site even once it has set off for another one.
    pub(super) fn pool(&self, group: &Group) -> Option<(V, f32)> {
        let r = group.migration.as_ref()?;
        r.sites
            .iter()
            .map(|&i| &self.sites[i])
            .find(|s| s.spring && s.water > 0.04 && dist2(s.at, group.centre) < 100. * 100.)
            .map(|s| (s.at, s.radius()))
    }

    // Take food and water only for calm, living animals actually there.
    // A frightened herd may pass a spring without getting a drink.
    pub(super) fn graze(&mut self, g: &mut Group, animals: &[Animal], dt: f32) -> Option<f32> {
        let r = g.migration.as_mut()?;
        let site = &mut self.sites[r.here];
        r.thirst = (r.thirst + dt * (0.0026 - site.moisture * 0.0014)).min(1.);
        if r.moving() || r.waiting {
            return None;
        }
        let radius = site.radius();
        if r.thirst >= 0.42 && radius > 0. {
            r.drinking = true;
        }
        if radius == 0. || r.thirst < 0.07 {
            r.drinking = false;
        }
        let mut count = 0;
        for a in &animals[g.members.clone()] {
            if a.hidden_until != 0 || a.alarm > 0.1 {
                continue;
            }
            let d2 = dist2(a.p, site.at);
            if r.drinking {
                let edge = bank(site.at, unit(flat(a.p - site.at)), radius);
                if (d2.sqrt() - edge).abs() <= 2.9 {
                    count += 1;
                }
            } else if d2 < 45. * 45. && d2 > radius * radius && a.velocity.length() < 2. {
                count += 1;
            }
        }
        if r.drinking {
            let volume = dt * count as f32;
            r.thirst = (r.thirst - volume * 0.065 / g.members.len() as f32).max(0.);
            site.water = (site.water - volume * 0.0006).max(0.);
            if r.thirst < 0.07 {
                self.drinks += 1;
                r.drinking = false;
                g.next = 0;
            }
            return Some(radius);
        }
        let appetite = if g.form == Bison { 0.00053 } else { 0.00033 };
        site.grass = (site.grass - dt * count as f32 * appetite).max(0.);
        None
    }

    pub(super) fn navigate(
        &mut self,
        h: &Heightfield,
        roads: &traffic::Traffic,
        fires: &fire::Fires,
        t: u32,
        g: &mut Group,
    ) -> bool {
        let Some(r) = &mut g.migration else { return false };
        let hub = self.sites[r.sites[0]].at;
        let mut arrived = false;
        if let Some(to) = r.to {
            if r.via_home && dist2(g.centre, hub) < 30. * 30. {
                r.via_home = false;
                g.goal = self.sites[to].at;
            }
            if dist2(g.centre, self.sites[to].at) < 32. * 32. {
                g.home = self.sites[to].at;
                g.next = t;
                r.here = to;
                r.to = None;
                r.reconsider = t + 30;
                arrived = true;
            }
        }
        if t < r.reconsider {
            return arrived;
        }
        r.reconsider = t + 40;
        let current = &self.sites[r.here];
        let danger = fires.threat(g.centre, 135.);
        let blocked = if let Some(to) = r.to {
            fires.blocks(g.centre, g.goal) || (r.via_home && fires.blocks(hub, self.sites[to].at))
        } else {
            fires.threat(current.at, 125.).is_some()
        };
        if r.waiting && !blocked {
            r.waiting = false;
            g.next = t;
        }
        if !blocked && (r.moving() || r.drinking) {
            return arrived;
        }
        // A small bias towards the present site prevents repeated turns
        // when two meadows have nearly the same value.
        let value = |s: &Site| {
            let water = if s.water > 0.08 { ((r.thirst - 0.34) * 4.).max(0.) } else { 0. };
            s.grass + water
        };
        let mut best = if blocked { f32::NEG_INFINITY } else { value(current) + 0.12 };
        let mut choice = None;
        for &id in &r.sites {
            if id == r.here && !r.moving() {
                continue;
            }
            let s = &self.sites[id];
            if fires.threat(s.at, 125.).is_some() {
                continue;
            }
            let mut score = value(s) - (s.at - g.centre).length() * 0.00027;
            if let Some(p) = danger {
                score += unit(g.centre - p).dot(unit(s.at - g.centre)) * 0.7;
            }
            if score <= best {
                continue;
            }
            let via = !passable(h, roads, g.centre, s.at) || fires.blocks(g.centre, s.at);
            if via {
                if dist2(g.centre, hub) < 32. * 32.
                    || id == r.sites[0]
                    || fires.blocks(g.centre, hub)
                    || fires.blocks(hub, s.at)
                {
                    continue;
                }
                score -= 0.08;
            }
            if score > best {
                choice = Some((id, via));
                best = score;
            }
        }
        if let Some((id, via)) = choice {
            if blocked {
                self.diversions += 1;
            }
            r.to = Some(id);
            r.waiting = false;
            r.via_home = via;
            r.drinking = false;
            g.goal = if via { hub } else { self.sites[id].at };
        } else if blocked {
            // Do not keep marching into a front if all exits are hot.
            r.to = None;
            r.drinking = false;
            r.waiting = true;
            g.goal = g.centre;
            g.next = t + 40;
        }
        arrived
    }
}

// Slide a walking animal around the bank. A startled animal can still
// flee through the shallows and will walk back out once it calms down.
pub(super) fn skirt_pool((centre, radius): (V, f32), p: V, v: V, dt: f32, walk: f32) -> V {
    let offset = flat(p - centre);
    if offset.dot(offset) > 24. * 24. {
        return v;
    }
    let next = offset + v * dt;
    let edge = bank(centre, unit(next), radius) + 0.75;
    if next.dot(next) >= edge * edge {
        return v;
    }
    let out = if offset.length() > 0.01 { unit(offset) } else { xz(1., 0.) };
    let side = right(out);
    let turn = if v.dot(side) < 0. { -1. } else { 1. };
    let speed = walk.max(v.length());
    let push = ((edge - offset.length()) / dt.max(0.1)).clamp(0., speed);
    out * push + side * (turn * (speed - push))
}

const TRAIL_LIFE: u32 = 1800;
struct Sign {
    at: V,
    tick: u32,
}

impl Habitat {
    // Twelve seconds between signs keeps even distant herds on the map
    // with at most fifteen marks apiece. Predators can lose an old trail.
    pub(super) fn mark(&mut self, g: &Group, animals: &[Animal], t: u32) {
        if g.members.clone().any(|i| animals[i].hidden_until == 0) {
            self.signs.push(Sign { at: g.centre, tick: t });
        }
    }

    pub(super) fn track(&mut self, g: &mut Group, fires: &fire::Fires, t: u32) -> bool {
        if g.prey.is_some() || t < g.rest {
            g.tracking = false;
            return false;
        }
        if g.tracking
            && (dist2(g.goal, g.centre) < 16. * 16. || t - g.last_sign >= TRAIL_LIFE || fires.blocks(g.centre, g.goal))
        {
            g.tracking = false;
            g.home = g.centre;
            g.next = t;
        }
        if t >= g.sniff {
            g.sniff = t + 30;
            // Newest local sign first. A distant herd's live position is
            // deliberately unavailable to the pack.
            if let Some(sign) = self.signs.iter().rev().take_while(|s| s.tick > g.last_sign).find(|s| {
                let d = dist2(s.at, g.centre);
                d < 380. * 380. && d > 16. * 16. && t - s.tick < TRAIL_LIFE && !fires.blocks(g.centre, s.at)
            }) {
                if !g.tracking {
                    self.tracks += 1;
                }
                g.goal = sign.at;
                g.last_sign = sign.tick;
                g.tracking = true;
            }
        }
        g.tracking
    }
}

impl Habitat {
    pub(super) fn spring(&self, groups: &[Group]) -> Option<V> {
        // Pick a busy shoreline, falling back to an unoccupied spring.
        self.sites
            .iter()
            .filter(|s| s.spring)
            .max_by_key(|s| {
                groups
                    .iter()
                    .filter(|g| g.migration.is_some())
                    .map(|g| {
                        let d = dist2(g.centre, s.at);
                        if d < 60. * 60. {
                            (3600. - d) as usize
                                + if g.migration.as_ref().is_some_and(|r| r.drinking) { 10000 } else { 0 }
                        } else {
                            0
                        }
                    })
                    .max()
                    .unwrap_or_default()
            })
            .map(|s| s.at)
    }

    #[cfg(feature = "std")]
    pub(super) fn grazing(&self, groups: &[Group]) -> Option<V> {
        groups
            .iter()
            .filter_map(|g| {
                let route = g.migration.as_ref()?;
                let site = &self.sites[route.here];
                (!route.moving() && !route.drinking && !site.spring && dist2(g.centre, site.at) < 32. * 32.)
                    .then_some((site.grass / site.fertility, g.centre))
            })
            .min_by_key(|(grass, _)| (*grass * 1000.) as u32)
            .map(|(_, p)| p)
    }

    #[cfg(feature = "std")]
    pub(super) fn report(&self) -> String {
        format!(
            "{} pastures, {} springs, drinks = {}, fire diversions = {}, trails followed = {}",
            self.sites.len(),
            self.sites.iter().filter(|s| s.spring).count(),
            self.drinks,
            self.diversions,
            self.tracks
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper2_render::Sky;

    fn herd(h: &Heightfield) -> Wild {
        let mut w = Wild::empty(77);
        let c = xz(860., 860.);
        w.spawn(h, Antelope, c, 23);
        let home = w.habitat.add(h, c);
        let spring = w.habitat.add(h, c + xz(320., 0.));
        let meadow = w.habitat.add(h, c + xz(0., 320.));
        w.habitat.sites[spring].spring = true;
        w.habitat.sites[spring].water = 0.8;
        w.habitat.sites[spring].grass = 0.39;
        w.habitat.sites[home].grass = 0.18;
        w.groups[0].migration = Some(Migration::new(vec![home, spring, meadow], 0.));
        w
    }

    #[test]
    fn forage_thirst_and_a_fire_across_the_trail_change_the_destination() {
        let h = field();
        let roads = traffic::Traffic::empty();
        let mut fires = fire::Fires::default();
        let mut w = herd(&h);
        w.habitat.navigate(&h, &roads, &fires, 10, &mut w.groups[0]);
        assert_eq!(w.groups[0].goal, w.habitat.sites[2].at);
        let mut w = herd(&h);
        let g = &mut w.groups[0];
        g.migration.as_mut().unwrap().thirst = 0.91;
        w.habitat.navigate(&h, &roads, &fires, 10, g);
        assert_eq!(g.goal, w.habitat.sites[1].at);
        assert!(fires.ignite(&h, g.centre + xz(160., 0.), &Sky::default()));
        w.habitat.navigate(&h, &roads, &fires, 51, g);
        assert_eq!(g.goal, w.habitat.sites[2].at);
        assert_eq!(w.habitat.diversions, 1);
        let mut w = herd(&h);
        w.habitat.sites[1].water = 0.;
        w.groups[0].migration.as_mut().unwrap().thirst = 1.;
        w.habitat.navigate(&h, &roads, &fire::Fires::default(), 10, &mut w.groups[0]);
        assert_eq!(w.groups[0].goal, w.habitat.sites[2].at);
    }

    #[test]
    fn an_unobserved_herd_drinks_moves_on_and_returns_to_recovered_pasture() {
        let h = field();
        let mut w = herd(&h);
        let roads = traffic::Traffic::empty();
        let env = Conditions::default();
        let far = xz(4500., 4500.);
        let bank = w.habitat.sites[1].at;
        let pop = w.animals.len();
        w.groups[0].migration.as_mut().unwrap().thirst = 0.9;
        let mut view = Living::default();
        let mut first_drink = None;
        let mut revisited = false;
        for t in 1..=12000 {
            let before = w.animals[0].p;
            w.step(&h, t, far, far, far, &env, &roads);
            assert!(dist2(before, w.animals[0].p) < 6. * 6.);
            if w.habitat.drinks == 1 && first_drink.is_none() {
                assert!(dist2(w.groups[0].centre, bank) < 28. * 28.);
                w.show(&h, 1., bank, &mut view);
                assert_eq!(view.poses.len(), pop);
                first_drink = Some(view.environment.pastures.iter().find(|s| s.at == bank).unwrap().pool_radius);
                w.show(&h, 1., far, &mut view);
                assert!(view.environment.pastures.is_empty());
            }
            if first_drink.is_some() && w.migrations >= 2 && w.groups[0].home == w.habitat.sites[0].at {
                revisited |= w.habitat.sites[0].grass > 0.48;
            }
        }
        assert!(revisited);
        assert!(w.habitat.drinks >= 2 && w.migrations >= 4);
        assert_eq!(w.animals.len(), pop);
        assert!(first_drink.unwrap() < 4. + 9. * 0.8f32.sqrt());
        assert!(w.animals.iter().all(|a| a.hidden_until == 0 && suitable(&h, Antelope, a.p)));
    }

    #[test]
    fn returning_to_a_burn_shows_new_grass_but_preserves_the_scar_and_spent_fuel() {
        let h = field();
        let mut w = herd(&h);
        let c = w.habitat.sites[0].at;
        let mut fires = fire::Fires::default();
        let sky = Sky::default();
        w.protect_pools(&mut fires);
        assert!(!fires.ignite(&h, w.habitat.sites[1].at, &sky));
        for d in [xz(0., 0.), xz(24., 0.), xz(-24., 0.), xz(0., 24.), xz(0., -24.)] {
            assert!(fires.ignite(&h, c + d, &sky));
        }
        let mut view = Environment::default();
        let mut previous = 0.;
        for sec in 1..=520 {
            fires.step(&h, sec, 1, 0., |_| sky);
            w.habitat.step(sec * 10, &fires);
            if [1, 45, 200, 430, 520].contains(&sec) {
                w.habitat.show(c, &mut view);
                fires.show(&h, c, &mut view);
                assert!(view.burnt(c));
                if sec <= 45 {
                    assert_eq!(view.grass(c), 0.);
                } else {
                    assert!(view.grass(c) > previous);
                }
                previous = view.grass(c);
                fires.show(&h, xz(4800., 4800.), &mut view);
                assert!(view.scars.is_empty());
            }
        }
        assert_eq!(previous, 1.);
        assert!(!fires.ignite(&h, c, &sky));
        assert_eq!(fires.area, 5);
    }

    #[test]
    fn wet_meadows_recover_faster_and_only_resident_animals_consume_forage() {
        let mut h = field();
        let mut w = herd(&h);
        let g = &mut w.groups[0];
        for a in &mut w.animals {
            a.alarm = 1.;
        }
        let grass = w.habitat.sites[0].grass;
        w.habitat.graze(g, &w.animals, 1.);
        assert_eq!(w.habitat.sites[0].grass, grass);
        for a in &mut w.animals {
            a.alarm = 0.;
        }
        w.habitat.graze(g, &w.animals, 1.);
        assert!(w.habitat.sites[0].grass < grass);
        let mut rainy = herd(&h);
        rainy.habitat.sites[1].moisture = 1.;
        let fires = fire::Fires::default();
        for t in 1..=300 {
            rainy.habitat.step(t, &fires);
            w.habitat.step(t, &fires);
        }
        let wet = &rainy.habitat.sites[1];
        let dry = &w.habitat.sites[1];
        assert!(wet.grass > dry.grass && wet.water > dry.water);
        assert!(basin(&h, wet.at));
        let k = (wet.at.z / 8.) as usize * h.cells + (wet.at.x / 8.) as usize;
        for class in [Class::Water, Class::Road, Class::Forest, Class::Pad] {
            h.class[k] = class;
            assert!(!basin(&h, wet.at));
        }
    }

    #[test]
    fn a_caught_bison_can_rejoin_its_migrating_herd_only_out_of_sight() {
        let h = field();
        let mut w = Wild::empty(89);
        let start = xz(445., 750.);
        let away = xz(950., 750.);
        let far = xz(4000., 4000.);
        w.spawn(&h, Bison, away, 14);
        w.groups[0].home = start;
        w.animals[0].p = start;
        w.animals[0].hidden_until = 3000;
        let roads = traffic::Traffic::empty();
        let env = Conditions::default();
        w.step(&h, 3000, far, away, far, &env, &roads);
        assert_ne!(w.animals[0].hidden_until, 0);
        w.step(&h, 3010, far, far, far, &env, &roads);
        assert_eq!(w.animals[0].hidden_until, 0);
        assert!(dist2(w.animals[0].p, away) < 35. * 35.);
        assert_eq!(w.animals[0].p, w.animals[0].last);
    }

    #[test]
    fn a_calm_herd_grazes_around_the_bank_after_drinking() {
        let h = field();
        let mut w = herd(&h);
        let roads = traffic::Traffic::empty();
        let env = Conditions::default();
        let c = w.groups[0].home;
        w.habitat.sites[0].spring = true;
        w.habitat.sites[0].water = 0.8;
        w.habitat.sites[0].grass = 0.78;
        for t in 1..=200 {
            w.step(&h, t, V::default(), c, c, &env, &roads);
        }
        let r = w.habitat.sites[0].radius();
        for a in &w.animals {
            assert!((a.p - c).length() >= bank(c, unit(a.p - c), r));
        }
    }

    #[test]
    fn local_sign_leads_to_a_real_hunt_and_old_trails_expire() {
        let h = field();
        let roads = traffic::Traffic::empty();
        let quiet = Conditions::default();
        let far = xz(4500., 4500.);
        let mut w = Wild::empty(23);
        let p = xz(520., 820.);
        w.spawn(&h, Wolf, p, 6);
        w.spawn(&h, Bison, p + xz(510., 0.), 14);
        w.habitat.signs.push(Sign { at: p + xz(295., 0.), tick: 1 });
        w.habitat.signs.push(Sign { at: p + xz(510., 0.), tick: 2 });
        for t in 3..=1200 {
            w.step(&h, t, far, far, far, &quiet, &roads);
            if t == 10 {
                assert!(w.groups[0].tracking);
                assert_eq!(w.groups[0].goal, p + xz(295., 0.));
                assert!(w.groups[0].prey.is_none());
            }
            if w.groups[0].prey.is_some() {
                break;
            }
        }
        assert!(w.groups[0].prey.is_some());
        assert!(!w.groups[0].tracking);
        w.habitat.step(3210, &quiet.fires);
        assert!(w.habitat.signs.is_empty());
    }
}

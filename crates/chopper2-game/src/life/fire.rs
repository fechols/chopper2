//! A fire owns its ignition point even when two edges meet. Adjacent fronts
//! share one fuel map, so a boundary never moves and no cell burns twice.
use super::*;
use alloc::collections::BTreeMap;
use chopper::warsim::Weather;
use chopper2_render::{
    Sky,
    environment::{BurnTile, Environment, Flame, Plume},
    weather::hash,
};

const SPREAD: f32 = 256.;
const CAPACITY: usize = 128;
const FRONTS: usize = 4;
const SIDES: [V; 4] = [V::new(8., 0., 0.), V::new(0., 0., 8.), V::new(-8., 0., 0.), V::new(0., 0., -8.)];

#[derive(Clone, Copy)]
struct Cell {
    p: V,
    age: u8,
    burn: u8,
    wind: V,
}

struct Front {
    origin: V,
    live: Vec<Cell>,
}

#[derive(Default)]
pub(super) struct Fires {
    fronts: Vec<Front>,
    smoke: Vec<Plume>,
    seconds: u32,
    scars: BTreeMap<(i32, i32), BurnTile>,
    paved: BTreeMap<(i32, i32), BurnTile>,
    pub(super) ignitions: u32,
    pub(super) area: u32,
}

pub(super) fn sky(w: &Weather, p: V, override_wind: Option<V>) -> Sky {
    let mut s = crate::weather::sky_at(w, p.x / TEXEL_M, p.z / TEXEL_M);
    if let Some(v) = override_wind {
        s.wind = [v.x, v.z];
    }
    s
}

fn centre(p: V) -> V {
    xz((p.x / 8.).floor() * 8. + 4., (p.z / 8.).floor() * 8. + 4.)
}

fn fuel(h: &Heightfield, p: V) -> u8 {
    if !inside(h, p) || h.grid_ground(p.x, p.z) <= 0. {
        return 0;
    }
    match class(h, p) {
        Class::Forest => 28,
        Class::Meadow | Class::FieldA | Class::FieldB => 18,
        Class::Grass => 13,
        _ => 0,
    }
}

fn dryness(s: &Sky) -> f32 {
    if s.depth > 0.025 || s.snow > 0.1 {
        return 0.;
    }
    (1. - s.wet * 1.65 - s.rain * 2.).max(0.)
}

fn light(scars: &mut BTreeMap<(i32, i32), BurnTile>, p: V, burn: u8, wind: V, seconds: u32) -> Option<Cell> {
    let (key, k, mask) = BurnTile::address(p);
    let tile = scars.entry(key).or_insert(BurnTile { key, ..Default::default() });
    if tile.bits[k] & mask != 0 {
        return None;
    }
    tile.bits[k] |= mask;
    tile.last_fire[BurnTile::plot(p)] = seconds;
    Some(Cell { p, age: 0, burn, wind })
}

fn paved(map: &BTreeMap<(i32, i32), BurnTile>, p: V) -> bool {
    let (key, k, mask) = BurnTile::address(p);
    map.get(&key).is_some_and(|tile| tile.bits[k] & mask != 0)
}

impl Fires {
    // Streets added by the village planner are absent from the war's terrain.
    // Burn them into a private mask so the island's collision map stays intact.
    pub(super) fn protect(&mut self, p: V) {
        let (key, k, mask) = BurnTile::address(p);
        let tile = self.paved.entry(key).or_insert(BurnTile { key, ..Default::default() });
        tile.bits[k] |= mask;
    }
    // A wreck in the road can throw sparks onto the verge. Propagation itself
    // uses cardinal neighbours only, so it cannot leap a one-cell firebreak.
    pub(super) fn ignite(&mut self, h: &Heightfield, p: V, s: &Sky) -> bool {
        if dryness(s) < 0.34 || !inside(h, p) || class(h, p).is_water() {
            return false;
        }
        let mut at = centre(p);
        if paved(&self.paved, at) {
            return false;
        }
        if fuel(h, at) == 0 {
            if !matches!(class(h, at), Class::Road | Class::Pad | Class::PadMark) {
                return false;
            }
            let Some(q) = SIDES.iter().map(|d| at + *d).find(|&p| fuel(h, p) > 0 && !paved(&self.paved, p)) else {
                return false;
            };
            at = q;
        }
        let (key, k, mask) = BurnTile::address(at);
        if self.scars.get(&key).is_some_and(|tile| tile.bits[k] & mask != 0) {
            return false;
        }
        let i = if let Some(i) = self.fronts.iter().position(|f| dist2(f.origin, at) < 48. * 48.) {
            i
        } else {
            if self.fronts.len() >= FRONTS {
                return false;
            }
            self.fronts.push(Front { origin: at, live: Vec::with_capacity(CAPACITY) });
            self.fronts.len() - 1
        };
        let cells = &mut self.fronts[i].live;
        if cells.len() == CAPACITY {
            return false;
        }
        if let Some(cell) = light(&mut self.scars, at, fuel(h, at), xz(s.wind[0], s.wind[1]), self.seconds) {
            cells.push(cell);
            self.ignitions += 1;
            self.area += 1;
            return true;
        }
        false
    }

    pub(super) fn step(&mut self, h: &Heightfield, sec: u32, seed: u32, scale: f32, weather: impl Fn(V) -> Sky) {
        self.seconds = sec;
        // Advance detached smoke even in rain, in fast-forward and out of view.
        self.smoke.retain(|s| sec.saturating_sub(s.born) < Plume::LIFETIME);
        for parcel in &mut self.smoke {
            parcel.at = parcel.at + parcel.wind;
            if inside(h, parcel.at) {
                let wind = weather(parcel.at).wind;
                parcel.wind = parcel.wind * 0.64 + xz(wind[0], wind[1]) * 0.36;
            }
        }
        for f in &mut self.fronts {
            // New cells start to spread on a subsequent second. Tick old
            // cells even at capacity, or a saturated front would never cool.
            for i in 0..f.live.len() {
                let a = &mut f.live[i];
                let s = weather(a.p);
                let dry = dryness(&s);
                a.wind = xz(s.wind[0], s.wind[1]);
                a.age += 1;
                if dry < 0.1 {
                    a.burn = a.burn.min(a.age);
                }
                if a.age >= a.burn || a.age < 2 {
                    continue;
                }
                let a = *a;
                let salt = (a.p.x as u32).wrapping_mul(4099) ^ a.p.z as u32 ^ seed;
                for (j, d) in SIDES.iter().enumerate() {
                    if f.live.len() >= CAPACITY {
                        break;
                    }
                    let q = a.p + *d;
                    if dist2(q, f.origin) > SPREAD * SPREAD {
                        continue;
                    }
                    let burn = fuel(h, q);
                    if burn == 0 || paved(&self.paved, q) {
                        continue;
                    }
                    let alignment = (a.wind.dot(*d) / 64.).clamp(-1., 1.);
                    let chance = (0.09 + 0.22 * alignment).max(0.012) * (burn as f32 / 21.) * dry * scale;
                    if hash(salt, sec.wrapping_mul(4).wrapping_add(j as u32)) >= chance {
                        continue;
                    }
                    if dryness(&weather(q)) < 0.25 {
                        continue;
                    }
                    if let Some(next) = light(&mut self.scars, q, burn, a.wind, sec) {
                        f.live.push(next);
                        self.area += 1;
                    }
                }
            }
            f.live.retain(|a| a.age < a.burn + 10);
            // Keep the source on the oldest burning cell until it goes out.
            // Wide fronts get a second column. Never move an existing parcel
            // when either source changes or the front dies.
            let mut hot = f.live.iter().filter(|a| a.age < a.burn);
            if let Some(first) = hot.next() {
                let other = hot.find(|a| dist2(first.p, a.p) >= 32. * 32.);
                for (i, a) in core::iter::once(first).chain(other).enumerate() {
                    self.smoke.push(Plume {
                        at: traffic::ground(h, a.p),
                        wind: a.wind,
                        born: sec,
                        seed: (a.p.x as u32).wrapping_mul(4099) ^ a.p.z as u32 ^ sec.wrapping_mul(31),
                        secondary: i > 0,
                        scale: if a.burn >= 24 { 1.12 } else { 0.87 },
                    });
                }
            }
        }
        self.fronts.retain(|f| !f.live.is_empty());
    }

    pub(super) fn cover(&self, p: V) -> f32 {
        let (key, k, bit) = BurnTile::address(p);
        match self.scars.get(&key) {
            Some(tile) if tile.bits[k] & bit != 0 => tile.regrowth(p, self.seconds),
            _ => 1.,
        }
    }

    pub(super) fn threat(&self, p: V, r: f32) -> Option<V> {
        let mut best = r * r;
        let mut found = None;
        for f in &self.fronts {
            if dist2(f.origin, p) > (r + SPREAD) * (r + SPREAD) {
                continue;
            }
            for a in &f.live {
                let d = dist2(p, a.p);
                if d < best && a.age < a.burn {
                    best = d;
                    found = Some(a.p);
                }
            }
        }
        found
    }
    // The closest point on an intended leg tests even narrow fronts
    // between waypoints. Ignore fire behind a group moving away from it.
    pub(super) fn blocks(&self, a: V, b: V) -> bool {
        let d = flat(b - a);
        let len2 = d.dot(d);
        if len2 < 0.01 {
            return false;
        }
        let closest = |p: V| a + d * ((p - a).dot(d) / len2).clamp(0., 1.);
        self.fronts.iter().any(|f| {
            dist2(f.origin, closest(f.origin)) < (SPREAD + 135.).powi(2)
                && f.live.iter().any(|cell| {
                    cell.age < cell.burn && (cell.p - a).dot(d) > 0. && dist2(cell.p, closest(cell.p)) < 135. * 135.
                })
        })
    }

    pub(super) fn active(&self) -> usize {
        self.fronts.iter().map(|f| f.live.iter().filter(|a| a.age < a.burn).count()).sum()
    }
    pub(super) fn nearby(&self, p: V, r: f32) -> bool {
        self.fronts.iter().any(|f| dist2(f.origin, p) < (r + SPREAD) * (r + SPREAD))
    }
    pub(super) fn focus(&self) -> Option<V> {
        let cells = &self.fronts.iter().max_by_key(|f| f.live.len())?.live;
        Some(cells.iter().fold(V::default(), |s, c| s + c.p) * (1. / cells.len() as f32))
    }
    pub(super) fn nearby_scars(&self, p: V) -> Vec<BurnTile> {
        let ((x, z), _, _) = BurnTile::address(p);
        self.scars
            .range((x - 4, i32::MIN)..=(x + 4, i32::MAX))
            .filter(|((_, k), _)| (k - z).abs() <= 4)
            .map(|(_, tile)| *tile)
            .collect()
    }

    pub(super) fn show(&self, h: &Heightfield, eye: V, out: &mut Environment) {
        out.seconds = self.seconds;
        out.scars.clear();
        out.fire.clear();
        out.smoke.clear();
        out.smoke.extend(self.smoke.iter().copied().filter(|s| dist2(eye, s.at) < 5800. * 5800.));
        // BTree order allows binary searches in both vegetation passes.
        let x = (eye.x / 128.) as i32;
        let z = (eye.z / 128.) as i32;
        for (&(_, k), tile) in self.scars.range((x - 21, i32::MIN)..=(x + 21, i32::MAX)) {
            if (k - z).abs() <= 21 {
                out.scars.push(*tile);
            }
        }
        for f in &self.fronts {
            if dist2(eye, f.origin) > 5750. * 5750. {
                continue;
            }
            for (i, a) in f.live.iter().enumerate() {
                let d = dist2(a.p, eye);
                if d > 1100. * 1100. || (d > 350. * 350. && i % 3 != 0) {
                    continue;
                }
                let heat = if a.age >= a.burn {
                    -1. + (a.age - a.burn) as f32 * 0.1
                } else {
                    ((a.burn - a.age) as f32 / 4.).min(1.) * if a.burn >= 24 { 1.5 } else { 1. }
                };
                out.fire.push(Flame { at: traffic::ground(h, a.p), heat, wind: a.wind });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn village_streets_are_firebreaks_even_on_meadow_terrain() {
        let h = field();
        let mut fires = Fires::default();
        for i in 0..256 {
            fires.protect(xz(1004., i as f32 * 8. + 4.));
        }
        let p = xz(996., 1068.);
        assert!(fires.ignite(&h, p, &mild()));
        for t in 1..240 {
            fires.step(&h, t, 1983, 1., |_| mild());
        }
        let mut view = Environment::default();
        fires.show(&h, p, &mut view);
        assert!(view.burnt(p));
        for x in [1004., 1012.] {
            for z in 0..256 {
                assert!(!view.burnt(xz(x, z as f32 * 8. + 4.)));
            }
        }
    }
    fn mild() -> Sky {
        Sky { wind: [9., 0.], ..Sky::default() }
    }

    #[test]
    fn fire_is_bounded_unique_and_persistent_across_rain() {
        let mut h = field();
        h.class.fill(Class::Forest);
        let mut fires = Fires::default();
        for p in [xz(356., 388.), xz(460., 388.), xz(1076., 1076.), xz(1660., 1660.)] {
            assert!(fires.ignite(&h, p, &mild()));
            assert!(!fires.ignite(&h, p, &mild()));
        }
        assert!(!fires.ignite(&h, xz(1900., 340.), &mild()));
        let mut max = 0;
        for time in 1..201 {
            fires.step(&h, time, 1983, 1., |_| mild());
            assert!(fires.smoke.len() <= FRONTS * 2 * Plume::LIFETIME as usize);
            let mut active = alloc::collections::BTreeSet::new();
            for front in &fires.fronts {
                assert!(front.live.len() <= CAPACITY);
                max = max.max(front.live.len());
                for a in &front.live {
                    assert!(dist2(front.origin, a.p) <= SPREAD * SPREAD);
                    assert!(active.insert((a.p.x as u32, a.p.z as u32)));
                }
            }
        }
        assert!(max > 40);
        let storm = Sky { rain: 0.8, wet: 0.7, ..Sky::default() };
        for time in 201..214 {
            fires.step(&h, time, 1983, 1., |_| storm);
        }
        assert!(fires.fronts.is_empty());
        assert_eq!(fires.active(), 0);
        assert!(fires.area > 100);
        let mut view = Environment::default();
        fires.show(&h, xz(356., 388.), &mut view);
        assert!(view.fire.is_empty() && view.burnt(xz(356., 388.)));
        assert_eq!(view.scars.iter().flat_map(|t| t.bits).map(u64::count_ones).sum::<u32>(), fires.area);
        assert!(!fires.ignite(&h, xz(356., 388.), &mild()));
        assert!(!fires.ignite(&h, xz(980., 124.), &storm));
    }

    #[test]
    fn rain_stops_emission_but_detached_smoke_keeps_moving() {
        let h = field();
        let mut fires = Fires::default();
        let p = xz(428., 428.);
        assert!(fires.ignite(&h, p, &mild()));
        fires.step(&h, 1, 1983, 1., |_| mild());
        let original = fires.smoke[0];
        let in_flight = original.position(1.999);
        let storm = Sky { rain: 1., wind: [0., -8.], ..Sky::default() };
        fires.step(&h, 2, 1983, 1., |_| storm);
        assert_eq!(fires.active(), 0);
        assert_eq!(fires.smoke.len(), 1);
        let a = fires.smoke[0];
        assert!((a.position(2.) - in_flight).length() < 0.03);
        assert!(a.at.x > p.x && a.wind.z < 0.);
        let mut view = Environment::default();
        fires.show(&h, xz(9000., 9000.), &mut view);
        assert!(view.smoke.is_empty());
        fires.show(&h, p, &mut view);
        assert_eq!(view.smoke.len(), 1);
        for i in 3..=1 + Plume::LIFETIME {
            fires.step(&h, i, 1983, 1., |_| storm);
        }
        assert!(fires.smoke.is_empty());
    }

    #[test]
    fn reproducible_wind_and_incombustible_strip() {
        let mut h = field();
        h.class.fill(Class::Forest);
        for row in h.class.chunks_mut(h.cells) {
            row[140] = Class::Road;
        }
        let run = |wind: f32| {
            let mut fires = Fires::default();
            let sky = Sky { wind: [wind, 0.], ..Sky::default() };
            let at = xz(1028., 1028.);
            assert!(fires.ignite(&h, at, &sky));
            for time in 1..46 {
                fires.step(&h, time, 712, 1., |_| sky);
            }
            let f = fires.focus().unwrap();
            for tile in fires.scars.values() {
                for (i, word) in tile.bits.iter().enumerate() {
                    for k in 0..64 {
                        if word & (1u64 << k) == 0 {
                            continue;
                        }
                        let col = tile.key.0 * 16 + ((64 * i + k) % 16) as i32;
                        assert!(col < 140);
                    }
                }
            }
            (f.x as u32, fires.area)
        };
        let east = run(9.);
        assert_eq!(east, run(9.));
        assert!(east.0 > 1040 && run(-9.).0 < 1010);
        let mut fires = Fires::default();
        for barrier in [Class::Rock, Class::Scree, Class::Pad, Class::Road] {
            h.class.fill(barrier);
            assert!(!fires.ignite(&h, xz(780., 1220.), &mild()));
        }
        h.class.fill(Class::Grass);
        assert!(!fires.ignite(&h, xz(780., 1220.), &Sky { depth: 0.1, ..mild() }));
        h.height.fill(-1.);
        assert!(!fires.ignite(&h, xz(780., 1220.), &mild()));
    }
}

impl Fires {
    pub(super) fn live_points(&self) -> Vec<V> {
        self.fronts.iter().flat_map(|f| f.live.iter().filter(|c| c.age < c.burn).map(|c| c.p)).collect()
    }
    pub(super) fn observations(&mut self, points: &[V]) {
        self.fronts.clear();
        for &p in points {
            if self.fronts.last().is_none_or(|f| dist2(f.origin, p) > SPREAD * SPREAD) {
                self.fronts.push(Front { origin: p, live: Vec::new() });
            }
            self.fronts.last_mut().unwrap().live.push(Cell { p, age: 0, burn: 1, wind: V::default() });
        }
    }
}

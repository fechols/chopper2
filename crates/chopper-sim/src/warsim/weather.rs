//! The weather over the island: clear, overcast, rain, a thunderstorm or snow, changing in spells of a few minutes, and
//! what it does to the war (grip on the roads and off them, how far anyone sees, how well they shoot) and
//! to the air the helicopter flies in.
//!
//! Stepped once a second by `War::step`. It has its own `Rng` (seeded from the war's seed): the war's one
//! stream of randomness is not drawn from, so a war in clear weather is the war as it was before there was
//! weather, bit for bit (every factor here is exactly 1.0 then). Only `+ - * /` and comparisons, so the
//! weather is the same on every machine, as the war is.
//!
//! It is not the same everywhere on the island. A new spell comes in as a **front**: an edge that crosses
//! the map with the wind in two and a half minutes, the old sky ahead of it and the new behind, so it can
//! rain on one base while another is still in the sun. And the island has a climate (`Land`): the high
//! ground is cold and gets more of what falls, so a rain front snows on the mountains, and snow lies there
//! longest. How wet the ground is and how deep the snow are kept on a grid of `GRID` cells a side.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::fmath::{self, Rng};
use super::nav::Move;
use super::terrain::Terrain;

/// Cells a side of the weather's grids (a kilometre each).
pub const GRID: usize = 16;
pub type Grid = [[f32; GRID]; GRID];

/// The island's climate, made once from its ground: how cold each cell is (0 the coast, 1 the high
/// mountains) and how much of what falls it gets (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Land {
    pub cold: Grid,
    pub damp: Grid,
}

/// Ground this high (texels: 320 m) and higher is as cold as it gets.
const HIGH: f32 = 40.0;

impl Land {
    /// No climate: mild and middling everywhere (the weather alone, with no island under it).
    pub const FLAT: Land = Land { cold: [[0.0; GRID]; GRID], damp: [[0.5; GRID]; GRID] };

    /// The climate of `t`'s ground: each cell by its mean height.
    pub fn of(t: &Terrain) -> Land {
        let mut land = Land::FLAT;
        let cell = t.size() / GRID as f32;
        for j in 0..GRID {
            for i in 0..GRID {
                let mut sum = 0.0;
                for b in 0..4 {
                    for a in 0..4 {
                        sum += t.ground((i as f32 + (a as f32 + 0.5) / 4.0) * cell, (j as f32 + (b as f32 + 0.5) / 4.0) * cell).max(0.0);
                    }
                }
                let cold = (sum / 16.0 / HIGH).min(1.0);
                land.cold[j][i] = cold;
                land.damp[j][i] = 0.35 + 0.65 * cold;
            }
        }
        land
    }
}

/// `g` at (u, v), between its cells' middles.
fn sample(g: &Grid, u: f32, v: f32) -> f32 {
    let at = |x: f32| {
        let x = (x / MAP * GRID as f32 - 0.5).clamp(0.0, GRID as f32 - 1.0);
        let i = (x as usize).min(GRID - 2);
        (i, x - i as f32)
    };
    let ((i, fx), (j, fy)) = (at(u), at(v));
    let (top, low) = (g[j][i] + (g[j][i + 1] - g[j][i]) * fx, g[j + 1][i] + (g[j + 1][i + 1] - g[j + 1][i]) * fx);
    top + (low - top) * fy
}

/// A spell's sky: cloud, what falls (rain or snow, by how cold the place is), how much of a storm.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Spell {
    cloud: f32,
    fall: f32,
    storm: f32,
    /// What falls is snow where the place's frost is over this (rain's line; snow's is under any frost).
    line: f32,
}

/// The sky over one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Local {
    pub cloud: f32,
    pub rain: f32,
    pub snow: f32,
    pub storm: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Clear,
    Overcast,
    Rain,
    Snow,
    /// A thunderstorm: the heaviest rain, the strongest wind, lightning.
    Storm,
}

/// A lightning strike: the `count`th of this war, at (u, v), in the second `at`.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Strike {
    pub count: u32,
    pub u: f32,
    pub v: f32,
    pub at: u32,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Clear => "clear",
            Kind::Overcast => "overcast",
            Kind::Rain => "rain",
            Kind::Snow => "snow",
            Kind::Storm => "storm",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        [Kind::Clear, Kind::Overcast, Kind::Rain, Kind::Snow, Kind::Storm].into_iter().find(|k| k.name() == s || (s == "rainy" && *k == Kind::Rain) || (s == "thunderstorm" && *k == Kind::Storm))
    }
}

/// What weather a war has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Climate {
    /// None: clear for ever, and nothing in the war differs from a war without weather.
    Clear,
    /// One kind throughout (snow lies deeper as it goes on).
    Fixed(Kind),
    /// Spells of each, drawn from the seed.
    Changing,
}

impl Climate {
    /// "clear", "overcast", "rain", "storm", "snow" (fixed) or "changing".
    pub fn parse(s: &str) -> Option<Climate> {
        match s {
            "changing" | "cycle" => Some(Climate::Changing),
            "clear" => Some(Climate::Clear),
            _ => Kind::parse(s).map(Climate::Fixed),
        }
    }
}

/// Seconds a front takes to cross the island, and how wide its edge is, texels (the sky changes over
/// that width: the cloud first, what falls with the second half of it).
const CROSS: f32 = 150.0;
const EDGE: f32 = 600.0;
/// Rain is snow where the frost (the place's cold, and the war's) is over this.
const FROST: f32 = 0.5;
/// The ground wetting in full rain (a minute and a half), and drying (five minutes).
const WET: f32 = 1.0 / 90.0;
const DRY: f32 = 1.0 / 300.0;
/// Snow lying: full cover after eight minutes of heavy snow.
const LIE: f32 = 1.0 / 480.0;
/// Snow melting: in the sun (fifteen minutes), under cloud (half an hour), in full rain (two minutes).
const MELT_CLEAR: f32 = 1.0 / 900.0;
const MELT_CLOUD: f32 = 1.0 / 1800.0;
const MELT_RAIN: f32 = 1.0 / 120.0;
/// The wind's change a second (strength; radians).
const WIND: f32 = 1.0 / 120.0;
const VEER: f32 = 0.01;
/// In a storm at its height, the chance of a lightning strike each second (one every five or so).
const STRIKE: f32 = 0.2;
/// The island's side, texels (strikes fall anywhere on it).
const MAP: f32 = 2048.0;
/// The cloud's underside, texels over the sea (650 m: the renderer's `clouds::BASE`, which a test in the
/// game holds to this), and how much cloud hides what is over it.
pub const CLOUD_BASE: f32 = 81.25;
const HIDES: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Weather {
    pub climate: Climate,
    pub kind: Kind,
    /// Seconds since the war began, and when this spell ends.
    pub seconds: u32,
    until: u32,
    /// How hard this spell's rain or snow falls at its height (0.5..1).
    heavy: f32,
    /// Cloud cover, 0 (clear) to 1 (overcast).
    pub cloud: f32,
    /// Rain and snow falling, 0 to 1.
    pub rain: f32,
    pub snow: f32,
    /// How much of a thunderstorm it is, 0 to 1 (the sky's darkness; lightning when nearly 1).
    pub storm: f32,
    /// The last lightning strike (`count` 0: none yet).
    pub strike: Strike,
    /// How wet the ground is, 0 to 1, and snow lying, 0 to 1 (everything covered): the island's means
    /// (`ground_at` for a place).
    pub wet: f32,
    pub depth: f32,
    /// The same, cell by cell.
    pub wet_grid: Grid,
    pub depth_grid: Grid,
    /// The island's climate.
    pub land: Land,
    /// The sky this spell brings and the one it takes the place of; seconds since its front set out; the
    /// way the front goes (a unit vector, texels) and the map's span along it.
    now: Spell,
    before: Spell,
    front: f32,
    way: (f32, f32),
    span: (f32, f32),
    /// The wind's strength (as `flight::Air`'s) and where it blows from, and what they are heading for.
    pub wind: f32,
    pub from: f32,
    from_goal: f32,
    /// How likely this war's rain is to be snow.
    cold: f32,
    rng: Rng,
}

/// The wind under a sky (near what `Weather::goal` gives a settled spell: 0.25 clear, 0.35 overcast, to
/// 0.7 in the heaviest rain, 0.9 in a thunderstorm).
pub fn blow(s: Local) -> f32 {
    (0.25 + 0.10 * s.cloud + 0.35 * s.rain + 0.10 * s.snow + 0.20 * s.storm).min(1.0)
}

fn toward(x: f32, goal: f32, rate: f32) -> f32 {
    if x < goal { (x + rate).min(goal) } else { (x - rate).max(goal) }
}

impl Weather {
    pub fn new(seed: u32, climate: Climate) -> Weather {
        let mut rng = Rng::new(seed ^ 0x5745_4154);
        // Most wars are warm or cold, few between.
        let c = rng.unit();
        let cold = if c < 0.5 { c * 0.4 } else { 1.0 - (1.0 - c) * 0.4 };
        let from = crate::flight::Air::LIGHT.from;
        let mut w = Weather {
            climate,
            kind: Kind::Clear,
            seconds: 0,
            until: u32::MAX,
            heavy: 1.0,
            cloud: 0.0,
            rain: 0.0,
            snow: 0.0,
            storm: 0.0,
            strike: Strike::default(),
            wet: 0.0,
            depth: 0.0,
            wet_grid: [[0.0; GRID]; GRID],
            depth_grid: [[0.0; GRID]; GRID],
            land: Land::FLAT,
            now: Spell::default(),
            before: Spell::default(),
            front: CROSS,
            way: (0.0, 1.0),
            span: (0.0, MAP),
            wind: crate::flight::Air::LIGHT.strength,
            from,
            from_goal: from,
            cold,
            rng,
        };
        match climate {
            Climate::Clear => {}
            Climate::Fixed(kind) => w.arrive(kind),
            Climate::Changing => {
                let r = w.rng.unit();
                let kind = if r < 0.5 {
                    Kind::Clear
                } else if r < 0.8 {
                    Kind::Overcast
                } else {
                    w.falling()
                };
                w.spell(kind);
                w.arrive(kind);
            }
        }
        w
    }

    /// Rain or snow, by how cold this war is; some rain is a thunderstorm.
    fn falling(&mut self) -> Kind {
        if self.rng.unit() < self.cold {
            Kind::Snow
        } else if self.rng.unit() < 0.4 {
            Kind::Storm
        } else {
            Kind::Rain
        }
    }

    /// The island's climate (a war's weather has its map's; alone, it has none).
    pub fn set_land(&mut self, land: Land) {
        self.land = land;
        self.settle();
    }

    /// Snow `depth` deep everywhere (a war begun in the snow).
    pub fn set_depth(&mut self, depth: f32) {
        self.depth_grid = [[depth.clamp(0.0, 1.0); GRID]; GRID];
        self.settle();
    }

    /// The weather turns to `kind` now: its front sets out across the island (a war in weather only; for
    /// the tests, and a war set up by hand).
    pub fn turn_to(&mut self, kind: Kind) {
        if self.climate != Climate::Clear {
            self.spell(kind);
        }
    }

    /// Begins a spell of `kind`: how long, how heavy, where the wind will come from; its front sets out
    /// from the side the wind will blow from.
    fn spell(&mut self, kind: Kind) {
        self.before = self.now;
        let minutes = match kind {
            Kind::Clear => 5 + self.rng.below(8),
            Kind::Overcast => 3 + self.rng.below(6),
            Kind::Rain | Kind::Snow => 4 + self.rng.below(7),
            Kind::Storm => 4 + self.rng.below(5),
        };
        self.kind = kind;
        self.until = self.seconds + minutes * 60;
        self.heavy = 0.5 + 0.5 * self.rng.unit();
        self.from_goal = (self.rng.unit() * 2.0 - 1.0) * core::f32::consts::PI;
        self.now = self.goal().0;
        // (The wind blows from `from`, so the front goes the other way.)
        let (du, dv) = fmath::step(self.from_goal, -1.0);
        self.way = (du, dv);
        self.span = (du.min(0.0) * MAP + dv.min(0.0) * MAP, du.max(0.0) * MAP + dv.max(0.0) * MAP);
        self.front = 0.0;
    }

    /// The sky at once what `kind`'s is, everywhere (a war's first weather; the ground as wet as its rain,
    /// no snow lying yet).
    fn arrive(&mut self, kind: Kind) {
        self.kind = kind;
        let (now, wind) = self.goal();
        (self.now, self.before, self.front) = (now, now, CROSS);
        (self.wind, self.from) = (wind, self.from_goal);
        for j in 0..GRID {
            for i in 0..GRID {
                self.wet_grid[j][i] = self.cell(i, j).rain;
            }
        }
        self.settle();
    }

    /// What this spell's sky is, and its wind.
    fn goal(&self) -> (Spell, f32) {
        let sky = |cloud, fall, storm, line| Spell { cloud, fall, storm, line };
        match self.kind {
            Kind::Clear => (sky(0.0, 0.0, 0.0, FROST), 0.25),
            Kind::Overcast => (sky(1.0, 0.0, 0.0, FROST), 0.35),
            Kind::Rain => (sky(1.0, self.heavy, 0.0, FROST), 0.4 + 0.3 * self.heavy),
            Kind::Snow => (sky(1.0, self.heavy, 0.0, -1.0), 0.3 + 0.2 * self.heavy),
            Kind::Storm => (sky(1.0, 1.0, 1.0, FROST), 0.9),
        }
    }

    /// How far the front is past (u, v): 0 not there yet (the old sky), 1 gone by (the new).
    fn passed(&self, u: f32, v: f32) -> f32 {
        self.passed_when(self.front, u, v)
    }

    /// The same when the front has been `front` seconds on its way.
    fn passed_when(&self, front: f32, u: f32, v: f32) -> f32 {
        if front >= CROSS {
            return 1.0;
        }
        let edge = self.span.0 + (self.span.1 - self.span.0 + EDGE) * (front / CROSS);
        ((edge - (u * self.way.0 + v * self.way.1)) / EDGE).clamp(0.0, 1.0)
    }

    /// The sky over (u, v) in `seconds`, as far as anyone can tell: the front under way run on. Exact
    /// while this spell lasts; what comes after it nobody knows, and the spell is taken to go on.
    pub fn forecast(&self, u: f32, v: f32, seconds: u32) -> Local {
        let b = self.passed_when((self.front + seconds as f32).min(CROSS), u, v);
        self.sky(b, sample(&self.land.cold, u, v), sample(&self.land.damp, u, v))
    }

    /// The front under way: the weather it brings and where it comes from (as the wind's `from`). None
    /// once it has crossed the island.
    pub fn coming(&self) -> Option<(Kind, f32)> {
        (self.climate != Climate::Clear && self.front < CROSS).then_some((self.kind, self.from_goal))
    }

    /// Seconds until the front under way is over (u, v) (its sky half come). None with no front, or
    /// where it has passed.
    pub fn eta(&self, u: f32, v: f32) -> Option<u32> {
        self.coming()?;
        let at = (u * self.way.0 + v * self.way.1 + 0.5 * EDGE - self.span.0) / (self.span.1 - self.span.0 + EDGE) * CROSS;
        (at > self.front).then(|| (at - self.front) as u32)
    }

    /// The sky where the front is `b` past, the place `cold` and `damp` (of `Land`).
    fn sky(&self, b: f32, cold: f32, damp: f32) -> Local {
        let (old, new) = (self.before, self.now);
        // What falls comes with the second half of the front's edge and goes with the first: it falls
        // from cloud.
        let late = |a: f32, z: f32| a + (z - a) * if z > a { (2.0 * b - 1.0).max(0.0) } else { (2.0 * b).min(1.0) };
        let fall = (late(old.fall, new.fall) * (0.7 + 0.6 * damp)).min(1.0);
        let line = if b > 0.5 { new.line } else { old.line };
        let snows = cold + (self.cold - 0.5) * 0.6 > line;
        Local { cloud: old.cloud + (new.cloud - old.cloud) * b, rain: if snows { 0.0 } else { fall }, snow: if snows { fall } else { 0.0 }, storm: late(old.storm, new.storm) }
    }

    /// The sky over the middle of grid cell (i, j).
    fn cell(&self, i: usize, j: usize) -> Local {
        let (u, v) = ((i as f32 + 0.5) * (MAP / GRID as f32), (j as f32 + 0.5) * (MAP / GRID as f32));
        self.sky(self.passed(u, v), self.land.cold[j][i], self.land.damp[j][i])
    }

    /// The sky over (u, v).
    pub fn at(&self, u: f32, v: f32) -> Local {
        self.sky(self.passed(u, v), sample(&self.land.cold, u, v), sample(&self.land.damp, u, v))
    }

    /// How wet the ground is at (u, v), and how deep the snow.
    pub fn ground_at(&self, u: f32, v: f32) -> (f32, f32) {
        (sample(&self.wet_grid, u, v), sample(&self.depth_grid, u, v))
    }

    /// The island's sky (the middle's) and its means, from the grids.
    fn settle(&mut self) {
        let mid = self.at(MAP / 2.0, MAP / 2.0);
        (self.cloud, self.rain, self.snow, self.storm) = (mid.cloud, mid.rain, mid.snow, mid.storm);
        let mean = |g: &Grid| g.iter().flatten().sum::<f32>() / (GRID * GRID) as f32;
        (self.wet, self.depth) = (mean(&self.wet_grid), mean(&self.depth_grid));
    }

    /// A second passes.
    pub fn step(&mut self) {
        if self.climate == Climate::Clear {
            return;
        }
        self.seconds += 1;
        if self.climate == Climate::Changing && self.seconds >= self.until {
            let r = self.rng.unit();
            let next = match self.kind {
                Kind::Clear => Kind::Overcast,
                Kind::Overcast if r < 0.35 => Kind::Clear,
                Kind::Overcast => self.falling(),
                Kind::Rain | Kind::Snow if r < 0.3 => self.kind,
                // Rain may build into a storm.
                Kind::Rain if r < 0.45 => Kind::Storm,
                Kind::Rain | Kind::Snow => Kind::Overcast,
                // A storm blows itself out into rain, or passes.
                Kind::Storm if r < 0.6 => Kind::Rain,
                Kind::Storm => Kind::Overcast,
            };
            self.spell(next);
        }
        self.front = (self.front + 1.0).min(CROSS);
        // Lightning: where the storm is at its height (a strike drawn for a place with none is none).
        if self.now.storm.max(self.before.storm) > 0.0 {
            let (r, u, v) = (self.rng.unit(), self.rng.unit() * MAP, self.rng.unit() * MAP);
            if r < STRIKE && self.at(u, v).storm > 0.8 {
                self.strike = Strike { count: self.strike.count + 1, u, v, at: self.seconds };
            }
        }
        // The ground, cell by cell: rain wets it and it dries; snow lies and melts (slower where it is
        // cold, faster in rain).
        for j in 0..GRID {
            for i in 0..GRID {
                let sky = self.cell(i, j);
                let wet = self.wet_grid[j][i];
                self.wet_grid[j][i] = if sky.rain > 0.0 { (wet + sky.rain * WET).min(1.0) } else { (wet - DRY).max(0.0) };
                let melt = (MELT_CLOUD + (MELT_CLEAR - MELT_CLOUD) * (1.0 - sky.cloud) + MELT_RAIN * sky.rain) * (1.0 - 0.6 * self.land.cold[j][i]);
                let depth = self.depth_grid[j][i];
                self.depth_grid[j][i] = if sky.snow > 0.0 { (depth + sky.snow * LIE).min(1.0) } else { (depth - melt).max(0.0) };
            }
        }
        self.settle();
        let wind = self.goal().1;
        self.wind = toward(self.wind, wind, WIND);
        let off = fmath::wrap(self.from_goal - self.from);
        self.from = fmath::wrap(self.from + off.clamp(-VEER, VEER));
    }

    /// How slippery the going is at (u, v), 0 (dry) to 1.
    pub fn slip(&self, u: f32, v: f32) -> f32 {
        let (wet, depth) = self.ground_at(u, v);
        wet.max(depth)
    }

    /// The share of its speed something moving as `mv` keeps at (u, v), on a road or off it: wheels lose
    /// most (wet roads, mud off them, snow anywhere), tracks and boots little, boats nothing.
    pub fn grip(&self, mv: Move, road: bool, u: f32, v: f32) -> f32 {
        if self.climate == Climate::Clear {
            return 1.0;
        }
        let (wet_here, depth_here) = self.ground_at(u, v);
        let (wet, snow) = match (mv, road) {
            (Move::Boat, _) => (0.0, 0.0),
            (Move::Wheeled, true) => (0.15, 0.40),
            (Move::Wheeled, false) => (0.30, 0.50),
            (Move::Tracked, true) => (0.05, 0.20),
            (Move::Tracked, false) => (0.10, 0.20),
        };
        (1.0 - wet * wet_here - snow * depth_here).max(0.35)
    }

    /// The share of its turn rate it keeps at (u, v) (wheels slide on a slippery road).
    pub fn turn(&self, mv: Move, u: f32, v: f32) -> f32 {
        match mv {
            Move::Wheeled if self.climate != Climate::Clear => 1.0 - 0.2 * self.slip(u, v),
            _ => 1.0,
        }
    }

    /// The share of its sight anyone at (u, v) keeps through what is falling there.
    pub fn sight(&self, u: f32, v: f32) -> f32 {
        if self.climate == Climate::Clear {
            return 1.0;
        }
        let s = self.at(u, v);
        1.0 - 0.25 * s.rain - 0.40 * s.snow - 0.10 * s.storm
    }

    /// The share of its chance to hit a shot from (u, v) keeps.
    pub fn aim(&self, u: f32, v: f32) -> f32 {
        if self.climate == Climate::Clear {
            return 1.0;
        }
        let s = self.at(u, v);
        1.0 - 0.15 * s.rain - 0.25 * s.snow - 0.05 * s.storm
    }

    /// How much wider shots at the helicopter scatter, fired from (u, v).
    pub fn scatter(&self, u: f32, v: f32) -> f32 {
        if self.climate == Climate::Clear {
            return 1.0;
        }
        let s = self.at(u, v);
        1.0 + 0.5 * s.rain.max(s.snow)
    }

    /// Whether the cloud over (u, v) hides something `h` texels over the sea from the ground there.
    pub fn hides(&self, u: f32, v: f32, h: f32) -> bool {
        self.climate != Climate::Clear && h > CLOUD_BASE && self.at(u, v).cloud > HIDES
    }

    /// The air the helicopter flies in (None in a war without weather: the game's own air stays).
    pub fn air(&self) -> Option<crate::flight::Air> {
        (self.climate != Climate::Clear).then_some(crate::flight::Air { strength: self.wind, from: self.from, storm: self.storm })
    }

    /// The air over (u, v): the wind of the sky there (a front brings its wind with it) and how much of
    /// a storm stands over the place.
    pub fn air_at(&self, u: f32, v: f32) -> Option<crate::flight::Air> {
        (self.climate != Climate::Clear).then(|| {
            let s = self.at(u, v);
            crate::flight::Air { strength: blow(s), from: self.from, storm: s.storm }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(w: &mut Weather, seconds: u32) {
        for _ in 0..seconds {
            w.step();
        }
    }

    /// A war without weather: nothing changes and every factor is exactly one (so the war is as it was).
    #[test]
    fn clear_changes_nothing() {
        let mut w = Weather::new(1983, Climate::Clear);
        let was = w;
        run(&mut w, 5400);
        assert_eq!(w, was);
        for mv in [Move::Wheeled, Move::Tracked, Move::Boat] {
            assert_eq!(w.grip(mv, true, 300.0, 900.0).to_bits(), 1.0f32.to_bits());
            assert_eq!(w.grip(mv, false, 300.0, 900.0).to_bits(), 1.0f32.to_bits());
            assert_eq!(w.turn(mv, 300.0, 900.0).to_bits(), 1.0f32.to_bits());
        }
        for x in [w.sight(300.0, 900.0), w.aim(300.0, 900.0), w.scatter(300.0, 900.0)] {
            assert_eq!(x.to_bits(), 1.0f32.to_bits());
        }
        assert_eq!(w.air(), None);
        assert_eq!(w.air_at(300.0, 900.0), None);
    }

    /// The forecast is what comes, while the spell lasts; a front is due where it is going later than
    /// where it comes from, and is there when it was due.
    #[test]
    fn the_forecast_is_what_comes() {
        let mut w = Weather::new(1, Climate::Fixed(Kind::Clear));
        assert_eq!((w.coming(), w.eta(900.0, 900.0)), (None, None));
        w.climate = Climate::Changing;
        w.spell(Kind::Storm);
        w.until = u32::MAX;
        assert_eq!(w.coming().map(|c| c.0), Some(Kind::Storm));
        let mid = MAP / 2.0;
        let (first, last) = ((mid - w.way.0 * 700.0, mid - w.way.1 * 700.0), (mid + w.way.0 * 700.0, mid + w.way.1 * 700.0));
        let (soon, late) = (w.eta(first.0, first.1).unwrap(), w.eta(last.0, last.1).unwrap());
        assert!(soon > 5 && soon + 40 < late && late < CROSS as u32, "{soon} {late}");
        for (seconds, at) in [(10, first), (40, last), (80, first), (200, last)] {
            let mut then = w;
            run(&mut then, seconds);
            assert_eq!(w.forecast(at.0, at.1, seconds), then.at(at.0, at.1), "{seconds} s on");
        }
        run(&mut w, soon);
        let cloud = w.at(first.0, first.1).cloud;
        assert!((cloud - 0.5).abs() < 0.02, "half come when due: {cloud}");
        assert_eq!(w.forecast(first.0, first.1, 0), w.at(first.0, first.1));
        run(&mut w, CROSS as u32);
        assert_eq!((w.coming(), w.eta(last.0, last.1)), (None, None));
    }

    /// Cloud hides what is over its base, and only cloud.
    #[test]
    fn cloud_hides_what_is_over_it() {
        let w = Weather::new(1, Climate::Fixed(Kind::Overcast));
        assert!(w.hides(500.0, 500.0, CLOUD_BASE + 5.0) && !w.hides(500.0, 500.0, CLOUD_BASE - 5.0));
        assert!(!Weather::new(1, Climate::Fixed(Kind::Clear)).hides(500.0, 500.0, 200.0));
        assert!(!Weather::new(1, Climate::Clear).hides(500.0, 500.0, 200.0));
    }

    /// The air is the place's: a storm's front brings its wind and its cell with it, and behind it the
    /// air is the storm's everywhere.
    #[test]
    fn a_storm_is_a_place() {
        let mut w = Weather::new(1, Climate::Fixed(Kind::Clear));
        w.climate = Climate::Changing;
        w.spell(Kind::Storm);
        w.until = u32::MAX;
        let mid = MAP / 2.0;
        let (first, last) = ((mid - w.way.0 * 900.0, mid - w.way.1 * 900.0), (mid + w.way.0 * 900.0, mid + w.way.1 * 900.0));
        let mut split = 0;
        for _ in 0..(CROSS as u32) {
            w.step();
            let (a, b) = (w.air_at(first.0, first.1).unwrap(), w.air_at(last.0, last.1).unwrap());
            assert!(a.storm >= b.storm && a.strength >= b.strength, "{a:?} {b:?}");
            split += (a.storm > 0.8 && b.storm == 0.0 && b.strength < 0.4) as u32;
        }
        assert!(split > 20, "a storm on one side only for {split} s");
        let (a, b) = (w.air_at(first.0, first.1).unwrap(), w.air_at(last.0, last.1).unwrap());
        assert!(a.storm == 1.0 && b.storm == 1.0 && a.strength > 0.85 && b.strength > 0.85, "{a:?} {b:?}");
    }

    /// The same seed is the same weather; another seed is not.
    #[test]
    fn the_seed_is_the_weather() {
        let (mut a, mut b, mut c) = (Weather::new(7, Climate::Changing), Weather::new(7, Climate::Changing), Weather::new(8, Climate::Changing));
        let mut differs = false;
        for _ in 0..5400 {
            a.step();
            b.step();
            c.step();
            assert_eq!(a, b);
            differs |= a.kind != c.kind;
        }
        assert!(differs);
    }

    /// Over many wars every kind of weather comes, and everything stays in its range.
    #[test]
    fn every_kind_comes() {
        let mut seen = [0u32; 5];
        let mut strikes = 0;
        for seed in 0..40 {
            let mut w = Weather::new(seed, Climate::Changing);
            for _ in 0..5400 {
                w.step();
                seen[w.kind as usize] += 1;
                for x in [w.cloud, w.rain, w.snow, w.storm, w.wet, w.depth, w.wind] {
                    assert!((0.0..=1.0).contains(&x), "{x}");
                }
                assert!(w.rain == 0.0 || w.snow == 0.0, "rain and snow together: {:?}", w.kind);
                assert!(w.sight(500.0, 1500.0) >= 0.6 && w.aim(500.0, 1500.0) >= 0.75);
                // Lightning only where it storms, somewhere on the island.
                assert!(w.strike.at != w.seconds || w.at(w.strike.u, w.strike.v).storm > 0.8, "{:?}", w.strike);
                assert!((0.0..=MAP).contains(&w.strike.u) && (0.0..=MAP).contains(&w.strike.v));
            }
            strikes += w.strike.count;
        }
        assert!(strikes > 100, "lightning in 40 wars: {strikes}");
        let all: u32 = seen.iter().sum();
        for (k, n) in seen.iter().enumerate() {
            assert!(*n * 50 > all, "kind {k} is rare: {seen:?}");
        }
    }

    /// Snow lies deeper as it falls, and rain washes it away faster than the sun melts it.
    #[test]
    fn snow_lies_and_melts() {
        let mut w = Weather::new(1, Climate::Fixed(Kind::Snow));
        run(&mut w, 240);
        let some = w.depth;
        assert!(some > 0.2 && some < 0.6, "{some}");
        run(&mut w, 600);
        assert_eq!(w.depth, 1.0);
        let (mut sun, mut rain) = (w, w);
        // (Its front gone by at once.)
        sun.spell(Kind::Clear);
        rain.spell(Kind::Rain);
        (sun.front, rain.front) = (CROSS, CROSS);
        run(&mut sun, 300);
        run(&mut rain, 300);
        assert!(sun.depth < 1.0 && sun.depth > 0.6, "{}", sun.depth);
        assert_eq!(rain.depth, 0.0);
    }

    /// Wheels lose more than tracks, and more off the road than on it.
    #[test]
    fn wheels_slip_most() {
        let mut w = Weather::new(1, Climate::Fixed(Kind::Snow));
        run(&mut w, 900);
        let (u, v) = (700.0, 1200.0);
        assert!(w.grip(Move::Wheeled, false, u, v) < w.grip(Move::Wheeled, true, u, v));
        assert!(w.grip(Move::Wheeled, true, u, v) < w.grip(Move::Tracked, true, u, v));
        assert!(w.turn(Move::Wheeled, u, v) < 1.0);
        assert_eq!(w.grip(Move::Boat, false, u, v), 1.0);
        let mut r = Weather::new(1, Climate::Fixed(Kind::Rain));
        run(&mut r, 300);
        assert!(r.grip(Move::Wheeled, false, u, v) < r.grip(Move::Wheeled, true, u, v) && r.grip(Move::Wheeled, true, u, v) < 1.0);
    }

    /// A front crosses the island: for a while it rains on one side and not on the other, and then
    /// everywhere; the ground is wet where it has rained.
    #[test]
    fn a_front_crosses_the_island() {
        let mut w = Weather::new(1, Climate::Fixed(Kind::Clear));
        w.climate = Climate::Changing;
        w.until = u32::MAX;
        w.spell(Kind::Rain);
        w.until = u32::MAX;
        // Where it comes from, and where it goes.
        let mid = MAP / 2.0;
        let (first, last) = ((mid - w.way.0 * 900.0, mid - w.way.1 * 900.0), (mid + w.way.0 * 900.0, mid + w.way.1 * 900.0));
        assert_eq!(w.at(first.0, first.1), Local::default());
        let mut split = 0;
        for _ in 0..(CROSS as u32) {
            w.step();
            let (a, b) = (w.at(first.0, first.1), w.at(last.0, last.1));
            assert!(a.cloud >= b.cloud && a.rain >= b.rain, "{a:?} {b:?}");
            split += (a.rain > 0.3 && b.cloud == 0.0) as u32;
        }
        assert!(split > 20, "raining on one side only for {split} s");
        let (a, b) = (w.at(first.0, first.1), w.at(last.0, last.1));
        assert!(a.cloud == 1.0 && b.cloud == 1.0 && a.rain == b.rain && b.rain >= 0.5, "{a:?} {b:?}");
        assert!(w.ground_at(first.0, first.1).0 > w.ground_at(last.0, last.1).0);
    }

    /// The island's climate: a rain front snows on the high ground (in a war that is not warm), the snow
    /// lies there, and more falls there than on the coast.
    #[test]
    fn it_snows_on_the_mountains() {
        let mut t = Terrain::flat(MAP, 16.0, 1.0, super::super::terrain::class::GRASS);
        // High ground in the north-west quarter.
        for j in 0..40 {
            for i in 0..40 {
                t.set_height(i, j, 60.0);
            }
        }
        let land = Land::of(&t);
        assert!(land.cold[1][1] == 1.0 && land.cold[12][12] < 0.05 && land.damp[1][1] > land.damp[12][12]);
        let mut w = Weather::new(1, Climate::Fixed(Kind::Rain));
        w.cold = 0.5;
        w.set_land(land);
        run(&mut w, 300);
        let (high, low) = (w.at(200.0, 200.0), w.at(1600.0, 1600.0));
        assert!(high.snow > 0.0 && high.rain == 0.0 && low.rain > 0.0 && low.snow == 0.0, "{high:?} {low:?}");
        assert!(high.snow > low.rain, "more falls on the high ground");
        let ((_, snow_high), (wet_low, snow_low)) = (w.ground_at(200.0, 200.0), w.ground_at(1600.0, 1600.0));
        assert!(snow_high > 0.2 && snow_low == 0.0 && wet_low > 0.5, "{snow_high} {snow_low} {wet_low}");
        // A snow spell snows everywhere.
        let mut s = Weather::new(1, Climate::Fixed(Kind::Snow));
        s.set_land(land);
        assert!(s.at(1600.0, 1600.0).snow > 0.0 && s.at(1600.0, 1600.0).rain == 0.0);
    }
}

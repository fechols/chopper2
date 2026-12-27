//! The part of the island that lives through a change of war. All distances here are
//! metres. Only the observations at the boundary use the war's 8 m texels.
use chopper::{port::Game, warsim::War};
#[cfg(not(feature = "std"))]
use chopper_nostd::prelude::*;
use chopper_world::{
    Heightfield, World,
    island::{Class, TEXEL_M},
    math::Vec3 as V,
};
use chopper2_render::{
    effects::Fx,
    life::{Form, Living, Pose},
};

mod battle;
mod conditions;
mod fire;
mod military;
mod scenario;
mod sound;
use conditions::Conditions;
mod community;
mod traffic;
pub mod turbo;
mod wild;

fn xz(x: f32, z: f32) -> V {
    V::new(x, 0., z)
}
fn flat(p: V) -> V {
    xz(p.x, p.z)
}
fn right(v: V) -> V {
    xz(-v.z, v.x)
}
fn unit(v: V) -> V {
    v * (1. / v.length().max(0.001))
}
fn dist2(a: V, b: V) -> f32 {
    let d = flat(a - b);
    d.dot(d)
}
fn dir(angle: f32) -> V {
    let (s, c) = angle.sin_cos();
    xz(c, s)
}
fn class(h: &Heightfield, p: V) -> Class {
    h.class_at((p.x / h.cell_m) as usize, (p.z / h.cell_m) as usize)
}
fn inside(h: &Heightfield, p: V) -> bool {
    let end = h.cells as f32 * h.cell_m - 5.;
    p.x >= 5. && p.z >= 5. && p.x < end && p.z < end
}
struct Dice(u32);
impl Dice {
    fn roll(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / 16777216.
    }
    fn angle(&mut self) -> V {
        dir(self.roll() * core::f32::consts::TAU)
    }
}

/// A sparse linked list per occupied cell. Clearing it costs only the number of
/// occupied cells. Entries are indices into a snapshot taken before steering.
struct Grid {
    heads: Vec<usize>,
    next: Vec<usize>,
    used: Vec<usize>,
}
const SIDE: usize = 256;
const EMPTY: usize = usize::MAX;
impl Grid {
    fn new() -> Self {
        Self { heads: vec![EMPTY; SIDE * SIDE], next: Vec::new(), used: Vec::new() }
    }
    fn cell(p: f32) -> usize {
        ((p / 64.) as usize).min(SIDE - 1)
    }
    fn reset(&mut self, n: usize) {
        for k in self.used.drain(..) {
            self.heads[k] = EMPTY;
        }
        self.next.resize(n, EMPTY);
    }
    fn add(&mut self, i: usize, p: V) {
        let k = Self::cell(p.z) * SIDE + Self::cell(p.x);
        if self.heads[k] == EMPTY {
            self.used.push(k);
        }
        self.next[i] = self.heads[k];
        self.heads[k] = i;
    }
    fn near(&self, p: V, r: f32, mut f: impl FnMut(usize)) {
        for z in Self::cell(p.z - r)..=Self::cell(p.z + r) {
            for x in Self::cell(p.x - r)..=Self::cell(p.x + r) {
                let mut i = self.heads[z * SIDE + x];
                while i != EMPTY {
                    f(i);
                    i = self.next[i];
                }
            }
        }
    }
}

#[cfg(test)]
fn field() -> Heightfield {
    Heightfield {
        cell_m: 8.,
        cells: 256,
        grid: 257,
        height: vec![8.; 257 * 257],
        class: vec![Class::Grass; 256 * 256],
        sun: vec![1.; 257 * 257],
        max_height: 8.,
        detail: false,
    }
}

pub struct Life {
    scene: Option<String>,
    scenario: scenario::Scenario,
    tick: u32,
    wild: wild::Wild,
    traffic: traffic::Traffic,
    env: Conditions,
    pub(crate) military: military::Military,
    density: chopper2_render::life::Density,
}
impl Life {
    pub fn new(world: &World, war: &War) -> Self {
        let density = chopper2_render::life::Density::default();
        let traffic = traffic::Traffic::new(world, war, density);
        let mut env = Conditions::default();
        let wild = wild::Wild::new(&world.heightfield, war.seed(), density, &traffic);
        if density.fire > 0. {
            traffic.firebreaks(&mut env.fires);
            wild.protect_pools(&mut env.fires);
        }
        let mut military = military::Military::new(war);
        military.survey(&world.heightfield, &traffic, war);
        let scenario = scenario::Scenario::new(&world.heightfield, &traffic, &wild);
        Self {
            scene: scenario.name.clone().filter(|s| scenario.anchor.is_some() || military::scene(s)),
            scenario,
            tick: 0,
            wild,
            traffic,
            env,
            density,
            military,
        }
    }

    /// The island starts at the aircraft's clock. No traffic existed before it.
    pub(crate) fn start_at(&mut self, tick: u32) {
        self.tick = tick;
    }

    pub(crate) fn aim_military(&mut self, war: Option<&War>) {
        if let (Some(name), Some(w)) = (self.scene.as_deref(), war)
            && military::scene(name)
        {
            self.military.aim(name, w);
        }
    }

    pub fn advance(&mut self, h: &Heightfield, game: &Game, night: f32, firing: bool, rpm: f32) {
        let Some(war) = &game.war else { return };
        let (x, z, y) = game.agent.pos();
        let pilot = V::new(x, y, z) * TEXEL_M;
        self.env.observe(h, game, pilot, firing, self.density);
        self.military.observe(war);
        if !self.env.remote {
            self.run(h, game.agent.t, pilot, night, war, rpm);
        }
    }

    fn run(&mut self, h: &Heightfield, now: u32, pilot: V, night: f32, war: &War, rpm: f32) {
        while now.saturating_sub(self.tick) >= 6 {
            self.tick += 6;
            let step = self.tick / 6;
            let carrier = chopper::deck::Fleet::get().deck(self.tick);
            let ship = xz(carrier.u, carrier.v) * TEXEL_M;
            #[cfg(feature = "std")]
            let focus = self.scene.as_deref().and_then(|s| self.wild.focus(s)).map(|f| f.0).unwrap_or(pilot);
            #[cfg(not(feature = "std"))]
            let focus = pilot;
            let focus = match self.scene.as_deref() {
                Some("waterhole" | "regrowth") => self.scenario.anchor.unwrap_or(focus),
                _ => focus,
            };
            let (pilot, rpm) =
                self.scenario.step(h, &mut self.env, &war.weather, step, self.density.fire).unwrap_or((pilot, rpm));
            self.env.weather(h, step, war, self.density.fire);
            let wind = fire::sky(&war.weather, pilot, self.env.override_wind).wind;
            self.env.wash(h, pilot, rpm, xz(wind[0], wind[1]), self.density.wash);
            self.wild.weather(step, &war.weather);
            self.wild.step(h, step, pilot, focus, ship, &self.env, &self.traffic);
            self.traffic.step(h, step, night, pilot, &self.env, &self.wild, war);
        }
    }

    pub fn present(&self, h: &Heightfield, now: u32, eye: V, frame: &mut Living, fx: &mut Vec<Fx>) {
        let t = now.saturating_sub(self.tick).min(6) as f32 / 6.;
        frame.poses.clear();
        frame.roads.clear();
        frame.footpaths.clear();
        frame.clearings.clear();
        self.wild.show(h, t, eye, frame);
        self.traffic.show(h, t, eye, frame);
        frame.environment.managed = true;
        frame.environment.wake = self.env.wake;
        self.env.fires.show(h, eye, &mut frame.environment);
        self.env.battle.effects(h, now, eye, fx);
    }
}

#[cfg(feature = "std")]
impl Life {
    pub fn set_scene(
        &mut self,
        name: &str,
        h: &Heightfield,
        war: Option<&War>,
        base: chopper2_render::Camera,
    ) -> Result<(), String> {
        self.scene = Some(name.into());
        self.scenario.venue = self.traffic.locals.focus(name);
        if name == "waterhole" && self.scenario.name.as_deref() != Some("waterhole") {
            self.scenario.anchor = self.wild.spring();
        }
        if matches!(name, "wind" | "canopy") && self.scenario.anchor.is_none() {
            self.scenario.anchor = scenario::near_middle(h, Class::Forest);
        }
        self.aim_military(war);
        self.camera(h, base).ok_or_else(|| format!("no {name} scene at this seed and time"))?;
        Ok(())
    }

    pub fn report(&self) -> String {
        let (closures, detours) = self.traffic.diversions();
        let (villages, routes, cars) = self.traffic.counts();
        let (groups, animals) = self.wild.counts();
        let (people, boats) = self.traffic.locals.counts();
        format!(
            "{villages} villages, {routes} routes, {cars} travellers, arrivals = {}, {animals} animals in {groups} groups, catches = {}, escapes = {}, migrations = {}, stoops = {}, {people} pedestrians, crossings = {}, {boats} fishing boats, landings = {}, ignitions = {}, burning = {}, burnt = {}, closures = {closures}, reroutes = {detours}, boarded = {}, sheltered = {}, returned = {}, {}, {}, {}",
            self.traffic.arrivals,
            self.wild.caught,
            self.wild.escaped,
            self.wild.migrations,
            self.wild.dives,
            self.traffic.locals.crossings,
            self.traffic.locals.landings,
            self.env.fires.ignitions,
            self.env.fires.active(),
            self.env.fires.area,
            self.traffic.locals.boardings,
            self.traffic.locals.sheltered,
            self.traffic.locals.returned,
            self.wild.report(),
            self.traffic.locals.report(),
            self.military.report()
        )
    }
}

impl Life {
    pub fn statistics(&self) -> [u32; 8] {
        let (a, b) = self.traffic.diversions();
        let l = &self.traffic.locals;
        [
            self.env.fires.active() as u32,
            self.env.fires.area,
            a,
            b,
            l.boardings,
            l.sheltered,
            l.returned,
            self.traffic.arrivals,
        ]
    }

    // Capture a real part of this run. The viewpoint only changes the local
    // update radius, never the helicopter's position, targeting or alarms.
    pub(crate) fn camera(&self, h: &Heightfield, base: chopper2_render::Camera) -> Option<chopper2_render::Camera> {
        let scene = self.scene.as_deref()?;
        let mut facing = None;
        let (mut at, back, up) = match scene {
            name if military::scene(name) => {
                let (p, direction, range, height) = self.military.view()?;
                facing = Some(direction);
                (p + V::new(0., 1.55, 0.), range, height)
            }
            #[cfg(feature = "std")]
            "walk" => (self.traffic.locals.walk()? + V::new(0., 0.85, 0.), 12., 4.),
            #[cfg(feature = "std")]
            "fishing" => (self.traffic.locals.fishing()?, 23., 10.),
            #[cfg(feature = "std")]
            "village" => (self.traffic.centre()?, 135., 91.),
            #[cfg(feature = "std")]
            "traffic" => (self.traffic.moving()?, 21., 8.),
            "market" | "school" | "work" => {
                let (p, face) = self.scenario.venue?;
                let (back, up) = if scene == "market" { (17., 7.) } else { (23., 9.) };
                (p - face * 2. + V::new(0., 1.3, 0.), back, up)
            }
            "delivery" => (self.traffic.delivery()?, 19., 8.),
            "commute" => (self.traffic.commute()?, 23., 9.),
            "waterhole" => (self.scenario.anchor?, 39., 20.),
            "regrowth" => (self.scenario.anchor?, 62., 37.),
            "fire" => (self.env.fires.focus().or(self.scenario.anchor)?, 154., 85.),
            "evacuation" => (self.scenario.stop?, 35., 18.),
            "convoy" | "return" => (self.traffic.convoy(scene == "return")?, 28., 11.),
            "wind" => {
                let at = self.scenario.anchor?;
                (at + dir(self.tick as f32 / 600.) * 56., 53., 22.)
            }
            "wash" => (flat(self.env.wake.rings[0].at), 31., 11.),
            "wake" => {
                let (p, d) = self.traffic.locals.wake_view()?;
                facing = Some(d * (-0.84) + right(d) * 0.54);
                (p - d * 14., 42., 24.)
            }
            "canopy" => (self.scenario.anchor?, 655., 179.),
            "plumes" => (self.env.fires.focus().or(self.scenario.anchor)? + V::new(0., 48., 0.), 410., 130.),
            #[cfg(feature = "std")]
            "battle" => (self.env.battle.focus()?, 176., 95.),
            #[cfg(feature = "std")]
            "ridge" | "forest" => {
                let k = if scene == "forest" { Class::Forest } else { Class::Rock };
                let mid = h.cells / 2;
                let i = (0..h.class.len())
                    .step_by(23)
                    .filter(|&i| h.class[i] == k)
                    .min_by_key(|&i| (i % h.cells).abs_diff(mid) + (i / h.cells).abs_diff(mid))?;
                (xz((i % h.cells) as f32, (i / h.cells) as f32) * h.cell_m, 132., 75.)
            }
            #[cfg(feature = "std")]
            _ => self.wild.focus(scene)?,
            #[cfg(not(feature = "std"))]
            _ => return None,
        };
        at.y += h.surface(at.x, at.z);
        let mut eye = if let Some(direction) = facing {
            at + direction * back + V::new(0., up, 0.)
        } else if let Some((_, face)) = self.scenario.venue {
            at + face * back + right(face) * (0.27 * back) + V::new(0., up, 0.)
        } else if scene == "fishing" {
            at + V::new(-back, up, back * 0.35)
        } else {
            at + V::new(back * 0.38, up, back)
        };
        eye.y = eye.y.max(h.surface(eye.x, eye.z) + 6.);
        let d = at - eye;
        Some(chopper2_render::Camera {
            eye,
            yaw: d.x.atan2(-d.z),
            pitch: d.y.atan2(d.x.hypot(d.z)),
            roll: 0.,
            fov: 0.91,
            near: 0.3,
            ..base
        })
    }
}

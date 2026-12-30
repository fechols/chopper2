//! A frame of the world (forked from chopperfpga's `chopper-render`). After the shadow atlas, the
//! cockpit and opaque world fill depth first so the GPU can reject hidden terrain early. The ground
//! shadow, decals, night vision and smoke follow the terrain.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::World;
use chopper_world::math::{Mat4, Vec3};

use crate::camera::Camera;
use crate::clouds::{self, CloudLayer};
use crate::cockpit::{self, CockpitRenderer, Gauges};
use crate::effects::{EffectRenderer, Fx};
use crate::glass::Glass;
use crate::list::{DrawList, Fog};
use crate::objects::{Instance, ObjectRenderer, Own};
use crate::own_shadow::{self, OwnShadow};
use crate::precip::{Bolt, Precip};
use crate::shadow::ShadowMap;
use crate::terrain::TerrainRenderer;
use crate::trails::{Mover, Trails};
use crate::weather::Sky;

/// Haze at the horizon (the clear colour and the fog's).
pub const HAZE: [f32; 4] = [0.66, 0.76, 0.86, 1.0];
/// The casters' polygon offset (slope factor, units) into the world and own rects.
const CAST_OFFSET: (f32, f32) = (1.5, 2.0);

#[derive(Clone, Copy, Debug)]
pub struct Atmosphere {
    pub fog_start: f32,
    pub fog_end: f32,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Self { fog_start: 2500.0, fog_end: 9000.0 }
    }
}

/// What a frame shows besides the world.
#[derive(Clone, Copy, Default)]
pub struct Contents<'a> {
    pub units: &'a [Instance<'a>],
    /// The player's helicopter: not drawn from inside it, but it casts a shadow.
    pub own: Option<&'a Own<'a>>,
    /// With gauges, the cockpit is drawn over the world, showing them.
    pub gauges: Option<&'a Gauges>,
    pub effects: &'a [Fx],
    /// Seconds of play (the clouds' drift).
    pub time: f32,
    /// The helicopter's own eye, when the drawn camera is a head turned inside the cabin: the cockpit
    /// stays where the cabin puts it and is lit and shadowed in the cabin's frame.
    pub cabin: Option<&'a Camera>,
    /// Lightning strikes to show.
    pub bolts: &'a [Bolt],
    /// The units that may leave marks behind them (ruts, wakes: `trails`).
    pub movers: &'a [Mover],
}

/// The rotor's wash, when the helicopter `own` is low: what it blows up from what is under it.
fn wash(own: &Own, world: &World, weather: Option<&crate::weather::Light>, time: f32) -> Option<Fx> {
    use chopper_world::island::Class;
    // (A rotor that is not turning blows nothing up.)
    if !own.blur {
        return None;
    }
    let at = own.to_world.transform_point(Vec3::default());
    let hf = &world.heightfield;
    let ground = hf.ground(at.x, at.z);
    if at.y - ground.max(0.0) > 15.0 {
        return None;
    }
    let class = hf.class_at((at.x / hf.cell_m).max(0.0) as usize, (at.z / hf.cell_m).max(0.0) as usize);
    let made = matches!(class, Class::Road | Class::Pad | Class::PadMark);
    let kind = if ground < 0.0 || class.is_water() {
        crate::effects::kind::WASH_WATER
    } else if weather.is_some_and(|l| l.depth > 0.15 && l.cover(1.0, (crate::weather::snow_key(at.x, ground, at.z, 0.5) + if made { 0.3 } else { 0.0 }).min(1.0)) > 0.5) {
        crate::effects::kind::WASH_SNOW
    } else if weather.is_some_and(|l| l.wet < 0.94) {
        crate::effects::kind::WASH_MIST
    } else if class == Class::Sand {
        crate::effects::kind::WASH_DUST
    } else {
        return None;
    };
    Some(Fx { kind, age: time * 60.0, pos: Vec3::new(at.x, ground.max(0.0), at.z) })
}

pub struct SceneRenderer {
    pub living: crate::life::Living,
    nature: crate::life::Batch,
    pub terrain: TerrainRenderer,
    pub objects: ObjectRenderer,
    pub effects: EffectRenderer,
    pub cockpit: CockpitRenderer,
    pub shadow: ShadowMap,
    pub own_shadow: OwnShadow,
    /// Draw the sun's shadows.
    pub shadows: bool,
    /// The clear sky's fog (the weather's is never further).
    pub atmosphere: Atmosphere,
    /// The weather (`Sky::default()`: none, the world as it was baked).
    pub sky: Sky,
    pub precip: Precip,
    /// The cloud base.
    pub clouds: CloudLayer,
    /// Ruts and wakes.
    pub trails: Trails,
    /// Night vision: wanted on, its lines, and the time it was last stepped to.
    pub night_vision: bool,
    pub wire: crate::wire::Wire,
    wire_time: f32,
    /// The drops on the windscreen (shown on a frame of 960 x 540 unless set to the frame's size:
    /// `Glass::new`), and the time they were last stepped to.
    pub glass: Glass,
    glass_time: f32,
}

impl SceneRenderer {
    /// The renderers for `world`, with a shadow atlas `atlas` texels wide (the backend's must be the
    /// same).
    pub fn new(world: &World, atlas: i32) -> Self {
        let objects = ObjectRenderer::new(&world.models.scenery, &world.models.scenery_far, &world.scenery, &world.heightfield, world.terrain.look);
        let effects = EffectRenderer::new(world.terrain.look, chopper_world::heightfield::SIZE_M);
        Self {
            // A node splits within six of its sides: 4 m cells out to 192 m, 8 m to 384 m, 16 m to
            // 768 m (decided with the user; `CHOPPER_SPLIT` for another, to measure). On the Pi, split 4,
            // 6 and 8 drew 35k, 60k and 90k triangles, the GPU 16.13, 16.29 and 16.56 ms a frame: 8 drops
            // frames.
            living: Default::default(),
            nature: Default::default(),
            terrain: TerrainRenderer::new(split()),
            objects,
            effects,
            cockpit: CockpitRenderer::new(&world.models.cockpit),
            shadow: ShadowMap::new(atlas),
            own_shadow: OwnShadow::default(),
            shadows: true,
            atmosphere: Atmosphere::default(),
            sky: Sky::default(),
            precip: Precip::default(),
            clouds: CloudLayer::default(),
            trails: Trails::default(),
            night_vision: false,
            wire: Default::default(),
            wire_time: f32::NAN,
            glass: Glass::new(960, 540),
            glass_time: f32::NAN,
        }
    }

    /// Everything in `sky`'s colours at once (a still, or weather set suddenly: `draw` otherwise brings
    /// a change on over some frames).
    pub fn settle(&mut self, world: &World) {
        let sky = Sky { flash: 0.0, ..self.sky };
        let light = (!sky.plain()).then(|| sky.light(&world.terrain.look));
        self.terrain.weather(light.as_ref());
        self.objects.light = light;
        self.wire.level = if self.night_vision { 1.0 } else { 0.0 };
        // The windscreen as wet as a quarter of a minute of this weather leaves it.
        self.glass.clear();
        for _ in 0..900 {
            self.glass.step(sky.rain, sky.snow, 0.0);
        }
    }

    /// Draws `world` and `c` from `camera` into `list` (cleared first).
    pub fn draw(&mut self, list: &mut DrawList, world: &World, camera: &Camera, c: &Contents) {
        let (units, own, gauges) = (c.units, c.own, c.gauges);
        let cabin = c.cabin.unwrap_or(camera);
        // The cockpit's frame: the cabin's eye, which a turned head (`Contents::cabin`) looks round in.
        let sun_eye = cabin.view().transform_dir(world.terrain.look.sun);
        let head = c.cabin.map_or(Mat4::IDENTITY, |cab| camera.view() * cab.to_world());
        list.clear();
        // The weather: the sky's colour and the fog's reach, the light everything is lit by (as baked
        // under a plain sky), lightning's flash over the whole frame.
        let look = world.terrain.look;
        let mut sky = self.sky;
        sky.flash = c.bolts.iter().map(|b| b.light_at(camera.eye)).fold(sky.flash, f32::max).min(1.0);
        let light = sky.light(&look);
        let weather = (!Sky { flash: 0.0, ..sky }.plain()).then_some(&light);
        // The air at the eye: over the cloud base the sky is clear and nothing falls, whatever the
        // ground is under; in the cloud the fog closes in.
        self.clouds.step(sky.wind, c.time);
        let under = 1.0 - clouds::above(camera.eye.y);
        let air = Sky { cloud: sky.cloud * under, rain: sky.rain * under, snow: sky.snow * under, storm: sky.storm * under, ..sky };
        let inside = self.clouds.inside(camera.eye, sky.cloud);
        let ceiling = crate::weather::cloud_colour(&sky);
        let haze = air.haze();
        let haze = [0, 1, 2].map(|k| haze[k] + (ceiling[k] * 0.9 - haze[k]) * inside);
        let (fog_start, fog_end) = air.fog(self.atmosphere);
        let (fog_start, fog_end) = (fog_start + (15.0 - fog_start) * inside, fog_end + (160.0 - fog_end) * inside);
        // In the fog that lies in the low ground the eye sees a few hundred metres; over it, far.
        let deep = sky.fog * ((crate::weather::mist_top(sky.fog) - camera.eye.y) / 40.0).clamp(0.0, 1.0);
        let (fog_start, fog_end) = (fog_start + (10.0 - fog_start) * deep, fog_end + (280.0 - fog_end) * deep);
        list.clear = [0, 1, 2].map(|k| (haze[k] * (1.0 + crate::weather::FLASH * sky.flash)).min(1.0));
        list.fog = Some(Fog { colour: haze, start: fog_start, end: fog_end });
        list.flash = sky.flash * (1.0 + 1.5 * sky.night);
        self.terrain.weather(weather);
        self.objects.light = weather.copied();
        // (The clouds' puffs are in the light of the air at the eye: over the layer the clear sky's, of
        // that hour.)
        self.effects.light = air.light(&look);
        self.effects.wind=Vec3::new(sky.wind[0],0.,sky.wind[1]);
        self.living.environment.wind=self.effects.wind;
        self.living.environment.flutter=self.nature.wind_fx();
        self.effects.cloud = crate::weather::cloud_colour(&Sky { cloud: sky.cloud * (1.0 - clouds::above(camera.eye.y)), ..sky });
        // The windscreen, from inside the cockpit: the drops a tick at a time, up to the frame's time.
        if gauges.is_some() {
            let dt = c.time - self.glass_time;
            let ticks = if dt > 0.0 && dt < 0.2 { (dt * 60.0).round() as u32 } else { 0 };
            for _ in 0..ticks {
                self.glass.step(air.rain, air.snow, self.precip.speed);
            }
            self.glass.show(&mut list.glass);
        } else {
            self.glass.clear();
        }
        self.glass_time = c.time;
        crate::probe::lap(1);
        self.nature.prepare(&self.living, world, camera, &light, sky.night,c.time);
        crate::probe::lap(2);
        // Only replace squads which fit in the local geometry budget.
        // Keep all original units for the night-vision overlay.
        let visible;
        let units = if self.nature.squads.is_empty() {
            units
        } else {
            visible = units.iter().copied().filter(|u| {
                !world.models.squad.iter().any(|m| core::ptr::eq(m, u.model))
                    || !self.nature.squads.iter().any(|p| p.x == u.pos.x && p.z == u.pos.z)
            }).collect::<Vec<_>>();
            visible.as_slice()
        };
        self.objects.vegetation(camera.eye,&self.living.environment,c.time);
        crate::probe::lap(3);
        // Under thick cloud the sun casts nothing worth an atlas pass.
        let shadows = self.shadows && light.sun > 0.15;
        self.shadow.own_active = false;
        self.shadow.active = false;
        self.shadow.far_active = false;
        if shadows {
            let sun = world.terrain.look.sun;
            let ground = world.heightfield.surface(camera.eye.x, camera.eye.z);
            self.shadow.fit(camera, sun, ground);
            // The player's helicopter casts into its own sharp rect when its shadow falls near and in
            // view (own_shadow.rs); otherwise into the world's, with everything else.
            let frustum = camera.frustum();
            let sharp = own.and_then(|o| own_shadow::ground(o, sun, &world.heightfield, camera.eye).map(|g| (o, g))).filter(|&(_, (_, g))| {
                let r = Vec3::new(1.0, 1.0, 1.0) * (2.0 * own_shadow::HALF);
                frustum.sees(g - r, g + r)
            });
            let world_rect = self.shadow.world;
            self.shadow.active = self.objects.cast_into(list, &world_rect, CAST_OFFSET, units, if sharp.is_some() { None } else { own }, None);
            self.shadow.active |= self.nature.cast(list, &world_rect, CAST_OFFSET);
            if self.shadow.cascade {
                // The far cascade takes everything in its box (the player too: high up, its shadow may
                // fall past the world box).
                let far_rect = self.shadow.far;
                self.shadow.far_active = self.objects.cast_into(list, &far_rect, CAST_OFFSET, units, own, None);
            }
            if let Some((o, (middle, g))) = sharp {
                self.shadow.fit_own(sun, middle, own_shadow::HALF);
                let own_rect = self.shadow.own;
                // Scenery and units whose shadows can reach the patch (trees are under 20 m).
                self.objects.cast_into(list, &own_rect, CAST_OFFSET, units, Some(o), Some((g, 2.0 * own_shadow::HALF + 20.0)));
                self.shadow.own_active = true;
            }
            if gauges.is_some() {
                self.shadow.fit_cockpit(sun_eye);
                self.cockpit.cast(list, &self.shadow);
                // The helicopter around the cabin (its body without glass, and the rotors at their
                // angle): the roof's, the mast's and the blades' shadows across the panel.
                if let Some(o) = own {
                    let rect = self.shadow.cockpit;
                    self.objects.cast_cabin(list, &rect, cockpit::CAST_OFFSET, cabin.view(), o, &world.models.player_hull);
                }
            }
        }
        crate::probe::lap(4);
        if let Some(g) = gauges {
            // (The panel has its own lamps: it does not go dark with the night.)
            let lamps = crate::weather::Light { ambient: light.ambient.max(0.26), ..light };
            self.cockpit.draw(list, camera, head, sun_eye, shadows.then_some(&self.shadow), g, &lamps);
            self.cockpit.display.draw(list, world, head, camera, g, self.night_vision);
            list.marked(false);
            list.fogged(true);
        }
        list.depth_range(if gauges.is_some() { cockpit::DEPTH } else { 0.0 }, 1.0);
        list.projection(camera.projection());
        list.to_eye(camera.view());
        clouds::stars(list, camera, sky.night * (1.0 - air.cloud) * (1.0 - sky.fog * 0.8 * (1.0 - clouds::above(camera.eye.y))));
        crate::probe::lap(5);
        // Give terrain first claim on the world's geometry budget and select its leaves for night
        // vision. The GPU draws it later, once the other opaque geometry has written depth.
        self.terrain.draw(list, &world.terrain, &world.heightfield, camera, shadows.then_some(&self.shadow));
        crate::probe::lap(6);
        if self.shadow.own_active {
            self.own_shadow.triangles = self.terrain.draw_own(list, &world.terrain, camera, &self.shadow);
        } else {
            self.own_shadow.triangles = 0;
        }
        let frustum = camera.frustum();
        self.objects.draw(list, camera, &frustum, &world.heightfield, units);
        crate::probe::lap(7);
        self.nature.draw(list);
        crate::probe::lap(8);
        // What the units leave behind them and throw up, and the rotor's wash under the helicopter.
        self.trails.update(c.movers, &world.heightfield, weather, &sky, c.time);
        self.trails.draw(list, camera, &frustum, &light, look.sun.y);
        crate::probe::lap(9);
        if !self.living.environment.managed && let Some(wash) = c.own.and_then(|o| wash(o, world, weather, c.time)) {
            self.trails.puffs.push(wash);
        }
        self.effects.draw(list, camera, &frustum, c.effects, &self.trails.puffs, c.time);
        self.effects.island(list,camera,&frustum,&self.living.environment,&world.heightfield,c.time);
        crate::probe::lap(10);
        // Night vision: the sensor's lines over the dark world (red under a helicopter too low).
        let dt = c.time - self.wire_time;
        self.wire_time = c.time;
        self.wire.step(self.night_vision, if dt > 0.0 && dt < 0.2 { dt } else { 0.0 });
        if self.wire.level > 0.0 {
            let low = c.own.is_some_and(|o| {
                use chopper_world::island::Class;
                let (at, hf) = (o.to_world.transform_point(Vec3::default()), &world.heightfield);
                let class = hf.class_at((at.x / hf.cell_m).max(0.0) as usize, (at.z / hf.cell_m).max(0.0) as usize);
                o.blur && at.y - hf.ground(at.x, at.z).max(0.0) < 12.0 && !matches!(class, Class::Pad | Class::PadMark)
            });
            let (objects, eye) = (&mut self.objects, camera.eye);
            self.wire.build(&world.terrain, self.terrain.leaves(), c.units, eye, &frustum, c.time, low, air.rain.max(air.snow), |f| objects.wire(eye, crate::wire::SCENERY, &frustum, f));
            self.wire.draw(list, if gauges.is_some() { cockpit::DEPTH } else { 0.0 });
        }
        // The cloud base: its underside the sky's grey darkened, its top white in the sun over it.
        let dark = Sky { flash: 0.0, ..sky }.haze().map(|h| h * 0.74);
        let moon = 1.0 - 0.8 * sky.night;
        let pale = [0.80 * moon, 0.82 * moon, 0.86 * moon];
        let under_side = [0, 1, 2].map(|k| pale[k] + (dark[k] - pale[k]) * sky.cloud);
        self.clouds.draw(list, camera, &frustum, &sky, under_side, [0.96 * moon, 0.96 * moon, 0.97 * moon], fog_end);
        crate::probe::lap(11);
        self.precip.draw(list, camera, &air, c.bolts, c.time);
        #[cfg(not(feature = "std"))]
        self.effects.draw_smoke(list, camera, self.living.environment.detail.full());
        crate::probe::lap(12);
        list.terrain_last();
        crate::probe::lap(6); // Count draw ordering with terrain preparation.
    }
}

/// How far the terrain is split (`chopper_world::terrain::Lod`): 6, or `CHOPPER_SPLIT`.
fn split() -> f32 {
    #[cfg(feature = "std")]
    if let Some(v) = std::env::var("CHOPPER_SPLIT").ok().and_then(|v| v.parse().ok()) {
        return v;
    }
    // Leave the WebAssembly renderer headroom for a village and a herd.
    if cfg!(feature = "std") { 6.0 } else { 4.0 }
}

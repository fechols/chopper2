//! The 3D cockpit (forked from chopperfpga's `chopper-render`; `assets/blender/build_models.py`'s
//! `cockpit.*`), drawn in the eye's space over the world: the panel, its coaming and the windscreen frame, the gauges' needles, the heading card and the
//! attitude ball moved from the helicopter's state, the caution lamps lit. Lit by the sun from the
//! helicopter's attitude, and shadowed by its own frame and roof (the shadow atlas's cockpit rect).
//!
//! The standby compass on the windscreen's top bar is one mesh in the models; its card is split from it
//! here and turns with the heading too.
//!
//! Moving parts turn about their pivots (the node's origin): needles and the heading card about the
//! node's local y (the panel's normal, after the glTF export's z-up to y-up turn), negative clockwise as
//! the pilot sees it; the attitude ball about its local z (towards the pilot: roll) and x (pitch).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;
use core::f32::consts::PI;

use chopper_world::gltf_models::Part;
use chopper_world::math::{Mat4, Vec3};
use chopper_world::models::index;

use crate::camera::Camera;
use crate::list::{DrawList, Kept, Kind, Lit};
use crate::shadow::ShadowMap;

/// What the instruments show.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Gauges {
    /// Knots.
    pub airspeed: f32,
    /// Feet over the ground.
    pub altitude: f32,
    /// Feet a minute, up positive.
    pub climb: f32,
    /// Engine and rotor speed, 1 = 100%.
    pub engine: f32,
    pub rotor: f32,
    /// Systems, in panel order. Temperatures in degrees C, other values as fractions of rated.
    pub torque: f32,
    pub turbine_temp: f32,
    pub fuel_flow: f32,
    pub oil_pressure: f32,
    pub oil_temp: f32,
    pub transmission_temp: f32,
    pub hydraulic_pressure: f32,
    pub generator_load: f32,
    /// Compass heading, radians (0 north, east positive).
    pub heading: f32,
    /// Radians: nose up and right bank positive.
    pub pitch: f32,
    pub roll: f32,
    /// Brightness, 0..1, in panel order (see LAMP_ON).
    pub lamps: [f32; 7],
    /// Lever travel, 0 down to 1 up. Starter, generator, autopilot, cruise, lock, night vision.
    pub switches: [f32; 6],
}

#[derive(Clone, Copy)]
enum Motion {
    Fixed,
    /// A needle at an angle (radians clockwise from 12 o'clock) from the gauges.
    Needle(fn(&Gauges) -> f32),
    Card,
    Ball,
    Lamp(usize),
    Switch(usize),
}

/// The casters' polygon offset (slope factor, units) into the cockpit's rect.
pub const CAST_OFFSET: (f32, f32) = (2.0, 4.0);

/// The front of the depth range the cockpit takes (the world is drawn behind it): 3,300 of D16's codes
/// (depth is 32-bit float unless `--depth 16`).
pub const DEPTH: f32 = 0.05;

/// The windscreen's sill beside the pod: this far down for each metre ahead of the eye (12 degrees;
/// `SILL` in `build_models.py`). The ground is visible through the chin windows below it.
pub const SILL: f32 = 0.2126;

/// The lamps' lit colours (rotor, low altitude, autopilot, sea, cargo, threat, radio).
const LAMP_ON: [[f32; 3]; 7] = [[1.0, 0.62, 0.1], [1.0, 0.15, 0.1], [0.2, 0.95, 0.3], [1.0, 0.62, 0.1], [1.0, 0.62, 0.1], [1.0, 0.15, 0.1], [0.3, 0.75, 1.0]];

struct Piece {
    transform: Mat4,
    motion: Motion,
    /// The shell casts the cabin's shadows; the shell and the panel receive them (the small moving parts
    /// are lit without).
    casts: bool,
    receives: bool,
    pos: Vec<[f32; 3]>,
    idx: Vec<u16>,
    /// Each face's colour in full sun and its normal, as the GPU lights them (`Kind::Lit`): made once.
    col: Vec<[u8; 4]>,
    nrm: Vec<[u8; 4]>,
    /// Where it is kept on the GPU from frame to frame (its vertices and its indices).
    kept: core::cell::Cell<(Kept, Kept)>,
}

pub struct CockpitRenderer {
    pieces: Vec<Piece>,
    pub display: crate::panel::Display,
    /// Light in the cabin's shade, as a fraction of full sun.
    pub ambient: f32,
    /// The view's near and far planes, metres.
    near: f32,
    far: f32,
}

/// The standby compass (`build_models.py`, `cockpit.detail.compass`), in its node's space (y towards the
/// pilot, the dial in x and z, 12 o'clock at -z): its card is the disc of radius 34 mm half a millimetre
/// proud of the bezel and the ticks a millimetre proud; the lubber line stands 3 mm proud, over them.
fn on_compass_card(t: &[Vec3; 3]) -> bool {
    t.iter().all(|p| (p.x * p.x + p.z * p.z).sqrt() < 0.0345 && p.y > 0.0003 && p.y < 0.0028)
}

/// The card's tick at 12 o'clock (north): a quad 18 to 30 mm up from the middle, 5 mm wide.
fn north_tick(t: &[Vec3; 3]) -> bool {
    t.iter().all(|p| p.x.abs() < 0.004 && p.z < -0.015 && p.y > 0.0008)
}

const COMPASS_NORTH: [f32; 3] = [0.9, 0.16, 0.1];

fn degrees(d: f32) -> f32 {
    d * PI / 180.0
}

/// Close graduations at a hover, enough range for the game's 15,000 ft/min climbs.
fn vsi(climb: f32) -> f32 {
    let f = climb.abs();
    let marks = if f < 500.0 {
        f / 500.0
    } else if f < 2000.0 {
        1.0 + (f - 500.0) / 1500.0
    } else if f < 8000.0 {
        2.0 + (f - 2000.0) / 6000.0
    } else {
        3.0 + ((f - 8000.0) / 12000.0).min(1.0)
    };
    degrees(-90.0 + 42.5 * marks.copysign(climb))
}

fn motion_of(name: &str) -> Motion {
    match name {
        "cockpit.needle.asi" => Motion::Needle(|g| degrees(300.0) * (g.airspeed / 160.0).clamp(0.0, 1.0)),
        "cockpit.needle.alt_long" => Motion::Needle(|g| 2.0 * PI * (g.altitude.max(0.0) / 1000.0).fract()),
        "cockpit.needle.alt_short" => Motion::Needle(|g| 2.0 * PI * (g.altitude.max(0.0) / 10000.0).fract()),
        "cockpit.needle.vsi" => Motion::Needle(|g| vsi(g.climb)),
        "cockpit.needle.rpm_engine" => Motion::Needle(|g| degrees(-135.0) + degrees(270.0) * (g.engine / 1.1).clamp(0.0, 1.0)),
        "cockpit.needle.rpm_rotor" => Motion::Needle(|g| degrees(-135.0) + degrees(270.0) * (g.rotor / 1.1).clamp(0.0, 1.0)),
        "cockpit.switch.starter" => Motion::Switch(0),
        "cockpit.switch.generator" => Motion::Switch(1),
        "cockpit.switch.ap" => Motion::Switch(2),
        "cockpit.switch.cruise" => Motion::Switch(3),
        "cockpit.switch.lock" => Motion::Switch(4),
        "cockpit.switch.nv" => Motion::Switch(5),
        "cockpit.card" | "cockpit.compass.card" => Motion::Card,
        "cockpit.ball" => Motion::Ball,
        "cockpit.lamp.rpm" => Motion::Lamp(0),
        "cockpit.lamp.low_alt" => Motion::Lamp(1),
        "cockpit.lamp.ap" => Motion::Lamp(2),
        "cockpit.lamp.sea" => Motion::Lamp(3),
        "cockpit.lamp.cargo" => Motion::Lamp(4),
        "cockpit.lamp.threat" => Motion::Lamp(5),
        "cockpit.lamp.radio" => Motion::Lamp(6),
        _ => Motion::Fixed,
    }
}

impl CockpitRenderer {
    pub fn new(parts: &HashMap<String, Part>) -> Self {
        let mut names: Vec<&String> = parts.keys().collect();
        names.sort();
        let mut pieces = Vec::new();
        for name in names {
            let part = &parts[name];
            let m = &part.model;
            // The faces of the part that make a piece, with a colour in place of the model's for some.
            let mut piece = |motion: Motion, faces: &[usize], paint: &dyn Fn(usize) -> Option<[f32; 3]>| {
                let tris: Vec<[Vec3; 3]> = faces.iter().map(|&k| m.tris[k]).collect();
                let ix = index(&tris);
                // Each face's colour and normal, as the GPU lights them (`Kind::Lit`): made here, once.
                let mut col = vec![[0, 0, 0, 255]; ix.pos.len()];
                let mut nrm = vec![[128, 255, 128, 255]; ix.pos.len()];
                for (&k, &s) in faces.iter().zip(&ix.slot) {
                    col[s as usize] = Lit::colour(paint(k).unwrap_or(m.albedo[k]), 0.0);
                    nrm[s as usize] = Lit::normal(m.normal(k), 1.0);
                }
                pieces.push(Piece {
                    transform: part.transform,
                    motion,
                    casts: name == "cockpit.shell",
                    receives: name == "cockpit.shell" || name == "cockpit.fixed",
                    col,
                    nrm,
                    idx: ix.idx,
                    pos: ix.pos,
                    kept: Default::default(),
                });
            };
            let all: Vec<usize> = (0..m.tris.len()).collect();
            if name == "cockpit.detail.compass" && !parts.contains_key("cockpit.compass.card") {
                // The standby compass is one mesh in the models: its card (the face and the ticks on it)
                // is taken out here to turn with the heading; the bezel, the lubber line and the bracket
                // stay. The north tick is painted red, so the card's turn can be read.
                let (card, fixed): (Vec<usize>, Vec<usize>) = all.iter().partition(|&&k| on_compass_card(&m.tris[k]));
                piece(Motion::Fixed, &fixed, &|_| None);
                piece(Motion::Card, &card, &|k| north_tick(&m.tris[k]).then_some(COMPASS_NORTH));
            } else {
                piece(motion_of(name), &all, &|_| None);
            }
        }
        // Nothing of the cockpit in view is nearer than 0.4 m; a near plane well out gives D16 (the board's
        // depth) about 2 codes a millimetre at the panel (the layers on it stand 4 mm apart).
        Self {
            pieces,
            display: crate::panel::Display::new(parts.get("cockpit.detail.mfd").map(|p| p.transform)),
            ambient: 0.42,
            near: 0.25,
            far: 3.0,
        }
    }

    /// Where the glare shield's edge (the hood's front, 0.6 m ahead and 3.5 cm under the eye) is on the
    /// screen, as a fraction of its height from the bottom: the HUD's marks stop there. (The world shows
    /// below it too, through the windscreen beside the instrument pod.)
    pub fn view_floor(camera: &Camera) -> f32 {
        let below = -0.035 / 0.60;
        0.5 + 0.5 * below / (camera.fov * 0.5).tan()
    }

    /// Where the windscreen's sill beside the instrument pod is on the screen, as a fraction of its height
    /// from the bottom: the cockpit hides everything under it, so the world is only drawn above it.
    pub fn world_floor(camera: &Camera) -> f32 {
        0.5 - 0.5 * SILL / (camera.fov * 0.5).tan()
    }

    pub fn triangles(&self) -> usize {
        self.pieces.iter().map(|p| p.idx.len() / 3).sum()
    }

    fn placement(p: &Piece, g: &Gauges) -> Mat4 {
        match p.motion {
            // (The export's z-up to y-up turn flips the sense: clockwise as the pilot sees it is negative
            // about the node's y.)
            Motion::Needle(f) => p.transform * Mat4::rotation_y(-f(g)),
            // The eye is about 40 degrees above the panel normal at the switch row.
            Motion::Switch(k) => p.transform * Mat4::rotation_x(degrees(30.0 - 98.0 * g.switches[k])),
            Motion::Card => p.transform * Mat4::rotation_y(g.heading),
            Motion::Ball => p.transform * Mat4::rotation_z(-g.roll) * Mat4::rotation_x(g.pitch),
            Motion::Fixed | Motion::Lamp(_) => p.transform,
        }
    }

    /// Casts the cockpit's shell into the shadow atlas's cockpit rect (fitted first: `fit_cockpit`).
    pub fn cast(&self, list: &mut DrawList, shadow: &ShadowMap) {
        let rect = &shadow.cockpit;
        for p in self.pieces.iter().filter(|p| p.casts) {
            let (mut v, mut i) = p.kept.get();
            list.cast_kept(&mut v, 0, &p.pos, &mut i, &p.idx, rect.light * p.transform, rect.viewport, CAST_OFFSET);
            p.kept.set((v, i));
        }
    }

    /// Draws the cockpit into `list` for `camera`, lit by a sun towards `sun_eye` (the cabin's eye space),
    /// shadowed if `shadow` is given (its cockpit rect cast this frame). `head` turns the cabin's eye space
    /// into the drawn one (the identity unless the head is turned: `Contents::cabin`). Takes the front of
    /// the depth range (the world must be drawn behind `DEPTH`), unfogged, its pixels marked; leaves the
    /// list's projection, depth range, fog and mark as the cockpit's (the caller sets the world's).
    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, head: Mat4, sun_eye: Vec3, shadow: Option<&ShadowMap>, g: &Gauges, light: &crate::weather::Light) {
        // The cabin's own ambient, as much brighter or darker as the sky's is; the sun's share as the sky
        // lets it through.
        let ambient = self.ambient * (light.ambient / light.base);
        let direct = (1.0 - self.ambient) * light.sun;
        list.projection(Mat4::perspective(camera.fov, camera.aspect, self.near, self.far));
        list.depth_range(0.0, DEPTH);
        list.fogged(false);
        list.marked(true);
        // (Where no ground is drawn this frame, the GPU still needs the light's tint.)
        if list.world.is_empty() {
            list.world = crate::weather::world(Some(light), &[], Default::default());
        }
        for p in self.pieces.iter() {
            let m = Self::placement(p, g);
            // The lens of a lamp catches sunlight; its filament shines even in a dark cabin.
            let glow = match p.motion {
                Motion::Lamp(j) => [LAMP_ON[j][0], LAMP_ON[j][1], LAMP_ON[j][2], g.lamps[j].clamp(0.0, 1.0)],
                _ => [0.0; 4],
            };
            list.lit(Lit { glow, ..Lit::placed(&m, sun_eye, 1.0, ambient, direct, false, false) });
            list.to_eye(head * m);
            let (mut v, mut i) = p.kept.get();
            match shadow.filter(|_| p.receives) {
                Some(s) => {
                    list.receive(s.cockpit.receive(m));
                    list.kept(Kind::LitReceiver, &mut v, 0, &p.pos, &p.col, Some(&p.nrm), &mut i, &p.idx);
                }
                None => list.kept(Kind::Lit, &mut v, 0, &p.pos, &p.col, Some(&p.nrm), &mut i, &p.idx),
            }
            p.kept.set((v, i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_left_sill_continues_to_the_door_without_closing_the_chin_window() {
        let lower = chopper_world::gltf_models::parts()["cockpit.detail.lower"].placed([0.0; 3]);
        // A ray from the pilot through a front-facing triangle lies inside all three edge planes.
        let covered = |ray: Vec3| {
            lower.tris.iter().any(|&[a, b, c]| {
                a.cross(b).dot(ray) <= 1e-6 && b.cross(c).dot(ray) <= 1e-6 && c.cross(a).dot(ray) <= 1e-6
            })
        };
        let half_height = 30_f32.to_radians().tan();
        for aspect in [3440.0 / 1440.0, 5120.0 / 1440.0, 4.0] {
            let left = -aspect * half_height;
            assert!(!covered(Vec3::new(left, -SILL + 0.01, -1.0)));
            for y in [-SILL - 0.01, -0.4, -half_height] {
                assert!(covered(Vec3::new(left, y, -1.0)), "gap at aspect {aspect}, height {y}");
            }
        }
        assert!(covered(Vec3::new(-1.0, -0.3, 0.0)), "missing wall when looking left");
        assert!(covered(Vec3::new(-1.3, -1.0, -0.95)), "open footwell below the corner");
        assert!(!covered(Vec3::new(-0.9, -0.55, -1.0)), "blocked chin window");
    }

    #[test]
    fn the_exported_panel_has_every_moving_part_and_keeps_its_pivots() {
        let mut parts = chopper_world::gltf_models::parts();
        parts.retain(|name, _| name.starts_with("cockpit."));
        let panel = CockpitRenderer::new(&parts);
        let cold = Gauges::default();
        let flying = Gauges {
            airspeed: 80.0, altitude: 450.0, climb: 500.0, engine: 1.0, rotor: 0.98,
            torque: 0.62, turbine_temp: 600.0, fuel_flow: 0.7, oil_pressure: 1.0,
            oil_temp: 80.0, transmission_temp: 70.0, hydraulic_pressure: 1.0, generator_load: 0.5,
            heading: 1.0, roll: 0.4, pitch: 0.1, switches: [1.0; 6], lamps: [1.0; 7],
        };
        let (mut needles, mut cards, mut balls) = (0, 0, 0);
        let (mut switches, mut lamps) = ([0; 6], [0; 7]);
        for piece in &panel.pieces {
            match piece.motion {
                Motion::Needle(_) => needles += 1,
                Motion::Card => cards += 1,
                Motion::Ball => balls += 1,
                Motion::Switch(k) => switches[k] += 1,
                Motion::Lamp(k) => { lamps[k] += 1; continue; }
                Motion::Fixed => continue,
            }
            let a = CockpitRenderer::placement(piece, &cold);
            let b = CockpitRenderer::placement(piece, &flying);
            assert_ne!(a, b);
            assert_eq!(a.0[3], b.0[3]);
        }
        assert_eq!((needles, cards, balls), (6, 2, 1));
        assert_eq!(switches, [1; 6]);
        assert_eq!(lamps, [1; 7]);
        // No painted needles left on the static panel.
        assert!(parts.contains_key("cockpit.detail.mfd"));
        let needle = parts["cockpit.needle.asi"].model.albedo[0];
        assert!(!parts["cockpit.fixed"].model.albedo.contains(&needle));
    }

    #[test]
    fn the_vsi_reads_each_graduation_and_stops_at_twenty_thousand() {
        for (i, v) in [0.0, 500.0, 2000.0, 8000.0, 20000.0].into_iter().enumerate() {
            for sign in [-1.0, 1.0] {
                assert_eq!(vsi(sign * v), degrees(-90.0 + sign * i as f32 * 42.5));
            }
        }
        assert_eq!(vsi(30000.0), vsi(20000.0));
        assert!(vsi(15000.0) < vsi(20000.0));
    }

    /// The GPU blends a lamp's lit lens with its own colour by how much it shines (`lit.vert`): each
    /// lamp's draw carries that colour and that level, and no lamp's vertices change.
    #[test]
    fn a_lamp_s_draw_carries_its_colour_and_how_much_it_shines() {
        let mut parts = chopper_world::gltf_models::parts();
        parts.retain(|name, _| name.starts_with("cockpit.lamp."));
        let mut panel = CockpitRenderer::new(&parts);
        let cam = Camera { eye: Vec3::default(), yaw: 0.0, pitch: 0.0, roll: 0.0, fov: 1.0, aspect: 1.6, near: 0.25, far: 3.0 };
        let light = crate::weather::Light { ambient: 0.16, sun: 0.0, ..crate::weather::Light::clear(&chopper_world::Look::default()) };
        let mut list = DrawList::default();
        for level in [0.0, 0.5, 1.0] {
            let g = Gauges { lamps: [level; 7], ..Gauges::default() };
            list.clear();
            panel.draw(&mut list, &cam, Mat4::IDENTITY, Vec3::default(), None, &g, &light);
            let lamps: Vec<usize> = panel.pieces.iter().filter_map(|p| if let Motion::Lamp(k) = p.motion { Some(k) } else { None }).collect();
            assert_eq!((lamps.len(), list.draws.len()), (7, 7));
            for (d, k) in list.draws.iter().zip(lamps) {
                assert_eq!(d.kind, Kind::Lit);
                let lit = list.state(d).lit;
                assert_eq!(lit.glow, [LAMP_ON[k][0], LAMP_ON[k][1], LAMP_ON[k][2], level]);
                // (The dark cabin's light, with no sun.)
                assert!(lit.light[0] > 0.0 && lit.light[1] == 0.0);
            }
        }
        // Nothing was put on the GPU again after the first frame.
        assert!(list.keep.spans.len() <= 4 * 7);
    }
}

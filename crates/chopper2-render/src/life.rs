//! Island life in a few flat-shaded batches. A pose is a snapshot in metres.
//! The renderer holds no animal or journey state and can miss frames safely.
use crate::{
    Camera, DrawList,
    list::{Kept, Kind, Lit},
    shadow::Rect,
    weather::{Light, hash},
};
use Form::*;
#[path = "canopy.rs"]
mod canopy;
#[path = "field.rs"]
mod field;
#[cfg(not(feature = "std"))]
use chopper_nostd::prelude::*;
use chopper_world::{Heightfield, World, island::Class, island_models::library, math::Vec3 as V};
pub use field::{Field, Freight};

/// Per-category percentages at startup. Zeus has no process environment,
/// so its overrides are read when building the cartridge.
#[derive(Clone, Copy)]
pub struct Density {
    pub trees: f32,
    pub rocks: f32,
    pub clutter: f32,
    pub wildlife: f32,
    pub traffic: f32,
    pub livestock: f32,
    pub pedestrians: f32,
    pub boats: f32,
    pub wind_fx: f32,
    pub wash: f32,
    pub fire: f32,
    pub evacuations: f32,
}
impl Default for Density {
    fn default() -> Self {
        macro_rules! fraction {
            ($name:literal) => {{
                #[cfg(feature = "std")]
                let value = std::env::var($name).ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(100);
                #[cfg(not(feature = "std"))]
                let value = option_env!($name).and_then(|s| s.parse::<u32>().ok()).unwrap_or(100);
                value.min(100) as f32 * 0.01
            }};
        }
        Self {
            trees: fraction!("CHOPPER_TREES"),
            rocks: fraction!("CHOPPER_BOULDERS"),
            clutter: fraction!("CHOPPER_CLUTTER"),
            wildlife: fraction!("CHOPPER_WILDLIFE"),
            traffic: fraction!("CHOPPER_TRAFFIC"),
            livestock: fraction!("CHOPPER_LIVESTOCK"),
            pedestrians: fraction!("CHOPPER_PEDESTRIANS"),
            boats: fraction!("CHOPPER_BOATS"),
            wind_fx: fraction!("CHOPPER_WIND_FX"),
            wash: fraction!("CHOPPER_WASH"),
            fire: fraction!("CHOPPER_FIRE"),
            evacuations: fraction!("CHOPPER_EVACUATIONS"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Form {
    Military(Field),
    Antelope,
    Bison,
    Wolf,
    Rabbit,
    Cow,
    Hawk,
    Bird,
    Gull,
    Fish,
    Dolphin,
    Whale,
    House,
    Barn,
    Market,
    School,
    Car,
    Pickup,
    Van,
    Bus,
    Stop,
    Tractor,
    Bike,
    Walker,
    Pupil,
    Shopper,
    Trawler,
    Pine,
    Spruce,
    Aspen,
    Oak,
    Stone,
    Shrub,
    Log,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pose {
    pub form: Form,
    pub p: V,
    pub dir: V,
    pub phase: f32,
    pub action: f32,
    pub variant: u32,
    pub passengers: u8,
    /// Produce and fish for civilian trips, supplies and ammo for military stores.
    pub stock: [u8; 2],
}
impl Pose {
    pub fn new(form: Form, p: V, dir: V, variant: u32) -> Self {
        Self { form, p, dir, variant, phase: 0., action: 0., passengers: 0, stock: [0, 0] }
    }
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Footpath {
    pub ends: [V; 2],
    pub crossing: bool,
}

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Living {
    pub environment: crate::environment::Environment,
    pub poses: Vec<Pose>,
    pub roads: Vec<[V; 2]>,
    pub footpaths: Vec<Footpath>,
    /// Fixed village and camp footprints, as (centre, radius in metres).
    pub clearings: Vec<(V, f32)>,
}

type Colour = [f32; 3];
const UP: V = V::new(0., 1., 0.);
const DARK: Colour = [0.12, 0.105, 0.09];
const WHITE: Colour = [0.94, 0.89, 0.77];
const GLASS: Colour = [0.18, 0.30, 0.35];
const PAINT: [Colour; 8] = [
    [0.9, 0.81, 0.66],
    [0.8, 0.15, 0.08],
    [0.18, 0.42, 0.68],
    [0.34, 0.58, 0.4],
    [0.89, 0.63, 0.18],
    [0.52, 0.55, 0.57],
    [0.4, 0.16, 0.12],
    [0.88, 0.92, 0.95],
];

/// What the GPU lights a face from (`Kind::Lit`): its colour in full sun, and its normal with its share
/// of the sun. Nothing here is lit on the CPU.
type Paint = ([u8; 4], [u8; 4]);

/// A face lying in the open, `sunlit` of the sun reaching it (level ground's light).
fn open(albedo: Colour, sunlit: f32) -> Paint {
    (Lit::colour(albedo, 0.), Lit::normal(UP, sunlit))
}

/// A face that shines by itself (a lamp): no normal tells the GPU so (`lit.vert`).
const LAMP: Paint = ([255, 239, 158, 255], [128, 128, 128, 255]);

#[derive(Default)]
struct Faces {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    nrm: Vec<[u8; 4]>,
}
impl Faces {
    fn clear(&mut self) {
        self.pos.clear();
        self.col.clear();
        self.nrm.clear();
    }
    fn add(&mut self, pts: [V; 3], paint: Paint) {
        self.pos.extend(pts.map(<[f32; 3]>::from));
        self.col.extend([paint.0; 3]);
        self.nrm.extend([paint.1; 3]);
    }
}

/// A body that stood as it stands for two frames or more: its faces, kept on the GPU until it moves
/// or changes (`Batch::held`), so it is built once and not again.
struct Held {
    faces: Faces,
    kept: core::cell::Cell<Kept>,
    /// The frame it was last shown in.
    used: u32,
}

/// Hands `f` each stretch of `runs` (each a first vertex and how many) that lies together: bodies kept
/// one after another on the GPU are one draw.
fn merge(runs: &mut [(u32, u32)], mut f: impl FnMut(u32, u32)) {
    runs.sort_unstable();
    let mut now: Option<(u32, u32)> = None;
    for &(at, n) in runs.iter() {
        now = match now {
            Some((first, count)) if first + count == at => Some((first, count + n)),
            Some((first, count)) => {
                f(first, count);
                Some((at, n))
            }
            None => Some((at, n)),
        };
    }
    if let Some((first, count)) = now {
        f(first, count);
    }
}

/// What a body is built from, as one number: its pose, which of the distances that change its shape
/// it is within, the night's lamps and its share of the sun. The same number is the same faces.
fn key_of(a: &Pose, d2: f32, night: f32, shade: f32) -> u64 {
    struct Fnv(u64);
    impl core::fmt::Write for Fnv {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for b in s.bytes() {
                self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
            Ok(())
        }
    }
    use core::fmt::Write;
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    let _ = write!(h, "{:?}", a.form);
    // (Every distance a body's shape changes at: the `near` of each form, a squad's and a field's.)
    let ring = [94.0f32, 100., 112., 114., 120., 195., 225., 260., 310., 340., 365.].iter().filter(|&&r| d2 < r * r).count() as u32;
    let lamps = (night > 0.18) as u32 + (night > 0.3) as u32 + (night > 0.4) as u32;
    for w in [
        a.p.x.to_bits(), a.p.y.to_bits(), a.p.z.to_bits(), a.dir.x.to_bits(), a.dir.y.to_bits(), a.dir.z.to_bits(),
        a.phase.to_bits(), a.action.to_bits(), a.variant, a.passengers as u32, a.stock[0] as u32 | (a.stock[1] as u32) << 8,
        ring, lamps, shade.to_bits(),
    ] {
        for b in w.to_le_bytes() {
            h.0 = (h.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    h.0
}

#[derive(Default)]
pub(super) struct Batch {
    density: Density,
    faces: Faces,
    roads: Faces,
    shadow: Vec<[f32; 3]>,
    indices: Vec<u16>,
    cells: crate::compat::HashMap<(i32, i32), Patch>,
    // Heights are immutable even as a fire spreads or the grass regrows.
    burn_heights: crate::compat::HashMap<(i32, i32), Vec<f32>>,
    visible: Vec<(f32, Pose)>,
    crowns: Vec<(f32, Pose)>,
    pub(super) squads: Vec<V>,
    /// Bodies that keep still, by what they are built from (`key_of`), and this frame's: each one's
    /// number and whether it casts. `seen` is the numbers of the frame before, in order.
    held: crate::compat::HashMap<u64, Held>,
    shown: Vec<(u64, bool)>,
    seen: Vec<u64>,
    keys: Vec<u64>,
    /// Scratch: where this frame's still bodies lie on the GPU.
    runs: Vec<(u32, u32)>,
    /// The far patches in view (each one's distance, squared, and which), and those whose crowns are
    /// shown with how many of their vertices.
    far: Vec<(f32, (i32, i32))>,
    far_shown: Vec<((i32, i32), u32)>,
    frame: u32,
    /// What the GPU lights this frame's faces by.
    lit: Lit,
}
fn v(x: f32, y: f32, z: f32) -> V {
    V::new(x, y, z)
}

// Light each triangle once. Coordinates are local, +z forward, +y up.
struct Body<'a> {
    at: V,
    x: V,
    y: V,
    z: V,
    shade: f32,
    out: &'a mut Faces,
    shadow: Option<&'a mut Vec<[f32; 3]>>,
}
impl Body<'_> {
    fn pos(&self, p: V) -> V {
        self.at + self.x * p.x + self.y * p.y + self.z * p.z
    }
    fn tri(&mut self, t: [V; 3], c: Colour) {
        let [a, b, d] = t.map(|p| self.pos(p));
        let n = (b - a).cross(d - a);
        let paint = if c[0] > 1. { LAMP } else { (Lit::colour(c, 0.), Lit::normal(n * (1. / n.length().max(1e-7)), self.shade)) };
        self.out.add([a, b, d], paint);
        if let Some(buf) = self.shadow.as_mut() {
            buf.extend([a, b, d].map(<[f32; 3]>::from));
        }
    }
    fn quad(&mut self, [a, b, d, e]: [V; 4], c: Colour) {
        self.tri([a, b, d], c);
        self.tri([a, d, e], c);
    }
    fn plate(&mut self, [a, b, d]: [V; 3], c: Colour) {
        self.tri([a, b, d], c);
        self.tri([a, d, b], c);
    }
    // A tapered four-sided section between two centres, e.g. a leg, body or muzzle.
    fn taper(&mut self, a: V, b: V, r: f32, s: f32, c: Colour) {
        let axis = (b - a).normalized();
        let side = if axis.y.abs() > 0.96 { v(1., 0., 0.) } else { UP.cross(axis).normalized() };
        let up = axis.cross(side);
        let ring = [side, up, side * (-1.), up * (-1.)];
        for k in 0..4 {
            let (x, y) = (ring[k], ring[(k + 1) % 4]);
            self.tri([a + x * r, a + y * r, b + x * s], c);
            if s > 0. {
                self.tri([a + y * r, b + y * s, b + x * s], c);
            }
        }
    }
    fn oval(&mut self, p: V, r: V, c: Colour) {
        let x = v(r.x, 0., 0.);
        let z = v(0., 0., r.z);
        let rim = [x, z, x * (-1.), z * (-1.)];
        for k in 0..4 {
            let (a, b) = (p + rim[k], p + rim[(k + 1) % 4]);
            self.tri([a, p + UP * r.y, b], c);
            self.tri([a, b, p - UP * r.y], c);
        }
    }
    fn boxy(&mut self, p: V, r: V, c: Colour) {
        let base = [v(-r.x, 0., -r.z), v(-r.x, 0., r.z), v(r.x, 0., r.z), v(r.x, 0., -r.z)].map(|a| p + a);
        let top = base.map(|a| a + UP * r.y);
        self.quad(top, c);
        for i in 0..4 {
            let j = (i + 1) % 4;
            self.quad([base[i], base[j], top[j], top[i]], c);
        }
    }
    fn model(&mut self, name: &str, size: f32, paint: Option<Colour>) {
        let m = &library()[name];
        for (t, c) in m.tris.iter().zip(&m.albedo) {
            let light = (c[0] + c[1] + c[2]) / 3.;
            let light = if matches!(name, "tractor" | "pickup") { light * 1.65 } else { light };
            let col = match paint {
                Some(body) if light > 0.47 => body.map(|x| x * (0.4 + light * 0.65)),
                Some(_) if light < 0.2 => DARK,
                Some(_) => GLASS,
                None if name == "spruce" && c[1] > c[0] => [c[1] * 0.43, c[1] * 0.92, c[2] * 0.71],
                None if name == "aspen" && c[1] > c[2] * 1.3 => [c[0] * 0.64, c[1] * 0.8, c[2]],
                None => c.map(|x| (x * 1.08).min(1.)),
            };
            self.tri(t.map(|p| p * size), col);
        }
    }
    fn bird(&mut self, a: Pose, near: bool) {
        let gull = a.form == Gull;
        let hawk = a.form == Hawk;
        let c = if hawk {
            [0.37, 0.21, 0.13]
        } else if gull {
            WHITE
        } else {
            [0.12, 0.15, 0.21]
        };
        if hawk {
            // Bank with wings spread, sweep them back for the dive.
            let bank = 0.19 * (a.phase * 0.5).sin();
            self.x = (self.x + self.y * bank).normalized();
            self.y = self.z.cross(self.x);
        }
        let beat = if hawk {
            if a.dir.y < -0.1 { -0.26 } else { 0.14 + a.dir.y * a.phase.sin() }
        } else if a.action < 0.1 {
            -0.18
        } else if gull && a.phase.sin() < 0.2 {
            0.12
        } else {
            a.phase.sin() * 0.62
        };
        let span = if hawk {
            1.4 - a.dir.y.min(0.).abs()
        } else if gull {
            1.23
        } else {
            0.89
        };
        if near {
            self.oval(v(0., 0., 0.), v(0.125, 0.13, 0.49), c);
        }
        if hawk && near {
            self.oval(v(0., 0.03, 0.34), v(0.1, 0.1, 0.15), [0.79, 0.61, 0.35]);
            self.taper(v(0., 0.04, 0.41), v(0., -0.04, 0.55), 0.07, 0., PAINT[4]);
        }
        for s in [-span, span] {
            let root = v(0., 0., 0.21);
            let joint = v(s * 0.53, beat * 0.55, 0.09);
            let tip = v(s, beat * span, -0.24);
            let back = v(s * 0.42, beat * 0.45, -0.19);
            self.plate([root, joint, v(0., 0., -0.31)], c);
            self.plate([joint, back, v(0., 0., -0.31)], c);
            self.plate([joint, tip, back], if gull && near { GLASS } else { c });
            if hawk && near {
                for j in 0..5 {
                    let z = j as f32 * 0.105;
                    self.plate([joint, back, v(s * (1.03 - z * z), beat * span, 0.1 - z)], DARK);
                }
                self.plate([back, joint, v(s * 0.69, beat * 0.62, -0.35)], [0.67, 0.41, 0.22]);
            }
        }
        if near {
            self.plate([v(-0.21, 0.1, -0.63), v(0., 0., -0.2), v(0.21, 0.1, -0.63)], c);
        }
    }
    fn mammal(&mut self, a: Pose, near: bool) {
        let (size, body, head) = match a.form {
            Antelope => (1.14, [0.82, 0.51, 0.22], [0.50, 0.29, 0.12]),
            Bison => (1.66, [0.39, 0.235, 0.135], [0.22, 0.135, 0.09]),
            Cow => (1.28, WHITE, if a.variant.is_multiple_of(3) { PAINT[6] } else { DARK }),
            Wolf => (0.95, [0.45, 0.43, 0.39], [0.57, 0.55, 0.5]),
            _ => (0.44, [0.61, 0.50, 0.39], [0.71, 0.58, 0.5]),
        };
        let size = size * (0.90 + (a.variant % 9) as f32 * 0.023);
        self.x = self.x * size;
        self.y = self.y * size;
        self.z = self.z * size;
        let stride = a.action.min(1.);
        let thick = if matches!(a.form, Bison | Cow) {
            0.46
        } else if a.form == Antelope {
            0.28
        } else {
            0.25
        };
        let y = if a.form == Rabbit {
            0.44
        } else if a.form == Wolf {
            0.68
        } else {
            0.88
        } + 0.09 * stride * a.phase.sin().abs();
        let grazing = if a.form == Wolf { 0. } else { (1. - stride * 5.).max(0.) };
        let chin = match a.form {
            Antelope => y + 0.52 - grazing * 1.12,
            Bison => y + 0.12 - grazing * 0.70,
            _ => y + 0.12 - grazing * 0.44,
        };
        self.oval(v(0., y, -0.1), v(thick, thick, 0.99), body);
        if a.form == Cow {
            self.oval(v(0., y, -0.49), v(0.41, 0.42, 0.42), head);
        } else if a.form == Bison {
            self.oval(v(0., y + 0.16, 0.33), v(0.48, 0.61, 0.57), head);
        }
        self.oval(v(0., chin, 0.84), v(thick * 0.69, thick * 0.83, 0.38), head);
        self.taper(v(0., y, 0.34), v(0., chin, 0.85), thick * 0.85, thick * 0.4, head);
        if !near {
            // A pair of tapered silhouettes still touch the ground at distance.
            for z in [-0.54, 0.33] {
                self.plate(
                    [v(-0.1, y, z - 0.14), v(0.1, y, z + 0.14), v(0., 0., z + stride * a.phase.sin() * z * 0.64)],
                    head,
                );
            }
            return;
        }
        self.oval(v(0., chin - 0.06, 1.11), v(0.12, 0.11, 0.17), DARK);
        for side in [-1., 1.] {
            let base = v(side * thick * 0.43, chin + thick * 0.32, 0.79);
            let (tip, c) = match a.form {
                Cow | Bison => (base + v(side * 0.24, 0.28, 0.08), WHITE),
                Antelope => (base + v(side * 0.13, 0.69, -0.27), DARK),
                Wolf => (base + v(side * 0.06, 0.24, -0.08), DARK),
                _ => (base + v(side * 0.13, 0.62, -0.23), body),
            };
            self.taper(base, tip, if a.form == Antelope { 0.05 } else { 0.1 }, 0., c);
            for front in [-1., 1.] {
                let beat = (a.phase + side * front * 1.57).sin();
                let joint = v(side * thick * 0.42, y, front * 0.43 - 0.1);
                let foot = v(joint.x, 0.04 + stride * beat.max(0.) * 0.24, joint.z + stride * beat * 0.41);
                let knee = (joint + foot) * 0.5 + v(0., 0., front * 0.09);
                self.taper(joint, knee, thick * 0.41, 0.076, body);
                self.taper(knee, foot, 0.079, 0.044, DARK);
            }
        }
        self.taper(
            v(0., y, -0.71),
            v(0.12 * a.phase.sin(), y - 0.36, if a.form == Wolf { -1.52 } else { -0.96 }),
            if a.form == Wolf { 0.16 } else { 0.08 },
            0.,
            if a.form == Rabbit { WHITE } else { head },
        );
    }
    fn swimmer(&mut self, a: Pose, near: bool) {
        let (s, c) = match a.form {
            Fish => (0.52, [0.66, 0.81, 0.81]),
            Dolphin => (1.64, [0.35, 0.56, 0.64]),
            _ => (6.8, [0.19, 0.32, 0.42]),
        };
        self.x = self.x * s;
        self.y = self.y * s;
        self.z = self.z * s;
        let sway = (a.phase * 2.).sin() * 0.21;
        let tail = if a.form == Fish { v(sway, 0., -0.94) } else { v(0., sway, -0.94) };
        self.oval(v(0., 0., 0.16), v(0.21, 0.21, 0.87), c);
        if near || a.form != Fish {
            self.taper(v(0., 0., 0.06), tail, 0.18, 0.047, c);
            self.plate([v(0., 0.09, 0.), v(0., 0.36, -0.26), v(0., 0.07, -0.24)], c);
            for x in [-1., 1.] {
                let tip = if a.form == Fish { v(0., x * 0.19, -0.26) } else { v(x * 0.32, 0., -0.19) };
                self.plate([tail, tail + tip, tail + v(0., 0., -0.21)], c);
                self.plate([v(x * 0.09, 0., 0.4), v(x * 0.39, -0.1, -0.11), v(x * 0.14, 0., 0.11)], c);
            }
        }
        // Flashes of foam at the waterline, and a spout near the top of a breath.
        if a.form != Fish && self.at.y > -s * 0.11 {
            self.y = UP * s;
            self.z = self.x.cross(UP);
            self.at.y = 0.13;
            for side in [-1., 1.] {
                self.plate([v(side * 0.13, 0., 0.72), v(side * 0.32, 0., -0.72), v(side * 0.41, 0., -0.87)], WHITE);
                if a.form == Whale && (1.1..1.8).contains(&a.phase) {
                    let t = (a.phase - 1.1) / 0.7;
                    self.taper(
                        v(0., 0.24, 0.42),
                        v(side * t * 0.27, 0.4 + (t * core::f32::consts::PI).sin() * 0.7, 0.36),
                        0.021,
                        0.09 * (1. - t),
                        WHITE,
                    );
                }
            }
        }
    }

    // Broad window and door frames remain legible above the street. The
    // boarding view is close enough to see the passengers through the glass.
    fn coach(&mut self, a: Pose, paint: Colour) {
        let belt = [0.95, 0.58, 0.13];
        self.boxy(UP * 0.37, v(1.25, 1., 5.21), paint);
        self.boxy(UP * 1.37, v(1.26, 0.18, 5.22), belt);
        self.boxy(UP * 1.55, v(1.2, 1.17, 5.18), GLASS);
        self.boxy(UP * 2.72, v(1.26, 0.28, 5.24), WHITE);
        self.boxy(UP * 3., v(0.76, 0.15, 1.44), [0.68, 0.69, 0.68]);
        for s in [-1., 1.] {
            // End caps, front destination panel and rear lamps.
            self.boxy(v(0., 0.43, s * 5.23), v(1.22, 0.2, 0.08), DARK);
            for x in [-0.96, 0.96] {
                let lamp = if s > 0. { WHITE } else { [0.87, 0.12, 0.04] };
                self.boxy(v(x, 0.81, s * 5.215), v(0.18, 0.16, 0.03), lamp);
            }
            for k in 0..=7 {
                let z = k as f32 * 1.46 - 5.11;
                let x = s * 1.21;
                self.quad(
                    [
                        v(x, 1.55, z + s * 0.055),
                        v(x, 1.55, z - s * 0.055),
                        v(x, 2.72, z - s * 0.055),
                        v(x, 2.72, z + s * 0.055),
                    ],
                    WHITE,
                );
                if k < 7 && a.passengers as i32 > k * 2 + i32::from(s < 0.) {
                    self.oval(v(x, 1.86, z + 0.7), v(0.055, 0.26, 0.22), DARK);
                }
            }
            for z in [-3.25, 3.33] {
                let hub = v(1.29 * s, 0.57, z);
                let mut edge = hub + UP * 0.48;
                for i in 1..=8 {
                    let (sin, cos) = (i as f32 * core::f32::consts::FRAC_PI_4).sin_cos();
                    let next = hub + v(0., cos * 0.48, sin * s * 0.48);
                    self.tri([hub, edge, next], DARK);
                    let inset = v(s * 0.4, 0., 0.);
                    self.quad([edge, edge - inset, next - inset, next], DARK);
                    edge = next;
                }
                self.oval(hub, v(0.04, 0.24, 0.24), [0.5, 0.52, 0.56]);
            }
        }
        self.boxy(v(0., 2.39, 5.18), v(0.95, 0.29, 0.03), DARK);
        self.boxy(v(0., 2.48, 5.22), v(0.55, 0.085, 0.02), belt);
        self.boxy(v(-1.24, 0.39, 4.44), v(0.04, 2.29, 0.59), DARK);
        if a.action > 0. {
            for z in [4.18, 4.71] {
                self.boxy(v(-1.28, 0.82, z), v(0.03, 1.72, 0.22), GLASS);
            }
        } else {
            self.boxy(v(-1.31, 0.22, 4.44), v(0.16, 0.19, 0.57), WHITE);
        }
    }
    fn shelter(&mut self) {
        for s in [-1., 1.] {
            self.boxy(v(-0.68, 0., s * 2.1), v(0.07, 2.6, 0.07), DARK);
        }
        self.boxy(UP * 2.56, v(1.03, 0.19, 2.53), [0.14, 0.43, 0.51]);
        self.boxy(v(-0.47, 0.49, 0.), v(0.26, 0.1, 1.92), WHITE);
        self.boxy(v(0.68, 0., 3.1), v(0.06, 2.35, 0.06), DARK);
        self.boxy(v(0.68, 2.16, 3.1), v(0.1, 0.73, 0.37), [0.98, 0.74, 0.12]);
    }
    fn crates(&mut self, at: V, amount: u8, fish: bool) {
        for j in 0..amount {
            let centre = at + v((j % 2) as f32 * 0.75 - 0.375, (j / 4) as f32 * 0.47, -(((j / 2) % 2) as f32) * 0.63);
            self.boxy(centre, v(0.346, 0.42, 0.29), if fish { [0.21, 0.51, 0.68] } else { [0.70, 0.42, 0.17] });
            let contents = if fish {
                [0.86, 0.96, 1.]
            } else if j % 2 == 0 {
                [0.97, 0.34, 0.07]
            } else {
                [0.63, 0.79, 0.18]
            };
            self.boxy(centre + UP * 0.42, v(0.29, 0.05, 0.24), contents);
        }
    }

    fn market(&mut self, a: Pose, near: bool) {
        let open = a.action > 0.;
        let stone = [0.62, 0.53, 0.4];
        self.boxy(UP * (-3.), v(5.7, 3.15, 3.9), stone);
        if near {
            self.boxy(v(0., -3., 4.2), v(5.7, 2.89, 0.3), stone);
            self.boxy(v(0., -3., 4.8), v(5.7, 2.63, 0.3), stone);
        }
        for (i, colour) in [[0.86, 0.22, 0.11], [0.09, 0.50, 0.62]].into_iter().enumerate() {
            let c = v(-2.67 + 5.34 * i as f32, 0.15, 0.);
            let wood = [0.44, 0.26, 0.12];
            self.boxy(c + v(0., 0., 1.4), v(2.15, 0.96, 0.72), wood);
            self.boxy(c + v(0., 0., -1.5), v(2.18, 2.9, 0.32), wood);
            if !near {
                self.boxy(c + UP * 2.85, v(2.54, 0.35, 2.7), if open { colour } else { wood });
                continue;
            }
            for x in [-2.13, 2.13] {
                self.boxy(c + v(x, 0., 2.), v(0.075, 2.7, 0.075), wood);
            }
            // A striped awning and a short valance over each counter.
            for j in 0..9 {
                let paint = if j % 2 == 0 { colour } else { WHITE };
                let x = j as f32 * 0.56 - 2.52;
                let p = c + v(x, 2.67, 2.48);
                let u = v(0.56, 0., 0.);
                let d = v(0., 0.85, -4.8);
                self.quad([p, p + u, p + u + d, p + d], paint);
                self.quad([p - UP * 0.32, p + u - UP * 0.32, p + u, p], paint);
            }
            if open {
                self.crates(c + v(-0.84, 0.96, 1.8), a.stock[i].min(4), i == 1);
                self.crates(c + v(0.91, 0.96, 1.8), a.stock[i].saturating_sub(4), i == 1);
            } else {
                self.boxy(c + v(0., 0.95, 1.7), v(2.15, 1.72, 0.14), [0.38, 0.35, 0.32]);
            }
        }
    }

    fn school(&mut self, near: bool) {
        let brick = [0.80, 0.65, 0.42];
        let tile = [0.70, 0.20, 0.12];
        self.boxy(UP * (-1.), v(6.45, 5., 3.9), brick);
        for side in [-1., 1.] {
            let slope = |x, z| v(x, if z == 0. { 6.2 } else { 4. }, z);
            self.tri([slope(6.45 * side, 3.9 * side), slope(6.45 * side, -3.9 * side), slope(6.45 * side, 0.)], brick);
            self.quad(
                [
                    slope(-6.9 * side, 4.35 * side),
                    slope(6.9 * side, 4.35 * side),
                    slope(6.9 * side, 0.),
                    slope(-6.9 * side, 0.),
                ],
                tile,
            );
        }
        self.boxy(v(0., 3., 1.7), v(1.46, 4.9, 1.5), WHITE);
        self.boxy(v(0., 7.85, 1.7), v(1.72, 0.36, 1.81), tile);
        if !near {
            return;
        }
        self.boxy(v(0., 0., 4.), v(1.17, 2.94, 0.21), DARK);
        self.boxy(v(0., 0., 4.62), v(1.69, 0.27, 0.86), [0.69, 0.68, 0.59]);
        for s in [-1., 1.] {
            for x in [2.6, 4.95] {
                self.boxy(v(x * s, 1.14, 0.), v(0.79, 1.87, 3.96), GLASS);
            }
            self.boxy(v(0., 6.24, 1.7 + s * 1.52), v(0.78, 1.25, 0.07), DARK);
        }
        self.taper(v(0., 6.38, 3.42), v(0., 7.4, 3.42), 0.59, 0.22, [0.96, 0.70, 0.15]);
        self.boxy(v(0., 8., 1.7), v(0.06, 2.73, 0.06), DARK);
        self.plate([v(0., 10.67, 1.7), v(2.33, 10.21, 1.94), v(0., 9.5, 1.7)], [0.95, 0.35, 0.13]);
    }

    fn vehicle(&mut self, a: Pose, near: bool, night: f32) {
        let paint = PAINT[a.variant as usize % PAINT.len()];
        if a.form == Bike {
            for z in [-0.6, 0.6] {
                self.oval(v(0., 0.36, z), v(0.07, 0.37, 0.37), DARK);
                self.taper(v(0., 0.36, z), v(0., 0.91, 0.), 0.055, 0.055, paint);
            }
            self.taper(v(0., 0.94, -0.15), v(0., 1.47, 0.2), 0.18, 0.24, paint);
            self.oval(v(0., 1.63, 0.26), v(0.16, 0.19, 0.18), WHITE);
            for s in [-1., 1.] {
                self.taper(v(0.16 * s, 1.36, 0.2), v(0.21 * s, 1.01, 0.62), 0.074, 0.048, DARK);
                self.taper(
                    v(0.11 * s, 0.94, -0.15),
                    v(0.1 * s, 0.38 + s * 0.17 * a.phase.sin(), 0.16),
                    0.11,
                    0.07,
                    DARK,
                );
            }
            return;
        }
        let (name, length, width, height) = match a.form {
            Car => ("car", 4.6, 0.97, 1.5),
            Pickup => ("pickup", 5.3, 1.05, 1.87),
            Van => ("van", 5.5, 1.09, 2.25),
            Bus => ("bus", 10.6, 1.33, 3.15),
            _ => ("tractor", 4.4, 1.16, 2.84),
        };
        if near && a.form == Bus {
            self.coach(a, paint);
        } else if near {
            self.model(name, length, Some(paint));
        } else {
            self.boxy(UP * 0.16, v(width, height * 0.53, length * 0.5), paint);
            self.boxy(
                UP * (height * 0.53 + 0.16),
                v(width * 0.87, height * 0.37, length * if matches!(a.form, Bus | Van) { 0.45 } else { 0.27 }),
                GLASS,
            );
        }
        if near && a.stock != [0, 0] {
            let pos = match a.form {
                Van => v(0., 2.29, -0.38),
                Tractor => v(0., 1.24, -1.6),
                _ => v(0., 1.05, -1.20),
            };
            self.boxy(pos - UP * 0.09, v(0.88, 0.11, 0.96), DARK);
            self.crates(pos, a.stock[0] + a.stock[1], a.stock[1] > 0);
        }
        if night > 0.18 && a.action > 0. {
            for x in [-width * 0.7, width * 0.7] {
                self.oval(v(x, 0.72, length * 0.51), v(0.26, 0.18, 0.16), [2., 1., 1.]);
            }
        }
    }

    fn walker(&mut self, a: Pose, near: bool) {
        if a.form == Pupil {
            self.x = self.x * 0.81;
            self.y = self.y * 0.8;
            self.z = self.z * 0.81;
            if near {
                self.boxy(v(0., 0.83, -0.23), v(0.24, 0.57, 0.15), [0.09, 0.32, 0.64]);
                self.boxy(v(0., 1.12, -0.38), v(0.22, 0.1, 0.02), [0.98, 0.81, 0.25]);
            }
        } else if a.form == Shopper && near {
            let centre = v(0.34, 0.49, 0.03 - 0.17 * a.phase.sin() * a.action);
            self.boxy(centre, v(0.14, 0.34, 0.22), [0.86, 0.6, 0.24]);
            self.oval(centre + UP * 0.36, v(0.13, 0.11, 0.17), [0.49, 0.71, 0.18]);
        }
        let shirt = PAINT[a.variant as usize % PAINT.len()];
        let skin = [[0.72, 0.46, 0.31], [0.88, 0.65, 0.46], [0.49, 0.3, 0.2]][a.variant as usize % 3];
        let trousers = [0.16, 0.2, 0.27];
        let shoulder = v(0., 1.39, a.action * 0.1);
        self.taper(UP * 0.8, shoulder, 0.19, 0.26, shirt);
        self.oval(shoulder - UP * 0.06, v(0.27, 0.14, 0.18), shirt);
        self.oval(shoulder + UP * 0.20, v(0.15, 0.22, 0.16), skin);
        if !near {
            self.taper(V::default(), UP * 0.9, 0.1, 0.2, trousers);
            return;
        }
        self.oval(shoulder + v(0., 0.35, -0.02), v(0.16, 0.12, 0.17), DARK);
        for s in [-1., 1.] {
            let swing = s * a.phase.sin() * a.action;
            let lift = (s * a.phase.cos()).max(0.) * a.action;
            let hip = v(s * 0.1, 0.85, 0.);
            let knee = v(hip.x, 0.46 + lift * 0.16, 0.07 + swing * 0.36);
            let foot = v(hip.x, 0.07 + lift * 0.3, swing * 0.54 - lift * 0.21);
            self.taper(hip, knee, 0.12, 0.092, trousers);
            self.taper(knee, foot, 0.093, 0.07, trousers);
            self.oval(foot + v(0., 0., 0.05), v(0.09, 0.08, 0.15), DARK);
            let arm = shoulder + v(s * 0.19, 0., 0.);
            let elbow = arm + v(s * 0.06, -0.29, -swing * 0.31);
            self.taper(arm, elbow, 0.12, 0.085, shirt);
            self.taper(elbow, elbow + v(0., -0.27, 0.12 - swing * 0.18), 0.083, 0.058, skin);
        }
    }

    fn trawler(&mut self, a: Pose, near: bool, night: f32) {
        let paint = PAINT[1 + a.variant as usize % 6];
        let deck = [0.62, 0.49, 0.32];
        let mast = v(0., 5.7, -0.63);
        for side in [-1., 1.] {
            let bow = v(0., 1.35, 5.4);
            let stern = v(0., 0.95, -4.6);
            let edge = v(1.63 * side, 0.95, -4.6);
            let rail = v(1.78 * side, 1.1, 2.2);
            let keel = v(0., -0.48, 4.3);
            let base = v(side * 1.31, -0.6, 2.);
            let rear = v(side * 1.17, -0.6, -4.);
            let mut panel = |mut points: [V; 4], c| {
                if side < 0. {
                    points.reverse();
                }
                self.quad(points, c);
            };
            panel([stern, bow, rail, edge], deck);
            panel([edge, rail, base, rear], paint);
            panel([rail, bow, keel, base], paint);
            panel([edge, rear, v(0., -0.6, -4.), stern], paint);
            if a.action > 0.05 {
                // A low curl along the bow. The stern and spreading arms are
                // water decals left in the hull's actual track.
                let spray = 0.14 * a.action * (1. + (a.phase * 2. + side).sin() * 0.32);
                let lip = v(side * 1.76, 0.15 + spray, 2.);
                let tip = v(side * 0.28, 0.16, 5.);
                let edge = v(side * (1.4 + 1.55 * a.action), 0.025, -1.6);
                self.plate([tip, lip, edge], [0.83, 0.94, 0.97]);
                self.plate([lip, v(side * 1.62, 0.03, -4.5), edge], [0.47, 0.75, 0.80]);
            }
        }
        self.boxy(v(0., 1., 1.24), v(1.18, 1.1, 1.18), WHITE);
        self.boxy(v(0., 2.1, 1.24), v(1.08, 0.7, 1.08), GLASS);
        self.boxy(v(0., 2.8, 1.24), v(1.33, 0.17, 1.32), WHITE);
        self.taper(v(0., 0.95, -0.63), mast, 0.11, 0.065, DARK);
        if near {
            self.oval(mast, v(0.14, 0.14, 0.14), if night > 0.4 { [2.; 3] } else { WHITE });
            self.boxy(v(0., 2.96, 1.1), v(0.76, 0.27, 0.15), paint);
            for s in [-1., 1.] {
                let boom = v(s * 2.73, 3.8, -2.7);
                self.taper(v(s, 1.1, -1.8), boom, 0.11, 0.07, WHITE);
                self.taper(boom, mast, 0.035, 0.03, DARK);
                self.taper(boom, v(s * 1.65, 1.12, -3.8), 0.036, 0.03, DARK);
                self.boxy(v(s * 0.76, 1., -3.1), v(0.49, 0.65, 0.78), if s > 0. { PAINT[4] } else { GLASS });
                self.taper(v(s * 1.2, 1.08, -4.6), v(s * 1.2, 1.42, -4.6), 0.25, 0.25, DARK);
            }
        }
    }

    fn building(&mut self, a: Pose, near: bool) {
        let (name, size) = if a.form == Barn {
            ("barn", 15.)
        } else if a.variant % 2 == 1 {
            ("house_a", 11.5)
        } else {
            ("house_b", 10.)
        };
        self.at.y -= 0.4;
        if near {
            self.model(name, size, None);
            return;
        }
        let x = size * 0.41;
        let z = size * 0.49;
        let y = size * 0.36;
        let roof = if a.variant % 3 == 1 { [0.34, 0.37, 0.4] } else { [0.61, 0.3, 0.2] };
        self.boxy(V::default(), v(x, y, z), WHITE);
        for s in [-1., 1.] {
            let apex = |t: f32| v(0., y * 1.6, z * t);
            self.tri([v(-x * s, y, z * s), v(x * s, y, z * s), apex(s)], WHITE);
            self.quad([v(x * s, y, -z * s), apex(-s), apex(s), v(x * s, y, z * s)], roof);
        }
    }

    fn plant(&mut self, a: Pose, near: bool, env: &crate::environment::Environment, time: f32, distance: f32) {
        if !matches!(a.form, Stone | Log) {
            if env.burnt(a.p) {
                if a.form != Shrub {
                    let h = a.action * 0.62;
                    let bark = [0.105, 0.078, 0.05];
                    self.taper(UP * (-1.), UP * h, 0.59, 0.19, bark);
                    if near {
                        self.taper(UP * h * 0.47, v(1.2, h * 0.8, 0.), 0.25, 0.07, bark);
                    }
                }
                return;
            }
            if distance < 300. {
                let flex = match a.form {
                    Pine | Spruce => 0.48,
                    Oak => 0.58,
                    Aspen => 0.95,
                    _ => 1.28,
                };
                self.y = self.y + env.bend(a.p, time, flex * ((300. - distance) / 130.).min(1.));
            }
        }
        let s = a.action;
        self.at.y -= s * 0.09;
        let bark = [0.38, 0.25, 0.14];
        match a.form {
            Stone => {
                if near {
                    self.model(["boulder_a", "boulder_b", "boulder_c"][a.variant as usize % 3], s, None)
                } else {
                    self.oval(UP * (s * 0.16), v(0.46, 0.42, 0.5) * s, [0.47, 0.46, 0.43])
                }
            }
            Log => self.taper(v(0., 0.21, -s * 0.5), v(0., 0.24, s * 0.5), 0.26, 0.24, bark),
            Shrub => self.oval(UP * (s * 0.36), v(0.7, 0.56, 0.69) * s, [0.29, 0.48, 0.19]),
            _ => {
                if near {
                    self.model(
                        match a.form {
                            Pine => "pine",
                            Spruce => "spruce",
                            Aspen => "aspen",
                            _ => "tree",
                        },
                        s,
                        None,
                    )
                } else {
                    self.crown(a, false);
                }
            }
        }
    }
}

// Stable scatter in 128 m cells. Placement is independent of the order in
// which cells enter the view. Keep the clearings baked into the island.
pub const TILE: f32 = 128.;
const SAMPLES: u32 = 52;

/// Bounds and draw distances are fixed with the scatter. A ridge can
/// contain hundreds of cells beyond the range of all their undergrowth.
struct Patch {
    plants: Vec<Pose>,
    lo: V,
    hi: V,
    far: usize,
    /// Its trees as the crowns they are from afar, once it is all that far (`FAR`).
    crowns: Option<Crowns>,
}

/// From here on every tree of a patch is a crown (`canopy::distant`'s furthest handoff), and the patch
/// draws them all from the GPU's memory.
const FAR: f32 = 390.;

/// A far patch's crowns, made once and kept on the GPU: no tree of it is built again while the patch
/// stays as it is (`stamp`: what has burnt in it and which pools have filled).
struct Crowns {
    faces: Faces,
    /// Each tree, the furthest seen first: the share of the horizon it is seen to (`canopy::range`),
    /// and where its vertices end. Fewer are drawn the further the patch is.
    ends: Vec<(f32, u32)>,
    kept: core::cell::Cell<Kept>,
    stamp: u64,
}

impl Patch {
    /// What changes which of its trees stand: the burnt cells of its tile and the pools in or by it.
    fn stamp(&self, key: (i32, i32), env: &crate::environment::Environment) -> u64 {
        let mut stamp = 1;
        if let Ok(k) = env.scars.binary_search_by_key(&key, |t| t.key) {
            for (i, &w) in env.scars[k].bits.iter().enumerate() {
                stamp ^= w.rotate_left(i as u32 * 7 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            }
        }
        for s in &env.pastures {
            if s.pool_radius > 0. && s.at.x > self.lo.x - 16. && s.at.x < self.hi.x + 16. && s.at.z > self.lo.z - 16. && s.at.z < self.hi.z + 16. {
                stamp = (stamp ^ s.at.x.to_bits() as u64 ^ (s.at.z.to_bits() as u64) << 32).wrapping_mul(0x100_0000_01b3);
            }
        }
        stamp
    }

    /// Makes its crowns if it has none for `stamp`.
    fn grow(&mut self, h: &Heightfield, env: &crate::environment::Environment, stamp: u64) {
        if self.crowns.as_ref().is_some_and(|c| c.stamp == stamp) {
            return;
        }
        let mut trees: Vec<(f32, Pose)> = self.plants[..self.far]
            .iter()
            .filter(|a| {
                canopy::tree(a.form)
                    && !env.burnt(a.p)
                    && !env.pastures.iter().any(|s| s.pool_radius > 0. && (a.p.x - s.at.x).powi(2) + (a.p.z - s.at.z).powi(2) < 16. * 16.)
            })
            .map(|&a| (canopy::range(a, 1.), a))
            .collect();
        trees.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut faces = Faces::default();
        let mut ends = Vec::with_capacity(trees.len());
        for (share, a) in trees {
            canopy::far_crown(&mut faces, h, a);
            ends.push((share, faces.pos.len() as u32));
        }
        // (Its place on the GPU stays with the patch: other contents under another stamp.)
        let kept = self.crowns.take().map(|c| c.kept).unwrap_or_default();
        self.crowns = Some(Crowns { faces, ends, kept, stamp });
    }
}
impl Patch {
    fn new(mut plants: Vec<Pose>) -> Self {
        let mut lo = v(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = lo * -1.;
        let mut far = 0;
        for i in 0..plants.len() {
            let a = plants[i];
            let p = a.p;
            let r = a.action * 2.;
            lo = v(lo.x.min(p.x - r), lo.y.min(p.y - r), lo.z.min(p.z - r));
            hi = v(hi.x.max(p.x + r), hi.y.max(p.y + r), hi.z.max(p.z + r));
            if !matches!(a.form, Shrub | Log) {
                plants.swap(far, i);
                far += 1;
            }
        }
        Self { plants, lo, hi, far, crowns: None }
    }
}

pub fn scatter(h: &Heightfield, x: i32, z: i32, density: Density, clearings: &[(V, f32)]) -> Vec<Pose> {
    let mut out = Vec::new();
    if x < 0 || z < 0 {
        return out;
    }
    let end = h.cells as f32 * h.cell_m;
    let tile = x as u32 + z as u32 * 256;
    for i in 0..SAMPLES {
        let seed = tile * 1024 + i;
        let u = (x as f32 + hash(seed, 1)) * TILE;
        let w = (z as f32 + hash(seed, 2)) * TILE;
        if u >= end || w >= end {
            continue;
        }
        let k = h.class_at((u / h.cell_m) as usize, (w / h.cell_m) as usize);
        let t = hash(seed, 3);
        let (kind, size) = match k {
            Class::Forest => match (hash(tile, 40) * 2. + hash(seed, 7) * 2.) as u32 {
                0 => (Oak, 10.),
                1 => (Pine, 9.),
                2 => (Spruce, 9.),
                _ => (Aspen, 7.),
            },
            Class::Rock | Class::Scree | Class::Alpine | Class::Snow if t < 0.49 => (Stone, 6.),
            Class::Grass | Class::Meadow if t < 0.057 => (if t < 0.027 { Aspen } else { Oak }, 8.),
            Class::Grass | Class::Meadow | Class::Sand if t < 0.13 => (Stone, 2.),
            Class::Grass | Class::Meadow if t < 0.22 => (Log, 3.),
            Class::Grass | Class::Meadow if t < 0.55 => (Shrub, 1.3),
            _ => continue,
        };
        let keep = match kind {
            Stone => density.rocks,
            Log | Shrub => density.clutter,
            _ => density.trees,
        };
        if hash(seed, 11) >= keep {
            continue;
        }
        let a = hash(seed, 8) * core::f32::consts::TAU;
        let p = v(u, h.surface(u, w), w);
        if p.y < 0.35 || clearings.iter().any(|&(c, r)| (p.x - c.x).powi(2) + (p.z - c.z).powi(2) < r * r) {
            continue;
        }
        let mut pose = Pose::new(kind, p, v(a.sin(), 0., a.cos()), seed);
        pose.action = size * (0.6 + 0.88 * hash(seed, 10));
        out.push(pose);
    }
    out
}

impl Batch {
    pub(super) fn wind_fx(&self) -> f32 {
        self.density.wind_fx
    }

    fn ground_cover(&mut self, h: &Heightfield, camera: &Camera, live: &Living, time: f32) {
        let env = &live.environment;
        let fr = camera.frustum();
        let eye = camera.eye;
        let start = self.roads.pos.len();
        // Cache the 17 by 17 shared corners and 16 by 16 centres on each
        // fuel tile. Reserve room for the visible region (at most 18 by 18).
        let nearby = |x: i32, z: i32| {
            (x as f32 * TILE - eye.x).abs() <= 1150. && (z as f32 * TILE - eye.z).abs() <= 1150.
        };
        if self.burn_heights.len() > 400 {
            self.burn_heights.retain(|&(x, z), _| nearby(x, z));
        }
        for tile in &env.scars {
            let corner = v(tile.key.0 as f32 * TILE, 0., tile.key.1 as f32 * TILE);
            if !nearby(tile.key.0, tile.key.1) {
                continue;
            }
            let heights = self.burn_heights.entry(tile.key).or_insert_with(|| vec![f32::NAN; 17 * 17 + 16 * 16]);
            let mut at = |slot: usize, x: f32, z: f32| {
                let y = &mut heights[slot];
                if y.is_nan() {
                    *y = h.surface(x, z) + 0.19;
                }
                v(x, *y, z)
            };
            for (i, &word) in tile.bits.iter().enumerate() {
                let mut bits = word;
                while bits != 0 && self.roads.pos.len() - start < 12288 {
                    let k = bits.trailing_zeros() as usize + i * 64;
                    bits &= bits - 1;
                    let p = corner + v((k % 16) as f32 * 8., 0., (k / 16) as f32 * 8.);
                    let o = at(17 * 17 + k, p.x + 4., p.z + 4.);
                    let r = v(9., 9., 9.);
                    if !fr.sees(o - r, o + r) {
                        continue;
                    }
                    let j = k % 16 + (k / 16) * 17;
                    let a = at(j, p.x, p.z);
                    let b = at(j + 17, p.x, p.z + 8.);
                    let c = at(j + 18, p.x + 8., p.z + 8.);
                    let d = at(j + 1, p.x + 8., p.z);
                    let ash = hash(k as u32, 561) * 0.115;
                    // New grass shows through the ash. Keep a dark scar even
                    // at full recovery and leave the burnt trees in place.
                    let green = tile.regrowth(o, env.seconds);
                    let colour =
                        open([0.235 + ash + green * 0.045, 0.182 + ash + green * 0.17, 0.136 + ash], 1.);
                    self.roads.add([a, b, c], colour);
                    self.roads.add([a, c, d], colour);
                }
            }
        }
        for site in &env.pastures {
            let r = v(45., 4., 45.);
            let o = site.at + UP * h.surface(site.at.x, site.at.z);
            if !fr.sees(o - r, o + r) {
                continue;
            }
            let seed = o.x as u32 * 4099 + o.z as u32;
            let nearby = (o - eye).length() < 160.;
            let at = |q: V| v(q.x, h.surface(q.x, q.z) + 0.15, q.z);
            // Sparse bites and hoof marks shrink as the turf recovers.
            if nearby && site.grass < 0.86 {
                for i in 0..48 {
                    let size = (0.86 - site.grass - hash(seed, i) * 0.44) * 5.;
                    if size <= 0. {
                        continue;
                    }
                    let (s, c) = (hash(seed, i + 60) * core::f32::consts::TAU).sin_cos();
                    let offset = v(s, 0., c) * (hash(seed, i + 120).sqrt() * 34.);
                    if offset.length() < site.pool_radius + 4. {
                        continue;
                    }
                    let q = o + offset;
                    if q.x < 4.
                        || q.z < 4.
                        || q.x >= h.cells as f32 * h.cell_m - 4.
                        || q.z >= h.cells as f32 * h.cell_m - 4.
                        || env.burnt(q)
                        || !matches!(
                            h.class_at((q.x / h.cell_m) as usize, (q.z / h.cell_m) as usize),
                            Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB
                        )
                    {
                        continue;
                    }
                    let u = v(c, 0., -s) * size;
                    let w = v(s, 0., c) * size * 0.6;
                    let color = open([0.47, 0.40 + 0.08 * hash(seed, i + 77), 0.19], 1.);
                    self.roads.add([at(q - u), at(q + w), at(q + u)], color);
                    self.roads.add([at(q - u), at(q + u), at(q - w)], color);
                }
            }
            let radius = site.pool_radius;
            if radius <= 0. {
                continue;
            }
            let deep = open([0.13, 0.42, 0.49], 1.);
            let ripple = open([0.58, 0.78, 0.73], 1.);
            let reed = open([0.43, 0.52, 0.13], 1.);
            let rim = |k: u32| {
                let (s, c) = (k as f32 * core::f32::consts::TAU / 20.).sin_cos();
                let d = v(c, 0., s);
                let scale = crate::environment::bank(o, d, 1.);
                let r = radius * scale;
                let outer = (14. + hash(seed, k + 23) * 1.7) * scale;
                [at(o + d * r * (0.62 + hash(seed, k) * 0.26)), at(o + d * r), at(o + d * outer)]
            };
            let mut last = rim(0);
            for i in 1..=20 {
                let next = rim(i % 20);
                let mud = open([0.46, 0.37 + hash(seed, i + 89) * 0.10, 0.21], 1.);
                let shoal = open([0.21, 0.49 + hash(seed, i + 43) * 0.08, 0.52], 1.);
                self.roads.add([at(o), next[0], last[0]], deep);
                for (j, colour) in [shoal, mud].into_iter().enumerate() {
                    self.roads.add([last[j], next[j], next[j + 1]], colour);
                    self.roads.add([last[j], next[j + 1], last[j + 1]], colour);
                }
                if nearby && env.detail.full() {
                    let p = at(o) + (last[0] - at(o)) * (0.27 + hash(seed, i + 73) * 0.69) + UP * 0.072;
                    let glint = 0.63 + 0.56 * (time * 2. + i as f32 * 7.).sin();
                    self.roads.add([p - v(glint, 0., 0.), p + v(0., 0., 0.16), p + v(glint, 0., 0.)], ripple);
                    if hash(seed, i + 98) < 0.45 {
                        for j in 0..5 {
                            let p = last[1] + (next[1] - last[1]) * (0.1 * j as f32);
                            let tip = p + UP * (0.55 + hash(i, j) * 1.25) + env.bend(p, time, 1.15);
                            let q = p + v(0.18, 0., 0.08);
                            self.faces.add([p, q, tip], reed);
                            self.faces.add([q, p, tip], reed);
                        }
                    }
                }
                last = next;
            }
        }
        for r in env.wake.rings.iter().step_by(3) {
            if r.power < 0.05 || (r.at - eye).length() > 175. || h.grid_ground(r.at.x, r.at.z) >= 0. {
                continue;
            }
            let phase = (time * 1.4 + r.age * 0.75).rem_euclid(1.);
            let radius = r.radius * (0.2 + 0.64 * phase);
            let width = r.power * (1. - phase) * 0.95;
            let color = open([0.48, 0.76, 0.86], 1.);
            let mut prev = v(1., 0., 0.);
            let centre = v(r.at.x, 0.13, r.at.z);
            for i in 1..=28 {
                let (s, c) = (i as f32 * core::f32::consts::TAU / 28.).sin_cos();
                let next = v(c, 0., s);
                let a = centre + prev * radius;
                let b = centre + next * radius;
                if h.grid_ground(a.x, a.z) < 0. && h.grid_ground(b.x, b.z) < 0. {
                    self.roads.add([a, b, a + prev * width], color);
                    self.roads.add([b, b + next * width, a + prev * width], color);
                }
                prev = next;
            }
        }
        // A stable grid of small tufts only at low altitude. Each blade shares
        // the trees' gust, with more flex and little inertia under the disc.
        if !env.detail.full()
            || eye.y - h.grid_ground(eye.x, eye.z) > 68.
            || self.density.clutter == 0.
        {
            return;
        }
        let base = self.faces.pos.len();
        for x in (eye.x as i32 / 5 - 14)..=(eye.x as i32 / 5 + 14) {
            for z in (eye.z as i32 / 5 - 14)..=(eye.z as i32 / 5 + 14) {
                if self.faces.pos.len() - base > 3400 {
                    return;
                }
                if x < 0 || z < 0 {
                    continue;
                }
                let seed = (x as u32) * 4099 + z as u32;
                if hash(seed, 110) > self.density.clutter {
                    continue;
                }
                let u = (x as f32 + hash(seed, 112)) * 5.;
                let w = (z as f32 + hash(seed, 113)) * 5.;
                if u >= h.cells as f32 * h.cell_m || w >= h.cells as f32 * h.cell_m {
                    continue;
                }
                if !matches!(
                    h.class_at((u / h.cell_m) as usize, (w / h.cell_m) as usize),
                    Class::Grass | Class::Meadow | Class::FieldA | Class::FieldB
                ) {
                    continue;
                }
                let p = v(u, h.surface(u, w), w);
                let r = v(1.4, 1., 1.4);
                if !fr.sees(p - r, p + r)
                    || live.clearings.iter().any(|&(c, r)| (c.x - u).powi(2) + (c.z - w).powi(2) < r * r)
                {
                    continue;
                }
                let far = (p - eye).length();
                let height = (0.45 + hash(seed, 114) * 0.47) * ((70. - far) / 14.).clamp(0., 1.) * env.grass(p);
                if height < 0.04 {
                    continue;
                }
                let push = env.bend(p, time, 1.8);
                let color = open([0.32 + hash(seed, 115) * 0.26, 0.53, 0.14], h.sunlit(u, w));
                for tip in [v(0.26, 0., 0.), v(-0.09, 0., 0.24), v(-0.19, 0., -0.18)] {
                    let a = p - tip;
                    let b = p + tip;
                    let c = p + (UP * (1. - push.length().min(0.74)) + push + tip * 2.) * height;
                    self.faces.add([a, b, c], color);
                    self.faces.add([b, a, c], color);
                }
            }
        }
    }

    pub(super) fn prepare(
        &mut self,
        live: &Living,
        world: &World,
        camera: &Camera,
        light: &Light,
        night: f32,
        time: f32,
    ) {
        self.faces.clear();
        self.roads.clear();
        self.shadow.clear();
        self.visible.clear();
        self.crowns.clear();
        self.squads.clear();
        self.shown.clear();
        self.keys.clear();
        self.far.clear();
        self.far_shown.clear();
        self.frame += 1;
        self.lit = Lit::placed(&chopper_world::math::Mat4::IDENTITY, world.terrain.look.sun, 1., light.ambient, (1. - light.base) * light.sun, false, false);
        let h = &world.heightfield;
        let eye = camera.eye;
        let fr = camera.frustum();
        let mut consider =
            |a: Pose, range: f32, r: f32, plant: bool| {
                let d = a.p - eye;
                let r = v(r, r, r);
                let d2 = d.dot(d);
                if d2 < range * range && fr.sees(a.p - r, a.p + r) {
                    // Most of a terrain cell can be out of range or behind the
                    // pilot. Only check visible plants against the water's edge.
                    if plant
                        && live.environment.pastures.iter().any(|s| {
                            s.pool_radius > 0. && (a.p.x - s.at.x).powi(2) + (a.p.z - s.at.z).powi(2) < 16. * 16.
                        })
                    {
                        return;
                    }
                    if plant && canopy::distant(a, d2) {
                        if !live.environment.burnt(a.p) {
                            // Prefer the larger silhouettes at a given distance.
                            self.crowns.push((d2 / a.action, a));
                        }
                    } else {
                        self.visible.push((d2, a));
                    }
                }
            };
        for &a in &live.poses {
            let (range, r) = match a.form {
                Military(Field::Squad { .. }) => (360., 12.),
                Military(_) => (1050., 16.),
                House | Barn | Market | School => (1900., 17.),
                Bird | Gull | Rabbit | Hawk | Walker | Pupil | Shopper => (625., 2.),
                Fish => (220., 1.),
                Whale | Trawler | Bus => (1500., 10.),
                _ => (1050., 4.),
            };
            consider(a, range, r, false);
        }
        let (x, z) = ((eye.x / TILE).floor() as i32, (eye.z / TILE).floor() as i32);
        // Cache enough cells for a full turn without continuously
        // regenerating the outer rows when the view crosses a tile edge.
        let quality = live.environment.detail;
        let horizon = quality.horizon;
        // Keep one ring beyond the largest visible radius to avoid churn during tier changes.
        let radius = (crate::quality::Detail::Maximum.profile().horizon / TILE).ceil() as i32 + 1;
        if self.cells.len() > ((2 * radius + 1) * (2 * radius + 1) + 100) as usize {
            self.cells.retain(|&(i, j), _| (i - x).abs() <= radius && (j - z).abs() <= radius);
        }
        let tiles = (horizon / TILE).ceil() as i32;
        for i in x - tiles..=x + tiles {
            for j in z - tiles..=z + tiles {
                let corner = v(i as f32 * TILE, -10., j as f32 * TILE);
                let dx = ((eye.x - corner.x - TILE * 0.5).abs() - TILE * 0.5).max(0.);
                let dz = ((eye.z - corner.z - TILE * 0.5).abs() - TILE * 0.5).max(0.);
                let closest = dx * dx + dz * dz;
                if closest > horizon * horizon {
                    continue;
                }
                if !fr.sees(corner - v(12., 0., 12.), corner + v(TILE + 12., 2500., TILE + 12.)) {
                    continue;
                }
                let patch = self
                    .cells
                    .entry((i, j))
                    .or_insert_with(|| Patch::new(scatter(h, i, j, self.density, &live.clearings)));
                let n = if closest > 155. * 155. { patch.far } else { patch.plants.len() };
                if n == 0 || !fr.sees(patch.lo, patch.hi) {
                    continue;
                }
                // A patch this far is all crowns: they are drawn from the GPU's memory, not built.
                let far = closest >= FAR * FAR;
                if far {
                    self.far.push((closest, (i, j)));
                }
                for &a in &patch.plants[..n] {
                    if far && canopy::tree(a.form) {
                        continue;
                    }
                    let range = match a.form {
                        Shrub | Log => 155.,
                        Stone => a.action * 97.,
                        _ => canopy::range(a, horizon),
                    };
                    consider(a, range, a.action * 2., true);
                }
            }
        }
        // Draw nearer silhouettes first when a dense valley fills the frame.
        // Reserve detail for mobile groups and villages when a forest is behind them.
        let key = |(d, p): &(f32, Pose)| {
            if matches!(p.form, Pine | Spruce | Aspen | Oak | Shrub | Stone | Log) { *d + 160000. } else { *d }
        };
        self.visible.sort_unstable_by(|a, b| key(a).total_cmp(&key(b)));
        let mut still = 0;
        for (index, &(d2, a)) in self.visible.iter().enumerate() {
            if self.faces.pos.len() + still >= quality.foreground {
                // If the foreground runs out of faces, fill gaps between
                // close trees and the first row of distant silhouettes.
                for &(d, p) in &self.visible[index..] {
                    if canopy::tree(p.form) && d > 145. * 145. && !live.environment.burnt(p.p) {
                        self.crowns.push((d / p.action, p));
                    }
                }
                break;
            }
            let width = UP.cross(a.dir);
            if width.dot(width) < 1e-5 {
                continue;
            }
            let x = width.normalized();
            let cast = d2 < quality.caster_range * quality.caster_range
                && self.shadow.len() + still < quality.casters
                && !matches!(a.form, Fish | Dolphin | Whale | Trawler);
            let shade = h.sunlit(a.p.x, a.p.z);
            if matches!(a.form, Military(Field::Squad { .. })) {
                self.squads.push(a.p);
            }
            // A body that is not a plant (those are too many for a draw each, and move in the wind) and
            // is built from what it was built from the frame before keeps still: it is built once, for
            // the GPU to keep, and only shown after that.
            let key = (!matches!(a.form, Pine | Spruce | Aspen | Oak | Shrub | Stone | Log)).then(|| key_of(&a, d2, night, shade));
            if let Some(key) = key {
                self.keys.push(key);
                if let Some(held) = self.held.get_mut(&key) {
                    held.used = self.frame;
                    still += held.faces.pos.len();
                    self.shown.push((key, cast));
                    continue;
                }
            }
            let keep = key.filter(|k| self.seen.binary_search(k).is_ok());
            let mut own = Faces::default();
            let mut b = Body {
                at: a.p,
                x,
                y: a.dir.cross(x),
                z: a.dir,
                shade,
                out: if keep.is_some() { &mut own } else { &mut self.faces },
                shadow: if cast && keep.is_none() { Some(&mut self.shadow) } else { None },
            };
            match a.form {
                Military(form) => b.field(form, a, h, d2, night),
                Bird | Gull | Hawk => b.bird(a, d2 < 120. * 120.),
                Cow | Wolf | Bison | Antelope | Rabbit => b.mammal(a, d2 < 114. * 114.),
                Dolphin | Whale | Fish => b.swimmer(a, d2 < 100. * 100.),
                Car | Bike | Van | Bus | Pickup | Tractor => b.vehicle(a, d2 < 225. * 225., night),
                Stop => b.shelter(),
                Walker | Pupil | Shopper => b.walker(a, d2 < 112. * 112.),
                Trawler => b.trawler(a, d2 < 365. * 365., night),
                Market => b.market(a, d2 < 260. * 260.),
                School => b.school(d2 < 310. * 310.),
                Barn | House => b.building(a, d2 < 340. * 340.),
                _ => b.plant(a, d2 < 126. * 126., &live.environment, time, d2.sqrt()),
            }
            if let Some(key) = keep {
                still += own.pos.len();
                self.held.insert(key, Held { faces: own, kept: Default::default(), used: self.frame });
                self.shown.push((key, cast));
            }
        }
        // (The numbers of this frame's bodies, for the next to know which kept still; and the kept ones
        // that have not been shown for a while are let go.)
        core::mem::swap(&mut self.seen, &mut self.keys);
        self.seen.sort_unstable();
        if self.held.len() > 2 * self.shown.len() + 64 {
            let frame = self.frame;
            self.held.retain(|_, b| frame - b.used < 240);
        }
        self.skyline(h, quality.crowns);
        // The far patches' crowns, the nearest patches first, share what is left of the crowns' number.
        let mut room = quality.crowns.saturating_sub(self.crowns.len());
        self.far.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for &(closest, key) in &self.far {
            if room == 0 {
                break;
            }
            let Some(patch) = self.cells.get_mut(&key) else {
                continue;
            };
            let stamp = patch.stamp(key, &live.environment);
            patch.grow(h, &live.environment, stamp);
            let Some(c) = &patch.crowns else {
                continue;
            };
            let distance = closest.sqrt();
            let n = c.ends.partition_point(|e| e.0 * horizon > distance).min(room);
            if n > 0 {
                room -= n;
                self.far_shown.push((key, c.ends[n - 1].1));
            }
        }
        for &[a, b] in &live.roads {
            if self.roads.pos.len() > 6000 {
                break;
            }
            let r = v(14., 14., 14.);
            if !fr.sees(a - r, a + r) {
                continue;
            }
            let along = v(b.x - a.x, 0., b.z - a.z);
            if along.dot(along) < 0.001 {
                continue;
            }
            let d = along.normalized();
            let side = UP.cross(d) * 4.;
            let at = |p: V| v(p.x, h.surface(p.x, p.z) + 0.14, p.z);
            let (l, m, n, o) =
                (at(a - side - d * 0.4), at(b - side + d * 0.4), at(b + side + d * 0.4), at(a + side - d * 0.4));
            let c = open([0.47, 0.425, 0.36], h.sunlit(a.x, a.z));
            // Sample the crown too. A single quad cuts through the ground
            // where a village road climbs over a small ridge.
            if (eye - a).length() < 440. {
                let u = at(a - d * 0.4);
                let w = at(b + d * 0.4);
                for face in [[l, m, w], [l, w, u], [u, w, n], [u, n, o]] {
                    self.roads.add(face, c);
                }
            } else {
                self.roads.add([l, m, n], c);
                self.roads.add([l, n, o], c);
            }
        }
        // Pavements and the central crosswalks use the same edges as the
        // walkers. Subdivide long strips so they follow the terrain.
        for &Footpath { ends: [a, b], crossing } in &live.footpaths {
            let delta = b - a;
            let short = delta.dot(delta) < 20. * 20.;
            let pieces = if short { 2 } else { 8 };
            let d = delta.normalized();
            let side = UP.cross(d) * if short && !crossing { 0.8 } else { 1.35 };
            let at = |p: V| v(p.x, h.surface(p.x, p.z) + if crossing { 0.22 } else { 0.14 }, p.z);
            let col = if crossing { WHITE } else { [0.69, 0.62, 0.51] };
            let c = open(col, h.sunlit(a.x, a.z));
            for i in 0..if crossing { 5 } else { pieces } {
                let (p, q) = if crossing {
                    let p = a + d * (2.2 + 1.55 * i as f32);
                    (p, p + d * 0.73)
                } else {
                    let start = if i == 0 { 1.35 } else { 0.18 };
                    let end = if i + 1 == pieces { 1.35 } else { 0.18 };
                    (
                        a + delta * (i as f32 / pieces as f32) - d * start,
                        a + delta * ((i + 1) as f32 / pieces as f32) + d * end,
                    )
                };
                let [l, m, n, o] = [p - side, q - side, q + side, p + side].map(at);
                self.roads.add([l, m, n], c);
                self.roads.add([l, n, o], c);
            }
        }
        self.ground_cover(h, camera, live, time);
    }
    pub(super) fn cast(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32)) -> bool {
        // (The bodies that keep still: those that lie together on the GPU in one draw.)
        self.runs.clear();
        for &(key, cast) in &self.shown {
            if let Some(b) = self.held.get(&key).filter(|b| cast && !b.faces.pos.is_empty()) {
                let mut k = b.kept.get();
                match list.hold(&mut k, 0, &b.faces.pos, None, None) {
                    Some(at) => self.runs.push((at, b.faces.pos.len() as u32)),
                    None => list.cast_kept_plain(&mut k, 0, &b.faces.pos, rect.light, rect.viewport, offset),
                }
                b.kept.set(k);
            }
        }
        let any = !self.runs.is_empty();
        merge(&mut self.runs, |first, count| list.cast_run(first, count, rect.light, rect.viewport, offset));
        let n = self.shadow.len();
        if n == 0 {
            return any;
        }
        if list.pos.len() + n > 300000 || list.idx.len() + n > 950000 {
            list.limited = true;
            return false;
        }
        if self.indices.len() < n {
            self.indices.extend(self.indices.len() as u16..n as u16);
        }
        list.cast(&self.shadow, &self.indices[..n], rect.light, rect.viewport, offset);
        true
    }
    pub(super) fn draw(&mut self, list: &mut DrawList) {
        // (All of it is in the world's space and lit by the GPU: each face has its colour and normal.)
        list.lit(self.lit);
        for (kind, faces) in [(Kind::LitDecal, &self.roads), (Kind::Lit, &self.faces)] {
            let n = faces.pos.len().min(330000usize.saturating_sub(list.pos.len())) / 3 * 3;
            list.limited |= n < faces.pos.len();
            list.plain_shaded(kind, &faces.pos[..n], &faces.col[..n], &faces.nrm[..n]);
        }
        self.runs.clear();
        for &(key, _) in &self.shown {
            if let Some(b) = self.held.get(&key).filter(|b| !b.faces.pos.is_empty()) {
                let mut k = b.kept.get();
                match list.hold(&mut k, 0, &b.faces.pos, Some(&b.faces.col), Some(&b.faces.nrm)) {
                    Some(at) => self.runs.push((at, b.faces.pos.len() as u32)),
                    None => list.plain_shaded(Kind::Lit, &b.faces.pos, &b.faces.col, &b.faces.nrm),
                }
                b.kept.set(k);
            }
        }
        for &(key, n) in &self.far_shown {
            let Some(c) = self.cells.get(&key).and_then(|p| p.crowns.as_ref()) else {
                continue;
            };
            let mut k = c.kept.get();
            let f = &c.faces;
            match list.hold(&mut k, c.stamp, &f.pos, Some(&f.col), Some(&f.nrm)) {
                Some(at) => self.runs.push((at, n)),
                None => list.plain_shaded(Kind::Lit, &f.pos[..n as usize], &f.col[..n as usize], &f.nrm[..n as usize]),
            }
            c.kept.set(k);
        }
        merge(&mut self.runs, |first, count| list.run(Kind::Lit, first, count));
    }
}

#[cfg(test)]
mod still_tests {
    use super::*;

    /// Bodies kept one after another are one draw, in whatever order they were shown.
    #[test]
    fn bodies_that_lie_together_are_one_draw() {
        let mut runs = vec![(900, 30), (100, 60), (160, 90), (250, 6), (300, 3)];
        let mut out = Vec::new();
        merge(&mut runs, |first, count| out.push((first, count)));
        assert_eq!(out, [(100, 156), (300, 3), (900, 30)]);
    }

    /// A body's number is the same while it is built from the same, and another when its pose, the
    /// distance that changes its shape, the night's lamps or its share of the sun is.
    #[test]
    fn a_body_s_number_follows_what_it_is_built_from() {
        let a = Pose::new(House, v(10., 2., 30.), v(0., 0., 1.), 7);
        let k = key_of(&a, 300. * 300., 0., 1.);
        assert_eq!(k, key_of(&a, 290. * 290., 0.1, 1.));
        let moved = Pose { p: v(10., 2., 30.5), ..a };
        let others = [key_of(&moved, 300. * 300., 0., 1.), key_of(&a, 350. * 350., 0., 1.), key_of(&a, 300. * 300., 0.5, 1.), key_of(&a, 300. * 300., 0., 0.5), key_of(&Pose { form: Barn, ..a }, 300. * 300., 0., 1.)];
        assert!(others.iter().all(|&o| o != k));
    }
}

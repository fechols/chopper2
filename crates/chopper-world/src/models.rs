//! Placeholder 3D models, ported from Chopper's procedural meshes (`../chopper/src/scene.rs`, MIT): the
//! trees, buildings and pad markers, and every unit kind in each side's colours, its wreck and the
//! carrier's deck. They stand in until the Blender models are made.
//!
//! The C64 meshes are in texels on axes (u east, v south, up), which are left-handed; here they are in
//! metres on (x east, y up, z south), right-handed, so every face's winding is reversed to keep it
//! anticlockwise seen from outside (GL's front).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use core::f32::consts::TAU;

use crate::island::{Class, Island, MAP, TEXEL_M};
use crate::math::{Mat4, Vec3};

/// What a face is made of (the C64's shade ramps, as colours).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Foliage,
    Rock,
    Wall,
    Roof,
    Marker,
    Enemy,
    Allied,
    Bright,
    Wreck,
    Deck,
    DeckCheck,
    /// The new war's flags: the enemy's and the allies'.
    FlagRed,
    FlagBlue,
}

impl Material {
    /// Colour in full sun.
    pub fn albedo(self) -> [f32; 3] {
        match self {
            Material::Foliage => [0.15, 0.34, 0.13],
            Material::Rock => [0.50, 0.46, 0.42],
            Material::Wall => [0.80, 0.76, 0.66],
            Material::Roof => [0.56, 0.26, 0.19],
            Material::Marker => [0.95, 0.82, 0.18],
            Material::Enemy => [0.52, 0.24, 0.17],
            Material::Allied => [0.40, 0.47, 0.33],
            Material::Bright => [0.95, 0.94, 0.86],
            Material::Wreck => [0.12, 0.11, 0.10],
            Material::Deck => [0.36, 0.35, 0.33],
            Material::DeckCheck => [0.28, 0.31, 0.24],
            Material::FlagRed => [0.85, 0.14, 0.10],
            Material::FlagBlue => [0.16, 0.32, 0.88],
        }
    }
}

/// A model in metres, x east, y up, z south, facing north (-z) at yaw 0. Triangles wound anticlockwise
/// from outside.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub tris: Vec<[Vec3; 3]>,
    /// Each face's colour in full sun.
    pub albedo: Vec<[f32; 3]>,
    /// Parts that turn (a helicopter's rotors), drawn besides `tris`.
    pub spinners: Vec<Spinner>,
}

/// A part of a model turning about an axis through a pivot (a rotor), in the model's space.
#[derive(Clone, Debug, Default)]
pub struct Spinner {
    /// The part at rest.
    pub blades: Model,
    pub pivot: Vec3,
    /// A unit vector; the part turns anticlockwise looking down it.
    pub axis: Vec3,
    /// Turns for each turn of the model's rotor angle (the main rotor 1, the tail rotor faster).
    pub ratio: f32,
    /// The part as it looks at speed (`<node>_blur`: the blades' sweep in a frame), drawn in place of
    /// `blades` when asked (`Instance::blur`); placed and turned as they are.
    pub blur: Option<Model>,
}

impl Spinner {
    /// What to draw: the blur at speed if asked and there is one, else the blades.
    pub fn part(&self, blur: bool) -> &Model {
        match &self.blur {
            Some(b) if blur => b,
            _ => &self.blades,
        }
    }

    /// The part's placement in the model at rotor angle `angle` (radians).
    pub fn at(&self, angle: f32) -> Mat4 {
        let p = self.pivot;
        Mat4::translation(p.x, p.y, p.z) * Mat4::rotation_axis(self.axis, angle * self.ratio) * Mat4::translation(-p.x, -p.y, -p.z)
    }
}

/// A model as an indexed mesh for flat shading: each face's colour sits on its own provoking (last)
/// vertex (`slot`); its other two corners are shared freely. Faces are rotated (winding kept) so that
/// their last corner is one no other face has claimed; a corner is copied only when all three are.
#[derive(Clone, Debug, Default)]
pub struct Indexed {
    pub pos: Vec<[f32; 3]>,
    pub idx: Vec<u16>,
    /// Each face's provoking vertex.
    pub slot: Vec<u16>,
}

pub fn index(tris: &[[Vec3; 3]]) -> Indexed {
    use crate::compat::HashMap;
    let mut out = Indexed::default();
    let mut ids: HashMap<[u32; 3], u16> = HashMap::new();
    let mut claimed: Vec<bool> = Vec::new();
    for t in tris {
        let v = t.map(|p| {
            *ids.entry([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).or_insert_with(|| {
                out.pos.push(p.into());
                claimed.push(false);
                (out.pos.len() - 1) as u16
            })
        });
        // Rotations keeping the winding, each ending on a different corner.
        let rot = [[v[0], v[1], v[2]], [v[1], v[2], v[0]], [v[2], v[0], v[1]]];
        let tri = match rot.iter().find(|r| !claimed[r[2] as usize]) {
            Some(r) => *r,
            None => {
                out.pos.push(out.pos[v[2] as usize]);
                claimed.push(false);
                [v[0], v[1], (out.pos.len() - 1) as u16]
            }
        };
        claimed[tri[2] as usize] = true;
        out.idx.extend(tri);
        out.slot.push(tri[2]);
    }
    assert!(out.pos.len() <= u16::MAX as usize, "a mesh of {} vertices", out.pos.len());
    out
}

impl Model {
    pub fn normal(&self, k: usize) -> Vec3 {
        let [a, b, c] = self.tris[k];
        (b - a).cross(c - a).normalized()
    }

    /// The furthest any point reaches from the origin, the spinners at any angle included.
    pub fn radius(&self) -> f32 {
        let own = self.tris.iter().flatten().map(|p| p.length()).fold(0.0, f32::max);
        self.spinners
            .iter()
            .map(|s| s.pivot.length() + s.blades.tris.iter().flatten().map(|&p| (p - s.pivot).length()).fold(0.0, f32::max))
            .fold(own, f32::max)
    }

    /// The model in one piece, its spinners at rest (for a wreck).
    pub fn flattened(&self) -> Model {
        let mut m = Model { tris: self.tris.clone(), albedo: self.albedo.clone(), spinners: Vec::new() };
        for s in &self.spinners {
            let b = s.blades.flattened();
            m.tris.extend(b.tris);
            m.albedo.extend(b.albedo);
        }
        m
    }
}

/// The C64's mesh builder (texels, u v up, outward = `(b-a)x(c-a)` in those axes).
#[derive(Default, Clone)]
struct Mesh {
    faces: Vec<([[f32; 3]; 3], Material)>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    cross(sub(b, a), sub(c, a))
}

impl Mesh {
    fn quad(&mut self, p: [[f32; 3]; 4], out: [f32; 3], mat: Material) {
        let mut p = p;
        if dot(normal(p[0], p[1], p[2]), out) < 0.0 {
            p.reverse();
        }
        self.faces.push(([p[0], p[1], p[2]], mat));
        self.faces.push(([p[0], p[2], p[3]], mat));
    }

    fn tri(&mut self, p: [[f32; 3]; 3], out: [f32; 3], mat: Material) {
        let mut p = p;
        if dot(normal(p[0], p[1], p[2]), out) < 0.0 {
            p.swap(1, 2);
        }
        self.faces.push((p, mat));
    }

    fn plate(&mut self, p: [[f32; 3]; 4], mat: Material) {
        let n = normal(p[0], p[1], p[2]);
        self.quad(p, n, mat);
        self.quad(p, [-n[0], -n[1], -n[2]], mat);
    }

    fn cone(&mut self, n: usize, r0: f32, bands: &[(f32, f32, Material)], tip: (f32, Material)) {
        let ring = |k: usize, h: f32, r: f32| {
            let a = k as f32 / n as f32 * TAU;
            [r * a.cos(), r * a.sin(), h]
        };
        let (mut h0, mut r) = (0.0, r0);
        for &(h1, r1, mat) in bands {
            for k in 0..n {
                let mid = (k as f32 + 0.5) / n as f32 * TAU;
                self.quad([ring(k, h0, r), ring(k + 1, h0, r), ring(k + 1, h1, r1), ring(k, h1, r1)], [mid.cos(), mid.sin(), 0.3], mat);
            }
            (h0, r) = (h1, r1);
        }
        for k in 0..n {
            let mid = (k as f32 + 0.5) / n as f32 * TAU;
            self.tri([ring(k, h0, r), ring(k + 1, h0, r), [0.0, 0.0, tip.0]], [mid.cos(), mid.sin(), 0.5], tip.1);
        }
    }

    fn cuboid(&mut self, lo: [f32; 3], hi: [f32; 3], side: Material, top: Option<Material>) {
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let corner = |i: usize| {
            [if i & 1 != 0 { hi[0] } else { lo[0] }, if i & 2 != 0 { hi[1] } else { lo[1] }, if i & 4 != 0 { hi[2] } else { lo[2] }]
        };
        let faces: [([usize; 4], Option<Material>); 5] =
            [([4, 5, 7, 6], top), ([0, 1, 5, 4], Some(side)), ([2, 3, 7, 6], Some(side)), ([0, 2, 6, 4], Some(side)), ([1, 3, 7, 5], Some(side))];
        for (f, m) in faces {
            let Some(m) = m else { continue };
            let p = f.map(corner);
            let fc = [0, 1, 2].map(|a| p.iter().map(|q| q[a]).sum::<f32>() / 4.0);
            self.quad(p, sub(fc, c), m);
        }
    }

    fn gable(&mut self, lo: [f32; 2], hi: [f32; 2], h0: f32, h1: f32, wall: Material, roof: Material) {
        let mv = (lo[1] + hi[1]) / 2.0;
        let (a, b, c, d) = ([lo[0], lo[1], h0], [hi[0], lo[1], h0], [hi[0], hi[1], h0], [lo[0], hi[1], h0]);
        let (r0, r1) = ([lo[0], mv, h1], [hi[0], mv, h1]);
        self.quad([a, b, r1, r0], [0.0, -1.0, 1.0], roof);
        self.quad([d, c, r1, r0], [0.0, 1.0, 1.0], roof);
        self.tri([a, d, r0], [-1.0, 0.0, 0.0], wall);
        self.tri([b, c, r1], [1.0, 0.0, 0.0], wall);
    }

    fn add(&mut self, other: &Mesh, at: [f32; 3]) {
        for (f, m) in &other.faces {
            self.faces.push((f.map(|v| [v[0] + at[0], v[1] + at[1], v[2] + at[2]]), *m));
        }
    }

    /// In metres on (x, y, z), scaled by `scale`, windings reversed for the change of handedness.
    fn model(&self, scale: f32) -> Model {
        let k = TEXEL_M * scale;
        let p = |v: [f32; 3]| Vec3::new(v[0] * k, v[2] * k, v[1] * k);
        Model {
            tris: self.faces.iter().map(|(f, _)| [p(f[0]), p(f[2]), p(f[1])]).collect(),
            albedo: self.faces.iter().map(|(_, m)| m.albedo()).collect(),
            spinners: Vec::new(),
        }
    }
}

/// Unit kinds, as Chopper's `actors::kind`.
pub mod kind {
    pub const TRUCK: u8 = 0;
    pub const APC: u8 = 1;
    pub const TANK: u8 = 2;
    pub const AA: u8 = 3;
    pub const SAM: u8 = 4;
    pub const RADAR: u8 = 5;
    pub const GUNBOAT: u8 = 6;
    pub const MISSILE_BOAT: u8 = 7;
    pub const GUNSHIP: u8 = 8;
    pub const DEPOT: u8 = 9;
    pub const BUNKER: u8 = 10;
    pub const CARRIER: u8 = 11;
    pub const DESTROYER: u8 = 12;
    pub const TRACER: u8 = 13;
    pub const MISSILE: u8 = 14;
    pub const COUNT: u8 = 15;
}

/// How much larger units are drawn than modelled (Chopper's `actors::UNIT_SCALE`; the simulation's deck
/// height and formation spacing assume it). Projectiles keep their size.
pub const UNIT_SCALE: f32 = 2.0;

fn vehicle(k: u8, mat: Material) -> Mesh {
    let mut m = Mesh::default();
    let pyramid = |r: f32, h: f32, mat: Material| {
        let mut t = Mesh::default();
        t.cone(4, r, &[], (h, mat));
        t
    };
    match k {
        kind::TRUCK => m.cuboid([-0.4, -0.9, 0.0], [0.4, 0.9, 0.7], mat, Some(mat)),
        kind::APC => {
            m.cuboid([-0.5, -0.8, 0.0], [0.5, 0.8, 0.5], mat, Some(mat));
            m.add(&pyramid(0.3, 0.35, mat), [0.0, 0.0, 0.5]);
        }
        kind::TANK => {
            m.cuboid([-0.55, -0.8, 0.0], [0.55, 0.8, 0.35], mat, Some(mat));
            m.add(&pyramid(0.45, 0.4, mat), [0.0, 0.0, 0.35]);
            m.quad([[-0.06, 0.2, 0.55], [0.06, 0.2, 0.55], [0.06, 1.4, 0.55], [-0.06, 1.4, 0.55]], [0.0, 0.0, 1.0], mat);
        }
        kind::AA => {
            m.cuboid([-0.5, -0.7, 0.0], [0.5, 0.7, 0.4], mat, Some(mat));
            m.add(&pyramid(0.4, 0.35, mat), [0.0, 0.0, 0.4]);
            for x in [-0.15, 0.15] {
                m.tri([[x, 0.0, 0.6], [x, 1.1, 1.2], [x + 0.05, 0.0, 0.7]], [0.0, 0.0, 1.0], mat);
            }
        }
        kind::SAM => {
            m.cuboid([-0.5, -0.8, 0.0], [0.5, 0.8, 0.35], mat, Some(mat));
            for x in [-0.25, 0.25] {
                m.quad([[x - 0.1, -0.6, 0.4], [x + 0.1, -0.6, 0.4], [x + 0.1, 0.8, 1.2], [x - 0.1, 0.8, 1.2]], [0.0, -0.5, 1.0], Material::Bright);
            }
        }
        kind::RADAR => {
            m.cone(3, 0.25, &[], (1.6, mat));
            m.plate([[-0.7, 0.0, 1.2], [0.7, 0.0, 1.2], [0.7, 0.2, 2.0], [-0.7, 0.2, 2.0]], Material::Bright);
        }
        kind::GUNBOAT | kind::MISSILE_BOAT => {
            m.cuboid([-0.45, -1.2, 0.0], [0.45, 1.2, 0.35], mat, Some(mat));
            m.add(&pyramid(0.35, 0.45, mat), [0.0, -0.2, 0.35]);
            if k == kind::MISSILE_BOAT {
                m.quad([[-0.2, 0.3, 0.45], [0.2, 0.3, 0.45], [0.2, 1.0, 0.8], [-0.2, 1.0, 0.8]], [0.0, -0.5, 1.0], Material::Bright);
            }
        }
        kind::GUNSHIP => {
            m.cuboid([-0.3, -0.9, 0.3], [0.3, 0.9, 0.8], mat, Some(mat));
            m.plate([[-0.08, -0.9, 0.6], [0.08, -0.9, 0.6], [0.08, -2.0, 0.7], [-0.08, -2.0, 0.7]], mat);
            m.quad([[-1.2, -1.2, 1.0], [1.2, -1.2, 1.0], [1.2, 1.2, 1.0], [-1.2, 1.2, 1.0]], [0.0, 0.0, 1.0], Material::Bright);
        }
        kind::CARRIER => {
            m.cuboid([-2.0, -7.0, 0.0], [2.0, 7.0, 1.2], mat, None);
            m.cuboid([1.0, 0.0, 1.2], [1.8, 2.2, 3.0], mat, Some(mat));
        }
        kind::DESTROYER => {
            m.cuboid([-0.7, -2.5, 0.0], [0.7, 2.5, 0.5], mat, Some(mat));
            m.add(&pyramid(0.5, 0.8, mat), [0.0, 0.5, 0.5]);
        }
        kind::DEPOT => m.cone(5, 0.8, &[(1.0, 0.8, mat)], (1.4, mat)),
        kind::BUNKER => m.cone(4, 1.2, &[(0.5, 0.8, mat)], (0.7, mat)),
        kind::TRACER => m.plate([[-0.06, 0.0, 0.0], [0.06, 0.0, 0.0], [0.06, 1.5, 0.0], [-0.06, 1.5, 0.0]], Material::Bright),
        _ => {
            m.plate([[-0.12, -0.4, 0.0], [0.12, -0.4, 0.0], [0.12, 0.4, 0.0], [-0.12, 0.4, 0.0]], Material::Bright);
            m.plate([[0.0, -0.4, -0.12], [0.0, -0.4, 0.12], [0.0, 0.4, 0.12], [0.0, 0.4, -0.12]], Material::Bright);
        }
    }
    m
}

fn wreck(k: u8) -> Mesh {
    let mut m = vehicle(k, Material::Wreck);
    let ship = matches!(k, kind::GUNBOAT | kind::MISSILE_BOAT | kind::DESTROYER | kind::CARRIER);
    let floor = m.faces.iter().flat_map(|(f, _)| f.iter().map(|v| v[2])).fold(f32::MAX, f32::min);
    for (f, mat) in m.faces.iter_mut() {
        for v in f.iter_mut() {
            let [x, y, z] = *v;
            let z = z - floor;
            let (mut nx, mut nz) = (x + 0.4 * (z - 0.45).max(0.0), 0.55 * z + 0.12 * x);
            if ship {
                nz = 0.8 * z - 0.35 + 0.08 * y;
                nx = x;
            }
            *v = [nx, y, nz];
        }
        *mat = Material::Wreck;
    }
    m
}

fn deck() -> Mesh {
    let mut m = Mesh::default();
    for k in 0..7 {
        let (y0, y1) = (-7.0 + 2.0 * k as f32, -5.0 + 2.0 * k as f32);
        let mat = if k % 2 == 0 { Material::Deck } else { Material::DeckCheck };
        m.quad([[-2.0, y0, 1.2], [2.0, y0, 1.2], [2.0, y1, 1.2], [-2.0, y1, 1.2]], [0.0, 0.0, 1.0], mat);
    }
    m
}

/// Static scenery models.
pub mod scenery {
    pub const TREE: usize = 0;
    pub const HOUSE: usize = 1;
    pub const HANGAR: usize = 2;
    pub const TOWER: usize = 3;
    pub const MARKER: usize = 4;
    pub const COUNT: usize = 5;
}

/// Every model the game draws.
pub struct Models {
    /// `unit[kind][side]` (side 0 the enemy, 1 the allies).
    pub unit: Vec<[Model; 2]>,
    /// The same seen from afar (`unit.<kind>_far`: the simple procedural model a Ludo model replaced;
    /// the near one where there is none). Shadows are cast with these too.
    pub unit_far: Vec<[Model; 2]>,
    pub wreck: Vec<Model>,
    pub deck: Model,
    pub scenery: Vec<Model>,
    /// The scenery seen from afar (the same, but for a simpler tree).
    pub scenery_far: Vec<Model>,
    /// The player's helicopter (seen by its shadow).
    pub player: Model,
    /// Its body without glass or rotors (`gltf_models::hull`): it casts into the cockpit's shadow.
    pub player_hull: Model,
    /// The cockpit's parts by name (`cockpit.fixed`, `cockpit.needle.*`, ...), in the eye's space.
    pub cockpit: crate::compat::HashMap<String, crate::gltf_models::Part>,
    /// The new war's infantry squad by side, near and far (placeholders: eight men in a loose wedge).
    pub squad: [Model; 2],
    pub squad_far: [Model; 2],
    /// A site's flag: the enemy's, the allies', neither's.
    pub flag: [Model; 3],
}

/// The new war's placeholder models (`Models::squad`, `flag`).
fn war_models() -> ([Model; 2], [Model; 2], [Model; 3]) {
    // Eight men in a loose wedge, each a three-sided spike (texels; drawn at the units' scale).
    const WEDGE: [(f32, f32); 8] = [(0.0, 0.5), (-0.3, 0.2), (0.3, 0.2), (-0.6, -0.1), (0.6, -0.1), (-0.3, -0.35), (0.3, -0.35), (0.0, -0.6)];
    let squad = |mat: Material, men: usize| {
        let mut m = Mesh::default();
        for &(x, y) in WEDGE.iter().take(men) {
            let ring = |k: usize| {
                let a = k as f32 / 3.0 * TAU;
                [x + 0.07 * a.cos(), y + 0.07 * a.sin(), 0.0]
            };
            for k in 0..3 {
                let mid = (k as f32 + 0.5) / 3.0 * TAU;
                m.tri([ring(k), ring(k + 1), [x, y, 0.26]], [mid.cos(), mid.sin(), 0.5], mat);
            }
        }
        m.model(UNIT_SCALE)
    };
    let flag = |mat: Material| {
        let mut m = Mesh::default();
        m.cuboid([-0.05, -0.05, 0.0], [0.05, 0.05, 3.2], Material::Bright, Some(Material::Bright));
        m.plate([[0.05, 0.0, 3.1], [1.4, 0.0, 3.1], [1.4, 0.0, 2.3], [0.05, 0.0, 2.3]], mat);
        m.model(1.0)
    };
    (
        [squad(Material::Enemy, 8), squad(Material::Allied, 8)],
        [squad(Material::Enemy, 4), squad(Material::Allied, 4)],
        [flag(Material::FlagRed), flag(Material::FlagBlue), flag(Material::Bright)],
    )
}

impl Models {
    /// The Blender models (`gltf_models::GLB`).
    pub fn build() -> Self {
        use crate::gltf_models::{SCENERY_NAMES, SIDES, UNIT_NAMES, hull, with_rotors, wreck};
        let mut parts = crate::gltf_models::parts();
        let model = |name: &str, side: [f32; 3]| with_rotors(&parts, name, side).unwrap_or_else(|| panic!("model {name} missing"));
        let part = |name: &str| parts.get(name).unwrap_or_else(|| panic!("model {name} missing"));
        let mut unit: Vec<[Model; 2]> = UNIT_NAMES.iter().map(|n| { let n = format!("unit.{n}"); [model(&n, SIDES[0]), model(&n, SIDES[1])] }).collect();
        crate::island_models::vehicles(&mut unit);
        // A far model where there is one (`<name>_far`), else the near one.
        let far = |name: &str, side: [f32; 3]| with_rotors(&parts, &format!("{name}_far"), side).unwrap_or_else(|| model(name, side));
        let unit_far: Vec<[Model; 2]> = UNIT_NAMES.iter().map(|n| { let n = format!("unit.{n}"); [far(&n, SIDES[0]), far(&n, SIDES[1])] }).collect();
        let ship = |k: usize| matches!(k as u8, kind::GUNBOAT | kind::MISSILE_BOAT | kind::DESTROYER | kind::CARRIER);
        let wreck = unit_far.iter().enumerate().map(|(k, m)| wreck(&m[0].flattened(), ship(k))).collect();
        let deck = part("unit.deck").placed(SIDES[1]);
        let scenery: Vec<Model> = SCENERY_NAMES.iter().map(|n| part(&format!("scenery.{n}")).placed(SIDES[1])).collect();
        let scenery_far: Vec<Model> = SCENERY_NAMES
            .iter()
            .map(|n| parts.get(&format!("scenery.{n}_far")).unwrap_or_else(|| part(&format!("scenery.{n}"))).placed(SIDES[1]))
            .collect();
        let player = model("player", SIDES[1]);
        let player_hull = hull(&parts, "player").expect("model player missing");
        parts.retain(|name, _| name.starts_with("cockpit."));
        let (squad, squad_far, flag) = war_models();
        Self { unit, unit_far, wreck, deck, scenery, scenery_far, player, player_hull, cockpit: parts, squad, squad_far, flag }
    }

    /// The C64 build's meshes (`scene.rs`), as they were.
    pub fn placeholders() -> Self {
        let scale = |k: u8| if matches!(k, kind::TRACER | kind::MISSILE) { 1.0 } else { UNIT_SCALE };
        let unit: Vec<[Model; 2]> = (0..kind::COUNT)
            .map(|k| [vehicle(k, Material::Enemy).model(scale(k)), vehicle(k, Material::Allied).model(scale(k))])
            .collect();
        let wreck = (0..kind::COUNT).map(|k| wreck(k).model(scale(k))).collect();
        let mut scenery = Vec::new();
        let mut m = Mesh::default();
        m.cone(3, 0.9, &[], (3.0, Material::Foliage));
        scenery.push(m.model(1.0));
        let mut m = Mesh::default();
        m.cuboid([-1.5, -1.0, 0.0], [1.5, 1.0, 1.0], Material::Wall, None);
        m.gable([-1.5, -1.0], [1.5, 1.0], 1.0, 1.8, Material::Wall, Material::Roof);
        scenery.push(m.model(1.0));
        let mut m = Mesh::default();
        m.cuboid([-5.0, -3.0, 0.0], [5.0, 3.0, 2.5], Material::Wall, Some(Material::Roof));
        scenery.push(m.model(1.0));
        let mut m = Mesh::default();
        m.cuboid([-1.2, -1.2, 5.0], [1.2, 1.2, 6.2], Material::Roof, Some(Material::Roof));
        m.cuboid([-0.5, -0.5, 0.0], [0.5, 0.5, 5.0], Material::Wall, None);
        scenery.push(m.model(1.0));
        let mut m = Mesh::default();
        m.cone(3, 0.5, &[], (0.8, Material::Marker));
        scenery.push(m.model(1.0));
        let player = vehicle(kind::GUNSHIP, Material::Allied).model(UNIT_SCALE);
        let (squad, squad_far, flag) = war_models();
        Self {
            unit_far: unit.clone(),
            unit,
            wreck,
            deck: deck().model(UNIT_SCALE),
            scenery_far: scenery.clone(),
            scenery,
            player_hull: Model { spinners: Vec::new(), ..player.clone() },
            player,
            cockpit: Default::default(),
            squad,
            squad_far,
            flag,
        }
    }
}

/// A piece of scenery on the ground: model, position (metres; y is the ground), yaw (radians).
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub model: usize,
    pub pos: Vec3,
    pub yaw: f32,
}

fn scene_hash(u: i32, v: i32, salt: u32) -> f32 {
    let x = (u as u32).wrapping_mul(0x9E37_79B1) ^ (v as u32).wrapping_mul(0x85EB_CA77) ^ salt.wrapping_mul(0xC2B2_AE3D);
    let x = (x ^ x >> 15).wrapping_mul(0x2C1B_3C6D);
    ((x ^ x >> 13) >> 8) as f32 / (1u32 << 24) as f32
}

/// Half the hangar's width and length, metres.
pub const HANGAR_HALF: (f32, f32) = (24.0, 40.0);
/// How far the hangar's slab goes down below its floor, metres (`HANGAR_FOUNDATION` in
/// `assets/blender/build_models.py`): what is seen under it where the ground falls away.
pub const HANGAR_FOUNDATION: f32 = 16.0;
/// The hangar's heading: its doorway towards +z, the middle of the pad's edge.
pub const HANGAR_YAW: f32 = 0.0;

/// Chopper's scenery placement (`scene::objects`, less the mountains, which are now in the ground):
/// trees in the forests, the base at the first pad, markers at every pad's corners, houses by the others.
/// Heights from `ground`.
pub fn place_scenery(island: &Island, ground: impl Fn(f32, f32) -> f32) -> Vec<Placed> {
    let mut out = Vec::new();
    let yaw = |u: i32, v: i32| scene_hash(u, v, 3) * TAU;
    let mut put = |model: usize, u: f32, v: f32, yaw: f32| {
        let (x, z) = (u * TEXEL_M, v * TEXEL_M);
        let mut y = ground(x, z);
        if model == scenery::HANGAR {
            // (Its length lies along z at `HANGAR_YAW`.)
            for a in -4..=4 {
                for b in -3..=3 {
                    y = y.max(ground(x + b as f32 * HANGAR_HALF.0 / 3.0, z + a as f32 * HANGAR_HALF.1 / 4.0));
                }
            }
        }
        out.push(Placed { model, pos: Vec3::new(x, y, z), yaw });
    };
    for v in (5..MAP - 5).step_by(10) {
        for u in (5..MAP - 5).step_by(10) {
            let ju = u + (scene_hash(u as i32, v as i32, 5) * 8.0) as usize - 4;
            let jv = v + (scene_hash(u as i32, v as i32, 6) * 8.0) as usize - 4;
            if island.class_at(ju, jv) == Class::Forest && scene_hash(u as i32, v as i32, 7) < 0.33 {
                put(scenery::TREE, ju as f32 + 0.5, jv as f32 + 0.5, yaw(u as i32, v as i32));
            }
        }
    }
    for (k, pad) in island.pads.iter().enumerate() {
        let (pu, pv, h) = (pad.u as f32, pad.v as f32, pad.half as f32);
        for (du, dv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            put(scenery::MARKER, pu + du * (h + 1.5), pv + dv * (h + 1.5), 0.0);
        }
        if k == 0 {
            // The hangar stands in a corner of the base's own level ground, open towards the middle of
            // its edge (beside the pad the ground climbs 44 m in the hangar's length, and it hung in the
            // air over the low end). On the highest ground under it, so that none comes up through its
            // floor; its foundation (`HANGAR_FOUNDATION`) goes down to the rest.
            let (hu, hv) = (pu + h - HANGAR_HALF.0 / TEXEL_M - 0.5, pv - HANGAR_HALF.1 / TEXEL_M);
            put(scenery::HANGAR, hu, hv, HANGAR_YAW);
            put(scenery::TOWER, pu - h - 6.0, pv - h - 2.0, 0.0);
            for i in 0..4 {
                put(scenery::HOUSE, pu - h - 8.0 + 5.0 * i as f32, pv + h + 9.0, 0.0);
            }
        } else {
            for i in 0..3 {
                let a = (k * 3 + i) as f32 * 2.1;
                put(scenery::HOUSE, pu + (h + 9.0) * a.cos(), pv + (h + 9.0) * a.sin(), a);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed shapes face outward: every face's normal points away from the model's centre.
    #[test]
    fn faces_point_outward() {
        let models = Models::placeholders();
        for (k, sides) in models.unit.iter().enumerate() {
            if matches!(k as u8, kind::TRACER | kind::MISSILE | kind::RADAR | kind::GUNSHIP | kind::TANK | kind::AA | kind::SAM | kind::MISSILE_BOAT | kind::CARRIER) {
                continue; // plates and fins are seen from both sides or stick out; the carrier is not convex
            }
            let m = &sides[0];
            let n = m.tris.len() as f32 * 3.0;
            let centre = m.tris.iter().flatten().fold(Vec3::default(), |a, &p| a + p) * (1.0 / n);
            for (i, t) in m.tris.iter().enumerate() {
                let fc = (t[0] + t[1] + t[2]) * (1.0 / 3.0);
                assert!(m.normal(i).dot(fc - centre) > -1e-3, "kind {k} face {i} faces in");
            }
        }
        let house = &models.scenery[scenery::HOUSE];
        assert!(house.normal(house.tris.len() - 1).length() > 0.99);
    }

    /// The Blender models: all there, the deck where the simulation lands on it, units standing on
    /// the ground facing +z.
    #[test]
    fn the_blender_models_fit_the_simulation() {
        let m = Models::build();
        assert_eq!(m.unit.len(), kind::COUNT as usize);
        assert_eq!(m.scenery.len(), scenery::COUNT);
        let top = m.deck.tris.iter().flatten().map(|v| v.y).fold(f32::MIN, f32::max);
        assert!((top - 19.22).abs() < 0.05, "deck top {top}");
        let (lo, hi) = m.deck.tris.iter().flatten().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v.z), b.max(v.z)));
        assert!((hi - lo - 208.0).abs() < 1.0, "deck length {}", hi - lo);
        for (k, sides) in m.unit.iter().enumerate() {
            let floor = sides[0].tris.iter().flatten().map(|v| v.y).fold(f32::MAX, f32::min);
            if !matches!(k as u8, kind::TRACER | kind::MISSILE) {
                assert!(floor.abs() < 0.05, "kind {k} stands at {floor}");
            }
        }
        // The tank's barrel points along +z.
        let tank = &m.unit[kind::TANK as usize][0];
        let front = tank.tris.iter().flatten().map(|v| v.z).fold(f32::MIN, f32::max);
        let back = tank.tris.iter().flatten().map(|v| v.z).fold(f32::MAX, f32::min);
        assert!(front > -back + 1.0, "tank front {front}, back {back}");
        for name in ["cockpit.fixed", "cockpit.shell", "cockpit.ball", "cockpit.card", "cockpit.needle.asi", "cockpit.lamp.sea"] {
            assert!(m.cockpit.contains_key(name), "{name}");
        }
        // The panel is one receiver: few colours, a bounded size.
        let fixed = &m.cockpit["cockpit.fixed"].model;
        assert!(fixed.tris.len() < 2600, "cockpit.fixed {} faces", fixed.tris.len());
        let mut colours: Vec<[f32; 3]> = fixed.albedo.clone();
        colours.sort_by(|a, b| a.partial_cmp(b).unwrap());
        colours.dedup();
        assert!(colours.len() <= 12, "cockpit.fixed {} colours", colours.len());
    }

    /// The helicopters' rotors: a main rotor turning about the vertical over the cabin, a tail rotor
    /// turning about the sideways axis at the tail; none on the wrecks.
    #[test]
    fn helicopters_have_rotors() {
        let m = Models::build();
        for h in [&m.unit[kind::GUNSHIP as usize][0], &m.unit[kind::GUNSHIP as usize][1], &m.player] {
            assert_eq!(h.spinners.len(), 2);
            let (main, tail) = (&h.spinners[0], &h.spinners[1]);
            assert!(main.axis.y.abs() > 0.999 && main.pivot.y > 4.0, "main {main:?}");
            // (Models face +z: the tail is towards -z.)
            assert!(tail.axis.x.abs() > 0.999 && tail.pivot.z < -7.0, "tail {:?} {:?}", tail.axis, tail.pivot);
            // The blades reach about 8 m from the mast, and the radius counts them.
            let reach = main.blades.tris.iter().flatten().map(|&p| (p - main.pivot).length()).fold(0.0, f32::max);
            assert!((7.5..8.5).contains(&reach), "rotor reach {reach}");
            assert!(h.radius() > reach);
            // Turning keeps the pivot where it is.
            assert!((main.at(1.0).transform_point(main.pivot) - main.pivot).length() < 1e-4);
            // Both rotors have a blur, as wide as their blades reach and a few faces only.
            for s in [main, tail] {
                let blur = s.blur.as_ref().expect("a rotor blur");
                assert!(blur.tris.len() <= 64, "blur {} faces", blur.tris.len());
                let r = blur.tris.iter().flatten().map(|&p| (p - s.pivot).length()).fold(0.0, f32::max);
                let b = s.blades.tris.iter().flatten().map(|&p| (p - s.pivot).length()).fold(0.0, f32::max);
                assert!((r - b).abs() < 0.3, "blur reach {r}, blades {b}");
            }
        }
        assert!(m.wreck[kind::GUNSHIP as usize].spinners.is_empty());
        assert!(m.player.tris.len() < 1500, "player {} faces", m.player.tris.len());
        assert!(m.unit[kind::GUNSHIP as usize][0].tris.len() < 800);
    }

    /// The vehicles remade with Ludo: a near model within its budget (plus 10%), the old one as the far
    /// model, and some of each painted in its side's colour.
    #[test]
    fn ludo_vehicles_have_near_and_far_models() {
        use crate::gltf_models::SIDES;
        let m = Models::build();
        let budgets = [
            (kind::TRUCK, 250),
            (kind::APC, 300),
            (kind::TANK, 350),
            (kind::AA, 300),
            (kind::SAM, 300),
            (kind::GUNBOAT, 350),
            (kind::MISSILE_BOAT, 350),
            (kind::DESTROYER, 700),
            (kind::CARRIER, 800),
        ];
        for (k, budget) in budgets {
            let (near, far) = (&m.unit[k as usize], &m.unit_far[k as usize]);
            assert!(near[0].tris.len() <= budget * 11 / 10, "kind {k}: {} faces near", near[0].tris.len());
            assert_ne!(near[0].tris.len(), far[0].tris.len(), "kind {k}: no far model");
            // (The big ships' hulls are a neutral grey, as before: only the small craft are side-painted.)
            if !matches!(k, kind::DESTROYER | kind::CARRIER) {
                for side in 0..2 {
                    assert!(near[side].albedo.iter().any(|&c| c == SIDES[side]), "kind {k} side {side}: no side colour");
                }
            }
        }
    }

    /// Indexing keeps every face (same corners, same winding) and gives each its own provoking vertex.
    #[test]
    fn indexing_keeps_faces_and_their_own_colour_slots() {
        let m = &Models::build().unit[kind::TANK as usize][0];
        let ix = index(&m.tris);
        assert_eq!(ix.idx.len(), m.tris.len() * 3);
        let mut seen = crate::compat::HashSet::new();
        for (f, t) in ix.idx.chunks(3).enumerate() {
            assert!(seen.insert(t[2]), "slot {} shared", t[2]);
            assert_eq!(t[2], ix.slot[f]);
            let p: Vec<Vec3> = t.iter().map(|&i| Vec3::from(ix.pos[i as usize])).collect();
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized();
            assert!((n.dot(m.normal(f)) - 1.0).abs() < 1e-3, "face {f} winding");
        }
        assert!(ix.pos.len() < 2 * m.tris.len(), "{} vertices for {} faces", ix.pos.len(), m.tris.len());
    }

    /// The new war's placeholders are cheap: a squad no dearer than a vehicle's far model, a flag a few
    /// triangles; and they stand on the ground.
    #[test]
    fn the_war_placeholders_fit_the_budget() {
        let m = Models::placeholders();
        for side in 0..2 {
            assert!(m.squad[side].tris.len() <= 30, "squad {}", m.squad[side].tris.len());
            assert!(m.squad_far[side].tris.len() <= 15);
        }
        for f in &m.flag {
            assert!(f.tris.len() <= 16, "flag {}", f.tris.len());
            let low = f.tris.iter().flatten().map(|p| p.y).fold(f32::MAX, f32::min);
            assert!(low.abs() < 1e-4, "the flag stands on the ground: {low}");
        }
    }
}

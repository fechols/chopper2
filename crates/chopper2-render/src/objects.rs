//! Drawing models (forked from chopperfpga's `chopper-render`): the scenery, each model kept once on the
//! GPU (a near and a far version) and drawn at its places, a 256 m cell's in one draw, and the units,
//! kept likewise and placed by each draw. The GPU lights them all and bends the trees in the wind:
//! no vertex is touched from frame to frame. Everything is drawn indexed
//! (`models::index`): each face's colour on its own provoking vertex, its other corners shared, about a
//! third of the vertices a plain triangle list has.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;

use chopper_world::Heightfield;
use chopper_world::heightfield::SIZE_M;
use chopper_world::math::{Mat4, Vec3};
use chopper_world::models::{Indexed, Model, Placed, index};
use chopper_world::terrain::Look;

use crate::camera::{Camera, Frustum};
use crate::list::{DrawList, Kept, Kind, Lit, Place};
use crate::shadow::Rect;
use crate::weather::{Light, hash};

/// Scenery and units nearer than this are drawn with their materials' texture (`DrawList::fine`).
const FINE_M: f32 = 220.0;

const CELL: f32 = 256.0;
const CELLS: usize = (SIZE_M / CELL) as usize;

/// A face's colour: albedo under ambient light, plus the sun by N.L where the ground is sunlit.
pub fn lit(albedo: [f32; 3], n: Vec3, look: &Look, sunlit: f32) -> [u8; 4] {
    let k = look.ambient + (1.0 - look.ambient) * n.dot(look.sun).max(0.0) * sunlit;
    let c = albedo.map(|a| (a * k * 255.0).clamp(0.0, 255.0) as u8);
    [c[0], c[1], c[2], 255]
}

/// Model-to-world: placed at `pos`, turned to `yaw` (heading: 0 north, positive east), models facing
/// north at yaw 0.
pub fn placement(pos: Vec3, yaw: f32) -> Mat4 {
    Mat4::translation(pos.x, pos.y, pos.z) * Mat4::rotation_y(-yaw)
}

/// A scenery model as the GPU keeps it, once for all its places (`Kind::LitPlaced`): each face's colour
/// in full sun and its own share of its number for the snow in `col`, its normal in `nrm`. Made once:
/// no light, weather or wind changes any of it.
#[derive(Default)]
struct Mesh {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    nrm: Vec<[u8; 4]>,
    idx: Vec<u16>,
    /// Where it is kept on the GPU from frame to frame (its vertices and its indices).
    kept: core::cell::Cell<(Kept, Kept)>,
}

impl Mesh {
    /// `m` indexed; `key` varies which faces the snow takes first.
    fn new(m: &Model, key: u32) -> Self {
        let ix = index(&m.tris);
        let mut col = vec![[0, 0, 0, 255]; ix.pos.len()];
        let mut nrm = vec![[128, 255, 128, 255]; ix.pos.len()];
        for (f, &s) in ix.slot.iter().enumerate() {
            col[s as usize] = Lit::surfaced(m.albedo[f], hash(f as u32, key), crate::surface::guess_scenery(m.albedo[f], m.normal(f)));
            nrm[s as usize] = Lit::normal(m.normal(f), 1.0);
        }
        Self { pos: ix.pos, col, nrm, idx: ix.idx, kept: Default::default() }
    }

    /// At each of `count` kept places from `first`. False if the GPU has no room to keep it.
    fn draw(&self, list: &mut DrawList, first: u32, count: u32) -> bool {
        let (mut v, mut i) = self.kept.get();
        let drawn = list.kept_placed(&mut v, &self.pos, &self.col, &self.nrm, &mut i, &self.idx, first, count);
        self.kept.set((v, i));
        drawn
    }

    fn cast(&self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), first: u32, count: u32) -> bool {
        let (mut v, mut i) = self.kept.get();
        let cast = list.cast_placed(&mut v, &self.pos, &mut i, &self.idx, first, count, rect.light, rect.viewport, offset);
        self.kept.set((v, i));
        cast
    }
}

/// Some of a cell's places: `count` from `first`, all of one model.
struct Run {
    model: usize,
    first: u32,
    count: u32,
}

struct Cell {
    /// Where its scenery stands, by model (`runs`): what the GPU draws the models at.
    places: Vec<Place>,
    runs: Vec<Run>,
    /// Its trees: each one's root and which of `places` it is.
    trees: Vec<(Vec3, u32)>,
    /// How many of them are gone (burnt).
    gone: u32,
    lo: Vec3,
    hi: Vec3,
    /// Where its places are kept on the GPU, and which they are: another `version` when one changed.
    kept: core::cell::Cell<Kept>,
    version: u64,
    /// Its triangles, in the near models and in the far ones.
    near: usize,
    far: usize,
    /// Its far models' edges, for night vision (`wire`): made when first asked for.
    wire: Option<Vec<[[f32; 3]; 2]>>,
}

impl Cell {
    /// The first of its places among the GPU's kept ones, put there if they are not (or not as they
    /// are now). None if there is no room.
    fn at(&self, list: &mut DrawList) -> Option<u32> {
        let mut k = self.kept.get();
        let at = list.keep.places(&mut k, self.version, &self.places);
        self.kept.set(k);
        at
    }
}

/// One unit to draw this frame.
#[derive(Clone, Copy, Debug)]
pub struct Instance<'a> {
    pub model: &'a Model,
    /// Its simple version (`Models::unit_far`), drawn beyond `ObjectRenderer::unit_lod_range` and
    /// always cast into the shadow atlas; none to draw `model` at every distance.
    pub far: Option<&'a Model>,
    pub pos: Vec3,
    pub yaw: f32,
    /// The rotor's angle, radians (the model's spinners turn by it).
    pub rotor: f32,
    /// The rotor at speed: its spinners are drawn as their blur (`Spinner::part`).
    pub blur: bool,
    /// The enemy's (night vision draws it amber), ours, or nobody's.
    pub foe: Option<bool>,
}

/// The player's helicopter: not drawn from inside it, but it casts a shadow, at its full attitude.
#[derive(Clone, Copy, Debug)]
pub struct Own<'a> {
    pub model: &'a Model,
    /// Model to world.
    pub to_world: Mat4,
    pub rotor: f32,
    pub blur: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ObjectStats {
    pub cells: usize,
    pub units: usize,
    pub triangles: usize,
}

pub struct ObjectRenderer {
    cells: Vec<Cell>,
    /// The scenery's models, near and far, as the GPU keeps them.
    near: Vec<Mesh>,
    far: Vec<Mesh>,
    /// What the GPU moves the trees by this frame (`DrawList::wind`).
    wind: [[f32; 4]; crate::weather::WIND],
    look: Look,
    /// Scenery further than this is not drawn, metres.
    pub scenery_range: f32,
    /// Scenery further than this is drawn in its far version.
    pub near_range: f32,
    /// Units further than this are not drawn, metres.
    pub unit_range: f32,
    /// Units further than this are drawn as their far model (`Instance::far`).
    pub unit_lod_range: f32,
    /// Each unit model's indexed mesh, by the model's address (models live as long as the world).
    indexed: HashMap<usize, Indexed>,
    /// Where each unit model's mesh is kept on the GPU (its vertices and its indices), likewise, and
    /// each face's colour and normal as the GPU lights them (`Kind::Lit`), made when it is first drawn.
    kept: HashMap<usize, (Kept, Kept)>,
    paint: HashMap<usize, (Vec<[u8; 4]>, Vec<[u8; 4]>)>,
    /// Each unit model's radius, likewise.
    radius: HashMap<usize, f32>,
    /// The weather's light (None: the clear sky's, everything as baked).
    pub light: Option<Light>,
    pub stats: ObjectStats,
}

impl ObjectRenderer {
    /// Puts `placed` scenery (`near` and `far` models by index) into cells: each cell the places of its
    /// models, each place with the terrain's shadow where it stands. `look`'s sun lights them.
    pub fn new(near: &[Model], far: &[Model], placed: &[Placed], hf: &Heightfield, look: Look) -> Self {
        let tree = chopper_world::models::scenery::TREE;
        let mut grid: Vec<Vec<&Placed>> = (0..CELLS * CELLS).map(|_| Vec::new()).collect();
        for p in placed {
            let (ci, cj) = ((p.pos.x / CELL) as usize, (p.pos.z / CELL) as usize);
            if ci < CELLS && cj < CELLS {
                grid[cj * CELLS + ci].push(p);
            }
        }
        let cells = grid
            .into_iter()
            .filter(|c| !c.is_empty())
            .map(|mut here| {
                here.sort_by_key(|p| p.model);
                let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
                let mut cell = Cell { places: Vec::new(), runs: Vec::new(), trees: Vec::new(), gone: 0, lo, hi, kept: Default::default(), version: 0, near: 0, far: 0, wire: None };
                for p in here {
                    let at = Place::new(&placement(p.pos, p.yaw), hf.sunlit(p.pos.x, p.pos.z), p.model == tree);
                    for v in near[p.model].tris.iter().flatten() {
                        let [x, y, z] = at.point((*v).into());
                        lo = Vec3::new(lo.x.min(x), lo.y.min(y), lo.z.min(z));
                        hi = Vec3::new(hi.x.max(x), hi.y.max(y), hi.z.max(z));
                    }
                    let k = cell.places.len() as u32;
                    if p.model == tree {
                        cell.trees.push((p.pos, k));
                    }
                    match cell.runs.last_mut() {
                        Some(r) if r.model == p.model => r.count += 1,
                        _ => cell.runs.push(Run { model: p.model, first: k, count: 1 }),
                    }
                    cell.places.push(at);
                    cell.near += near[p.model].tris.len();
                    cell.far += far[p.model].tris.len();
                }
                Cell { lo, hi, ..cell }
            })
            .collect();
        Self {
            cells,
            near: near.iter().enumerate().map(|(k, m)| Mesh::new(m, k as u32)).collect(),
            far: far.iter().enumerate().map(|(k, m)| Mesh::new(m, k as u32)).collect(),
            wind: [[0.0; 4]; crate::weather::WIND],
            look,
            scenery_range: 2500.0,
            near_range: 900.0,
            unit_range: 4000.0,
            unit_lod_range: 400.0,
            indexed: HashMap::new(),
            kept: HashMap::new(),
            paint: HashMap::new(),
            radius: HashMap::new(),
            light: None,
            stats: ObjectStats::default(),
        }
    }

    /// What the trees move by this frame, for the GPU to bend them by (`placed.glsl`, which does what
    /// `Environment::bend` says), and which of them are burnt: those are gone, from the picture and from
    /// the shadows. No vertex is touched: a tree that burns or grows back is one place put again.
    pub(crate) fn vegetation(&mut self, eye: Vec3, env: &crate::environment::Environment, time: f32) {
        let wind = env.wind * env.flutter;
        self.wind[0] = [wind.x, wind.y, wind.z, time];
        self.wind[1] = [eye.x, eye.y, eye.z, env.detail.wind_range];
        for (to, ring) in self.wind[2..].iter_mut().zip(&env.wake.rings) {
            *to = [ring.at.x, ring.at.z, ring.radius, if env.managed { ring.power } else { 0.0 }];
        }
        for cell in &mut self.cells {
            if cell.trees.is_empty() || (env.scars.is_empty() && cell.gone == 0) {
                continue;
            }
            let d = eye
                - Vec3::new(
                    eye.x.clamp(cell.lo.x, cell.hi.x),
                    eye.y.clamp(cell.lo.y, cell.hi.y),
                    eye.z.clamp(cell.lo.z, cell.hi.z),
                );
            let seen = !env.scars.is_empty() && d.dot(d) < self.scenery_range * self.scenery_range;
            for &(root, k) in &cell.trees {
                let place = &mut cell.places[k as usize];
                let gone = seen && env.burnt(root);
                if place.is_gone() != gone {
                    place.gone(gone);
                    cell.gone = if gone { cell.gone + 1 } else { cell.gone - 1 };
                    cell.version += 1;
                    cell.wire = None;
                }
            }
        }
    }

    /// What the GPU lights a draw placed by `to_world` by: the weather's light or the clear sky's,
    /// `sunlit` of the sun reaching it, snow lying on it if `snow`.
    fn lit(&self, to_world: &Mat4, sunlit: f32, snow: bool) -> Lit {
        let (ambient, direct, mist) = match &self.light {
            Some(l) => (l.ambient, (1.0 - l.base) * l.sun, l.mist > 0.0),
            None => (self.look.ambient, 1.0 - self.look.ambient, false),
        };
        Lit::placed(to_world, self.look.sun, sunlit, ambient, direct, snow && self.light.is_some(), mist)
    }

    /// Triangles of scenery in all (near versions).
    pub fn scenery_triangles(&self) -> usize {
        self.cells.iter().map(|c| c.near).sum()
    }

    fn indexed(&mut self, m: &Model) -> &Indexed {
        self.indexed.entry(m as *const Model as usize).or_insert_with(|| index(&m.tris))
    }

    fn radius(&mut self, m: &Model) -> Vec3 {
        Vec3::new(1.0, 1.0, 1.0) * *self.radius.entry(m as *const Model as usize).or_insert_with(|| m.radius())
    }

    /// `m` and its spinners at `rotor` as casters into `rect`, placed by `to_box` (the model's space to
    /// the rect's box's).
    fn cast_model(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), to_box: Mat4, m: &Model, rotor: f32, blur: bool) {
        self.cast_one(list, rect, offset, rect.light * to_box, m);
        for s in &m.spinners {
            self.cast_one(list, rect, offset, rect.light * to_box * s.at(rotor), s.part(blur));
        }
    }

    /// `m`'s mesh as a caster by `to_light`: a model's is the same every frame, so it is kept.
    fn cast_one(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), to_light: Mat4, m: &Model) {
        let key = m as *const Model as usize;
        let ix = self.indexed.entry(key).or_insert_with(|| index(&m.tris));
        let (v, i) = self.kept.entry(key).or_default();
        list.cast_kept(v, 0, &ix.pos, i, &ix.idx, to_light, rect.viewport, offset);
    }

    /// Casts the helicopter around the cabin into `rect` (the cockpit's, whose box is in the cabin's eye
    /// space; `cabin_view` is the world to that space): `hull`, its body without glass
    /// (`Models::player_hull`: roof, doors, mast, cowling, boom), and `own`'s rotors at their angle, so the
    /// rotor's shadow meets the mast's and the roof's across the panel.
    pub fn cast_cabin(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), cabin_view: Mat4, own: &Own, hull: &Model) {
        let to_box = cabin_view * own.to_world;
        self.cast_one(list, rect, offset, rect.light * to_box, hull);
        for s in &own.model.spinners {
            self.cast_one(list, rect, offset, rect.light * to_box * s.at(own.rotor), s.part(own.blur));
        }
    }

    /// Casts the scenery and `units` (and `own`, the player's helicopter: a caster only) into `rect`;
    /// with `near` (a point and a distance), only what is within that distance of the point. Returns
    /// whether anything was cast.
    pub fn cast_into(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), units: &[Instance], own: Option<&Own>, near: Option<(Vec3, f32)>) -> bool {
        let mut drew = false;
        let close = |lo: Vec3, hi: Vec3| {
            near.is_none_or(|(p, d)| {
                let q = Vec3::new(p.x.clamp(lo.x, hi.x), p.y.clamp(lo.y, hi.y), p.z.clamp(lo.z, hi.z));
                (q - p).length() <= d
            })
        };
        for cell in &self.cells {
            if rect.covers(cell.lo, cell.hi) && close(cell.lo, cell.hi) {
                let Some(at) = cell.at(list) else {
                    continue;
                };
                for run in &cell.runs {
                    drew |= self.near[run.model].cast(list, rect, offset, at + run.first, run.count);
                }
            }
        }
        for u in units {
            let r = self.radius(u.model);
            if rect.covers(u.pos - r, u.pos + r) && close(u.pos - r, u.pos + r) {
                self.cast_model(list, rect, offset, placement(u.pos, u.yaw), u.far.unwrap_or(u.model), u.rotor, u.blur);
                drew = true;
            }
        }
        if let Some(o) = own {
            let (r, pos) = (self.radius(o.model), o.to_world.transform_point(Vec3::default()));
            if rect.covers(pos - r, pos + r) {
                self.cast_model(list, rect, offset, o.to_world, o.model, o.rotor, o.blur);
                drew = true;
            }
        }
        drew
    }

    /// Draws the scenery and `units` into `list`; leaves the view as its modelview.
    /// The scenery's edges for night vision: each cell within `range` of `eye` that `frustum` sees hands
    /// `f` its far mesh's edges and its number (the edges are made the first time, two cells a frame at
    /// most: the rest come in the frames after).
    pub fn wire(&mut self, eye: Vec3, range: f32, frustum: &Frustum, f: &mut dyn FnMut(&[[[f32; 3]; 2]], u32)) {
        let mut made = 0;
        let far = &self.far;
        for (k, cell) in self.cells.iter_mut().enumerate() {
            let near = Vec3::new(eye.x.clamp(cell.lo.x, cell.hi.x), eye.y.clamp(cell.lo.y, cell.hi.y), eye.z.clamp(cell.lo.z, cell.hi.z));
            if (near - eye).length() > range || !frustum.sees(cell.lo, cell.hi) {
                continue;
            }
            if cell.wire.is_none() {
                if made == 2 {
                    continue;
                }
                made += 1;
                // (Its far models where they stand, less the trees that are gone.)
                let tris = cell.runs.iter().flat_map(|run| {
                    let m = &far[run.model];
                    cell.places[run.first as usize..(run.first + run.count) as usize]
                        .iter()
                        .filter(|at| !at.is_gone())
                        .flat_map(move |at| m.idx.chunks_exact(3).map(move |t| [at.point(m.pos[t[0] as usize]), at.point(m.pos[t[1] as usize]), at.point(m.pos[t[2] as usize])]))
                });
                cell.wire = Some(crate::wire::edges_of(tris));
            }
            f(cell.wire.as_deref().unwrap_or(&[]), k as u32);
        }
    }

    pub fn draw(&mut self, list: &mut DrawList, camera: &Camera, frustum: &Frustum, hf: &Heightfield, units: &[Instance]) {
        let mut stats = ObjectStats::default();
        let view = camera.view();
        let distance = |lo: Vec3, hi: Vec3| {
            let c = (lo + hi) * 0.5;
            (c - camera.eye).length() - (hi - lo).length() * 0.5
        };
        list.to_eye(view);
        // (The scenery's places are in the world's space, each with its own share of the sun.)
        list.lit(self.lit(&Mat4::IDENTITY, 1.0, true));
        list.wind = self.wind;
        let (scenery_range, near_range) = (self.scenery_range, self.near_range);
        for cell in self.cells.iter() {
            let d = distance(cell.lo, cell.hi);
            if d < scenery_range && frustum.sees(cell.lo, cell.hi) {
                let (meshes, triangles) = if d < near_range { (&self.near, cell.near) } else { (&self.far, cell.far) };
                list.fine(d < FINE_M);
                let Some(at) = cell.at(list) else {
                    list.limited = true;
                    continue;
                };
                for run in &cell.runs {
                    if !meshes[run.model].draw(list, at + run.first, run.count) {
                        list.limited = true;
                    }
                }
                stats.cells += 1;
                stats.triangles += triangles;
            }
        }
        for u in units {
            let r = self.radius(u.model);
            let d = distance(u.pos - r, u.pos + r);
            if d > self.unit_range || !frustum.sees(u.pos - r, u.pos + r) {
                continue;
            }
            let m = match u.far {
                Some(far) if d > self.unit_lod_range => far,
                _ => u.model,
            };
            let to_world = placement(u.pos, u.yaw);
            let sunlit = hf.sunlit(u.pos.x, u.pos.z);
            list.fine(d < FINE_M);
            stats.triangles += self.draw_lit(list, view, to_world, m, sunlit, true);
            for s in &m.spinners {
                stats.triangles += self.draw_lit(list, view, to_world * s.at(u.rotor), s.part(u.blur), sunlit, false);
            }
            stats.units += 1;
        }
        list.fine(false);
        list.to_eye(view);
        self.stats = stats;
    }

    /// `m` for its placement `to_world`, under modelview `view * to_world`, from where the GPU keeps it
    /// and lit there; snow lies on it if `snow` (not on what spins). Returns its triangles.
    fn draw_lit(&mut self, list: &mut DrawList, view: Mat4, to_world: Mat4, m: &Model, sunlit: f32, snow: bool) -> usize {
        let key = m as *const Model as usize;
        let lit = self.lit(&to_world, sunlit, snow);
        self.indexed(m);
        let ix = &self.indexed[&key];
        let (col, nrm) = self.paint.entry(key).or_insert_with(|| {
            let mut col = vec![[0, 0, 0, 255]; ix.pos.len()];
            let mut nrm = vec![[128, 255, 128, 255]; ix.pos.len()];
            for (k, &s) in ix.slot.iter().enumerate() {
                col[s as usize] = Lit::surfaced(m.albedo[k], hash(k as u32, 5), crate::surface::guess(crate::surface::Thing::Machine, m.albedo[k], m.normal(k)));
                nrm[s as usize] = Lit::normal(m.normal(k), 1.0);
            }
            (col, nrm)
        });
        let (v, i) = self.kept.entry(key).or_default();
        list.to_eye(view * to_world);
        list.lit(lit);
        list.kept(Kind::Lit, v, 0, &ix.pos, col, Some(nrm), i, &ix.idx);
        m.tris.len()
    }
}

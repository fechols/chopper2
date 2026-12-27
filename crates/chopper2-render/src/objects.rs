//! Drawing models (forked from chopperfpga's `chopper-render`): the scenery, baked once into pre-lit meshes per 256 m cell (a near and a far version),
//! and the units, lit face by face each frame from their own orientation. Everything is drawn indexed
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
use crate::list::{DrawList, Kind};
use crate::shadow::Rect;
use crate::weather::{Light, hash};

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

/// What a baked face is lit from (its colour, its normal in the world, how much of the sun the ground
/// lets it have), to light it again in other weather.
type Lit = ([f32; 3], Vec3, f32);

/// An indexed mesh with its colours, ready to draw.
#[derive(Default)]
struct Mesh {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    idx: Vec<u16>,
    /// Each face's colour's place in `col`, and what it is lit from.
    faces: Vec<(u32, Lit)>,
}

impl Mesh {
    /// Faces (world space) and their colours, indexed.
    fn new(tris: &[[Vec3; 3]], colours: &[[u8; 4]], from: &[Lit]) -> Self {
        let ix = index(tris);
        let mut col = vec![[0, 0, 0, 255]; ix.pos.len()];
        for (f, &s) in ix.slot.iter().enumerate() {
            col[s as usize] = colours[f];
        }
        let faces = ix.slot.iter().zip(from).map(|(&s, &l)| (s as u32, l)).collect();
        Self { pos: ix.pos, col, idx: ix.idx, faces }
    }

    /// Lights every face again: in `light`'s weather (`key` varies which faces the snow takes first),
    /// or as baked.
    fn relight(&mut self, light: Option<&Light>, look: &Look, key: u32) {
        for (f, &(slot, (albedo, n, sunlit))) in self.faces.iter().enumerate() {
            self.col[slot as usize] = match light {
                Some(l) => {
                    let [x, y, z] = self.pos[slot as usize];
                    l.face(albedo, n, look.sun, sunlit, crate::weather::snow_key(x, y, z, hash(f as u32, key)), y)
                }
                None => lit(albedo, n, look, sunlit),
            };
        }
    }

    fn draw(&self, list: &mut DrawList) {
        list.indexed(Kind::Flat, &self.pos, &self.col, &self.idx);
    }

    fn cast(&self, list: &mut DrawList, rect: &Rect, offset: (f32, f32)) {
        list.cast(&self.pos, &self.idx, rect.light, rect.viewport, offset);
    }
}

struct Tree {
    at: Vec3,
    near: core::ops::Range<usize>,
    far: core::ops::Range<usize>,
}
struct Cell {
    trees: Vec<Tree>,
    // Only visible animated cells need a second copy of their original positions.
    rest: Option<Vec<[f32;3]>>,
    far_rest: Option<Vec<[f32;3]>>,
    lo: Vec3,
    hi: Vec3,
    near: Mesh,
    far: Mesh,
    /// The light its colours are in (None: as baked).
    lit: Option<Light>,
    /// Its far mesh's edges, for night vision (`wire`): made when first asked for.
    wire: Option<Vec<[[f32; 3]; 2]>>,
}

/// Scenery cells lit again in a frame, at most (the rest wait their turn in the old light).
const RELIGHT: usize = 6;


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
    /// Each unit model's radius, likewise.
    radius: HashMap<usize, f32>,
    col: Vec<[u8; 4]>,
    /// The weather's light (None: the clear sky's, everything as baked).
    pub light: Option<Light>,
    pub stats: ObjectStats,
}

type Faces = (Vec<[Vec3; 3]>, Vec<[u8; 4]>, Vec<Lit>, Vec<[Vec3; 3]>, Vec<[u8; 4]>, Vec<Lit>, Vec<Tree>);

impl ObjectRenderer {
    /// Bakes `placed` scenery (`near` and `far` models by index) into cells, lit by `look` and the
    /// terrain's shadow.
    pub fn new(near: &[Model], far: &[Model], placed: &[Placed], hf: &Heightfield, look: Look) -> Self {
        let mut grid: Vec<Option<Faces>> = (0..CELLS * CELLS).map(|_| None).collect();
        for p in placed {
            let (ci, cj) = ((p.pos.x / CELL) as usize, (p.pos.z / CELL) as usize);
            if ci >= CELLS || cj >= CELLS {
                continue;
            }
            let cell = grid[cj * CELLS + ci].get_or_insert_with(Default::default);
            if p.model==chopper_world::models::scenery::TREE {
                cell.6.push(Tree{at:p.pos,
                    near:cell.0.len()*3..(cell.0.len()+near[p.model].tris.len())*3,
                    far:cell.3.len()*3..(cell.3.len()+far[p.model].tris.len())*3,
                });
            }
            let to_world = placement(p.pos, p.yaw);
            let sunlit = hf.sunlit(p.pos.x, p.pos.z);
            for (m, tris, cols, from) in [(&near[p.model], &mut cell.0, &mut cell.1, &mut cell.2), (&far[p.model], &mut cell.3, &mut cell.4, &mut cell.5)] {
                for (k, t) in m.tris.iter().enumerate() {
                    let n = to_world.transform_dir(m.normal(k));
                    cols.push(lit(m.albedo[k], n, &look, sunlit));
                    from.push((m.albedo[k], n, sunlit));
                    tris.push(t.map(|v| to_world.transform_point(v)));
                }
            }
        }
        let cells = grid
            .into_iter()
            .flatten()
            .map(|(nt, nc, nf, ft, fc, ff,trees)| {
                let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
                for v in nt.iter().flatten() {
                    lo = Vec3::new(lo.x.min(v.x), lo.y.min(v.y), lo.z.min(v.z));
                    hi = Vec3::new(hi.x.max(v.x), hi.y.max(v.y), hi.z.max(v.z));
                }
                Cell { trees, rest:None, far_rest:None, lo, hi, near: Mesh::new(&nt, &nc, &nf), far: Mesh::new(&ft, &fc, &ff), lit: None, wire: None }
            })
            .collect();
        Self {
            cells,
            look,
            scenery_range: 2500.0,
            near_range: 900.0,
            unit_range: 4000.0,
            unit_lod_range: 400.0,
            indexed: HashMap::new(),
            radius: HashMap::new(),
            col: Vec::new(),
            light: None,
            stats: ObjectStats::default(),
        }
    }

    /// Change tree vertices in-place before the shadow and colour passes.
    /// Frame positions always derive from bind pose, including after a camera cut.
    pub(crate) fn vegetation(&mut self, eye: Vec3, env: &crate::environment::Environment, time: f32) {
        let radius = env.detail.wind_range;
        for cell in &mut self.cells {
            if cell.trees.is_empty() {
                continue;
            }
            let d = eye
                - Vec3::new(
                    eye.x.clamp(cell.lo.x, cell.hi.x),
                    eye.y.clamp(cell.lo.y, cell.hi.y),
                    eye.z.clamp(cell.lo.z, cell.hi.z),
                );
            let d2 = d.dot(d);
            let animate = d2 < radius * radius;
            let burnt = !env.scars.is_empty()
                && d2 < self.scenery_range * self.scenery_range
                && cell.trees.iter().any(|tree| env.burnt(tree.at));
            if !animate && !burnt && let Some(rest) = cell.rest.take() {
                cell.near.pos = rest;
            }
            if !burnt && let Some(rest) = cell.far_rest.take() {
                cell.far.pos = rest;
                cell.wire = None;
            }
            if !animate && !burnt {
                continue;
            }
            let rest = cell.rest.get_or_insert_with(|| cell.near.pos.clone());
            // A whole 256 m cell can touch the fringe of the animated area.
            // Reset it in one contiguous copy and only deform the nearby trees.
            cell.near.pos.copy_from_slice(rest);
            for tree in &cell.trees {
                let root = tree.at;
                let charred = burnt && env.burnt(root);
                let delta = root - eye;
                if !charred && delta.dot(delta) >= radius * radius {
                    continue;
                }
                let bend = env.bend(root, time, 0.56 * ((radius - delta.length()) / 90.).clamp(0., 1.));
                let displace = |rest: [f32; 3]| {
                    let [x, y, z] = rest;
                    let height = (y - root.y).max(0.);
                    if charred {
                        // Burnt trees disappear from both colour and shadow geometry.
                        [root.x, root.y, root.z]
                    } else {
                        <[f32; 3]>::from(Vec3::new(x, y, z) + bend * (height * height * 0.085))
                    }
                };
                for &j in &cell.near.idx[tree.near.clone()] {
                    cell.near.pos[j as usize] = displace(rest[j as usize]);
                }
                if charred {
                    let far = cell.far_rest.get_or_insert_with(|| cell.far.pos.clone());
                    for &j in &cell.far.idx[tree.far.clone()] {
                        cell.far.pos[j as usize] = displace(far[j as usize]);
                    }
                    if cell.wire.is_some() {
                        cell.wire = None;
                    }
                }
            }
        }
    }

    /// Lights all the scenery in `light` now (a still, a sudden change; `draw` does a few cells a frame).
    pub fn relight_all(&mut self) {
        let (want, look) = (self.light.map(|l| l.stepped()), self.look);
        for (k, cell) in self.cells.iter_mut().enumerate().filter(|(_, c)| c.lit != want) {
            cell.near.relight(want.as_ref(), &look, k as u32);
            cell.far.relight(want.as_ref(), &look, k as u32);
            cell.lit = want;
        }
    }

    /// Triangles of scenery in all (near versions).
    pub fn scenery_triangles(&self) -> usize {
        self.cells.iter().map(|c| c.near.idx.len() / 3).sum()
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
        let ix = self.indexed(m);
        list.cast(&ix.pos, &ix.idx, rect.light * to_box, rect.viewport, offset);
        for s in &m.spinners {
            let ix = self.indexed(s.part(blur));
            list.cast(&ix.pos, &ix.idx, rect.light * to_box * s.at(rotor), rect.viewport, offset);
        }
    }

    /// Casts the helicopter around the cabin into `rect` (the cockpit's, whose box is in the cabin's eye
    /// space; `cabin_view` is the world to that space): `hull`, its body without glass
    /// (`Models::player_hull`: roof, doors, mast, cowling, boom), and `own`'s rotors at their angle, so the
    /// rotor's shadow meets the mast's and the roof's across the panel.
    pub fn cast_cabin(&mut self, list: &mut DrawList, rect: &Rect, offset: (f32, f32), cabin_view: Mat4, own: &Own, hull: &Model) {
        let to_box = cabin_view * own.to_world;
        let ix = self.indexed(hull);
        list.cast(&ix.pos, &ix.idx, rect.light * to_box, rect.viewport, offset);
        for s in &own.model.spinners {
            let ix = self.indexed(s.part(own.blur));
            list.cast(&ix.pos, &ix.idx, rect.light * to_box * s.at(own.rotor), rect.viewport, offset);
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
                cell.near.cast(list, rect, offset);
                drew = true;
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
                let m = &cell.far;
                cell.wire = Some(crate::wire::edges_of(m.idx.chunks_exact(3).map(|t| [m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]])));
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
        let (want, look, mut relit) = (self.light.map(|l| l.stepped()), self.look, 0);
        let (scenery_range, near_range) = (self.scenery_range, self.near_range);
        for (k, cell) in self.cells.iter_mut().enumerate() {
            let d = distance(cell.lo, cell.hi);
            if d < scenery_range && frustum.sees(cell.lo, cell.hi) {
                // The weather has changed since this cell was lit: light it again (a few a frame).
                if cell.lit != want && relit < RELIGHT {
                    cell.near.relight(want.as_ref(), &look, k as u32);
                    cell.far.relight(want.as_ref(), &look, k as u32);
                    cell.lit = want;
                    relit += 1;
                }
                let mesh = if d < near_range { &cell.near } else { &cell.far };
                // Preserve space for units, nearby island life and effects in the fixed Zeus list.
                if d >= near_range && !list.room(mesh.pos.len() + 80_000, mesh.idx.len() + 100_000) {
                    list.limited = true;
                    continue;
                }
                mesh.draw(list);
                stats.cells += 1;
                stats.triangles += mesh.idx.len() / 3;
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
            stats.triangles += self.draw_lit(list, view, to_world, m, sunlit, true);
            for s in &m.spinners {
                stats.triangles += self.draw_lit(list, view, to_world * s.at(u.rotor), s.part(u.blur), sunlit, false);
            }
            stats.units += 1;
        }
        list.to_eye(view);
        self.stats = stats;
    }

    /// `m` lit face by face for its placement `to_world`, under modelview `view * to_world`; snow lies
    /// on it if `snow` (not on what spins). Returns its triangles.
    fn draw_lit(&mut self, list: &mut DrawList, view: Mat4, to_world: Mat4, m: &Model, sunlit: f32, snow: bool) -> usize {
        let look = self.look;
        let light = self.light.map(|l| if snow { l } else { Light { depth: 0.0, ..l } });
        let mut col = core::mem::take(&mut self.col);
        let ix = self.indexed(m);
        col.clear();
        col.resize(ix.pos.len(), [0, 0, 0, 255]);
        let height = to_world.transform_point(Vec3::default()).y;
        for (k, &s) in ix.slot.iter().enumerate() {
            let n = to_world.transform_dir(m.normal(k));
            col[s as usize] = match &light {
                Some(l) => l.face(m.albedo[k], n, look.sun, sunlit, hash(k as u32, 5), height),
                None => lit(m.albedo[k], n, &look, sunlit),
            };
        }
        list.to_eye(view * to_world);
        list.indexed(Kind::Flat, &ix.pos, &col, &ix.idx);
        self.col = col;
        m.tris.len()
    }
}

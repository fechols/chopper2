//! Drawing the terrain (forked from chopperfpga's `chopper-render`): choose leaves for the eye,
//! cull them to the view, and draw each from the terrain's vertex arrays with its stitch mask's index
//! list; the leaves the sun's shadow box covers as receivers.
//!
//! No vertex is touched once it is made: each is kept on the GPU as it was baked, with its class and
//! its numbers for the weather (`params`), and the GPU lights it by the frame's light
//! (`weather::world`, `Kind::Ground`).
//!
//! Near the eye, level-0 leaves are drawn as their 4 m detail nodes (`chopper_world::detail`), built
//! here as the eye comes near and kept in a small cache (`Detail`): the whole map's would not fit in
//! the Pi's memory.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::HashMap;

use chopper_world::Heightfield;
use chopper_world::heightfield::SIZE_M;
use chopper_world::island::Class;
use chopper_world::math::{Mat4, Vec3};
use chopper_world::terrain::{DetailLeaf, Leaf, Lod, Node, Terrain, albedo, shadowed};

use crate::camera::Camera;
use crate::list::{DrawList, Kept, Kind};
use crate::shadow::{self, ShadowMap};
use crate::weather::{self, Light, Texture, hash, pool_key, snow_key};

/// What the last frame drew.
#[derive(Clone, Copy, Debug, Default)]
pub struct TerrainStats {
    pub leaves: usize,
    pub drawn: usize,
    pub triangles: usize,
    /// Of those, drawn receiving the sun's shadow map.
    pub receivers: usize,
    pub receiver_draws: usize,
    /// 4 m detail nodes drawn, built this frame, and kept.
    pub detail: usize,
    pub detail_built: usize,
    pub detail_kept: usize,
}

/// Terrain to draw: a node's box, its vertices from its first slot, and the indices into them.
pub struct Patch<'a> {
    pub lo: Vec3,
    pub hi: Vec3,
    pub pos: &'a [[f32; 3]],
    /// Each vertex's colour as baked, and its class and numbers for the weather (`params`).
    pub col: &'a [[u8; 4]],
    pub par: &'a [[u8; 4]],
    pub idx: &'a [u16],
    /// Which vertices these are, and which of the template's index lists: what `draw` keeps on the GPU
    /// by. `vertices` of `pos` are the node's.
    of: Of,
    vertices: usize,
    list: (bool, u8),
}

/// Whose vertices a patch's are: a node of the terrain's, or an entry of the detail's.
#[derive(Clone, Copy)]
enum Of {
    Node(usize),
    Detail(usize),
}

/// Where the terrain is kept on the GPU from frame to frame (`DrawList::kept`): each node's vertices
/// and each detail entry's, and the template's index lists (the sea's and the land's, by mask).
#[derive(Default)]
struct KeptTerrain {
    nodes: Vec<Kept>,
    detail: Vec<Kept>,
    lists: [Vec<Kept>; 2],
}

/// 4 m detail nodes kept at most, and built in a frame at most (each well under 0.1 ms; until a level-0
/// square's four are built it is drawn as it was).
const DETAIL_CAP: usize = 512;
const DETAIL_BUILDS: usize = 24;

/// The 4 m detail nodes built so far, each in its entry's slots (`Terrain::template.slots()` an entry),
/// with its numbers for the weather, as the terrain's own.
#[derive(Default)]
struct Detail {
    slots: usize,
    nodes: Vec<Node>,
    keys: Vec<(u16, u16)>,
    /// The frame each entry was last wanted in.
    used: Vec<u32>,
    index: HashMap<(u16, u16), usize>,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    class: Vec<u8>,
    par: Vec<[u8; 4]>,
    frame: u32,
    /// Which build each entry holds, of all there were: another node's vertices are other vertices.
    built: Vec<u32>,
    builds: u32,
}

impl Detail {
    /// Builds detail node (`x`, `z`) into a free entry, or the one wanted longest ago (not this frame);
    /// false if there is none to take.
    fn build(&mut self, terrain: &Terrain, hf: &Heightfield, x: u16, z: u16) -> bool {
        let slots = terrain.template.slots();
        let k = if self.nodes.len() < DETAIL_CAP {
            self.slots = slots;
            let n = self.nodes.len() * slots;
            for v in [&mut self.col, &mut self.par] {
                v.resize(n + slots, [0; 4]);
            }
            self.pos.resize(n + slots, [0.0; 3]);
            self.class.resize(n + slots, 0);
            self.nodes.push(terrain.nodes[0]);
            self.keys.push((x, z));
            self.used.push(0);
            self.built.push(0);
            self.nodes.len() - 1
        } else {
            match (0..self.nodes.len()).filter(|&k| self.used[k] != self.frame).min_by_key(|&k| self.used[k]) {
                Some(k) => {
                    self.index.remove(&self.keys[k]);
                    k
                }
                None => return false,
            }
        };
        let s = k * slots..(k + 1) * slots;
        let node = terrain.build_detail(hf, x, z, &mut self.pos[s.clone()], &mut self.col[s.clone()], &mut self.class[s.clone()]);
        // (With the slots' own snow, a little apart from the terrain's.)
        params(&self.pos, &self.class, &mut self.par, s, 0x4000_0000);
        self.nodes[k] = node;
        self.keys[k] = (x, z);
        self.used[k] = self.frame;
        self.builds += 1;
        self.built[k] = self.builds;
        self.index.insert((x, z), k);
        true
    }
}

pub struct TerrainRenderer {
    lod: Lod,
    leaves: Vec<Leaf>,
    /// Outer sea squares (bounds), and this frame's visible ones as triangles.
    squares: Vec<(Vec3, Vec3)>,
    sea: Vec<[f32; 3]>,
    /// All of them as triangles, where they are few enough to draw every frame: kept on the GPU (what
    /// is out of view costs it nothing to speak of, and the CPU nothing at all).
    sea_all: Option<Vec<[f32; 3]>>,
    sea_kept: Kept,
    sea_col: Vec<[u8; 4]>,
    sea_par: Vec<[u8; 4]>,
    /// Every vertex's class and numbers for the weather (`params`), as `Terrain::col`: each node's are
    /// made when it is first drawn (`keyed`), and never again.
    par: Vec<[u8; 4]>,
    keyed: Vec<bool>,
    /// Each class's colour in shadow as baked, and the light the GPU lights the ground by (None: as
    /// baked).
    palette: Vec<[u8; 4]>,
    light: Option<Light>,
    /// How much of the ground's texture shows (none until `set_texture`).
    texture: Texture,
    /// The 4 m detail near the eye (when the heightfield has it), and this frame's detail leaves.
    detail: Detail,
    detail_leaves: Vec<DetailLeaf>,
    kept: KeptTerrain,
    pub stats: TerrainStats,
}

/// Slots `range` of `pos`/`class` for the weather, into `par`: each vertex's class, its number for the
/// snow (`snow_key`; `salt` apart in its hash from other arrays' slots) and its number for puddles
/// (`pool_key`), each a byte. Made once: the GPU lights the vertex by them in any weather.
fn params(pos: &[[f32; 3]], class: &[u8], par: &mut [[u8; 4]], range: core::ops::Range<usize>, salt: u32) {
    let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    for i in range {
        let [x, y, z] = pos[i];
        // Water stands only where the ground is level: by the next point of the node's grid.
        let level = pos.get(i + 1).is_none_or(|&[nx, ny, nz]| {
            let d = (nx - x).hypot(nz - z);
            d > 70.0 || (ny - y).abs() <= 0.05 * d
        });
        let pool = if level { pool_key(x, z) } else { 1.0 };
        let key = snow_key(x, y, z, hash((i as u32).wrapping_add(salt), 77));
        par[i] = [class[i].min(Class::ALL.len() as u8 - 1), byte(key), byte(pool), 0];
    }
}

/// The sea beyond the map, in `SQUARE` m squares out to `REACH` m past each edge, overlapping the map's own
/// border sea by `OVERLAP` m half a metre down (same colour), so a sub-pixel seam shows water, not sky.
/// Fog is worked out per vertex, so the squares are small enough for it to fade evenly to the horizon.
const REACH: f32 = 12_000.0;
const SQUARE: f32 = 2_000.0;
const OVERLAP: f32 = 256.0;
const SEA_Y: f32 = -0.5;

impl TerrainRenderer {
    pub fn new(split: f32) -> Self {
        let mut squares = Vec::new();
        let n = ((SIZE_M + 2.0 * REACH) / SQUARE).ceil() as i32;
        let (inner_lo, inner_hi) = (OVERLAP, SIZE_M - OVERLAP);
        for j in 0..n {
            for i in 0..n {
                let (x0, z0) = (-REACH + i as f32 * SQUARE, -REACH + j as f32 * SQUARE);
                let (x1, z1) = (x0 + SQUARE, z0 + SQUARE);
                // Clip each square against the map's interior: keep the parts outside it.
                let xs = [x0, x0.max(inner_lo).min(x1), x1.min(inner_hi).max(x0), x1];
                let zs = [z0, z0.max(inner_lo).min(z1), z1.min(inner_hi).max(z0), z1];
                for b in 0..3 {
                    for a in 0..3 {
                        let (ax, bx, az, bz) = (xs[a], xs[a + 1], zs[b], zs[b + 1]);
                        if bx - ax < 0.5 || bz - az < 0.5 {
                            continue;
                        }
                        let inside = ax >= inner_lo && bx <= inner_hi && az >= inner_lo && bz <= inner_hi;
                        if !inside {
                            squares.push((Vec3::new(ax, SEA_Y, az), Vec3::new(bx, SEA_Y, bz)));
                        }
                    }
                }
            }
        }
        let c = albedo(Class::Water);
        let col = [(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, 255];
        Self {
            lod: Lod::new(split),
            leaves: Vec::new(),
            sea_all: (squares.len() * 6 <= 6 * 4096).then(|| {
                squares.iter().flat_map(|&(lo, hi)| {
                    let q = [[lo.x, SEA_Y, lo.z], [lo.x, SEA_Y, hi.z], [hi.x, SEA_Y, hi.z], [hi.x, SEA_Y, lo.z]];
                    [q[0], q[1], q[2], q[0], q[2], q[3]]
                }).collect()
            }),
            sea_kept: Kept::default(),
            squares,
            sea: Vec::new(),
            sea_col: vec![col; 6 * 4096],
            // (Water, where no puddle stands: the GPU gives it the sky's brightness.)
            sea_par: vec![[Class::Water as u8, 0, 255, 0]; 6 * 4096],
            par: Vec::new(),
            keyed: Vec::new(),
            palette: Vec::new(),
            light: None,
            texture: Texture::default(),
            detail: Detail::default(),
            detail_leaves: Vec::new(),
            kept: KeptTerrain::default(),
            stats: TerrainStats::default(),
        }
    }

    pub fn set_split(&mut self, split: f32) {
        self.lod.split = split;
    }

    /// How much of the ground's texture shows from the next `draw` on.
    pub fn set_texture(&mut self, texture: Texture) {
        self.texture = texture;
    }

    /// The leaves chosen in the last `draw` (before culling to the view).
    pub fn leaves(&self) -> &[Leaf] {
        &self.leaves
    }

    /// Each class's colour in shadow, as bytes.
    pub fn palette(terrain: &Terrain) -> Vec<[u8; 4]> {
        Class::ALL.iter().map(|&c| shadow::shade(shadowed(c, &terrain.look))).collect()
    }

    /// The terrain's light (None: as baked) from the next `draw` on. The GPU lights every vertex by it
    /// (`weather::world`): nothing is re-coloured, here or in `draw`, whatever the weather does.
    pub fn weather(&mut self, light: Option<&Light>) {
        self.light = light.copied();
    }

    /// Builds the detail nodes the level-0 leaves near the eye want (nearest first, `DETAIL_BUILDS` at
    /// most), then marks the leaves whose detail is ready.
    fn select_detail(&mut self, terrain: &Terrain, hf: &Heightfield, eye: Vec3) {
        self.detail_leaves.clear();
        if !hf.detail {
            return;
        }
        let d = &mut self.detail;
        d.frame = d.frame.wrapping_add(1);
        let mut wanted: Vec<(f32, u16, u16)> = Vec::new();
        for leaf in &self.leaves {
            let node = &terrain.nodes[leaf.node as usize];
            if node.level == 0 && self.lod.wants_detail(terrain, eye, node.x, node.z) {
                let (x, z) = node.origin();
                let d2 = (x + node.size() * 0.5 - eye.x).powi(2) + (z + node.size() * 0.5 - eye.z).powi(2);
                wanted.push((d2, node.x, node.z));
            }
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut built = 0;
        for &(_, x, z) in &wanted {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let key = (2 * x + dx, 2 * z + dz);
                if let Some(&k) = d.index.get(&key) {
                    d.used[k] = d.frame;
                } else if built < DETAIL_BUILDS && d.build(terrain, hf, key.0, key.1) {
                    built += 1;
                }
            }
        }
        let index = &d.index;
        self.lod.detail(terrain, eye, |x, z| index.contains_key(&(x, z)), &mut self.leaves, &mut self.detail_leaves);
        self.stats.detail_built = built;
        self.stats.detail_kept = d.nodes.len();
    }

    /// What was drawn in the last `draw`: the leaves (those drawn as detail left out) and the detail
    /// nodes.
    pub fn patches<'a>(&'a self, terrain: &'a Terrain) -> impl Iterator<Item = Patch<'a>> + 'a {
        let slots = terrain.template.slots();
        let leaves = self.leaves.iter().filter(|l| !l.detailed).map(move |leaf| {
            let node = &terrain.nodes[leaf.node as usize];
            let (lo, hi) = node.bounds();
            let first = node.first as usize;
            let vertices = slots.min(terrain.pos.len() - first);
            Patch { lo, hi, pos: &terrain.pos[first..], col: &terrain.col[first..], par: &self.par[first..], idx: terrain.indices(*leaf), of: Of::Node(leaf.node as usize), vertices, list: (node.sea, leaf.mask) }
        });
        let d = &self.detail;
        let detail = self.detail_leaves.iter().filter_map(move |leaf| {
            let &k = d.index.get(&(leaf.x, leaf.z))?;
            let node = &d.nodes[k];
            let (lo, hi) = node.bounds();
            let first = k * d.slots;
            Some(Patch { lo, hi, pos: &d.pos[first..], col: &d.col[first..], par: &d.par[first..], idx: terrain.mask_indices(node.sea, leaf.mask), of: Of::Detail(k), vertices: d.slots, list: (node.sea, leaf.mask) })
        });
        leaves.chain(detail)
    }

    /// Draws the terrain and the sea round it for `camera` into `list`, in the world's space; the
    /// leaves the shadow's world box covers receive it (when it holds anything).
    pub fn draw(&mut self, list: &mut DrawList, terrain: &Terrain, hf: &Heightfield, camera: &Camera, shadow: Option<&ShadowMap>) {
        if self.palette.is_empty() {
            self.palette = Self::palette(terrain);
        }
        list.world = weather::world(self.light.as_ref(), &self.palette, self.texture);
        if let Some(s) = shadow {
            list.receive(s.world_receive());
        }
        self.lod.select(terrain, camera.eye, &mut self.leaves);
        self.select_detail(terrain, hf, camera.eye);
        let frustum = camera.frustum();
        let mut stats = TerrainStats { leaves: self.leaves.len(), detail_built: self.stats.detail_built, detail_kept: self.stats.detail_kept, ..Default::default() };
        self.sea.clear();
        let slack = Vec3::new(0.0, 1.0, 0.0);
        match &self.sea_all {
            // Every square, in view or not: the same pixels, and nothing to make or copy.
            Some(all) => list.kept_plain(Kind::GroundFlat, &mut self.sea_kept, 0, all, &self.sea_col[..all.len()], Some(&self.sea_par[..all.len()])),
            None => {
                for &(lo, hi) in &self.squares {
                    if self.sea.len() + 6 <= self.sea_col.len() && frustum.sees(lo - slack, hi + slack) {
                        let q = [[lo.x, SEA_Y, lo.z], [lo.x, SEA_Y, hi.z], [hi.x, SEA_Y, hi.z], [hi.x, SEA_Y, lo.z]];
                        self.sea.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
                    }
                }
                list.plain_shaded(Kind::GroundFlat, &self.sea, &self.sea_col, &self.sea_par);
            }
        }
        stats.detail = self.detail_leaves.len();
        // The numbers for the weather of the nodes in view that have none yet (a node's are made once).
        if self.par.len() != terrain.col.len() {
            self.par = vec![[0; 4]; terrain.col.len()];
            self.keyed = vec![false; terrain.nodes.len()];
        }
        let slots = terrain.template.slots();
        for leaf in self.leaves.iter().filter(|l| !l.detailed) {
            let k = leaf.node as usize;
            let node = &terrain.nodes[k];
            let (lo, hi) = node.bounds();
            if !self.keyed[k] && frustum.sees(lo - Vec3::new(1.0, 1.0, 1.0), hi + Vec3::new(1.0, 1.0, 1.0)) {
                let first = node.first as usize;
                params(&terrain.pos, &terrain.class, &mut self.par, first..(first + slots).min(terrain.col.len()), 0);
                self.keyed[k] = true;
            }
        }
        let world = shadow;
        let first = list.draws.len();
        self.put(list, terrain, |p| {
            // A little slack: the leaf's faces are exactly inside, but cull conservatively.
            if !frustum.sees(p.lo - Vec3::new(1.0, 1.0, 1.0), p.hi + Vec3::new(1.0, 1.0, 1.0)) {
                return None;
            }
            stats.drawn += 1;
            stats.triangles += p.idx.len() / 3;
            if world.is_some_and(|s| s.receives(p.lo, p.hi)) {
                stats.receivers += 1;
                stats.receiver_draws += 1;
                Some(Kind::Ground)
            } else {
                Some(Kind::GroundFlat)
            }
        });
        // Those that receive together, then the rest: the GPU changes how it draws once, not at
        // every patch on the shadow box's edge. (All are opaque: their order is nothing to the picture.)
        list.draws[first..].sort_by_key(|d| d.kind != Kind::Ground);
        self.stats = stats;
    }

    /// The helicopter's own sharp shadow on the ground just drawn: the patches its box covers, drawn
    /// again from where the GPU keeps them, over themselves and only inside its rect
    /// (`Kind::GroundOwn`). The triangles drawn.
    pub fn draw_own(&mut self, list: &mut DrawList, terrain: &Terrain, camera: &Camera, shadow: &ShadowMap) -> usize {
        let frustum = camera.frustum();
        let mut triangles = 0;
        list.receive(shadow.own.receive(Mat4::IDENTITY));
        self.put(list, terrain, |p| {
            // (As `draw` culls them: only what it drew has its numbers, and is kept.)
            if !shadow.own.covers(p.lo, p.hi) || !frustum.sees(p.lo - Vec3::new(1.0, 1.0, 1.0), p.hi + Vec3::new(1.0, 1.0, 1.0)) {
                return None;
            }
            triangles += p.idx.len() / 3;
            Some(Kind::GroundOwn)
        });
        triangles
    }

    /// Draws the patches `kind` gives a kind, each from where the GPU keeps it: a node's vertices and
    /// each index list stay there while they are drawn, whatever the light (a detail entry's are
    /// other vertices when it holds another build).
    fn put(&mut self, list: &mut DrawList, terrain: &Terrain, mut kind: impl FnMut(&Patch) -> Option<Kind>) {
        let mut kept = core::mem::take(&mut self.kept);
        if kept.nodes.len() != terrain.nodes.len() {
            kept.nodes = vec![Kept::default(); terrain.nodes.len()];
        }
        kept.detail.resize(self.detail.nodes.len(), Kept::default());
        for lists in &mut kept.lists {
            lists.resize(256, Kept::default());
        }
        for p in self.patches(terrain) {
            let Some(kind) = kind(&p) else { continue };
            let (v, stamp) = match p.of {
                Of::Node(k) => (&mut kept.nodes[k], 0),
                Of::Detail(k) => (&mut kept.detail[k], self.detail.built[k] as u64),
            };
            let i = &mut kept.lists[p.list.0 as usize][p.list.1 as usize];
            let n = p.vertices;
            list.kept(kind, v, stamp, &p.pos[..n], &p.col[..n], Some(&p.par[..n]), i, p.idx);
        }
        self.kept = kept;
    }
}

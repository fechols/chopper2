//! Drawing the terrain (forked from chopperfpga's `chopper-render`): choose leaves for the eye,
//! cull them to the view, and draw each from the terrain's vertex arrays with its stitch mask's index
//! list; the leaves the sun's shadow box covers as receivers, each face with its class's colour in shadow.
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
use chopper_world::math::Vec3;
use chopper_world::terrain::{DetailLeaf, Leaf, Lod, Node, Terrain, albedo, shadowed};

use crate::camera::Camera;
use crate::list::{DrawList, Kind};
use crate::shadow::{self, ShadowMap};
use crate::weather::{Light, hash, pool_key, snow_key};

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
    pub col: &'a [[u8; 4]],
    pub shade: &'a [[u8; 4]],
    pub idx: &'a [u16],
}

/// 4 m detail nodes kept at most, and built in a frame at most (each well under 0.1 ms; until a level-0
/// square's four are built it is drawn as it was).
const DETAIL_CAP: usize = 512;
const DETAIL_BUILDS: usize = 24;

/// The 4 m detail nodes built so far, each in its entry's slots (`Terrain::template.slots()` an entry),
/// with its colours in shadow and in the weather, as the terrain's own.
#[derive(Default)]
struct Detail {
    slots: usize,
    nodes: Vec<Node>,
    keys: Vec<(u16, u16)>,
    /// The frame each entry was last wanted in, and the light version its weather colours are in.
    used: Vec<u32>,
    lit: Vec<u32>,
    index: HashMap<(u16, u16), usize>,
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    class: Vec<u8>,
    shade: Vec<[u8; 4]>,
    w_col: Vec<[u8; 4]>,
    w_shade: Vec<[u8; 4]>,
    frame: u32,
}

impl Detail {
    /// Builds detail node (`x`, `z`) into a free entry, or the one wanted longest ago (not this frame);
    /// false if there is none to take.
    fn build(&mut self, terrain: &Terrain, hf: &Heightfield, palette: &[[u8; 4]], x: u16, z: u16) -> bool {
        let slots = terrain.template.slots();
        let k = if self.nodes.len() < DETAIL_CAP {
            self.slots = slots;
            let n = self.nodes.len() * slots;
            for v in [&mut self.col, &mut self.shade, &mut self.w_col, &mut self.w_shade] {
                v.resize(n + slots, [0; 4]);
            }
            self.pos.resize(n + slots, [0.0; 3]);
            self.class.resize(n + slots, 0);
            self.nodes.push(terrain.nodes[0]);
            self.keys.push((x, z));
            self.used.push(0);
            self.lit.push(0);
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
        for i in s {
            self.shade[i] = palette[(self.class[i] as usize).min(palette.len() - 1)];
            self.w_col[i] = self.col[i];
            self.w_shade[i] = self.shade[i];
        }
        self.nodes[k] = node;
        self.keys[k] = (x, z);
        self.used[k] = self.frame;
        self.lit[k] = 0;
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
    sea_col: Vec<[u8; 4]>,
    /// The sea's colour as baked.
    sea_base: [u8; 4],
    /// Every vertex's face's colour in shadow (by its class), as `Terrain::col`: made at the first draw.
    shade: Vec<[u8; 4]>,
    /// The colours in the weather (`weather`): `col` and `shade` as the sky's light and the snow have
    /// them, each node's re-coloured when it is next drawn; used while `weathered`.
    w_col: Vec<[u8; 4]>,
    w_shade: Vec<[u8; 4]>,
    weathered: bool,
    /// The light the colours are brought to (in steps: `Light::stepped`); `version` counts its changes,
    /// and `node_lit` is the version each node's colours are in (0: never coloured).
    lit_for: Option<Light>,
    version: u32,
    node_lit: Vec<u32>,
    /// The 4 m detail near the eye (when the heightfield has it), and this frame's detail leaves.
    detail: Detail,
    detail_leaves: Vec<DetailLeaf>,
    pub stats: TerrainStats,
}

/// Brings slots `range` of `pos`/`col`/`class` to `light`, into `w_col` and `w_shade` (`salt` apart in
/// the snow's hash from other arrays' slots).
#[allow(clippy::too_many_arguments)]
fn relight_slots(light: &Light, pos: &[[f32; 3]], col: &[[u8; 4]], class: &[u8], w_col: &mut [[u8; 4]], w_shade: &mut [[u8; 4]], range: core::ops::Range<usize>, salt: u32) {
    for i in range {
        let class = Class::ALL[(class[i] as usize).min(Class::ALL.len() - 1)];
        let [x, y, z] = pos[i];
        // Water stands only where the ground is level: by the next point of the node's grid.
        let level = pos.get(i + 1).is_none_or(|&[nx, ny, nz]| {
            let d = (nx - x).hypot(nz - z);
            d > 70.0 || (ny - y).abs() <= 0.05 * d
        });
        let pool = if level { pool_key(x, z) } else { 1.0 };
        let (c, s) = light.ground(col[i], class, snow_key(x, y, z, hash((i as u32).wrapping_add(salt), 77)), pool, y);
        // (The class stays in the colour's alpha, as baked.)
        w_col[i] = [c[0], c[1], c[2], col[i][3]];
        w_shade[i] = shadow::shade(s);
    }
}

/// Nodes re-coloured in a frame for a light one step on from theirs, at most (the rest are drawn a
/// frame or two longer in the step before: a step is too small to see). A node further behind is
/// re-coloured at once, whatever the count.
const RELIGHT: usize = 24;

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
            squares,
            sea: Vec::new(),
            sea_col: vec![col; 6 * 4096],
            sea_base: col,
            shade: Vec::new(),
            w_col: Vec::new(),
            w_shade: Vec::new(),
            weathered: false,
            lit_for: None,
            version: 1,
            node_lit: Vec::new(),
            detail: Detail::default(),
            detail_leaves: Vec::new(),
            stats: TerrainStats::default(),
        }
    }

    pub fn set_split(&mut self, split: f32) {
        self.lod.split = split;
    }

    /// The leaves chosen in the last `draw` (before culling to the view).
    pub fn leaves(&self) -> &[Leaf] {
        &self.leaves
    }

    /// Each class's colour in shadow, as bytes.
    pub fn palette(terrain: &Terrain) -> Vec<[u8; 4]> {
        Class::ALL.iter().map(|&c| shadow::shade(shadowed(c, &terrain.look))).collect()
    }

    fn bake_shade(&mut self, terrain: &Terrain) {
        if self.shade.is_empty() {
            let palette = Self::palette(terrain);
            self.shade = terrain.class.iter().map(|&c| palette[(c as usize).min(palette.len() - 1)]).collect();
        }
    }

    /// Room for the weather's colours (as much again as the baked ones), made now and not in the frame
    /// the weather first shows.
    pub fn prepare(&mut self, terrain: &Terrain) {
        self.bake_shade(terrain);
        if self.w_col.is_empty() {
            self.w_col.clone_from(&terrain.col);
            self.w_shade.clone_from(&self.shade);
            self.node_lit = vec![0; terrain.nodes.len()];
        }
    }

    /// The terrain's colours in `light` (None: as baked) from the next `draw` on. Nothing is re-coloured
    /// here: `draw` re-colours the nodes it draws whose colours are in an older light (`RELIGHT`), so
    /// the cost is that of what is in view, and nothing in settled weather. `all`: whatever is drawn
    /// next is in this light at once (a still, a sudden change).
    pub fn weather(&mut self, terrain: &Terrain, light: Option<&Light>, all: bool) {
        let Some(light) = light.map(Light::stepped) else {
            self.weathered = false;
            self.lit_for = None;
            return;
        };
        self.prepare(terrain);
        if !self.weathered || all {
            // (Coming on, or set suddenly: no node's colours are a step from this.)
            self.weathered = true;
            self.lit_for = Some(light);
            self.version += 2;
        } else if self.lit_for != Some(light) {
            self.lit_for = Some(light);
            self.version += 1;
        }
        let sea = light.ground(self.sea_base, Class::Water, 0.0, 1.0, 0.0).0;
        if self.sea_col[0] != sea {
            self.sea_col.fill(sea);
        }
    }

    /// Re-colours the nodes of `self.leaves` in view whose colours are in an older light.
    fn relight(&mut self, terrain: &Terrain, frustum: &crate::camera::Frustum) {
        let Some(light) = self.lit_for.filter(|_| self.weathered) else { return };
        let (version, slots) = (self.version, terrain.template.slots());
        let mut budget = RELIGHT;
        for leaf in &self.leaves {
            let k = leaf.node as usize;
            let at = self.node_lit[k];
            if at == version {
                continue;
            }
            let node = &terrain.nodes[k];
            let (lo, hi) = node.bounds();
            if !frustum.sees(lo - Vec3::new(1.0, 1.0, 1.0), hi + Vec3::new(1.0, 1.0, 1.0)) {
                continue;
            }
            if at + 1 == version {
                if budget == 0 {
                    continue;
                }
                budget -= 1;
            }
            let first = node.first as usize;
            let range = first..(first + slots).min(terrain.col.len());
            relight_slots(&light, &terrain.pos, &terrain.col, &terrain.class, &mut self.w_col, &mut self.w_shade, range, 0);
            self.node_lit[k] = version;
        }
        // The detail nodes drawn, likewise (with the slots' own snow, a little apart from the terrain's).
        let d = &mut self.detail;
        for leaf in &self.detail_leaves {
            let Some(&k) = d.index.get(&(leaf.x, leaf.z)) else { continue };
            if d.lit[k] == version {
                continue;
            }
            let (lo, hi) = d.nodes[k].bounds();
            if !frustum.sees(lo - Vec3::new(1.0, 1.0, 1.0), hi + Vec3::new(1.0, 1.0, 1.0)) {
                continue;
            }
            if d.lit[k] + 1 == version {
                if budget == 0 {
                    continue;
                }
                budget -= 1;
            }
            let range = k * d.slots..(k + 1) * d.slots;
            relight_slots(&light, &d.pos, &d.col, &d.class, &mut d.w_col, &mut d.w_shade, range, 0x4000_0000);
            d.lit[k] = version;
        }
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
        let palette = Self::palette(terrain);
        let mut built = 0;
        for &(_, x, z) in &wanted {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let key = (2 * x + dx, 2 * z + dz);
                if let Some(&k) = d.index.get(&key) {
                    d.used[k] = d.frame;
                } else if built < DETAIL_BUILDS && d.build(terrain, hf, &palette, key.0, key.1) {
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
    /// nodes, with the colours they were drawn in.
    pub fn patches<'a>(&'a self, terrain: &'a Terrain) -> impl Iterator<Item = Patch<'a>> + 'a {
        let (col, shade) = self.colours(terrain);
        let leaves = self.leaves.iter().filter(|l| !l.detailed).map(move |leaf| {
            let node = &terrain.nodes[leaf.node as usize];
            let (lo, hi) = node.bounds();
            let first = node.first as usize;
            Patch { lo, hi, pos: &terrain.pos[first..], col: &col[first..], shade: &shade[first..], idx: terrain.indices(*leaf) }
        });
        let d = &self.detail;
        let (dcol, dshade) = if self.weathered { (&d.w_col, &d.w_shade) } else { (&d.col, &d.shade) };
        let detail = self.detail_leaves.iter().filter_map(move |leaf| {
            let &k = d.index.get(&(leaf.x, leaf.z))?;
            let node = &d.nodes[k];
            let (lo, hi) = node.bounds();
            let first = k * d.slots;
            Some(Patch { lo, hi, pos: &d.pos[first..], col: &dcol[first..], shade: &dshade[first..], idx: terrain.mask_indices(node.sea, leaf.mask) })
        });
        leaves.chain(detail)
    }

    /// The terrain's colours as drawn: lit, and in shadow (the weather's, or as baked).
    pub fn colours<'a>(&'a self, terrain: &'a Terrain) -> (&'a [[u8; 4]], &'a [[u8; 4]]) {
        if self.weathered { (&self.w_col, &self.w_shade) } else { (&terrain.col, &self.shade) }
    }

    /// Draws the terrain and the sea round it for `camera` into `list`, in the world's space; the
    /// leaves the shadow's world box covers receive it (when it holds anything).
    pub fn draw(&mut self, list: &mut DrawList, terrain: &Terrain, hf: &Heightfield, camera: &Camera, shadow: Option<&ShadowMap>) {
        self.bake_shade(terrain);
        if !self.weathered && self.sea_col[0] != self.sea_base {
            self.sea_col.fill(self.sea_base);
        }
        if let Some(s) = shadow {
            list.receive(s.world_receive());
        }
        self.lod.select(terrain, camera.eye, &mut self.leaves);
        self.select_detail(terrain, hf, camera.eye);
        let frustum = camera.frustum();
        self.relight(terrain, &frustum);
        let mut stats = TerrainStats { leaves: self.leaves.len(), detail_built: self.stats.detail_built, detail_kept: self.stats.detail_kept, ..Default::default() };
        self.sea.clear();
        let slack = Vec3::new(0.0, 1.0, 0.0);
        for &(lo, hi) in &self.squares {
            if self.sea.len() + 6 <= self.sea_col.len() && frustum.sees(lo - slack, hi + slack) {
                let q = [[lo.x, SEA_Y, lo.z], [lo.x, SEA_Y, hi.z], [hi.x, SEA_Y, hi.z], [hi.x, SEA_Y, lo.z]];
                self.sea.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
            }
        }
        list.plain(Kind::Flat, &self.sea, &self.sea_col);
        stats.detail = self.detail_leaves.len();
        for p in self.patches(terrain) {
            // A little slack: the leaf's faces are exactly inside, but cull conservatively.
            if !frustum.sees(p.lo - Vec3::new(1.0, 1.0, 1.0), p.hi + Vec3::new(1.0, 1.0, 1.0)) {
                continue;
            }
            stats.drawn += 1;
            stats.triangles += p.idx.len() / 3;
            if shadow.is_some_and(|s| s.receives(p.lo, p.hi)) {
                stats.receivers += 1;
                stats.receiver_draws += 1;
                list.indexed_shaded(Kind::Receiver, p.pos, p.col, p.shade, p.idx);
            } else {
                list.indexed(Kind::Flat, p.pos, p.col, p.idx);
            }
        }
        self.stats = stats;
    }
}

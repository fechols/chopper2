//! The terrain as meshes for every level of detail, and the choice of which to draw.
//!
//! The map is a quadtree of nodes, each 8 x 8 cells: at level 0 a cell is the heightfield's (8 m, a node
//! 64 m, for the fine grid), and at the top level one node covers the whole map with 2048 m cells. Every node of every level is built once (the whole
//! island stays resident); each frame `Lod::select` picks the leaves to draw.
//!
//! **Flat colours.** Faces are drawn `GL_FLAT`: a triangle takes the colour of its last (provoking)
//! vertex. Every triangle therefore owns one vertex slot: a node's vertex array has two layers of the 9 x 9
//! grid (each cell's two triangles end on different slots) plus extra slots for the triangles that only
//! stitched edges have.
//!
//! **No cracks.** Neighbouring leaves differ by at most one level (`Lod::select` balances them). Along an
//! edge next to a coarser leaf, the finer node collapses each odd edge vertex onto the even one before it,
//! so its edge has exactly the coarser node's vertices. One index list per combination of coarser edges
//! (16) serves every node.
//!
//! **Water.** The drawn surface is the ground or the sea surface (`y = 0`), so the shoreline needs no
//! separate water plane (which would z-fight in D16 depth). Faces under the sea take a water colour by
//! depth; a node that is all deep water is one colour and drawn as a fan from its centre to its edge
//! vertices (at most 32 triangles, keeping the vertices its neighbours' edges have).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

use crate::heightfield::Heightfield;
use crate::island::Class;
use crate::math::Vec3;

/// Cells on a node's side.
pub const NODE_CELLS: usize = 8;
const SIDE: usize = NODE_CELLS + 1;
const LAYER: usize = SIDE * SIDE;
/// Base vertex slots: two layers of the grid.
pub const BASE_SLOTS: usize = 2 * LAYER;

/// Edge bits in a stitch mask: the neighbour on that side is one level coarser.
pub mod edge {
    pub const NORTH: u8 = 1; // z = 0
    pub const EAST: u8 = 2; // x = 8
    pub const SOUTH: u8 = 4; // z = 8
    pub const WEST: u8 = 8; // x = 0
}

/// A grid of ground the nodes are built from: the heightfield's (8 m), or its 4 m detail
/// (`detail::Detail`). Points (`i`, `j`) are `cell_m` apart; a cell's class is its north-west point's.
pub trait Grid: Sync {
    fn cell_m(&self) -> f32;
    /// The ground (the sea bed under the sea).
    fn at(&self, i: usize, j: usize) -> f32;
    /// The drawn surface: the ground, or the sea over it.
    fn surface_at(&self, i: usize, j: usize) -> f32;
    fn class_at(&self, i: usize, j: usize) -> Class;
    fn sun_at(&self, i: usize, j: usize) -> f32;
}

impl Grid for Heightfield {
    fn cell_m(&self) -> f32 {
        self.cell_m
    }
    fn at(&self, i: usize, j: usize) -> f32 {
        Heightfield::at(self, i, j)
    }
    fn surface_at(&self, i: usize, j: usize) -> f32 {
        Heightfield::surface_at(self, i, j)
    }
    fn class_at(&self, i: usize, j: usize) -> Class {
        Heightfield::class_at(self, i, j)
    }
    fn sun_at(&self, i: usize, j: usize) -> f32 {
        Heightfield::sun_at(self, i, j)
    }
}

/// The lighting and colours the terrain is baked with.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// Towards the sun, normalised.
    pub sun: Vec3,
    /// Light in full shadow, as a fraction of full sun.
    pub ambient: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { sun: Vec3::new(-0.62, 0.5, 0.6).normalized(), ambient: 0.32 }
    }
}

/// Base colour of each class in full sun (linear 0..1).
pub fn albedo(class: Class) -> [f32; 3] {
    match class {
        Class::Water => [0.08, 0.24, 0.42],
        Class::Shallow => [0.18, 0.46, 0.58],
        Class::Sand => [0.84, 0.76, 0.52],
        Class::Grass => [0.38, 0.58, 0.22],
        Class::Meadow => [0.52, 0.64, 0.26],
        Class::Forest => [0.17, 0.36, 0.14],
        Class::FieldA => [0.70, 0.64, 0.30],
        Class::FieldB => [0.47, 0.54, 0.20],
        Class::Rock => [0.50, 0.46, 0.42],
        Class::Scree => [0.60, 0.55, 0.47],
        Class::Road => [0.56, 0.46, 0.33],
        Class::Pad => [0.42, 0.42, 0.44],
        Class::PadMark => [0.92, 0.92, 0.88],
        Class::Snow => [0.93, 0.94, 0.96],
        Class::Alpine => [0.48, 0.55, 0.30],
    }
}

/// A face's colour in a dynamic shadow (the sun blocked: ambient light only), by its class. Water is
/// darkened from its colour by depth.
pub fn shadowed(class: Class, look: &Look) -> [f32; 3] {
    let a = albedo(class);
    let k = if class.is_water() { 0.6 } else { look.ambient };
    [a[0] * k, a[1] * k, a[2] * k]
}

/// Water's colour by depth (metres).
fn water(depth: f32) -> [f32; 3] {
    let shallow = [0.30, 0.62, 0.66];
    let mid = albedo(Class::Shallow);
    let deep = albedo(Class::Water);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    if depth < 6.0 {
        mix(shallow, mid, depth / 6.0)
    } else {
        mix(mid, deep, ((depth - 6.0) / 24.0).min(1.0))
    }
}

/// Height above which gentle mountain ground is snow, metres.
const SNOW_LINE: f32 = 480.0;

/// Depth below which a node counts as open sea (one colour, two triangles).
const DEEP: f32 = 30.0;

type GridPoint = (u8, u8);

/// The index lists every node shares.
pub struct Template {
    /// Triangles that only stitched edges have: grid points, provoking last. Slot `BASE_SLOTS + k`.
    pub extras: Vec<[GridPoint; 3]>,
    /// Index list per stitch mask (0..16), u16 indices into a node's vertex array.
    pub masks: Vec<Vec<u16>>,
    /// Open sea, per stitch mask: a fan from the centre to the edge vertices.
    pub sea: Vec<Vec<u16>>,
}

/// Slot of grid point (x, z) in layer 0 or 1.
fn slot(layer: usize, (x, z): GridPoint) -> u16 {
    (layer * LAYER + z as usize * SIDE + x as usize) as u16
}

/// The node's 128 triangles: per cell, A ends on layer 0 of (x+1, z+1) and B on layer 1 of (x, z+1); both
/// wind anticlockwise seen from above (negative `area2`).
fn base_triangles() -> Vec<([GridPoint; 3], u16)> {
    let mut out = Vec::with_capacity(2 * NODE_CELLS * NODE_CELLS);
    for z in 0..NODE_CELLS as u8 {
        for x in 0..NODE_CELLS as u8 {
            out.push(([(x + 1, z), (x, z), (x + 1, z + 1)], slot(0, (x + 1, z + 1))));
            out.push(([(x + 1, z + 1), (x, z), (x, z + 1)], slot(1, (x, z + 1))));
        }
    }
    out
}

/// Twice the signed area in the x-z plane; negative is anticlockwise seen from above.
fn area2(t: &[GridPoint; 3]) -> i32 {
    let p = |k: usize| (t[k].0 as i32, t[k].1 as i32);
    let (a, b, c) = (p(0), p(1), p(2));
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Where a grid point goes when the edges in `mask` are stitched to a coarser neighbour.
fn collapse(mask: u8, (x, z): GridPoint) -> GridPoint {
    let n = NODE_CELLS as u8;
    let (mut x, mut z) = (x, z);
    if (z == 0 && mask & edge::NORTH != 0) || (z == n && mask & edge::SOUTH != 0) {
        x -= x % 2;
    }
    if (x == 0 && mask & edge::WEST != 0) || (x == n && mask & edge::EAST != 0) {
        z -= z % 2;
    }
    (x, z)
}

/// Open sea's triangles for `mask`: every slot has the same colour there, so any provoking vertex will do.
fn sea_fan(mask: u8) -> Vec<u16> {
    let n = NODE_CELLS as u8;
    let mut ring: Vec<GridPoint> = Vec::new();
    let walk = (0..n).map(|x| (x, 0)).chain((0..n).map(|z| (n, z))).chain((1..=n).rev().map(|x| (x, n))).chain((1..=n).rev().map(|z| (0, z)));
    for p in walk {
        let c = collapse(mask, p);
        if ring.last() != Some(&c) && ring.first() != Some(&c) {
            ring.push(c);
        }
    }
    let centre = (n / 2, n / 2);
    let mut idx = Vec::new();
    for k in 0..ring.len() {
        let mut t = [ring[k], ring[(k + 1) % ring.len()], centre];
        if area2(&t) > 0 {
            t.swap(0, 1);
        }
        idx.extend(t.map(|p| slot(0, p)));
    }
    idx
}

impl Template {
    pub fn build() -> Self {
        let base = base_triangles();
        let mut extras: Vec<[GridPoint; 3]> = Vec::new();
        let mut masks = Vec::with_capacity(16);
        for mask in 0..16u8 {
            let mut idx = Vec::with_capacity(base.len() * 3);
            for (tri, provoking) in &base {
                let t = tri.map(|p| collapse(mask, p));
                if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                    continue;
                }
                let last = if t == *tri {
                    *provoking
                } else {
                    let k = extras.iter().position(|e| *e == t).unwrap_or_else(|| {
                        extras.push(t);
                        extras.len() - 1
                    });
                    (BASE_SLOTS + k) as u16
                };
                idx.extend([slot(0, t[0]), slot(0, t[1]), last]);
            }
            masks.push(idx);
        }
        let sea = (0..16u8).map(sea_fan).collect();
        Self { extras, masks, sea }
    }

    /// Vertex slots per node.
    pub fn slots(&self) -> usize {
        BASE_SLOTS + self.extras.len()
    }

    /// Every triangle a node can draw (for colouring): grid points and its provoking slot.
    fn colour_triangles(&self) -> Vec<([GridPoint; 3], u16)> {
        let mut out = base_triangles();
        out.extend(self.extras.iter().enumerate().map(|(k, t)| (*t, (BASE_SLOTS + k) as u16)));
        out
    }
}

/// One node: where its vertices start in the shared arrays, and its bounds.
#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub level: u8,
    pub x: u16,
    pub z: u16,
    /// First vertex in `Terrain::pos` / `col`.
    pub first: u32,
    pub min_y: f32,
    pub max_y: f32,
    pub sea: bool,
    /// Its side, metres.
    pub side_m: f32,
}

impl Node {
    /// Side in metres.
    pub fn size(&self) -> f32 {
        self.side_m
    }
    /// North-west corner (x, z) in metres.
    pub fn origin(&self) -> (f32, f32) {
        (self.x as f32 * self.size(), self.z as f32 * self.size())
    }
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let (x, z) = self.origin();
        let s = self.size();
        (Vec3::new(x, self.min_y, z), Vec3::new(x + s, self.max_y, z + s))
    }
}

pub struct Terrain {
    /// Levels: 0 (finest) to `levels - 1` (one node).
    pub levels: usize,
    /// Level-0 nodes on the map's side.
    pub roots0: usize,
    pub template: Template,
    pub nodes: Vec<Node>,
    pub pos: Vec<[f32; 3]>,
    pub col: Vec<[u8; 4]>,
    /// Each slot's face class (`Class as u8`): what colour it takes in a dynamic shadow (`shadowed`).
    pub class: Vec<u8>,
    pub look: Look,
    /// Every triangle a node can draw, with its provoking slot (for colouring a node).
    tris: Vec<([GridPoint; 3], u16)>,
}

impl Terrain {
    /// No GPU terrain arrays on a flight-only processor.
    pub fn simulation(look: Look) -> Self {
        Self {
            levels: 0,
            roots0: 0,
            template: Template::build(),
            nodes: Vec::new(),
            pos: Vec::new(),
            col: Vec::new(),
            class: Vec::new(),
            look,
            tris: Vec::new(),
        }
    }

    /// Builds every node at every level from `hf` (whose sun should already be baked for `look.sun`).
    pub fn build(hf: &Heightfield, look: Look) -> Self {
        Self::build_from(hf, look, None)
    }

    /// Restore pre-lit faces in template order and each node's min, max
    /// and deep-water flag. Positions come from the original height grid.
    pub fn from_baked(hf: &Heightfield, look: Look, colours: Vec<[u8; 4]>, bounds: &[[f32; 3]]) -> Self {
        Self::build_from(hf, look, Some((colours, bounds)))
    }

    fn build_from(hf: &Heightfield, look: Look, baked: Option<(Vec<[u8; 4]>, &[[f32; 3]])>) -> Self {
        let template = Template::build();
        let tris = template.colour_triangles();
        let slots = template.slots();
        let roots0 = hf.cells / NODE_CELLS;
        assert!(roots0.is_power_of_two() && roots0 * NODE_CELLS == hf.cells);
        let levels = roots0.trailing_zeros() as usize + 1;
        let mut ids = Vec::new();
        for level in 0..levels {
            for z in 0..roots0 >> level {
                for x in 0..roots0 >> level {
                    ids.push((level as u8, x as u16, z as u16));
                }
            }
        }
        // Every node straight into its place in the arrays (a copy of each first, joined after, left
        // the process twice the size: 800 MB with the fine grid).
        let mut pos = vec![[0f32; 3]; ids.len() * slots];
        let (mut col, bounds) = match baked {
            Some((col, bounds)) => {
                assert_eq!(col.len(), ids.len() * slots);
                assert_eq!(bounds.len(), ids.len());
                (col, Some(bounds))
            }
            None => (vec![[0u8; 4]; ids.len() * slots], None),
        };
        let mut class = vec![Class::Water as u8; ids.len() * slots];
        let (all_pos, all_col, all_class) = (crate::par::Shared::new(&mut pos), crate::par::Shared::new(&mut col), crate::par::Shared::new(&mut class));
        let nodes: Vec<Node> = crate::par::map(ids.len(), |k| {
            let (level, x, z) = ids[k];
            // Node k's own `slots` of each.
            let (pos, col, class) = unsafe { (all_pos.part(k * slots, slots), all_col.part(k * slots, slots), all_class.part(k * slots, slots)) };
            let mut node = if let Some(bounds) = bounds {
                // Each point occurs once per layer, plus any extras used to
                // stitch a coarser neighbour. Only read the height once.
                let step = 1usize << level;
                let (i0, j0) = (x as usize * NODE_CELLS * step, z as usize * NODE_CELLS * step);
                for dz in 0..SIDE {
                    let j = j0 + dz * step;
                    for dx in 0..SIDE {
                        let i = i0 + dx * step;
                        pos[dz * SIDE + dx] = [i as f32 * hf.cell_m, hf.height[j * hf.grid + i].max(0.), j as f32 * hf.cell_m];
                    }
                }
                pos.copy_within(0..LAYER, LAYER);
                for (extra, t) in template.extras.iter().enumerate() {
                    pos[BASE_SLOTS + extra] = pos[slot(0, t[2]) as usize];
                }
                for (dst, c) in class.iter_mut().zip(col.iter()) {
                    *dst = c[3];
                }
                let [min_y, max_y, water] = bounds[k];
                Node { level, x, z, first: 0, min_y, max_y, sea: water != 0., side_m: (NODE_CELLS << level) as f32 * hf.cell_m }
            } else {
                build_node(hf, look, &template, &tris, level, x, z, pos, col, class)
            };
            node.first = (k * slots) as u32;
            node
        });
        Self { levels, roots0, template, nodes, pos, col, class, look, tris }
    }

    /// The 4 m detail node (`x`, `z`) (32 m squares, four to a level-0 node) of `hf`, the fine grid the
    /// terrain was built from: its vertices into `pos`, `col` and `class` (`template.slots()` each). Its
    /// `first` is 0, its level 0.
    pub fn build_detail(&self, hf: &Heightfield, x: u16, z: u16, pos: &mut [[f32; 3]], col: &mut [[u8; 4]], class: &mut [u8]) -> Node {
        let grid = crate::detail::Detail { hf };
        build_node(&grid, self.look, &self.template, &self.tris, 0, x, z, pos, col, class)
    }

    /// Indices to draw a node (`sea` or not) with stitch mask `mask`.
    pub fn mask_indices(&self, sea: bool, mask: u8) -> &[u16] {
        let set = if sea { &self.template.sea } else { &self.template.masks };
        &set[mask as usize]
    }

    /// No nodes at all (for tests that draw no ground).
    pub fn empty() -> Self {
        let template = Template::build();
        let tris = template.colour_triangles();
        Self { levels: 0, roots0: 0, template, nodes: Vec::new(), pos: Vec::new(), col: Vec::new(), class: Vec::new(), look: Look::default(), tris }
    }

    /// Nodes on a side at `level`.
    pub fn side(&self, level: usize) -> usize {
        self.roots0 >> level
    }

    /// Index of the first node of `level` in `nodes`.
    pub fn level_offset(&self, level: usize) -> usize {
        (0..level).map(|l| self.side(l) * self.side(l)).sum()
    }

    pub fn node(&self, level: usize, x: usize, z: usize) -> &Node {
        &self.nodes[self.level_offset(level) + z * self.side(level) + x]
    }

    pub fn node_index(&self, level: usize, x: usize, z: usize) -> u32 {
        (self.level_offset(level) + z * self.side(level) + x) as u32
    }

    /// Indices to draw `leaf` with (into its node's vertices).
    pub fn indices(&self, leaf: Leaf) -> &[u16] {
        let set = if self.nodes[leaf.node as usize].sea { &self.template.sea } else { &self.template.masks };
        &set[leaf.mask as usize]
    }

    /// Vertex memory, bytes.
    pub fn bytes(&self) -> usize {
        self.pos.len() * (12 + 4)
    }

    /// Every node as a record for IcarusCE's terrain unit (gpu/model/plum_terrain.h), in `nodes`'
    /// order: each of the 128 cell triangles' colour (its base slot's, class in alpha: a stitched
    /// triangle keeps its cell triangle's colour), the 9 x 9 heights in 1/32 m, the sea flag and the
    /// height range.
    pub fn records(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.nodes.len() * RECORD_BYTES];
        for (node, rec) in self.nodes.iter().zip(out.chunks_exact_mut(RECORD_BYTES)) {
            let first = node.first as usize;
            for (k, (_, provoking)) in base_triangles().iter().enumerate() {
                rec[4 * k..4 * k + 4].copy_from_slice(&self.col[first + *provoking as usize]);
            }
            let (mut qmin, mut qmax) = (u16::MAX, 0u16);
            for z in 0..SIDE as u8 {
                for x in 0..SIDE as u8 {
                    let q = height_q(self.pos[first + slot(0, (x, z)) as usize][1]);
                    let at = RECORD_HEIGHTS + 2 * (z as usize * SIDE + x as usize);
                    rec[at..at + 2].copy_from_slice(&q.to_le_bytes());
                    (qmin, qmax) = (qmin.min(q), qmax.max(q));
                }
            }
            rec[RECORD_FLAGS..RECORD_FLAGS + 2].copy_from_slice(&u16::from(node.sea).to_le_bytes());
            rec[RECORD_FLAGS + 2..RECORD_FLAGS + 4].copy_from_slice(&qmin.to_le_bytes());
            rec[RECORD_FLAGS + 4..RECORD_FLAGS + 6].copy_from_slice(&qmax.to_le_bytes());
        }
        out
    }

    /// A leaf's place for the terrain unit: its north-west grid point and level.
    pub fn grid_origin(&self, leaf: Leaf) -> (u32, u32, u32) {
        let n = &self.nodes[leaf.node as usize];
        let step = (NODE_CELLS as u32) << n.level;
        (n.x as u32 * step, n.z as u32 * step, n.level as u32)
    }
}

/// IcarusCE's terrain records (gpu/model/plum_terrain.h): bytes a node, where the heights and the flags
/// are, and heights a metre.
pub const RECORD_BYTES: usize = 768;
const RECORD_HEIGHTS: usize = 512;
const RECORD_FLAGS: usize = 674;
pub const HEIGHT_Q_PER_M: f32 = 32.0;

/// A surface height as the records hold it: 1/32 m, 0 to 2047.97 m.
pub fn height_q(y: f32) -> u16 {
    (y * HEIGHT_Q_PER_M).round().clamp(0.0, 65535.0) as u16
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
fn build_node<G: Grid>(
    hf: &G,
    look: Look,
    template: &Template,
    tris: &[([GridPoint; 3], u16)],
    level: u8,
    nx: u16,
    nz: u16,
    pos: &mut [[f32; 3]],
    col: &mut [[u8; 4]],
    class: &mut [u8],
) -> Node {
    let step = 1usize << level;
    let (i0, j0) = (nx as usize * NODE_CELLS * step, nz as usize * NODE_CELLS * step);
    let grid = |(x, z): GridPoint| (i0 + x as usize * step, j0 + z as usize * step);
    let world = |p: GridPoint| {
        let (i, j) = grid(p);
        Vec3::new(i as f32 * hf.cell_m(), hf.surface_at(i, j), j as f32 * hf.cell_m())
    };
    let (mut min_y, mut max_y) = (f32::MAX, f32::MIN);
    let mut deepest_shallow = f32::MIN;
    for z in 0..SIDE as u8 {
        for x in 0..SIDE as u8 {
            let p = world((x, z));
            pos[slot(0, (x, z)) as usize] = p.into();
            pos[slot(1, (x, z)) as usize] = p.into();
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
            let (i, j) = grid((x, z));
            deepest_shallow = deepest_shallow.max(hf.at(i, j));
        }
    }
    for (k, t) in template.extras.iter().enumerate() {
        pos[BASE_SLOTS + k] = world(t[2]).into();
    }
    let sea = deepest_shallow < -DEEP;
    class.fill(Class::Water as u8);
    if sea {
        col.fill(to_bytes(water(DEEP)));
    } else {
        for (t, provoking) in tris {
            let (c, k) = face_colour(hf, look, t.map(world), t.map(grid));
            col[*provoking as usize] = c;
            class[*provoking as usize] = k as u8;
        }
    }
    // The face's class in its colour's alpha (terrain is opaque): IcarusCE's shadow unit picks the
    // shadowed colour by it (`plumShadowIndexed`).
    for (c, k) in col.iter_mut().zip(class.iter()) {
        c[3] = *k;
    }
    Node { level, x: nx, z: nz, first: 0, min_y, max_y, sea, side_m: (NODE_CELLS << level) as f32 * hf.cell_m() }
}

fn to_bytes(c: [f32; 3]) -> [u8; 4] {
    [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8, 255]
}

/// A small, stable per-face brightness variation, so large flat areas read as facets.
fn facet_jitter(i: usize, j: usize, k: usize) -> f32 {
    let h = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77) ^ (k as u32).wrapping_mul(0xC2B2_AE3D);
    let h = (h ^ h >> 15).wrapping_mul(0x2C1B_3C6D);
    1.0 + 0.05 * (((h >> 8) as f32 / (1u32 << 24) as f32) - 0.5)
}

fn face_colour<G: Grid>(hf: &G, look: Look, p: [Vec3; 3], g: [(usize, usize); 3]) -> ([u8; 4], Class) {
    // Under the sea: water by the mean depth of the true ground.
    let ground = g.iter().map(|&(i, j)| hf.at(i, j)).sum::<f32>() / 3.0;
    if ground < 0.0 {
        return (to_bytes(water(-ground)), if -ground < 12.0 { Class::Shallow } else { Class::Water });
    }
    let n = (p[1] - p[0]).cross(p[2] - p[0]).normalized() * -1.0;
    let n = if n.y < 0.0 { n * -1.0 } else { n };
    // The class at the face's centroid; steep faces are rock whatever is painted.
    let (ci, cj) = ((g[0].0 + g[1].0 + g[2].0) / 3, (g[0].1 + g[1].1 + g[2].1) / 3);
    let mut class = hf.class_at(ci, cj);
    if class.is_water() {
        class = Class::Sand;
    }
    // The range was painted rock and scree texel by texel for the C64's flat floor; with height, slope
    // decides: gentle ground is alpine grass (or snow up high), then scree, then rock.
    let high = p.iter().map(|v| v.y).sum::<f32>() / 3.0 > SNOW_LINE;
    if matches!(class, Class::Rock | Class::Scree) {
        class = if n.y > 0.93 {
            if high { Class::Snow } else { Class::Alpine }
        } else if n.y > 0.82 {
            if high { Class::Snow } else { Class::Scree }
        } else {
            Class::Rock
        };
    }
    if n.y < 0.72 && !class.is_built() {
        class = Class::Rock;
    }
    let shadow = g.iter().map(|&(i, j)| hf.sun_at(i, j)).sum::<f32>() / 3.0;
    let light = look.ambient + (1.0 - look.ambient) * n.dot(look.sun).max(0.0) * shadow;
    let k = light * facet_jitter(ci, cj, g[0].0 + g[2].1);
    let a = albedo(class);
    (to_bytes([(a[0] * k).min(1.0), (a[1] * k).min(1.0), (a[2] * k).min(1.0)]), class)
}

/// A node to draw and the edges it stitches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leaf {
    pub node: u32,
    pub mask: u8,
    /// A level-0 leaf drawn as its four 4 m detail nodes instead (`Lod::detail`).
    pub detailed: bool,
}

/// A 4 m detail node to draw: its 32 m square, and the edges it stitches to level-0 leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailLeaf {
    pub x: u16,
    pub z: u16,
    pub mask: u8,
}

/// From `eye` to the nearest point of `node`'s box.
fn distance(node: &Node, eye: Vec3) -> f32 {
    let (lo, hi) = node.bounds();
    Vec3::new((lo.x - eye.x).max(eye.x - hi.x).max(0.0), (lo.y - eye.y).max(eye.y - hi.y).max(0.0), (lo.z - eye.z).max(eye.z - hi.z).max(0.0)).length()
}

/// Level-of-detail selection, with its scratch space.
pub struct Lod {
    /// Leaf level covering each level-0 node square (`roots0` a side).
    map: Vec<u8>,
    roots0: usize,
    leaves: Vec<(u8, u16, u16)>,
    /// Each level-0 square drawn as detail nodes (`detail`).
    detailed: Vec<bool>,
    /// A node splits while the eye is closer than `split` times its size.
    pub split: f32,
    /// What `select` last chose and for what (the eye, `split`): an eye that has not moved is given
    /// the same again.
    chosen: Vec<Leaf>,
    chosen_for: Option<([u32; 3], u32)>,
}

impl Lod {
    pub fn new(split: f32) -> Self {
        Self { map: Vec::new(), roots0: 0, leaves: Vec::new(), detailed: Vec::new(), split, chosen: Vec::new(), chosen_for: None }
    }

    /// Whether level-0 node (`x`, `z`) should be drawn as 4 m detail nodes for an eye at `eye`: closer
    /// than `split` times a detail node's side (half the node's), and not open sea.
    pub fn wants_detail(&self, terrain: &Terrain, eye: Vec3, x: u16, z: u16) -> bool {
        let node = terrain.node(0, x as usize, z as usize);
        !node.sea && distance(node, eye) < self.split * node.size() * 0.5
    }

    /// After `select`: the level-0 leaves of `leaves` (as `select` wrote them) near enough for detail,
    /// whose four detail nodes are `ready` and whose neighbours are all level 0 (so no edge differs by
    /// more than one level), are marked `detailed`; their detail nodes, with stitch masks, go to `out`.
    pub fn detail(&mut self, terrain: &Terrain, eye: Vec3, ready: impl Fn(u16, u16) -> bool, leaves: &mut [Leaf], out: &mut Vec<DetailLeaf>) {
        out.clear();
        let r = self.roots0;
        self.detailed.clear();
        self.detailed.resize(r * r, false);
        let mut squares = Vec::new();
        for (k, &(l, x, z)) in self.leaves.iter().enumerate() {
            if l != 0 || !self.wants_detail(terrain, eye, x, z) || self.around(0, x, z).any(|(_, a, b)| self.map[b * r + a] != 0) {
                continue;
            }
            if [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|&(dx, dz)| ready(2 * x + dx, 2 * z + dz)) {
                self.detailed[z as usize * r + x as usize] = true;
                leaves[k].detailed = true;
                squares.push((x, z));
            }
        }
        // A detail node's edge on its square's edge stitches when the square there is not detail.
        let coarse = |a: isize, b: isize| (0..r as isize).contains(&a) && (0..r as isize).contains(&b) && !self.detailed[b as usize * r + a as usize];
        for (x, z) in squares {
            let (xi, zi) = (x as isize, z as isize);
            for (dx, dz) in [(0u16, 0u16), (1, 0), (0, 1), (1, 1)] {
                let mut mask = 0;
                if dz == 0 && coarse(xi, zi - 1) {
                    mask |= edge::NORTH;
                }
                if dz == 1 && coarse(xi, zi + 1) {
                    mask |= edge::SOUTH;
                }
                if dx == 0 && coarse(xi - 1, zi) {
                    mask |= edge::WEST;
                }
                if dx == 1 && coarse(xi + 1, zi) {
                    mask |= edge::EAST;
                }
                out.push(DetailLeaf { x: 2 * x + dx, z: 2 * z + dz, mask });
            }
        }
    }

    /// Chooses the leaves for an eye at `eye` and writes them, with their stitch masks, to `out`.
    pub fn select(&mut self, terrain: &Terrain, eye: Vec3, out: &mut Vec<Leaf>) {
        let key = ([eye.x.to_bits(), eye.y.to_bits(), eye.z.to_bits()], self.split.to_bits());
        if self.roots0 == terrain.roots0 && self.chosen_for == Some(key) {
            out.clear();
            out.extend_from_slice(&self.chosen);
            return;
        }
        self.leaves.clear();
        if self.roots0 != terrain.roots0 {
            self.roots0 = terrain.roots0;
            self.map = vec![0; terrain.roots0 * terrain.roots0];
        }
        self.descend(terrain, eye, terrain.levels as u8 - 1, 0, 0);
        for k in 0..self.leaves.len() {
            let (l, x, z) = self.leaves[k];
            self.paint(l, x, z);
        }
        // Balance: split any leaf with a neighbour more than one level finer.
        loop {
            let mut changed = false;
            let mut k = 0;
            while k < self.leaves.len() {
                let (l, x, z) = self.leaves[k];
                if l > 0 && self.finest_neighbour(l, x, z) + 1 < l {
                    self.leaves.swap_remove(k);
                    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let child = (l - 1, 2 * x + dx, 2 * z + dz);
                        self.leaves.push(child);
                        self.paint(child.0, child.1, child.2);
                    }
                    changed = true;
                } else {
                    k += 1;
                }
            }
            if !changed {
                break;
            }
        }
        out.clear();
        for &(l, x, z) in &self.leaves {
            out.push(Leaf { node: terrain.node_index(l as usize, x as usize, z as usize), mask: self.mask(l, x, z), detailed: false });
        }
        self.chosen.clear();
        self.chosen.extend_from_slice(out);
        self.chosen_for = Some(key);
    }

    fn descend(&mut self, terrain: &Terrain, eye: Vec3, level: u8, x: u16, z: u16) {
        let node = terrain.node(level as usize, x as usize, z as usize);
        let d = distance(node, eye);
        if level > 0 && !node.sea && d < self.split * node.size() {
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                self.descend(terrain, eye, level - 1, 2 * x + dx, 2 * z + dz);
            }
        } else {
            self.leaves.push((level, x, z));
        }
    }

    fn paint(&mut self, level: u8, x: u16, z: u16) {
        let span = 1usize << level;
        let (x0, z0) = (x as usize * span, z as usize * span);
        for zz in z0..z0 + span {
            self.map[zz * self.roots0 + x0..zz * self.roots0 + x0 + span].fill(level);
        }
    }

    /// Level-0 squares just outside each edge of a leaf: (edge bit, x, z).
    fn around(&self, level: u8, x: u16, z: u16) -> impl Iterator<Item = (u8, usize, usize)> + use<> {
        let span = 1isize << level;
        let (x0, z0) = (x as isize * span, z as isize * span);
        let n = self.roots0 as isize;
        (0..span)
            .flat_map(move |t| {
                [
                    (edge::NORTH, x0 + t, z0 - 1),
                    (edge::SOUTH, x0 + t, z0 + span),
                    (edge::WEST, x0 - 1, z0 + t),
                    (edge::EAST, x0 + span, z0 + t),
                ]
            })
            .filter(move |&(_, a, b)| (0..n).contains(&a) && (0..n).contains(&b))
            .map(|(e, a, b)| (e, a as usize, b as usize))
    }

    /// The finest and the coarsest level among the level-0 squares just outside each edge of a leaf
    /// (north, south, west, east; None where the map ends there): what `around` visits, edge by edge.
    fn edges(&self, level: u8, x: u16, z: u16) -> [Option<(u8, u8)>; 4] {
        let span = 1usize << level;
        let (x0, z0) = (x as usize * span, z as usize * span);
        let n = self.roots0;
        let ends = |squares: &mut dyn Iterator<Item = u8>| squares.fold((u8::MAX, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
        let row = |zz: usize| ends(&mut self.map[zz * n + x0..zz * n + x0 + span].iter().copied());
        let column = |xx: usize| ends(&mut (z0..z0 + span).map(|zz| self.map[zz * n + xx]));
        [(z0 > 0).then(|| row(z0 - 1)), (z0 + span < n).then(|| row(z0 + span)), (x0 > 0).then(|| column(x0 - 1)), (x0 + span < n).then(|| column(x0 + span))]
    }

    fn finest_neighbour(&self, level: u8, x: u16, z: u16) -> u8 {
        self.edges(level, x, z).iter().flatten().map(|e| e.0).min().unwrap_or(level)
    }

    fn mask(&self, level: u8, x: u16, z: u16) -> u8 {
        let mut m = 0;
        for (e, ends) in [edge::NORTH, edge::SOUTH, edge::WEST, edge::EAST].into_iter().zip(self.edges(level, x, z)) {
            if ends.is_some_and(|(_, coarsest)| coarsest > level) {
                m |= e;
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mask's triangles tile the node exactly, all face up, and the stitched edges use only even
    /// vertices.
    #[test]
    fn stitch_templates_tile_the_node() {
        let t = Template::build();
        let base = base_triangles();
        for mask in 0..16u8 {
            let mut area = 0;
            let mut tris = Vec::new();
            for (tri, _) in &base {
                let c = tri.map(|p| collapse(mask, p));
                if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] {
                    continue;
                }
                let a = area2(&c);
                assert!(a < 0, "mask {mask}: {c:?} faces down or is degenerate");
                area -= a;
                tris.push(c);
            }
            assert_eq!(area, 2 * (NODE_CELLS * NODE_CELLS) as i32, "mask {mask} covers the node");
            assert_eq!(t.masks[mask as usize].len(), tris.len() * 3);
            let n = NODE_CELLS as u8;
            for c in &tris {
                for &(x, z) in c {
                    let odd_on = |bit: u8, on: bool, coord: u8| mask & bit != 0 && on && coord % 2 == 1;
                    assert!(!odd_on(edge::NORTH, z == 0, x) && !odd_on(edge::SOUTH, z == n, x));
                    assert!(!odd_on(edge::WEST, x == 0, z) && !odd_on(edge::EAST, x == n, z));
                }
            }
        }
    }

    /// The sea fans cover the node and face up too.
    #[test]
    fn sea_fans_tile_the_node() {
        let t = Template::build();
        let point = |s: u16| ((s as usize % SIDE) as u8, (s as usize / SIDE) as u8);
        for (mask, idx) in t.sea.iter().enumerate() {
            let mut area = 0;
            for tri in idx.chunks(3) {
                let a = area2(&[point(tri[0]), point(tri[1]), point(tri[2])]);
                assert!(a < 0, "sea mask {mask} has a triangle facing down");
                area -= a;
            }
            assert_eq!(area, 2 * (NODE_CELLS * NODE_CELLS) as i32, "sea mask {mask}");
            assert!(idx.len() / 3 <= 32);
        }
    }

    /// No two triangles of one mask share a provoking slot (each keeps its own colour).
    #[test]
    fn provoking_slots_are_unique() {
        let t = Template::build();
        for (mask, idx) in t.masks.iter().enumerate() {
            let mut seen = crate::compat::HashSet::new();
            for tri in idx.chunks(3) {
                assert!(seen.insert(tri[2]), "mask {mask} reuses slot {}", tri[2]);
            }
        }
        assert!(t.slots() < 256, "{} slots", t.slots());
    }

    #[test]
    fn restored_terrain_matches_every_vertex_and_stitch() {
        let cells = 4 * NODE_CELLS;
        let grid = cells + 1;
        let hf = Heightfield {
            cell_m: 8., cells, grid,
            height: (0..grid * grid).map(|k| (k % grid) as f32 * 4. - 68. + (k / grid % 3) as f32).collect(),
            sun: vec![1.; grid * grid],
            class: vec![Class::Grass; cells * cells],
            max_height: 62., detail: false,
        };
        let look = Look::default();
        let original = Terrain::build(&hf, look);
        let bounds: Vec<_> = original.nodes.iter().map(|n| [n.min_y, n.max_y, u8::from(n.sea) as f32]).collect();
        let loaded = Terrain::from_baked(&hf, look, original.col.clone(), &bounds);
        assert!(original.nodes.iter().any(|n| n.sea) && original.nodes.iter().any(|n| !n.sea));
        assert_eq!(loaded.nodes.len(), original.nodes.len());
        for (a, b) in loaded.nodes.iter().zip(&original.nodes) {
            assert_eq!((a.level, a.x, a.z, a.first, a.sea, a.side_m), (b.level, b.x, b.z, b.first, b.sea, b.side_m));
            assert_eq!(a.bounds(), b.bounds());
        }
        assert_eq!(loaded.pos, original.pos);
        assert_eq!(loaded.col, original.col);
        assert_eq!(loaded.class, original.class);
    }

    fn small_terrain() -> Terrain {
        let island = crate::island::generate(1983);
        let mut hf = Heightfield::build(&island);
        let look = Look::default();
        hf.bake_sun(look.sun);
        Terrain::build(&hf, look)
    }

    /// Detail near the eye: each detailed level-0 square is four detail nodes; with the leaves they
    /// cover the map once; a detail node stitches exactly the edges it shares with a square that is not
    /// detail.
    #[test]
    fn detail_replaces_level_zero_near_the_eye() {
        let terrain = small_terrain();
        let mut lod = Lod::new(4.0);
        let (mut leaves, mut detail) = (Vec::new(), Vec::new());
        // Over land, low.
        let eye = Vec3::new(8000.0, 120.0, 8400.0);
        lod.select(&terrain, eye, &mut leaves);
        lod.detail(&terrain, eye, |_, _| true, &mut leaves, &mut detail);
        assert!(!detail.is_empty(), "detail near the eye");
        assert_eq!(detail.len(), 4 * leaves.iter().filter(|l| l.detailed).count());
        let r = terrain.roots0;
        let detailed = |x: isize, z: isize| (0..r as isize).contains(&x) && (0..r as isize).contains(&z) && lod.detailed[z as usize * r + x as usize];
        for d in &detail {
            let (sx, sz) = ((d.x / 2) as isize, (d.z / 2) as isize);
            assert!(detailed(sx, sz));
            let inner = |bit: u8, on_edge: bool, nx: isize, nz: isize| {
                let want = on_edge && (0..r as isize).contains(&nx) && (0..r as isize).contains(&nz) && !detailed(nx, nz);
                assert_eq!(d.mask & bit != 0, want, "{d:?} edge {bit}");
            };
            inner(edge::NORTH, d.z % 2 == 0, sx, sz - 1);
            inner(edge::SOUTH, d.z % 2 == 1, sx, sz + 1);
            inner(edge::WEST, d.x % 2 == 0, sx - 1, sz);
            inner(edge::EAST, d.x % 2 == 1, sx + 1, sz);
        }
        // Not ready: none.
        lod.select(&terrain, eye, &mut leaves);
        lod.detail(&terrain, eye, |_, _| false, &mut leaves, &mut detail);
        assert!(detail.is_empty() && leaves.iter().all(|l| !l.detailed));
    }

    /// A detail node's vertices are the 4 m surface, its 8 m points the level-0 node's, and the ground
    /// (`Heightfield::ground`, what the helicopter flies over) is on its triangles.
    #[test]
    fn detail_nodes_are_the_ground() {
        let island = crate::island::generate_war(1983);
        let mut hf = Heightfield::build_fine(&island);
        hf.detail = true;
        let look = Look::default();
        hf.bake_sun(look.sun);
        let terrain = Terrain::build(&hf, look);
        let slots = terrain.template.slots();
        let (mut pos, mut col, mut class) = (vec![[0f32; 3]; slots], vec![[0u8; 4]; slots], vec![0u8; slots]);
        let mut land = 0;
        for (x, z) in [(250u16, 262u16), (300, 200), (180, 300), (256, 256)] {
            let node = terrain.build_detail(&hf, x, z, &mut pos, &mut col, &mut class);
            assert_eq!(node.size(), 32.0);
            land += usize::from(!node.sea);
            for zz in 0..SIDE as u8 {
                for xx in 0..SIDE as u8 {
                    let [px, py, pz] = pos[slot(0, (xx, zz)) as usize];
                    assert!((py - hf.ground(px, pz).max(0.0)).abs() < 1e-3, "({px}, {pz})");
                    if xx % 2 == 0 && zz % 2 == 0 {
                        assert_eq!(py, hf.surface_at((px / 8.0) as usize, (pz / 8.0) as usize));
                    }
                }
            }
            // Mid-cell, on the cell's triangles.
            let [px, _, pz] = pos[slot(0, (3, 4)) as usize];
            let (a, b, c) = (hf.ground(px, pz), hf.ground(px + 4.0, pz + 4.0), hf.ground(px + 2.0, pz + 2.0));
            assert!((c - (a + b) / 2.0).abs() < 1e-3);
        }
        assert!(land > 0);
        // The simulation's grid holds the same surface, in steps of 1 / q m.
        let q = 50.0;
        let grid = hf.detail_grid(q);
        let n = 2 * hf.cells + 1;
        for k in (0..n * n).step_by(9973) {
            assert!((grid[k] as f32 / q - crate::detail::surface(&hf, k % n, k / n)).abs() <= 0.5 / q + 1e-4);
        }
    }

    /// The fine grid makes one more level of nodes half the size.
    #[test]
    fn the_fine_grid_adds_a_level() {
        let island = crate::island::generate(1983);
        let fine = Terrain::build(&Heightfield::build_fine(&island), Look::default());
        assert_eq!((fine.levels, fine.roots0, fine.node(0, 0, 0).size()), (9, 256, 64.0));
        assert_eq!(fine.node(8, 0, 0).size(), crate::heightfield::SIZE_M);
        let mut lod = Lod::new(4.0);
        let mut leaves = Vec::new();
        lod.select(&fine, Vec3::new(8000.0, 300.0, 7000.0), &mut leaves);
        let area: usize = leaves.iter().map(|l| 1usize << (2 * fine.nodes[l.node as usize].level)).sum();
        assert_eq!(area, 256 * 256);
    }

    /// The edges' summaries say what a walk round the leaf does, and an eye that has not moved is
    /// given the same leaves again.
    #[test]
    fn a_leaf_s_edges_are_as_a_walk_round_it_finds_them() {
        let terrain = small_terrain();
        let mut lod = Lod::new(3.0);
        let (mut leaves, mut again) = (Vec::new(), Vec::new());
        for eye in [Vec3::new(8000.0, 300.0, 7000.0), Vec3::new(120.0, 40.0, 15000.0), Vec3::new(9000.5, 2500.0, 9000.5), Vec3::new(-500.0, 10.0, 4000.0)] {
            lod.select(&terrain, eye, &mut leaves);
            assert!(!leaves.is_empty());
            for &(l, x, z) in &lod.leaves {
                let walked = lod.around(l, x, z).map(|(_, a, b)| lod.map[b * lod.roots0 + a]).min().unwrap_or(l);
                assert_eq!(lod.finest_neighbour(l, x, z), walked);
                let mut m = 0;
                for (e, a, b) in lod.around(l, x, z) {
                    if lod.map[b * lod.roots0 + a] > l {
                        m |= e;
                    }
                }
                assert_eq!(lod.mask(l, x, z), m);
            }
            lod.select(&terrain, eye, &mut again);
            assert_eq!(leaves, again);
        }
    }

    #[test]
    fn selection_is_balanced_and_covers_the_map() {
        let terrain = small_terrain();
        let mut lod = Lod::new(2.0);
        let mut leaves = Vec::new();
        let eye = Vec3::new(8000.0, 300.0, 7000.0);
        lod.select(&terrain, eye, &mut leaves);
        // Coverage: leaf areas add up to the map.
        let area: usize = leaves.iter().map(|l| 1usize << (2 * terrain.nodes[l.node as usize].level)).sum();
        let n = terrain.roots0;
        assert_eq!(area, n * n);
        // Balance: every level-0 square's neighbours differ by at most one level.
        for z in 0..n {
            for x in 0..n {
                let l = lod.map[z * n + x] as i32;
                if x + 1 < n {
                    assert!((l - lod.map[z * n + x + 1] as i32).abs() <= 1);
                }
                if z + 1 < n {
                    assert!((l - lod.map[(z + 1) * n + x] as i32).abs() <= 1);
                }
            }
        }
        // The node under the eye is finest.
        let (ex, ez) = ((eye.x / 128.0) as usize, (eye.z / 128.0) as usize);
        assert_eq!(lod.map[ez * n + ex], 0);
    }

    /// Along every edge between leaves, both sides put their edge vertices at the same places.
    #[test]
    fn leaf_edges_match() {
        let terrain = small_terrain();
        let mut lod = Lod::new(2.0);
        let mut leaves = Vec::new();
        lod.select(&terrain, Vec3::new(5000.0, 200.0, 9000.0), &mut leaves);
        use crate::compat::HashMap;
        // Every boundary segment drawn, by its endpoints (rounded to cm), counted.
        let mut segments: HashMap<((i64, i64, i64), (i64, i64, i64)), u32> = HashMap::new();
        let key = |p: [f32; 3]| ((p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64, (p[2] * 100.0).round() as i64);
        for leaf in &leaves {
            let node = &terrain.nodes[leaf.node as usize];
            let base = node.first as usize;
            let (x0, z0) = node.origin();
            let s = node.size();
            let on_edge = |p: [f32; 3]| (p[0] - x0).abs() < 0.01 || (p[0] - x0 - s).abs() < 0.01 || (p[2] - z0).abs() < 0.01 || (p[2] - z0 - s).abs() < 0.01;
            let idx = terrain.indices(*leaf);
            for tri in idx.chunks(3) {
                let p: Vec<[f32; 3]> = tri.iter().map(|&i| terrain.pos[base + i as usize]).collect();
                for k in 0..3 {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    let same_side = ((a[0] - b[0]).abs() < 0.01 && ((a[0] - x0).abs() < 0.01 || (a[0] - x0 - s).abs() < 0.01))
                        || ((a[2] - b[2]).abs() < 0.01 && ((a[2] - z0).abs() < 0.01 || (a[2] - z0 - s).abs() < 0.01));
                    if on_edge(a) && on_edge(b) && same_side {
                        let (ka, kb) = (key(a), key(b));
                        let k2 = if ka < kb { (ka, kb) } else { (kb, ka) };
                        *segments.entry(k2).or_default() += 1;
                    }
                }
            }
        }
        // Inside the map, each segment is drawn by exactly two leaves (one each side).
        let edge_cm = (crate::heightfield::SIZE_M * 100.0) as i64;
        let on_map_edge = |a: (i64, i64, i64), b: (i64, i64, i64)| {
            (a.0 == b.0 && (a.0 == 0 || a.0 == edge_cm)) || (a.2 == b.2 && (a.2 == 0 || a.2 == edge_cm))
        };
        let unmatched: Vec<_> = segments.iter().filter(|(k, n)| **n != 2 && !on_map_edge(k.0, k.1)).collect();
        assert!(unmatched.is_empty(), "{} unmatched segments, e.g. {:?}", unmatched.len(), unmatched.first());
    }
}

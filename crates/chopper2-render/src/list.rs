//! A frame as a list of draws: what the renderers here work out, and all the Vulkan backend
//! (`chopper2-gpu`) is given. Every vertex of the frame is copied into the list (positions, colours,
//! shadowed colours and indices each in one array), so the backend uploads four buffers and replays the
//! draws. A mesh that is the same from frame to frame need not be copied again: `kept` and `cast_kept`
//! put it once in the GPU's kept memory (`Keep`) and draw it there until it changes or is not drawn for
//! a while. What is made anew each frame (smoke, rain, the sea's squares) is copied as before.
//!
//! Faces are flat: one colour a face, on its last vertex as chopperfpga's meshes have it. Vulkan takes a
//! flat face's colour from its first vertex, so `indexed` turns each triangle round as it copies it
//! (winding kept). A WebGPU adapter with last-vertex flat shading can use the original order.
//!
//! Shadows: `casts` are drawn first, depth only, into the sun's atlas (`shadow`); a receiver's pixels
//! then take its lit colour or its shadowed one (a second colour a face, `shade`) by the atlas.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::{Mat4, Vec3};

/// How a draw is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Flat colours, depth tested and written, fogged by the frame's fog.
    Flat,
    /// As `Flat`, each pixel its face's colour or its shadowed colour by the sun's atlas (`Receive`).
    Receiver,
    /// A receiver drawn again over pixels already drawn (the helicopter's own sharp shadow on the
    /// ground): depth tested less-or-equal with a little offset towards the eye, not written.
    Overlay,
    /// A mark lying on the ground (a rut, a wake): flat colours over pixels already drawn, depth tested
    /// less-or-equal with the overlay's offset towards the eye, not written, either way round.
    Decal,
    /// The terrain: as `Receiver`, but each vertex is as it was baked and the GPU lights it by the
    /// frame's light (`DrawList::world`). Its second colour stream holds no colour: its class and its
    /// numbers for the weather (`terrain::params`).
    Ground,
    /// As `Ground`, where no shadow falls (as `Flat`).
    GroundFlat,
    /// As `Ground`, drawn again over pixels already drawn and only inside the rect it receives (the
    /// helicopter's own sharp shadow on the ground): depth tested as `Overlay`.
    GroundOwn,
    /// A mesh as it was made (scenery, a unit, a piece of the cockpit), lit by the GPU (`Lit`): its
    /// colour stream holds each face's colour in full sun and its number for the snow, its second
    /// each face's normal and its share of the sun (`Lit::colour`, `Lit::normal`). As `Flat` otherwise.
    Lit,
    /// As `Lit`, receiving the sun's shadow map as `Receiver` does.
    LitReceiver,
    /// As `Lit`, drawn as `Decal` is (a road lying on the ground).
    LitDecal,
    /// As `Lit`, the mesh drawn at each of the draw's places (`Draw::places`, `Place`): the GPU puts it
    /// there, lights it by the place's share of the sun, and bends it in the wind (`DrawList::wind`).
    LitPlaced,
    /// As `Lit`, the mesh drawn as each of the draw's parts (`Draw::places` among `DrawList::parts`,
    /// `Part`): the GPU places, shapes and lights each one. What moves is a record a part, not a vertex.
    LitPart,
    /// Lines, not faces (night vision's, `wire`): pairs of points, depth tested less-or-equal and not
    /// written.
    Wire,
    /// Premultiplied translucent faces. The third vertex stream holds UV and layer.
    #[cfg(any(not(feature = "std"), test))]
    Smoke,
}

/// What the GPU lights a `Kind::Lit` draw's faces by (`lit.vert`), in the draw's own space: nothing of a
/// mesh is touched when its light or its place changes, only these.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lit {
    /// The way to the sun, and how much of the sun the ground lets the draw have.
    pub sun: [f32; 4],
    /// The world's up, and the height of the draw's origin over the sea (for the snow and the lying fog).
    pub up: [f32; 4],
    /// The ambient light, the sun's share, 1 if snow lies on it, 1 if lying fog covers it.
    pub light: [f32; 4],
    /// A lamp's own colour, and how much it shines (0: no lamp).
    pub glow: [f32; 4],
    /// The eye's x and z, and how far from it the trees are dense: one of the horizon's parts
    /// (`Part::spare`) is not drawn nearer than its own share of that.
    pub far: [f32; 4],
}

impl Lit {
    /// For a draw placed by `place` (its space to the one `sun` and up are in; no scale), `sunlit` of the
    /// sun reaching it, under `ambient` light and `direct` from the sun.
    pub fn placed(place: &Mat4, sun: Vec3, sunlit: f32, ambient: f32, direct: f32, snow: bool, mist: bool) -> Lit {
        // (The inverse of a turn is its transpose: each axis of the draw's space, as placed.)
        let axes = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)].map(|a| place.transform_dir(a));
        Lit {
            sun: [axes[0].dot(sun), axes[1].dot(sun), axes[2].dot(sun), sunlit],
            up: [axes[0].y, axes[1].y, axes[2].y, place.transform_point(Vec3::default()).y],
            light: [ambient, direct, snow as u32 as f32, mist as u32 as f32],
            glow: [0.0; 4],
            far: [0.0; 4],
        }
    }

    /// A face's colour in full sun and its number for the snow, as `Kind::Lit`'s colour stream has them:
    /// of no material (`Lit::surfaced`).
    pub fn colour(albedo: [f32; 3], key: f32) -> [u8; 4] {
        Self::surfaced(albedo, key, crate::surface::Surface::None)
    }

    /// As `colour`, the face of a material: the fourth byte's high four bits are the material and its
    /// low four the number for the snow (`surface.glsl`).
    pub fn surfaced(albedo: [f32; 3], key: f32, surface: crate::surface::Surface) -> [u8; 4] {
        // (A cast: it holds at 0 and 255, and no rounding function is called for every face.)
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        [byte(albedo[0]), byte(albedo[1]), byte(albedo[2]), surface.bits() | ((key * 15.0 + 0.5) as u8).min(15)]
    }

    /// A face's normal and how much of the sun it is let have, as `Kind::Lit`'s second stream has them.
    pub fn normal(n: Vec3, sunlit: f32) -> [u8; 4] {
        // (A cast: it holds at 0 and 255, and no rounding function is called for every face.)
        let byte = |v: f32| (v * 255.0 + 0.5) as u8;
        [byte(n.x * 0.5 + 0.5), byte(n.y * 0.5 + 0.5), byte(n.z * 0.5 + 0.5), byte(sunlit)]
    }
}

/// Where a receiver looks in the atlas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Receive {
    /// The draw's space to the atlas: rows giving a position's texel column, texel row (from the top)
    /// and depth there (0..1, the receiver's bias taken off).
    pub to_atlas: [[f32; 4]; 3],
    /// The rect's texels (first column and row, last column and row): outside it is lit, unless there
    /// is a second rect.
    pub window: [f32; 4],
    /// A second rect looked in where the place is outside the first (the world's far cascade), as
    /// `to_atlas` and `window`; a window of zeros for none.
    pub far_atlas: [[f32; 4]; 3],
    pub far_window: [f32; 4],
}

/// One place of a mesh that is kept once and drawn at many (scenery): an instance to the GPU
/// (`placed.glsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// The mesh's origin, in the draw's space.
    pub at: [f32; 3],
    /// The mesh's x axis there (its x and z), and its z axis: it is turned about the vertical only.
    pub turn: [f32; 4],
    /// Its share of the sun, its number for the snow (`Place::key`), 255 if it bends in the wind, 255
    /// if it is gone.
    pub par: [u8; 4],
}

impl Place {
    /// A mesh placed by `to_world` (a move and a turn about the vertical), let have `sunlit` of the sun.
    pub fn new(to_world: &Mat4, sunlit: f32, bends: bool) -> Self {
        let at = to_world.transform_point(Vec3::default());
        let (x, z) = (to_world.transform_dir(Vec3::new(1.0, 0.0, 0.0)), to_world.transform_dir(Vec3::new(0.0, 0.0, 1.0)));
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        // (Its number for the snow less each face's own share: `weather::snow_key`'s, where it stands.)
        let key = crate::weather::snow_key(at.x, at.y, at.z, 0.0);
        Place { at: at.into(), turn: [x.x, x.z, z.x, z.z], par: [byte(sunlit), byte(key), if bends { 255 } else { 0 }, 0] }
    }

    /// Gone or not (a burnt tree is no longer drawn or cast).
    pub fn gone(&mut self, gone: bool) {
        self.par[3] = if gone { 255 } else { 0 };
    }

    pub fn is_gone(&self) -> bool {
        self.par[3] != 0
    }

    /// A point of the mesh's, there.
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        [self.at[0] + p[0] * self.turn[0] + p[2] * self.turn[2], self.at[1] + p[1], self.at[2] + p[0] * self.turn[1] + p[2] * self.turn[3]]
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Range {
    /// `count` indices from `first`, each added to `base` (a vertex).
    Indexed { first: u32, count: u32, base: u32 },
    /// `count` vertices from `first`, three a triangle.
    Plain { first: u32, count: u32 },
}

/// One part of something drawn (`Kind::LitPart`): a kept mesh's place, colour and light, which is all
/// the CPU writes of it. 64 bytes, as `part.vert` reads them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    /// The mesh's space to the draw's: the rows of a 3 by 4 matrix.
    pub m: [[f32; 4]; 3],
    /// Its colour in full sun (`Lit::colour`); the mesh's faces that take a tint are tinted by it.
    pub col: [u8; 4],
    /// A taper's far end over its near one (`Part::PLAIN` for every other mesh).
    pub q: f32,
    /// How much of the sun the ground lets it have; `Part::LAMP`: it shines by itself.
    pub sun: f32,
    /// 0, but for one of the horizon's: how near the eye it gives way to the thing itself (over 0:
    /// that share of the distance the trees are dense to, `Lit::far`; under 0: so many metres).
    pub spare: f32,
}

impl Part {
    pub const PLAIN: f32 = 1.0;
    pub const LAMP: f32 = -1.0;

    /// A part whose mesh's axes are `x`, `y` and `z` from `at`.
    pub fn new(x: Vec3, y: Vec3, z: Vec3, at: Vec3, col: [u8; 4], q: f32, sun: f32) -> Self {
        Part { m: [[x.x, y.x, z.x, at.x], [x.y, y.y, z.y, at.y], [x.z, y.z, z.z, at.z]], col, q, sun, spare: 0.0 }
    }

    /// Its bytes as two places' (it is kept among them: `Keep::parts`).
    fn as_places(&self) -> [Place; 2] {
        let m = [self.m[0], self.m[1], self.m[2]].concat();
        let bits = |b: [u8; 4]| f32::from_bits(u32::from_ne_bytes(b));
        [
            Place { at: [m[0], m[1], m[2]], turn: [m[3], m[4], m[5], m[6]], par: m[7].to_bits().to_ne_bytes() },
            Place { at: [m[8], m[9], m[10]], turn: [m[11], bits(self.col), self.q, self.sun], par: self.spare.to_bits().to_ne_bytes() },
        ]
    }

    /// Where the GPU puts the mesh's point `p` (a taper's far ring drawn in as it is there).
    pub fn point(&self, p: [f32; 3], taper: bool) -> [f32; 3] {
        let k = if taper { 1.0 + (self.q - 1.0) * p[2] } else { 1.0 };
        let l = [p[0] * k, p[1] * k, p[2], 1.0];
        self.m.map(|r| r[0] * l[0] + r[1] * l[1] + r[2] * l[2] + r[3] * l[3])
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub kind: Kind,
    pub range: Range,
    /// What it is drawn by: one of the frame's states (`DrawList::states`), which a run of draws
    /// shares, so that what is the same for all of them is made and sent once.
    pub state: u32,
    /// A `Kind::LitPlaced` draw's places: the first of them in the kept places, and how many.
    pub places: (u32, u32),
    /// A lit mesh near enough for its materials' texture to show (`DrawList::fine`): drawn with it.
    pub fine: bool,
}

/// A caster: triangles drawn into a rect of the atlas, depth only, both sides.
#[derive(Clone, Copy, Debug)]
pub struct Cast {
    pub range: Range,
    /// The caster's space to the light's clip space, as OpenGL has it.
    pub to_light: Mat4,
    /// The rect: its first column and row (from the top), its width and height, texels.
    pub viewport: [i32; 4],
    /// Polygon offset: slope factor and units.
    pub offset: (f32, f32),
    /// As `Draw::places`: the caster at each of so many places (none: at one, by `to_light` alone).
    pub places: (u32, u32),
    /// The places are parts (`DrawList::parts`), not kept places.
    pub parts: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Fog {
    pub colour: [f32; 3],
    pub start: f32,
    pub end: f32,
}

/// What a renderer holds for a mesh's vertices, or its indices, kept in the GPU's memory from frame to
/// frame: nothing until it is first drawn, and nothing again once its place was given to another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    slot: u32,
    /// The slot's when this was put there: another since means its place is another's. 0: none.
    generation: u32,
    /// What the caller says its contents are: another means they are to be put again.
    stamp: u64,
}

/// Part of one of `Keep`'s arrays that the GPU has not yet: `count` elements from `first`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// 0 positions, 1 colours, 2 colours in shadow, 3 indices, 4 places.
    pub stream: u32,
    pub first: u32,
    pub count: u32,
}

struct Slot {
    at: u32,
    /// 0: not in use.
    len: u32,
    /// The frame it was last drawn in.
    used: u32,
    generation: u32,
    /// Which of the colours it has (1) and of the colours in shadow (2).
    streams: u8,
}

/// Room in one of the kept arrays, in slots: first fit, and the least recently drawn give way.
struct Pool {
    slots: Vec<Slot>,
    vacant: Vec<u32>,
    /// What is free, by place: (first, length), no two touching.
    free: Vec<(u32, u32)>,
}

impl Pool {
    fn new(room: u32) -> Self {
        Pool { slots: Vec::new(), vacant: Vec::new(), free: alloc_vec((0, room)) }
    }

    fn live(&self, k: &Kept) -> Option<usize> {
        let s = self.slots.get(k.slot as usize)?;
        (k.generation != 0 && s.generation == k.generation && s.len != 0).then_some(k.slot as usize)
    }

    fn release(&mut self, i: usize) {
        let s = &mut self.slots[i];
        let (at, len) = (s.at, s.len);
        s.len = 0;
        s.generation += 1;
        self.vacant.push(i as u32);
        let k = self.free.partition_point(|f| f.0 < at);
        self.free.insert(k, (at, len));
        if k + 1 < self.free.len() && self.free[k].0 + self.free[k].1 == self.free[k + 1].0 {
            self.free[k].1 += self.free[k + 1].1;
            self.free.remove(k + 1);
        }
        if k > 0 && self.free[k - 1].0 + self.free[k - 1].1 == self.free[k].0 {
            self.free[k - 1].1 += self.free[k].1;
            self.free.remove(k);
        }
    }

    /// A slot of `len`, those not drawn in `frame` or the one before giving way, the longest undrawn
    /// first; None if that is not room enough (or would take too long to find).
    fn take(&mut self, len: u32, frame: u32) -> Option<usize> {
        for _ in 0..=Self::EVICTIONS {
            if let Some(k) = self.free.iter().position(|f| f.1 >= len) {
                let at = self.free[k].0;
                if self.free[k].1 == len {
                    self.free.remove(k);
                } else {
                    self.free[k] = (at + len, self.free[k].1 - len);
                }
                let slot = Slot { at, len, used: frame, generation: 1, streams: 0 };
                return Some(match self.vacant.pop() {
                    Some(i) => {
                        let generation = self.slots[i as usize].generation;
                        self.slots[i as usize] = Slot { generation, ..slot };
                        i as usize
                    }
                    None => {
                        self.slots.push(slot);
                        self.slots.len() - 1
                    }
                });
            }
            let old = self.slots.iter().enumerate().filter(|(_, s)| s.len != 0 && s.used + 1 < frame).min_by_key(|(_, s)| s.used)?.0;
            self.release(old);
        }
        None
    }

    /// The most slots that give way for one.
    const EVICTIONS: usize = 32;
}

fn alloc_vec<T>(v: T) -> Vec<T> {
    let mut out = Vec::new();
    out.push(v);
    out
}

/// Meshes kept in the GPU's memory from frame to frame: these arrays as the GPU's kept ones are (after
/// its frame's, see `Keep::VERTEX_BASE`), and which parts of them it has not yet.
pub struct Keep {
    pub pos: Vec<[f32; 3]>,
    pub col: Vec<[u8; 4]>,
    pub shade: Vec<[u8; 4]>,
    pub idx: Vec<u16>,
    /// The places of meshes drawn at many: an array of its own on the GPU.
    pub places: Vec<Place>,
    /// What was written since the backend last took them (it clears this when it has).
    pub spans: Vec<Span>,
    vertices: Pool,
    indices: Pool,
    placed: Pool,
    frame: u32,
    /// Off: everything is copied each frame, as if nothing could be kept.
    pub on: bool,
}

impl Default for Keep {
    fn default() -> Self {
        Keep {
            pos: Vec::new(),
            col: Vec::new(),
            shade: Vec::new(),
            idx: Vec::new(),
            places: Vec::new(),
            spans: Vec::new(),
            vertices: Pool::new(Self::VERTICES as u32),
            indices: Pool::new(Self::INDICES as u32),
            placed: Pool::new(Self::PLACES as u32),
            frame: 2,
            on: true,
        }
    }
}

impl Keep {
    /// Room for kept vertices and indices, after a frame's own in the GPU's arrays.
    pub const VERTICES: usize = 600_000;
    pub const INDICES: usize = 1_500_000;
    /// Room for places.
    pub const PLACES: usize = 524_288;
    /// Where the kept vertices and indices begin in the GPU's arrays.
    pub const VERTEX_BASE: u32 = DrawList::VERTICES as u32;
    pub const INDEX_BASE: u32 = DrawList::INDICES as u32;

    /// Vertices and indices kept now.
    pub fn held(&self) -> (usize, usize) {
        let sum = |p: &Pool| p.slots.iter().map(|s| s.len as usize).sum();
        (sum(&self.vertices), sum(&self.indices))
    }

    fn span(&mut self, stream: u32, first: u32, count: u32) {
        match self.spans.last_mut() {
            Some(s) if s.stream == stream && s.first + s.count == first => s.count += count,
            _ => self.spans.push(Span { stream, first, count }),
        }
    }

    /// `pos` (and `col` and `shade`, where given and not there yet) in a slot of `k`'s: where, a vertex
    /// of the kept array. None if there is no room.
    fn vertices(&mut self, k: &mut Kept, stamp: u64, pos: &[[f32; 3]], col: Option<&[[u8; 4]]>, shade: Option<&[[u8; 4]]>) -> Option<u32> {
        fn put<T: Copy + Default>(to: &mut Vec<T>, at: usize, from: &[T]) {
            if to.len() < at + from.len() {
                to.resize(at + from.len(), T::default());
            }
            to[at..at + from.len()].copy_from_slice(from);
        }
        let n = pos.len() as u32;
        if n == 0 || !self.on {
            return None;
        }
        let i = match self.vertices.live(k) {
            Some(i) if self.vertices.slots[i].len == n && k.stamp == stamp => i,
            held => {
                // Other contents: in its place if they are as many, or in another.
                let i = match held {
                    Some(i) if self.vertices.slots[i].len == n => i,
                    _ => {
                        if let Some(i) = held {
                            self.vertices.release(i);
                        }
                        *k = Kept::default();
                        self.vertices.take(n, self.frame)?
                    }
                };
                let s = &mut self.vertices.slots[i];
                s.streams = 0;
                *k = Kept { slot: i as u32, generation: s.generation, stamp };
                let at = s.at;
                put(&mut self.pos, at as usize, pos);
                self.span(0, at, n);
                i
            }
        };
        let s = &mut self.vertices.slots[i];
        s.used = self.frame;
        let (at, had) = (s.at, s.streams);
        for (bit, stream, from) in [(1, 1, col), (2, 2, shade)] {
            if let Some(from) = from.filter(|_| had & bit == 0) {
                put(if stream == 1 { &mut self.col } else { &mut self.shade }, at as usize, &from[..n as usize]);
                self.span(stream, at, n);
                self.vertices.slots[i].streams |= bit;
            }
        }
        Some(at)
    }

    /// `from` in a slot of `k`'s among the kept places, put there again when `stamp` is another than it
    /// was: where, the first of them. None if there is no room.
    pub fn places(&mut self, k: &mut Kept, stamp: u64, from: &[Place]) -> Option<u32> {
        let n = from.len() as u32;
        if n == 0 || !self.on {
            return None;
        }
        let i = match self.placed.live(k) {
            Some(i) if self.placed.slots[i].len == n && k.stamp == stamp => i,
            held => {
                let i = match held {
                    Some(i) if self.placed.slots[i].len == n => i,
                    _ => {
                        if let Some(i) = held {
                            self.placed.release(i);
                        }
                        *k = Kept::default();
                        self.placed.take(n, self.frame)?
                    }
                };
                let s = &self.placed.slots[i];
                *k = Kept { slot: i as u32, generation: s.generation, stamp };
                let at = s.at as usize;
                if self.places.len() < at + from.len() {
                    self.places.resize(at + from.len(), Place::default());
                }
                self.places[at..at + from.len()].copy_from_slice(from);
                self.span(4, at as u32, n);
                i
            }
        };
        let s = &mut self.placed.slots[i];
        s.used = self.frame;
        Some(s.at)
    }

    /// `from` kept among the places (a part is two places long), put there again when `stamp` is
    /// another than it was: where, the first of them, as a draw's parts are numbered
    /// (`DrawList::run_parts`). None if there is no room.
    pub fn parts(&mut self, k: &mut Kept, stamp: u64, from: &[Part]) -> Option<u32> {
        // (One place more than they fill, so that they start at an even one: a whole part.)
        let n = from.len() as u32 * 2 + 1;
        if from.is_empty() || !self.on {
            return None;
        }
        let i = match self.placed.live(k) {
            Some(i) if self.placed.slots[i].len == n && k.stamp == stamp => i,
            held => {
                let i = match held {
                    Some(i) if self.placed.slots[i].len == n => i,
                    _ => {
                        if let Some(i) = held {
                            self.placed.release(i);
                        }
                        *k = Kept::default();
                        self.placed.take(n, self.frame)?
                    }
                };
                let s = &self.placed.slots[i];
                *k = Kept { slot: i as u32, generation: s.generation, stamp };
                let at = ((s.at + 1) & !1) as usize;
                if self.places.len() < at + from.len() * 2 {
                    self.places.resize(at + from.len() * 2, Place::default());
                }
                for (to, part) in self.places[at..].chunks_exact_mut(2).zip(from) {
                    to.copy_from_slice(&part.as_places());
                }
                self.span(4, at as u32, n - 1);
                i
            }
        };
        let s = &mut self.placed.slots[i];
        s.used = self.frame;
        Some((s.at + 1) / 2)
    }

    /// `idx`'s whole faces in a slot of `k`'s, turned as the adapter wants them (`turn`): where, an
    /// index of the kept array, and how many. None if there is no room.
    fn indices(&mut self, k: &mut Kept, stamp: u64, idx: &[u16], turn: bool) -> Option<(u32, u32)> {
        let count = (idx.len() / 3 * 3) as u32;
        // (A slot is an even number of indices: its bytes are whole words, as a write to the GPU is.)
        let len = (count + 1) & !1;
        if count == 0 || !self.on {
            return None;
        }
        let i = match self.indices.live(k) {
            Some(i) if self.indices.slots[i].len == len && k.stamp == stamp => i,
            held => {
                let i = match held {
                    Some(i) if self.indices.slots[i].len == len => i,
                    _ => {
                        if let Some(i) = held {
                            self.indices.release(i);
                        }
                        *k = Kept::default();
                        self.indices.take(len, self.frame)?
                    }
                };
                let s = &self.indices.slots[i];
                *k = Kept { slot: i as u32, generation: s.generation, stamp };
                let at = s.at as usize;
                if self.idx.len() < at + len as usize {
                    self.idx.resize(at + len as usize, 0);
                }
                let to = &mut self.idx[at..at + count as usize];
                if turn {
                    for (to, t) in to.chunks_exact_mut(3).zip(idx.chunks_exact(3)) {
                        to.copy_from_slice(&[t[2], t[0], t[1]]);
                    }
                } else {
                    to.copy_from_slice(&idx[..count as usize]);
                }
                self.span(3, at as u32, len);
                i
            }
        };
        let s = &mut self.indices.slots[i];
        s.used = self.frame;
        Some((s.at, count))
    }
}

/// A frame's draws and their vertices.
pub struct DrawList {
    pub pos: Vec<[f32; 3]>,
    pub col: Vec<[u8; 4]>,
    /// Each vertex's face's colour in shadow (receivers'; zeros for the rest), as long as `pos`.
    pub shade: Vec<[u8; 4]>,
    pub idx: Vec<u16>,
    pub draws: Vec<Draw>,
    /// Scratch space reused to defer terrain and overlays until the end of the opaque draws.
    deferred: Vec<Draw>,
    pub casts: Vec<Cast>,
    /// Cockpit and HUD glyphs, in clip space.
    pub letters: Vec<crate::letters::Vertex>,
    /// The light the GPU lights `Kind::Ground` by (`weather::world`); empty where no ground is drawn.
    pub world: Vec<[f32; 4]>,
    /// What the GPU moves plants by (`placed.glsl`; `world`'s last rows): the wind times how much they
    /// flutter and the time, the eye and how far from it they move, the rings of rotor wash.
    pub wind: [[f32; 4]; crate::weather::WIND],
    /// Flight symbols in pixels, with Y up from the bottom.
    pub line_pos: Vec<[f32; 2]>,
    pub line_col: Vec<[u8; 4]>,
    pub clear: [f32; 3],
    pub fog: Option<Fog>,
    /// Lightning's light, 0 to 1: every pixel drawn is brightened by it.
    pub flash: f32,
    /// The drops on the windscreen (`glass`), drawn over the finished frame where it is not the cockpit.
    pub glass: Vec<crate::glass::Shown>,
    /// Geometry was clipped to fit the frame. Lower detail before the next picture.
    pub limited: bool,
    /// Whether the lit meshes that follow are drawn with their materials' texture (`fine`).
    fine: bool,
    /// Preserve the mesh order on adapters that take flat attributes from the last corner.
    pub last_provoking_vertex: bool,
    /// The frame's parts (`Kind::LitPart`): an array of its own on the GPU.
    pub parts: Vec<Part>,
    /// The meshes kept from frame to frame.
    pub keep: Keep,
    /// The states the frame's draws are drawn by (`Draw::state`).
    pub states: Vec<State>,
    /// What new draws take, and whether it was set since the last draw (a state of its own then).
    state: State,
    fresh: bool,
}

/// What a run of draws is drawn by.
#[derive(Clone, Copy, Debug)]
pub struct State {
    /// The draw's space to the eye's (the modelview).
    pub to_eye: Mat4,
    /// The eye's space to clip space, as OpenGL has it (the world's projection, or the cockpit's).
    pub projection: Mat4,
    /// The depth range drawn into: 0..1 the whole of it (the world keeps behind the cockpit's share).
    pub depth: (f32, f32),
    /// Fogged (the world) or not (the cockpit).
    pub fog: bool,
    /// The frame's mark bit for these pixels (the cockpit's).
    pub mark: bool,
    /// A receiver's place in the atlas.
    pub receive: Receive,
    /// What a `Kind::Lit` draw is lit by.
    pub lit: Lit,
}

impl Default for State {
    fn default() -> Self {
        State { lit: Lit::default(), to_eye: Mat4::IDENTITY, projection: Mat4::IDENTITY, depth: (0.0, 1.0), fog: true, mark: false, receive: Receive::default() }
    }
}

impl Default for DrawList {
    fn default() -> Self {
        DrawList {
            last_provoking_vertex: false,
            world: Vec::new(),
            wind: [[0.0; 4]; crate::weather::WIND],
            limited: false,
            fine: false,
            pos: Vec::new(),
            col: Vec::new(),
            shade: Vec::new(),
            idx: Vec::new(),
            draws: Vec::new(),
            deferred: Vec::new(),
            casts: Vec::new(),
            letters: Vec::new(),
            line_pos: Vec::new(),
            line_col: Vec::new(),
            clear: [0.0; 3],
            fog: None,
            flash: 0.0,
            glass: Vec::new(),
            parts: Vec::new(),
            keep: Keep::default(),
            states: Vec::new(),
            state: State::default(),
            fresh: true,
        }
    }
}

impl DrawList {
    // Match the WebGPU adapter's position and index arrays.
    pub const VERTICES: usize = 350_000;
    pub const INDICES: usize = 1_000_000;
    /// The most parts in a frame.
    pub const PARTS: usize = 32_768;
    /// A frame's first part, numbered as the GPU has them: after the kept places (two to a part).
    pub const PART_BASE: u32 = (Keep::PLACES / 2) as u32;

    pub(crate) fn room(&self, vertices: usize, indices: usize) -> bool {
        cfg!(feature = "std") || (self.pos.len() + vertices <= Self::VERTICES && self.idx.len() + indices <= Self::INDICES)
    }

    fn fits(&mut self, vertices: usize, indices: usize) -> bool {
        let fits = self.room(vertices, indices);
        self.limited |= !fits;
        fits
    }

    pub fn clear(&mut self) {
        self.limited = false;
        self.fine = false;
        self.pos.clear();
        self.col.clear();
        self.shade.clear();
        self.idx.clear();
        self.draws.clear();
        self.casts.clear();
        self.letters.clear();
        self.world.clear();
        self.line_pos.clear();
        self.line_col.clear();
        self.fog = None;
        self.flash = 0.0;
        self.glass.clear();
        self.parts.clear();
        self.states.clear();
        self.state = State::default();
        self.fresh = true;
        self.keep.frame += 1;
    }

    /// The scene builds ground before any overlays. Move both together in their original order,
    /// keeping each draw's state and geometry in place. Only other depth writers stay ahead of them.
    pub(crate) fn terrain_last(&mut self) {
        self.deferred.extend(self.draws.extract_if(.., |d| match d.kind {
            Kind::Flat | Kind::Receiver | Kind::Lit | Kind::LitReceiver | Kind::LitPlaced | Kind::LitPart => false,
            Kind::Ground | Kind::GroundFlat | Kind::GroundOwn => true,
            Kind::Overlay | Kind::Decal | Kind::LitDecal | Kind::Wire => true,
            #[cfg(any(not(feature = "std"), test))]
            Kind::Smoke => true,
        }));
        self.draws.append(&mut self.deferred);
    }

    pub(crate) fn current_projection(&self) -> Mat4 {self.state.projection}

    /// The modelview of the draws that follow.
    pub fn to_eye(&mut self, m: Mat4) {
        self.state.to_eye = m;
        self.fresh = true;
    }

    /// The projection of the draws that follow.
    pub fn projection(&mut self, m: Mat4) {
        self.state.projection = m;
        self.fresh = true;
    }

    /// The depth range of the draws that follow.
    pub fn depth_range(&mut self, near: f32, far: f32) {
        self.state.depth = (near, far);
        self.fresh = true;
    }

    /// Whether the draws that follow are fogged.
    pub fn fogged(&mut self, fog: bool) {
        self.state.fog = fog;
        self.fresh = true;
    }

    /// Whether the lit meshes that follow (`Kind::Lit`, `LitReceiver`, `LitPlaced`, `LitPart`) are drawn
    /// with their materials' texture (`surface.rs`): those near enough for it to show. The rest are
    /// drawn as they were before there was one, which costs the GPU less for every pixel of them.
    pub fn fine(&mut self, fine: bool) {
        self.fine = fine;
    }

    /// Whether the draws that follow set the frame's mark bit.
    pub fn marked(&mut self, mark: bool) {
        self.state.mark = mark;
        self.fresh = true;
    }

    /// Where the receivers that follow look in the atlas.
    pub fn receive(&mut self, r: Receive) {
        self.state.receive = r;
        self.fresh = true;
    }

    /// What the `Kind::Lit` draws from here on are lit by.
    pub fn lit(&mut self, l: Lit) {
        self.state.lit = l;
        self.fresh = true;
    }

    fn push(&mut self, kind: Kind, range: Range) {
        if self.fresh || self.states.is_empty() {
            self.states.push(self.state);
            self.fresh = false;
        }
        self.draws.push(Draw { kind, range, state: self.states.len() as u32 - 1, places: (0, 0), fine: self.fine });
    }

    /// What `d`, one of this frame's draws, is drawn by.
    pub fn state(&self, d: &Draw) -> &State {
        &self.states[d.state as usize]
    }

    /// Keep the winding and put the colour on the adapter's provoking vertex.
    fn copy_indexed(&mut self, pos: &[[f32; 3]], col: Option<&[[u8; 4]]>, shade: Option<&[[u8; 4]]>, idx: &[u16]) -> Option<Range> {
        let n = idx.iter().copied().max()? as usize + 1;
        if !self.fits(n, idx.len()) {
            return None;
        }
        let (base, first) = (self.pos.len() as u32, self.idx.len() as u32);
        self.pos.extend_from_slice(&pos[..n]);
        self.fill(col.map(|c| &c[..n]), shade.map(|s| &s[..n]));
        if self.last_provoking_vertex {
            self.idx.extend_from_slice(&idx[..idx.len() / 3 * 3]);
        } else {
            for t in idx.chunks_exact(3) {
                self.idx.extend([t[2], t[0], t[1]]);
            }
        }
        Some(Range::Indexed { first, count: idx.len() as u32 / 3 * 3, base })
    }

    /// Brings `col` and `shade` up to `pos`'s length with what is given, or zeros.
    fn fill(&mut self, col: Option<&[[u8; 4]]>, shade: Option<&[[u8; 4]]>) {
        let n = self.pos.len();
        match col {
            Some(c) => self.col.extend_from_slice(c),
            None => self.col.resize(n, [0; 4]),
        }
        match shade {
            Some(s) => self.shade.extend_from_slice(s),
            None => self.shade.resize(n, [0; 4]),
        }
        debug_assert!(self.col.len() == n && self.shade.len() == n);
    }

    /// Triangles of `pos` and `col` (as many of each as the indices reach) by `idx`, three a face, the
    /// face's colour on its last vertex.
    pub fn indexed(&mut self, kind: Kind, pos: &[[f32; 3]], col: &[[u8; 4]], idx: &[u16]) {
        if let Some(range) = self.copy_indexed(pos, Some(col), None, idx) {
            self.push(kind, range);
        }
    }

    /// As `indexed`, with each face's colour in shadow (`shade`, on its last vertex too): a receiver.
    pub fn indexed_shaded(&mut self, kind: Kind, pos: &[[f32; 3]], col: &[[u8; 4]], shade: &[[u8; 4]], idx: &[u16]) {
        if let Some(range) = self.copy_indexed(pos, Some(col), Some(shade), idx) {
            self.push(kind, range);
        }
    }

    /// Triangles of `pos` and `col`, three vertices a face, all three of the face's colour.
    pub fn plain(&mut self, kind: Kind, pos: &[[f32; 3]], col: &[[u8; 4]]) {
        if !pos.is_empty() && self.fits(pos.len(), 0) {
            let first = self.pos.len() as u32;
            self.pos.extend_from_slice(pos);
            self.fill(Some(&col[..pos.len()]), None);
            self.push(kind, Range::Plain { first, count: pos.len() as u32 });
        }
    }

    /// As `plain`, with each face's colour in shadow: a receiver.
    pub fn plain_shaded(&mut self, kind: Kind, pos: &[[f32; 3]], col: &[[u8; 4]], shade: &[[u8; 4]]) {
        if !pos.is_empty() && self.fits(pos.len(), 0) {
            let first = self.pos.len() as u32;
            self.pos.extend_from_slice(pos);
            self.fill(Some(&col[..pos.len()]), Some(&shade[..pos.len()]));
            self.push(kind, Range::Plain { first, count: pos.len() as u32 });
        }
    }

    /// A mesh's range in the kept arrays, if there is room for it there.
    fn keep_indexed(&mut self, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], col: Option<&[[u8; 4]]>, shade: Option<&[[u8; 4]]>, i: &mut Kept, idx: &[u16]) -> Option<Range> {
        debug_assert!(idx.iter().all(|&k| (k as usize) < pos.len()));
        let base = self.keep.vertices(v, stamp, pos, col, shade)?;
        let (first, count) = self.keep.indices(i, 0, idx, !self.last_provoking_vertex)?;
        Some(Range::Indexed { first: Keep::INDEX_BASE + first, count, base: Keep::VERTEX_BASE + base })
    }

    /// As `indexed` (or `indexed_shaded`, with `shade`), the mesh kept on the GPU from frame to frame:
    /// `v` its vertices' place there and `i` its indices', which the caller keeps with the mesh. All of
    /// `pos` is the mesh's (and as much of `col` and `shade`); `stamp` is another when any of them has
    /// changed, and `idx` never changes under one `i`. Copied as `indexed` does where nothing more can
    /// be kept.
    #[allow(clippy::too_many_arguments)]
    pub fn kept(&mut self, kind: Kind, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], col: &[[u8; 4]], shade: Option<&[[u8; 4]]>, i: &mut Kept, idx: &[u16]) {
        let range = match self.keep_indexed(v, stamp, pos, Some(col), shade, i, idx) {
            Some(range) => Some(range),
            None => self.copy_indexed(pos, Some(col), shade, idx),
        };
        if let Some(range) = range {
            self.push(kind, range);
        }
    }

    /// As `plain` (or `plain_shaded`, with `shade`), the triangles kept on the GPU from frame to frame as
    /// `kept` keeps a mesh's vertices.
    pub fn kept_plain(&mut self, kind: Kind, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], col: &[[u8; 4]], shade: Option<&[[u8; 4]]>) {
        match self.keep.vertices(v, stamp, pos, Some(col), shade) {
            Some(at) => self.push(kind, Range::Plain { first: Keep::VERTEX_BASE + at, count: pos.len() as u32 }),
            None => match shade {
                Some(shade) => self.plain_shaded(kind, pos, col, shade),
                None => self.plain(kind, pos, col),
            },
        }
    }

    /// As `cast`, the mesh kept as `kept` keeps it (the same `v`, `stamp` and `i` where it is drawn too).
    #[allow(clippy::too_many_arguments)]
    pub fn cast_kept(&mut self, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], i: &mut Kept, idx: &[u16], to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        let range = match self.keep_indexed(v, stamp, pos, None, None, i, idx) {
            Some(range) => Some(range),
            None => self.copy_indexed(pos, None, None, idx),
        };
        if let Some(range) = range {
            self.casts.push(Cast { range, to_light, viewport, offset, places: (0, 0), parts: false });
        }
    }

    /// A lit mesh kept as `kept` keeps it (`col` and `nrm` as `Kind::Lit` has them), drawn at each of
    /// `count` of the kept places from `first` (`Keep::places`). False if it could not be kept: it is
    /// not drawn then.
    #[allow(clippy::too_many_arguments)]
    pub fn kept_placed(&mut self, v: &mut Kept, pos: &[[f32; 3]], col: &[[u8; 4]], nrm: &[[u8; 4]], i: &mut Kept, idx: &[u16], first: u32, count: u32) -> bool {
        let Some(range) = self.keep_indexed(v, 0, pos, Some(col), Some(nrm), i, idx) else {
            return false;
        };
        self.push(Kind::LitPlaced, range);
        if let Some(d) = self.draws.last_mut() {
            d.places = (first, count);
        }
        true
    }

    /// As `cast_kept`, the caster at each of `count` of the kept places from `first`; `to_light` is the
    /// places' space to the light's.
    #[allow(clippy::too_many_arguments)]
    pub fn cast_placed(&mut self, v: &mut Kept, pos: &[[f32; 3]], i: &mut Kept, idx: &[u16], first: u32, count: u32, to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) -> bool {
        let Some(range) = self.keep_indexed(v, 0, pos, None, None, i, idx) else {
            return false;
        };
        self.casts.push(Cast { range, to_light, viewport, offset, places: (first, count), parts: false });
        true
    }

    /// Plain triangles kept as `kept_plain` keeps them, not drawn: where they are, a vertex of the GPU's
    /// arrays, for `run` and `cast_run` to draw many that lie together in one draw. None if there is
    /// no room to keep them.
    pub fn hold(&mut self, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], col: Option<&[[u8; 4]]>, shade: Option<&[[u8; 4]]>) -> Option<u32> {
        self.keep.vertices(v, stamp, pos, col, shade).map(|at| Keep::VERTEX_BASE + at)
    }

    /// `count` kept vertices from `first` (`hold`'s), three a triangle, as one draw.
    pub fn run(&mut self, kind: Kind, first: u32, count: u32) {
        self.push(kind, Range::Plain { first, count });
    }

    /// Puts `parts` among the frame's: where, the first of them and how many, for `run_parts` and
    /// `cast_parts`. None if the frame has no room for them.
    pub fn part_run(&mut self, parts: &[Part]) -> Option<(u32, u32)> {
        if self.parts.len() + parts.len() > Self::PARTS {
            self.limited = true;
            return None;
        }
        let first = Self::PART_BASE + self.parts.len() as u32;
        self.parts.extend_from_slice(parts);
        Some((first, parts.len() as u32))
    }

    /// A kept mesh (`count` vertices from `first`, `hold`'s) drawn as each of `parts` (`part_run`'s).
    pub fn run_parts(&mut self, first: u32, count: u32, parts: (u32, u32)) {
        if parts.1 == 0 {
            return;
        }
        self.push(Kind::LitPart, Range::Plain { first, count });
        if let Some(d) = self.draws.last_mut() {
            d.places = parts;
        }
    }

    /// As `run_parts`, cast.
    pub fn cast_parts(&mut self, first: u32, count: u32, parts: (u32, u32), to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        if parts.1 != 0 {
            self.casts.push(Cast { range: Range::Plain { first, count }, to_light, viewport, offset, places: parts, parts: true });
        }
    }

    /// As `run`, cast.
    pub fn cast_run(&mut self, first: u32, count: u32, to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        self.casts.push(Cast { range: Range::Plain { first, count }, to_light, viewport, offset, places: (0, 0), parts: false });
    }

    /// As `cast_kept`, plain triangles kept as `kept_plain` keeps them (the same `v` and `stamp`).
    pub fn cast_kept_plain(&mut self, v: &mut Kept, stamp: u64, pos: &[[f32; 3]], to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        if let Some(at) = self.keep.vertices(v, stamp, pos, None, None) {
            self.casts.push(Cast { range: Range::Plain { first: Keep::VERTEX_BASE + at, count: pos.len() as u32 }, to_light, viewport, offset, places: (0, 0), parts: false });
        } else if self.fits(pos.len(), 0) {
            let first = self.pos.len() as u32;
            self.pos.extend_from_slice(pos);
            self.fill(None, None);
            self.casts.push(Cast { range: Range::Plain { first, count: pos.len() as u32 }, to_light, viewport, offset, places: (0, 0), parts: false });
        }
    }

    /// A caster: `pos` by `idx` into the atlas's rect `viewport`, by `to_light`.
    pub fn cast(&mut self, pos: &[[f32; 3]], idx: &[u16], to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        if let Some(range) = self.copy_indexed(pos, None, None, idx) {
            self.casts.push(Cast { range, to_light, viewport, offset, places: (0, 0), parts: false });
        }
    }

    /// Triangles in all (drawn, not cast).
    pub fn triangles(&self) -> usize {
        self.draws
            .iter()
            .filter(|d| d.kind != Kind::Wire)
            .map(|d| match d.range {
                Range::Indexed { count, .. } | Range::Plain { count, .. } => count as usize / 3 * d.places.1.max(1) as usize,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_follows_opaque_geometry_and_precedes_overlays() {
        use Kind::*;
        let mut list = DrawList::default();
        let kinds = [LitReceiver, GroundFlat, Ground, GroundOwn, LitPlaced, Lit, LitDecal, LitPart, Decal, Flat, Wire, Flat, Smoke];
        for kind in kinds {
            list.to_eye(Mat4::IDENTITY);
            list.plain(kind, &[[0.; 3]; 3], &[[0; 4]; 3]);
        }
        list.terrain_last();
        let order: Vec<_> = list.draws.iter().map(|d| (d.kind, d.state)).collect();
        assert_eq!(order, [
            (LitReceiver, 0), (LitPlaced, 4), (Lit, 5), (LitPart, 7), (Flat, 9), (Flat, 11),
            (GroundFlat, 1), (Ground, 2), (GroundOwn, 3), (LitDecal, 6), (Decal, 8), (Wire, 10), (Smoke, 12),
        ]);
    }

    /// The face's colour, on its last vertex as given, is on its first as drawn; the winding is kept.
    #[test]
    fn indexed_turns_each_face_to_put_its_colour_first() {
        let mut l = DrawList::default();
        let pos = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let col = [[0; 4], [0; 4], [9, 9, 9, 255], [7, 7, 7, 255]];
        l.indexed(Kind::Flat, &pos, &col, &[0, 1, 2, 2, 1, 3]);
        l.indexed(Kind::Flat, &pos, &col, &[0, 1, 2]);
        assert_eq!(l.idx, [2, 0, 1, 3, 2, 1, 2, 0, 1]);
        assert_eq!(l.pos.len(), 4 + 3);
        match (l.draws[0].range, l.draws[1].range) {
            (Range::Indexed { first: 0, count: 6, base: 0 }, Range::Indexed { first: 6, count: 3, base: 4 }) => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(l.triangles(), 3);
    }

    #[test]
    fn last_vertex_adapter_keeps_lit_and_shadow_colours_across_frames() {
        let mut l = DrawList { last_provoking_vertex: true, ..Default::default() };
        let idx = [0, 1, 2, 2, 1, 3];
        for _ in 0..2 {
            l.clear();
            l.indexed_shaded(Kind::Receiver, &[[0.; 3]; 4], &[[1; 4], [2; 4], [3; 4], [4; 4]],
                &[[5; 4], [6; 4], [7; 4], [8; 4]], &idx);
            assert_eq!(l.idx, idx);
            for (i, face) in l.idx.chunks_exact(3).enumerate() {
                let v = face[2] as usize;
                assert_eq!((l.col[v], l.shade[v]), ([(3 + i) as u8; 4], [(7 + i) as u8; 4]));
            }
        }
    }

    /// A kept mesh is put once, drawn where it was put, and put again only when its stamp is another;
    /// what it draws is what a copy draws.
    #[test]
    fn a_kept_mesh_is_put_once_and_draws_as_a_copy() {
        let pos = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]];
        let col = [[1; 4], [2; 4], [3; 4], [4; 4]];
        let shade = [[5; 4], [6; 4], [7; 4], [8; 4]];
        let idx = [0, 1, 2, 2, 1, 3];
        let mut copy = DrawList::default();
        copy.indexed_shaded(Kind::Receiver, &pos, &col, &shade, &idx);
        let mut l = DrawList::default();
        let (mut v, mut i) = (Kept::default(), Kept::default());
        for frame in 0..3 {
            l.clear();
            // Cast first, as a scene is: the colours come when it is drawn.
            l.cast_kept(&mut v, 7, &pos, &mut i, &idx, Mat4::IDENTITY, [0, 0, 4, 4], (1.0, 1.0));
            l.kept(Kind::Receiver, &mut v, 7, &pos, &col, Some(&shade), &mut i, &idx);
            assert!(l.pos.is_empty() && l.idx.is_empty(), "nothing is copied");
            let Range::Indexed { first, count, base } = l.draws[0].range else { panic!() };
            assert_eq!((first, count, base), (Keep::INDEX_BASE, 6, Keep::VERTEX_BASE));
            assert!(matches!(l.casts[0].range, Range::Indexed { first: f, count: 6, base: b } if f == first && b == base));
            assert_eq!((&l.keep.pos[..], &l.keep.col[..], &l.keep.shade[..], &l.keep.idx[..]), (&copy.pos[..], &copy.col[..], &copy.shade[..], &copy.idx[..]));
            assert_eq!(l.keep.spans.len(), if frame == 0 { 4 } else { 0 }, "frame {frame}");
            l.keep.spans.clear();
        }
        // Other colours under another stamp: the same place, all of it put again.
        l.clear();
        l.kept(Kind::Flat, &mut v, 8, &pos, &shade, None, &mut i, &idx);
        assert_eq!(l.keep.col, shade);
        assert_eq!(l.keep.spans, [Span { stream: 0, first: 0, count: 4 }, Span { stream: 1, first: 0, count: 4 }]);
        assert_eq!(l.keep.held(), (4, 6));
    }

    #[test]
    fn kept_triangles_draw_as_plain_ones() {
        let pos = [[1.0; 3]; 6];
        let col = [[4; 4]; 6];
        let mut l = DrawList::default();
        let mut v = Kept::default();
        l.kept_plain(Kind::Flat, &mut v, 1, &pos, &col, None);
        assert!(l.pos.is_empty());
        assert!(matches!(l.draws[0].range, Range::Plain { first: Keep::VERTEX_BASE, count: 6 }));
        assert_eq!((&l.keep.pos[..], &l.keep.col[..]), (&pos[..], &col[..]));
    }

    /// With no room left, what was not drawn lately gives way; with none of that either, the mesh is
    /// copied, and draws the same.
    #[test]
    fn kept_meshes_give_way_or_are_copied() {
        let pos = vec![[0.0; 3]; Keep::VERTICES / 2 + 1];
        let col = vec![[9; 4]; pos.len()];
        let idx = [0, 1, 2];
        let mut l = DrawList::default();
        let mut k = [(Kept::default(), Kept::default()); 3];
        l.clear();
        l.kept(Kind::Flat, &mut k[0].0, 0, &pos, &col, None, &mut k[0].1, &idx);
        // No room for a second, and the first was drawn this frame: copied.
        l.kept(Kind::Flat, &mut k[1].0, 0, &pos[..3], &col, None, &mut k[1].1, &idx);
        l.kept(Kind::Flat, &mut k[2].0, 0, &pos, &col, None, &mut k[2].1, &idx);
        assert_eq!((l.pos.len(), l.idx.len(), l.draws.len()), (3, 3, 3));
        assert!(matches!(l.draws[2].range, Range::Indexed { first: 0, count: 3, base: 0 }));
        assert_eq!(k[2].0, Kept::default());
        // Two frames on the first has not been drawn: it gives way, and knows it when drawn again.
        l.clear();
        l.clear();
        l.kept(Kind::Flat, &mut k[2].0, 0, &pos, &col, None, &mut k[2].1, &idx);
        assert!(l.pos.is_empty());
        assert_eq!(l.keep.vertices.live(&k[0].0), None);
        assert!(l.keep.vertices.live(&k[2].0).is_some());
        l.kept(Kind::Flat, &mut k[0].0, 0, &pos, &col, None, &mut k[0].1, &idx);
        assert_eq!(l.pos.len(), 3, "copied: the other was drawn this frame");
        // Off, everything is copied.
        l.clear();
        l.keep.on = false;
        l.kept(Kind::Flat, &mut k[2].0, 0, &pos[..3], &col, None, &mut k[2].1, &idx);
        assert_eq!(l.pos.len(), 3);
    }

    /// The three vertex arrays keep in step whatever is drawn or cast.
    #[test]
    fn the_arrays_keep_in_step() {
        let mut l = DrawList::default();
        let pos = [[0.0; 3]; 3];
        let col = [[1; 4]; 3];
        l.plain(Kind::Flat, &pos, &col);
        l.cast(&pos, &[0, 1, 2], Mat4::IDENTITY, [0, 0, 4, 4], (1.0, 1.0));
        l.indexed_shaded(Kind::Receiver, &pos, &col, &[[2; 4]; 3], &[0, 1, 2]);
        l.plain_shaded(Kind::Overlay, &pos, &col, &[[3; 4]; 3]);
        assert_eq!((l.pos.len(), l.col.len(), l.shade.len()), (12, 12, 12));
        assert_eq!(l.shade[6], [2; 4]);
        assert_eq!(l.shade[9], [3; 4]);
        assert_eq!((l.draws.len(), l.casts.len()), (3, 1));
    }

    /// A place puts a mesh's points where its placement does, and is one instance's 32 bytes.
    #[test]
    fn a_place_puts_points_where_the_placement_does() {
        assert_eq!(core::mem::size_of::<Place>(), 32);
        let to_world = crate::objects::placement(Vec3::new(120.0, 30.0, -45.0), 0.7);
        let place = Place::new(&to_world, 0.5, true);
        for p in [[1.0, 2.0, 3.0], [-4.0, 0.0, 0.5], [0.0, 9.0, -2.0]] {
            let want: [f32; 3] = to_world.transform_point(p.into()).into();
            let got = place.point(p);
            assert!(want.iter().zip(got).all(|(a, b)| (a - b).abs() < 1e-4), "{want:?} {got:?}");
        }
        assert_eq!((place.par[0], place.par[2], place.is_gone()), (128, 255, false));
    }

    /// Places are put on the GPU once, again only when they are said to be others, and a mesh drawn
    /// at them is one draw however many they are.
    #[test]
    fn kept_places_are_sent_once_and_drawn_in_one_draw() {
        let mut l = DrawList::default();
        let places = [Place::default(); 5];
        let (mut k, mut v, mut i) = (Kept::default(), Kept::default(), Kept::default());
        let pos = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let (col, nrm) = ([[9, 9, 9, 255]; 3], [[128, 255, 128, 255]; 3]);
        for (frame, stamp) in [0, 0, 1].into_iter().enumerate() {
            l.clear();
            l.keep.spans.clear();
            let at = l.keep.places(&mut k, stamp, &places).unwrap();
            assert!(l.kept_placed(&mut v, &pos, &col, &nrm, &mut i, &[0, 1, 2], at + 1, 3));
            let sent = l.keep.spans.iter().filter(|s| s.stream == 4).map(|s| s.count).sum::<u32>();
            assert_eq!(sent, if frame == 1 { 0 } else { 5 }, "frame {frame}");
            assert_eq!((l.draws.len(), l.draws[0].kind, l.draws[0].places, l.triangles()), (1, Kind::LitPlaced, (at + 1, 3), 3));
            assert!(l.pos.is_empty() && l.idx.is_empty());
        }
        assert!(l.cast_placed(&mut v, &pos, &mut i, &[0, 1, 2], 0, 5, Mat4::IDENTITY, [0, 0, 8, 8], (1.0, 1.0)));
        assert_eq!(l.casts[0].places, (0, 5));
    }

    /// A part kept among the places is its own bytes there, at a whole part's number.
    #[test]
    fn a_kept_part_is_its_bytes_among_the_places() {
        let part = Part { m: [[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0], [9.0, 10.0, 11.0, 12.0]], col: [1, 2, 3, 4], q: 0.25, sun: -1.0, spare: 7.5 };
        assert_eq!(core::mem::size_of::<Part>(), 2 * core::mem::size_of::<Place>());
        let places = part.as_places();
        // SAFETY: both are plain data of the same size, read as bytes.
        let (a, b) = unsafe { (core::slice::from_raw_parts(&part as *const Part as *const u8, 64), core::slice::from_raw_parts(places.as_ptr() as *const u8, 64)) };
        assert_eq!(a, b);
        let mut l = DrawList::default();
        let (mut odd, mut k) = (Kept::default(), Kept::default());
        l.keep.places(&mut odd, 1, &[Place::default()]).unwrap();
        let at = l.keep.parts(&mut k, 1, &[part, part]).unwrap();
        assert_eq!(l.keep.places[at as usize * 2..at as usize * 2 + 2], places);
        assert_eq!(l.keep.places[at as usize * 2 + 2..at as usize * 2 + 4], places);
        assert_eq!(l.keep.parts(&mut k, 1, &[part, part]), Some(at));
        assert!(at < DrawList::PART_BASE);
    }
}

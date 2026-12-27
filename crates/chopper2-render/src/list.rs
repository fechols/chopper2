//! A frame as a list of draws: what the renderers here work out, and all the Vulkan backend
//! (`chopper2-gpu`) is given. Every vertex of the frame is copied into the list (positions, colours,
//! shadowed colours and indices each in one array), so the backend uploads four buffers and replays the
//! draws; nothing is kept on the GPU from frame to frame. (The FPGA's GPU transformed every vertex on the
//! CPU; a copy is far less.)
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
use chopper_world::math::Mat4;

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
    /// Lines, not faces (night vision's, `wire`): pairs of points, depth tested less-or-equal and not
    /// written.
    Wire,
    /// Premultiplied translucent faces. The third vertex stream holds UV and layer.
    #[cfg(any(not(feature = "std"), test))]
    Smoke,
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

#[derive(Clone, Copy, Debug)]
pub enum Range {
    /// `count` indices from `first`, each added to `base` (a vertex).
    Indexed { first: u32, count: u32, base: u32 },
    /// `count` vertices from `first`, three a triangle.
    Plain { first: u32, count: u32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub kind: Kind,
    pub range: Range,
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
}

#[derive(Clone, Copy, Debug)]
pub struct Fog {
    pub colour: [f32; 3],
    pub start: f32,
    pub end: f32,
}

/// A frame's draws and their vertices.
pub struct DrawList {
    pub pos: Vec<[f32; 3]>,
    pub col: Vec<[u8; 4]>,
    /// Each vertex's face's colour in shadow (receivers'; zeros for the rest), as long as `pos`.
    pub shade: Vec<[u8; 4]>,
    pub idx: Vec<u16>,
    pub draws: Vec<Draw>,
    pub casts: Vec<Cast>,
    /// Cockpit and HUD glyphs, in clip space.
    pub letters: Vec<crate::letters::Vertex>,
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
    /// Preserve the mesh order on adapters that take flat attributes from the last corner.
    pub last_provoking_vertex: bool,
    /// What new draws take.
    state: State,
}

#[derive(Clone, Copy)]
struct State {
    to_eye: Mat4,
    projection: Mat4,
    depth: (f32, f32),
    fog: bool,
    mark: bool,
    receive: Receive,
}

impl Default for State {
    fn default() -> Self {
        State { to_eye: Mat4::IDENTITY, projection: Mat4::IDENTITY, depth: (0.0, 1.0), fog: true, mark: false, receive: Receive::default() }
    }
}

impl Default for DrawList {
    fn default() -> Self {
        DrawList {
            last_provoking_vertex: false,
            limited: false,
            pos: Vec::new(),
            col: Vec::new(),
            shade: Vec::new(),
            idx: Vec::new(),
            draws: Vec::new(),
            casts: Vec::new(),
            letters: Vec::new(),
            line_pos: Vec::new(),
            line_col: Vec::new(),
            clear: [0.0; 3],
            fog: None,
            flash: 0.0,
            glass: Vec::new(),
            state: State::default(),
        }
    }
}

impl DrawList {
    // Match the WebGPU adapter's position and index arrays.
    pub const VERTICES: usize = 350_000;
    pub const INDICES: usize = 1_000_000;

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
        self.pos.clear();
        self.col.clear();
        self.shade.clear();
        self.idx.clear();
        self.draws.clear();
        self.casts.clear();
        self.letters.clear();
        self.line_pos.clear();
        self.line_col.clear();
        self.fog = None;
        self.flash = 0.0;
        self.glass.clear();
        self.state = State::default();
    }

    pub(crate) fn current_projection(&self) -> Mat4 {self.state.projection}

    /// The modelview of the draws that follow.
    pub fn to_eye(&mut self, m: Mat4) {
        self.state.to_eye = m;
    }

    /// The projection of the draws that follow.
    pub fn projection(&mut self, m: Mat4) {
        self.state.projection = m;
    }

    /// The depth range of the draws that follow.
    pub fn depth_range(&mut self, near: f32, far: f32) {
        self.state.depth = (near, far);
    }

    /// Whether the draws that follow are fogged.
    pub fn fogged(&mut self, fog: bool) {
        self.state.fog = fog;
    }

    /// Whether the draws that follow set the frame's mark bit.
    pub fn marked(&mut self, mark: bool) {
        self.state.mark = mark;
    }

    /// Where the receivers that follow look in the atlas.
    pub fn receive(&mut self, r: Receive) {
        self.state.receive = r;
    }

    fn push(&mut self, kind: Kind, range: Range) {
        let s = self.state;
        self.draws.push(Draw { kind, range, to_eye: s.to_eye, projection: s.projection, depth: s.depth, fog: s.fog, mark: s.mark, receive: s.receive });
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

    /// A caster: `pos` by `idx` into the atlas's rect `viewport`, by `to_light`.
    pub fn cast(&mut self, pos: &[[f32; 3]], idx: &[u16], to_light: Mat4, viewport: [i32; 4], offset: (f32, f32)) {
        if let Some(range) = self.copy_indexed(pos, None, None, idx) {
            self.casts.push(Cast { range, to_light, viewport, offset });
        }
    }

    /// Triangles in all (drawn, not cast).
    pub fn triangles(&self) -> usize {
        self.draws
            .iter()
            .filter(|d| d.kind != Kind::Wire)
            .map(|d| match d.range {
                Range::Indexed { count, .. } | Range::Plain { count, .. } => count as usize / 3,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

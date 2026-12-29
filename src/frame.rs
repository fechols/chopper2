//! Draw the shadows, scene, cockpit and HUD with the Zeus 2 WebGPU bridge in zg.c.
use alloc::vec::Vec;

use chopper_world::math::Mat4;
use chopper2_render::list::{Kind, Range};
use chopper2_render::quality::Scaler;
use chopper2_render::{DrawList, dither};

/// Vertices and indices there is room for in a frame.
const VERTICES: usize = DrawList::VERTICES;
const INDICES: usize = DrawList::INDICES;
/// The most vertices of the HUD's lines as triangles: six a line.
const LINE_VERTICES: usize = 6 * 8192;
/// And of the windscreen's drops: six a drop.
const GLASS_VERTICES: usize = 6 * 1024;
/// A float depth's polygon offset units for D16's (chopper2-gpu's `units`).
const UNITS: f32 = 256.0;
/// The overlay's and the decal's offset towards the eye: slope factor, D16's units.
const OVERLAY_OFFSET: (f32, f32) = (-1.0, -2.0);

/// `push.glsl`'s block: 60 words.
#[repr(C)]
#[derive(Clone, Copy)]
struct Push {
    clip: [[f32; 4]; 4],
    eye_z: [f32; 4],
    fog: [f32; 4],
    fog_range: [f32; 2],
    seed: u32,
    flash: f32,
    atlas: [[f32; 4]; 3],
    window: [f32; 4],
    far_atlas: [[f32; 4]; 3],
    far_window: [f32; 4],
}

/// A draw as `zg.c` takes it.
#[repr(C)]
struct ZgDraw {
    /// 0 flat, 1 receiver, 2 overlay, 3 decal.
    kind: u32,
    indexed: u32,
    first: u32,
    count: u32,
    base: u32,
    /// A mesh at many places (`Draw::places`).
    places: [u32; 2],
    /// Polygon offset: units, slope factor.
    bias: [f32; 2],
    /// Which of the frame's states it is drawn by (`ZgState`).
    state: u32,
}

/// What a run of draws is drawn by (`list::State`), as `zg.c` takes it: its block is made and sent
/// once, however many draws share it.
#[repr(C)]
struct ZgState {
    depth: [f32; 2],
    block: Push,
    /// What a lit draw is lit by: the block's last words, for the kinds that have them (`list::Lit`).
    lit: [[f32; 4]; 5],
}

#[repr(C)]
struct ZgCast {
    indexed: u32,
    first: u32,
    count: u32,
    base: u32,
    places: [u32; 2],
    /// 1: the places are the frame's parts.
    parts: u32,
    viewport: [i32; 4],
    bias: [f32; 2],
    clip: [[f32; 4]; 4],
}

#[repr(C)]
struct ZgFrame {
    /// Where the GPU sees the arrays.
    pos: u32,
    col: u32,
    shade: u32,
    idx: u32,
    draws: *const ZgDraw,
    casts: *const ZgCast,
    states: *const ZgState,
    n_draws: u32,
    n_casts: u32,
    n_states: u32,
    /// The sky: red, green, blue.
    clear: [u8; 4],
    /// The HUD's lines as triangles: where the GPU sees their positions and colours, how many
    /// vertices, their block.
    line_pos: u32,
    line_col: u32,
    n_line: u32,
    line_block: Push,
    /// The drops on the windscreen: a square each, six floats a corner (the corner, the drop's
    /// centre, its radius and kind), how many corners, their block.
    glass: u32,
    n_glass: u32,
    glass_block: Push,
    /// How much of the arrays the frame uses: vertices, indices (for a GPU the arrays are copied to).
    n_vert: u32,
    n_idx: u32,
    letters: u32,
    n_letters: u32,
    /// The kept arrays (`Keep`'s positions, colours, colours in shadow and indices, which the GPU has
    /// after the frame's own in its arrays, and its places), and the parts of them it has not yet.
    kept: [u32; 5],
    spans: *const chopper2_render::list::Span,
    n_spans: u32,
    /// The light the GPU lights the ground by (`weather::world`), as so many `vec4`.
    world: *const [f32; 4],
    n_world: u32,
    /// The frame's parts (`list::Part`), where the GPU sees them, and how many.
    parts: u32,
    n_parts: u32,
}

unsafe extern "C" {
    fn zg_logical_width() -> u32;
    fn zg_init(atlas: u32, mask: *const u8, width: u32, height: u32);
    fn zg_render_height() -> u32;
    fn zg_frame(f: *const ZgFrame, tag: u64, height: u32, filter: Scaler, profile: bool) -> u32;
    fn zg_gpu_time(tag: *mut u64, ns: *mut u64) -> i32;
    fn zg_present() -> u32;
    fn zg_passed(mark: u32) -> i32;
}

/// Same coordinates for the flight camera, renderer, glass and HUD.
pub fn logical_size() -> (u32, u32) {
    // SAFETY: reads the console's suggested picture shape, kept from this rank's first call.
    (unsafe { zg_logical_width() }, 540)
}

pub fn render_height() -> u32 {
    // SAFETY: the height chosen when building the cartridge.
    unsafe { zg_render_height() }
}

/// A frame's arrays, in RAM the GPU sees: the draw list fills them (they are its own while it does,
/// never grown: there is room for the largest frame), the GPU reads them where they are, and the list
/// goes on with the other set. `mark` is after the commands that read them.
struct Set {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    shade: Vec<[u8; 4]>,
    idx: Vec<u16>,
    mark: Option<u32>,
}

// WebGPU copies these bytes on writeBuffer. They live in ordinary Wasm memory.
fn seen<T>(n: usize) -> Vec<T> {
    Vec::with_capacity(n)
}

fn range(r: Range) -> (u32, u32, u32, u32) {
    match r {
        Range::Indexed { first, count, base } => (1, first, count, base),
        Range::Plain { first, count } => (0, first, count, 0),
    }
}

/// The console's screen: a frame's draw list drawn by its GPU and shown.
pub struct Screen {
    /// OpenGL's clip space to the console's: y down, depth 0..1 (as Vulkan's).
    fix: Mat4,
    /// The set the list is not filling: the one the GPU may still be reading.
    spare: Option<Set>,
    pub frames: u32,
    logical: (u32, u32),
    /// The shadow atlas's width.
    atlas: u32,
    draws: Vec<ZgDraw>,
    casts: Vec<ZgCast>,
    states: Vec<ZgState>,
    /// The HUD's lines as triangles (the console's GPU draws no lines), in RAM the GPU sees: two sets,
    /// a frame's and the one before's, which the GPU may still be reading.
    lines: Option<[(Vec<[f32; 3]>, Vec<[u8; 4]>); 2]>,
    /// And the windscreen's drops' corners, the same way.
    glass: Option<[Vec<[f32; 6]>; 2]>,
}

impl Screen {
    pub fn new(atlas: u32) -> Self {
        let fix = Mat4::from_rows([[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.5, 0.5], [0.0, 0.0, 0.0, 1.0]]);
        Self { fix, logical: logical_size(), spare: None, frames: 0, atlas, draws: Vec::new(), casts: Vec::new(), states: Vec::new(), lines: None, glass: None }
    }

    /// Draws `list` and shows it; the list goes on in other arrays (the GPU reads these where they
    /// are). Returns the submission timestamp and time spent acquiring and presenting.
    fn show(&mut self, list: &mut DrawList, tag: u64, height: u32, filter: Scaler) -> (u64, u64) {
        let t0 = crate::time_us();
        if self.spare.is_none() {
            // SAFETY: once, on the CPU that draws.
            use chopper2_render::text::lettering::{MASK, WIDTH, HEIGHT};
            unsafe { zg_init(self.atlas, MASK.as_ptr(), WIDTH as u32, HEIGHT as u32) };
            // The first frame was made on the heap: copied once into a set of its own.
            let mut first = Set { pos: seen(VERTICES), col: seen(VERTICES), shade: seen(VERTICES), idx: seen(INDICES), mark: None };
            first.pos.extend_from_slice(&list.pos);
            first.col.extend_from_slice(&list.col);
            first.shade.extend_from_slice(&list.shade);
            first.idx.extend_from_slice(&list.idx);
            list.pos = first.pos;
            list.col = first.col;
            list.shade = first.shade;
            list.idx = first.idx;
            self.spare = Some(Set { pos: seen(VERTICES), col: seen(VERTICES), shade: seen(VERTICES), idx: seen(INDICES), mark: None });
        }
        assert!(list.pos.capacity() == VERTICES && list.idx.capacity() == INDICES, "a frame larger than its arrays");
        let seed = dither::seed(self.frames);
        let (fog_colour, fog_range) = match list.fog {
            Some(f) if f.end != f.start => (f.colour, [f.end, 1.0 / (f.end - f.start)]),
            _ => ([0.0; 3], [0.0, 0.0]),
        };
        let blank = Push { clip: Mat4::IDENTITY.0, eye_z: [0.0; 4], fog: [0.0; 4], fog_range: [0.0; 2], seed, flash: 0.0, atlas: [[0.0; 4]; 3], window: [0.0; 4], far_atlas: [[0.0; 4]; 3], far_window: [0.0; 4] };
        // (What plants move by is the world block's last rows.)
        if let Some(n) = list.world.len().checked_sub(list.wind.len()) {
            list.world[n..].copy_from_slice(&list.wind);
        }
        self.casts.clear();
        for c in &list.casts {
            let (indexed, first, count, base) = range(c.range);
            self.casts.push(ZgCast { indexed, first, count, base, places: [c.places.0, c.places.1], parts: c.parts as u32, viewport: c.viewport, bias: [c.offset.1 * UNITS, c.offset.0], clip: (self.fix * c.to_light).0 });
        }
        self.draws.clear();
        for d in &list.draws {
            let (kind, bias) = match d.kind {
                // (Near enough for its materials' texture: zg.c's K_LIT_FINE and the three after it.)
                Kind::Lit if d.fine => (21, (0.0, 0.0)),
                Kind::LitReceiver if d.fine => (22, (0.0, 0.0)),
                Kind::LitPlaced if d.fine => (23, (0.0, 0.0)),
                Kind::LitPart if d.fine => (24, (0.0, 0.0)),
                Kind::Flat => (0, (0.0, 0.0)),
                Kind::Smoke => (9, (0.0, 0.0)),
                Kind::Receiver => (1, (0.0, 0.0)),
                Kind::Overlay => (2, OVERLAY_OFFSET),
                Kind::Decal => (3, OVERLAY_OFFSET),
                Kind::Ground => (11, (0.0, 0.0)),
                Kind::GroundFlat => (12, (0.0, 0.0)),
                Kind::GroundOwn => (13, OVERLAY_OFFSET),
                Kind::Lit => (14, (0.0, 0.0)),
                Kind::LitReceiver => (15, (0.0, 0.0)),
                Kind::LitPlaced => (16, (0.0, 0.0)),
                Kind::LitDecal => (17, OVERLAY_OFFSET),
                Kind::LitPart => (19, (0.0, 0.0)),
                // The console's GPU draws no self.lines.
                Kind::Wire => continue,
            };
            let (indexed, first, count, base) = range(d.range);
            self.draws.push(ZgDraw { kind, indexed, first, count, base, places: [d.places.0, d.places.1], bias: [bias.1 * UNITS, bias.0], state: d.state });
        }
        self.states.clear();
        for d in &list.states {
            let block = Push {
                clip: (self.fix * d.projection * d.to_eye).0,
                eye_z: d.to_eye.row(2),
                fog: [fog_colour[0], fog_colour[1], fog_colour[2], d.mark as u32 as f32],
                fog_range: if d.fog { fog_range } else { [0.0, 0.0] },
                flash: chopper2_render::weather::FLASH * list.flash,
                atlas: d.receive.to_atlas,
                window: d.receive.window,
                far_atlas: d.receive.far_atlas,
                far_window: d.receive.far_window,
                ..blank
            };
            self.states.push(ZgState { depth: [d.depth.0, d.depth.1], block, lit: [d.lit.sun, d.lit.up, d.lit.light, d.lit.glow, d.lit.far] });
        }
        // A line a pixel wide is a rectangle half a pixel to each side of it, across its shorter way,
        // and half a pixel longer at each end.
        let (lpos, lcol) = &mut self.lines.get_or_insert_with(|| [(seen(LINE_VERTICES), seen(LINE_VERTICES)), (seen(LINE_VERTICES), seen(LINE_VERTICES))])[self.frames as usize & 1];
        lpos.clear();
        lcol.clear();
        for (ends, cols) in list.line_pos.chunks_exact(2).zip(list.line_col.chunks_exact(2)).take(LINE_VERTICES / 6) {
            let (a, b) = (ends[0], ends[1]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let wide = dx.abs() >= dy.abs();
            // Along the line, half a pixel; and across it.
            let (ex, ey) = if wide { (0.5f32.copysign(dx), 0.0) } else { (0.0, 0.5f32.copysign(dy)) };
            let (ox, oy) = if wide { (0.0, 0.5) } else { (0.5, 0.0) };
            let (a, b) = ([a[0] - ex, a[1] - ey], [b[0] + ex, b[1] + ey]);
            let corner = |p: [f32; 2], s: f32| [p[0] + s * ox, p[1] + s * oy, 0.0];
            lpos.extend_from_slice(&[corner(a, -1.0), corner(a, 1.0), corner(b, 1.0), corner(a, -1.0), corner(b, 1.0), corner(b, -1.0)]);
            lcol.extend_from_slice(&[cols[0], cols[0], cols[1], cols[0], cols[1], cols[1]]);
        }
        let corners = &mut self.glass.get_or_insert_with(|| [seen(GLASS_VERTICES), seen(GLASS_VERTICES)])[self.frames as usize & 1];
        corners.clear();
        for &[x, y, r, kind] in list.glass.iter().take(GLASS_VERTICES / 6) {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                corners.push([x + dx * r, y + dy * r, x, y, r, kind]);
            }
        }
        // The sky is not dithered: the nearest of the frame's steps (chopper2-gpu's scene).
        let sky = list.clear.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        let (w, h) = (self.logical.0 as f32, self.logical.1 as f32);
        let frame = ZgFrame {
            pos: crate::gpu_addr(list.pos.as_ptr()),
            col: crate::gpu_addr(list.col.as_ptr()),
            shade: crate::gpu_addr(list.shade.as_ptr()),
            idx: crate::gpu_addr(list.idx.as_ptr()),
            draws: self.draws.as_ptr(),
            casts: self.casts.as_ptr(),
            states: self.states.as_ptr(),
            n_draws: self.draws.len() as u32,
            n_casts: self.casts.len() as u32,
            n_states: self.states.len() as u32,
            clear: [sky[0], sky[1], sky[2], 0],
            line_pos: crate::gpu_addr(lpos.as_ptr()),
            line_col: crate::gpu_addr(lcol.as_ptr()),
            n_line: lpos.len() as u32,
            glass: crate::gpu_addr(corners.as_ptr()),
            n_glass: corners.len() as u32,
            // The frame's pixels (y down from the top) to clip space.
            glass_block: Push { clip: Mat4::from_rows([[2.0 / w, 0.0, 0.0, -1.0], [0.0, 2.0 / h, 0.0, -1.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).0, window: [w, h, 0.0, 0.0], ..blank },
            // Points in the frame's pixels, y up from the bottom, to clip space (y down); marked, as
            // the cockpit is: the HUD is this side of the windscreen (chopper2-gpu's scene).
            n_vert: list.pos.len() as u32,
            n_idx: list.idx.len() as u32,
            kept: [crate::gpu_addr(list.keep.pos.as_ptr()), crate::gpu_addr(list.keep.col.as_ptr()), crate::gpu_addr(list.keep.shade.as_ptr()), crate::gpu_addr(list.keep.idx.as_ptr()), crate::gpu_addr(list.keep.places.as_ptr())],
            spans: list.keep.spans.as_ptr(),
            n_spans: list.keep.spans.len() as u32,
            world: list.world.as_ptr(),
            n_world: list.world.len() as u32,
            parts: crate::gpu_addr(list.parts.as_ptr()),
            n_parts: list.parts.len() as u32,
            letters: crate::gpu_addr(list.letters.as_ptr()),
            n_letters: list.letters.len() as u32,
            line_block: Push { clip: Mat4::from_rows([[2.0 / w, 0.0, 0.0, -1.0], [0.0, -2.0 / h, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).0, fog: [0.0, 0.0, 0.0, 1.0], ..blank },
        };
        // SAFETY: the frame's arrays are where it says and stay as they are until its mark has passed.
        let t1 = crate::stage(2, t0);
        let acquire_us = unsafe { zg_frame(&frame, tag, height, filter, option_env!("CHOPPER_PROFILE").is_some()) } as u64;
        let t2 = crate::time_us();
        // (The GPU has them now: `zg_frame` copies what it is given.)
        list.keep.spans.clear();
        // SAFETY: after `zg_frame`.
        let mark = unsafe { zg_present() };
        let t3 = crate::time_us();
        if option_env!("CHOPPER_PROFILE").is_some() {
            use core::sync::atomic::Ordering::Relaxed;
            crate::STAGE_US[3].fetch_add((t2 - t1).saturating_sub(acquire_us), Relaxed);
            crate::STAGE_US[4].fetch_add(acquire_us + (t3 - t2), Relaxed);
            // The rest is what `show_play` took that is none of these.
            crate::STAGE_US[5].fetch_sub(t3 - t0, Relaxed);
        }
        self.frames += 1;
        // The list goes on in the other set, once the GPU has read what the frame before left there.
        let other = self.spare.as_mut().unwrap();
        if let Some(mark) = other.mark {
            // SAFETY: a mark `zg_frame` gave.
            while unsafe { zg_passed(mark) } == 0 {
                core::hint::spin_loop();
            }
        }
        core::mem::swap(&mut list.pos, &mut other.pos);
        core::mem::swap(&mut list.col, &mut other.col);
        core::mem::swap(&mut list.shade, &mut other.shade);
        core::mem::swap(&mut list.idx, &mut other.idx);
        other.mark = Some(mark);
        (t3, acquire_us + (t3 - t2))
    }

    pub fn show_play(&mut self, list: &mut DrawList, start: u64, budget: &mut chopper2_render::quality::FrameBudget, paused: bool) {
        let tier = budget.quality().tier;
        if option_env!("CHOPPER_FIXED_QUALITY").is_some() && list.limited {
            crate::println!("benchmark geometry limit at frame {}", self.frames);
        }
        let timed = !paused && option_env!("CHOPPER_GPU_TIMING") != Some("0");
        let (now, waits) = self.show(list, if timed { budget.gpu_tag() } else { 0 }, budget.render_height(), budget.scaler());
        let (mut tag, mut ns) = (0, 0);
        loop {
            // SAFETY: on the submitting CPU with two writable outputs.
            let status = unsafe { zg_gpu_time(&mut tag, &mut ns) };
            budget.set_gpu_available(status >= 0);
            if status <= 0 { break; }
            if !paused { budget.gpu_sample(tag, (ns + 500) / 1000); }
        }
        if !paused {
            let report = budget.presented(now, (now - start).saturating_sub(waits), list.limited);
            if option_env!("CHOPPER_PROFILE").is_some() && let Some(w) = &report {
                crate::println!("timing {} {:?} cpu90 {} us n={} gpu90 {} us n={} lost={} {:?} reach {:.2}",
                    self.frames, tier, w.cpu_us, w.cpu_samples,
                    w.gpu_us.map_or(-1, i64::from), w.gpu_samples, w.lost, w.decision, budget.quality().reach);
            }
            if budget.quality().tier != tier || self.frames == 1 {
                crate::println!("render detail {:?} (geometry limit {}, reason {:?})", budget.quality().tier,
                    list.limited, report.map_or(chopper2_render::quality::Decision::Hold, |w| w.decision));
            }
        }
    }
}

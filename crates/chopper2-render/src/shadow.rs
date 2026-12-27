//! The sun's shadow map (forked from chopperfpga's `chopper-render`): a depth atlas drawn each frame, in
//! four rects ([`layout`]):
//!
//! - **World**: an orthographic box from the sun over the ground ahead of the camera. Models cast; the
//!   terrain receives.
//! - **Far**: the world's second cascade: a box three times as wide, further ahead, at coarser texels.
//!   A receiver's pixel outside the world box looks here, so shadows carry on into the distance.
//! - **Cockpit**: a box from the sun round the cockpit, in the eye's space. The cockpit casts and
//!   receives (its frame's and roof's shadows over the panel, the rotor's).
//! - **Own**: a small box round the player's helicopter, for its own sharp shadow.
//!
//! The atlas is `n` texels wide and half that high: the world rect is its left half, the cockpit and
//! own rects a quarter of its width each, the far rect the half's width by a quarter under those two. The FPGA's GPU had n = 2048 (the world 1020 texels a side);
//! here it is a setting (`ShadowMap::new`), and a larger atlas gives every rect finer texels over the same
//! ground.
//!
//! The light's views are fixed rotations, so boxes snap to whole texels and do not shimmer. A receiver's
//! pixel takes its face's lit colour or its shadowed one by the atlas (2 x 2 texels weighed, in the
//! shader); outside its rect's window it is lit, so receivers may reach past the box.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::{Mat4, Vec3};

use crate::camera::Camera;
use crate::list::Receive;

/// A rect of the atlas: its first column and row (from the top), its width and height, texels.
pub type Viewport = [i32; 4];

/// The world, cockpit, own and far rects for an atlas `n` texels wide (2-texel gutters).
pub fn layout(n: i32) -> [Viewport; 4] {
    let (h, q) = (n / 2, n / 4);
    [[2, 2, h - 4, h - 4], [h + 2, 2, q - 4, q - 4], [h + q + 2, 2, q - 4, q - 4], [h + 2, q + 2, h - 4, q - 4]]
}

/// One rect of the atlas and the light's box drawn into it.
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub viewport: Viewport,
    pub light_view: Mat4,
    pub light_proj: Mat4,
    /// The box's space (the world's, or the eye's) to the light's clip space, as OpenGL has it.
    pub light: Mat4,
    /// Receiver depth bias, D16 codes (1/65535 of the box's depth, whatever the atlas's format).
    pub bias: f32,
}

impl Rect {
    fn new(viewport: Viewport, bias: f32) -> Self {
        let i = Mat4::IDENTITY;
        Self { viewport, light_view: i, light_proj: i, light: i, bias }
    }

    fn set(&mut self, view: Mat4, proj: Mat4) {
        self.light_view = view;
        self.light_proj = proj;
        self.light = proj * view;
    }

    /// As `receive`, looking in `far` where a place is outside this rect.
    pub fn receive_with(&self, far: &Rect, model: Mat4) -> Receive {
        let (near, far) = (self.receive(model), far.receive(model));
        Receive { far_atlas: far.to_atlas, far_window: far.window, ..near }
    }

    /// Where receivers placed by `model` (their positions to the box's space) look in the atlas.
    pub fn receive(&self, model: Mat4) -> Receive {
        let m = self.light * model;
        let [x0, y0, w, h] = self.viewport.map(|v| v as f32);
        let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let mix = |a: [f32; 4], ka: f32, kb: f32| [0, 1, 2, 3].map(|i| a[i] * ka + r3[i] * kb);
        Receive {
            to_atlas: [
                // Column: x0 + (x + 1) w / 2. Row, from the top: y0 + (1 - y) h / 2.
                mix(r0, w / 2.0, x0 + w / 2.0),
                mix(r1, -h / 2.0, y0 + h / 2.0),
                // Depth 0..1 as the casters wrote it, (z + 1) / 2, less the bias.
                mix(r2, 0.5, 0.5 - self.bias / 65535.0),
            ],
            window: [x0, y0, x0 + w - 1.0, y0 + h - 1.0],
            ..Default::default()
        }
    }

    /// The light's box's extent of the box (lo, hi) in its clip space (x, y).
    fn extent(&self, lo: Vec3, hi: Vec3) -> (Vec3, Vec3) {
        let (mut a, mut b) = (Vec3::new(f32::MAX, f32::MAX, 0.0), Vec3::new(f32::MIN, f32::MIN, 0.0));
        for i in 0..8 {
            let p = Vec3::new(if i & 1 != 0 { hi.x } else { lo.x }, if i & 2 != 0 { hi.y } else { lo.y }, if i & 4 != 0 { hi.z } else { lo.z });
            let q = self.light.transform_point(p);
            a = Vec3::new(a.x.min(q.x), a.y.min(q.y), 0.0);
            b = Vec3::new(b.x.max(q.x), b.y.max(q.y), 0.0);
        }
        (a, b)
    }

    /// Whether any of the box (lo, hi) falls inside the light's box.
    pub fn covers(&self, lo: Vec3, hi: Vec3) -> bool {
        let (a, b) = self.extent(lo, hi);
        a.x < 1.0 && b.x > -1.0 && a.y < 1.0 && b.y > -1.0
    }
}

pub struct ShadowMap {
    /// Half the world box's width, metres (the shadows' reach).
    pub half: f32,
    /// How far ahead of the eye the world box is centred, metres (along the level heading).
    pub ahead: f32,
    pub world: Rect,
    /// The world's far cascade: half its box's width (metres; its height follows its rect's shape), and
    /// how far ahead of the eye it is centred.
    pub far: Rect,
    pub far_half: f32,
    pub far_ahead: f32,
    /// Whether the far rect is drawn (`false`: one cascade, as the FPGA's GPU had).
    pub cascade: bool,
    /// Whether the far rect holds anything this frame.
    pub far_active: bool,
    pub cockpit: Rect,
    /// The player's helicopter's own sharp shadow: a small box round it (`fit_own`).
    pub own: Rect,
    /// Whether the world rect holds anything this frame (no casters: the terrain is drawn plain).
    pub active: bool,
    /// Whether the own rect is drawn this frame (and the player left out of the world rect).
    pub own_active: bool,
    /// The atlas's width, texels (its height is half that).
    pub atlas: i32,
}

/// The own box's reach along the sun either way from the helicopter, metres: ground further down clamps to
/// the far plane and still compares as shadowed, so this only needs to hold the helicopter, and keeping
/// it short keeps the bias small, and D16's steps where the atlas is D16: 600 m / 65535, about 1 cm a code.
const OWN_REACH: f32 = 300.0;

/// The atlas's width on the FPGA's GPU, texels: the biases below are for its texels.
pub const BOARD_ATLAS: i32 = 2048;

impl ShadowMap {
    /// A shadow map for an atlas `n` texels wide.
    pub fn new(n: i32) -> Self {
        let [world, cockpit, own, far] = layout(n);
        Self {
            half: 360.0,
            ahead: 220.0,
            world: Rect::new(world, 48.0),
            far: Rect::new(far, 96.0),
            far_half: 1100.0,
            far_ahead: 640.0,
            cascade: true,
            far_active: false,
            // 37 mm of bias over the cockpit box's 14 m of depth (fit_cockpit).
            cockpit: Rect::new(cockpit, 171.0),
            own: Rect::new(own, 24.0),
            active: false,
            own_active: false,
            atlas: n,
        }
    }

    /// Scales the receivers' biases from the FPGA GPU's (1: as there). They keep a receiver from
    /// shadowing itself across D16's steps and a texel's slope; a finer atlas (more texels, 32-bit depth)
    /// needs less, and with less a shadow starts nearer the foot of what casts it.
    pub fn scale_bias(&mut self, k: f32) {
        let base = ShadowMap::new(self.atlas);
        (self.world.bias, self.far.bias, self.cockpit.bias, self.own.bias) = (base.world.bias * k, base.far.bias * k, base.cockpit.bias * k, base.own.bias * k);
    }

    /// Fits the own box for a sun towards `sun`: `half` metres either side of `centre` (the helicopter's
    /// middle), snapped to its texels.
    pub fn fit_own(&mut self, sun: Vec3, centre: Vec3, half: f32) {
        let view = light_view(sun);
        let texel = 2.0 * half / self.own.viewport[2] as f32;
        let c = view.transform_point(centre);
        let (cx, cy) = ((c.x / texel).round() * texel, (c.y / texel).round() * texel);
        self.own.set(view, Mat4::ortho(cx - half, cx + half, cy - half, cy + half, -c.z - OWN_REACH, -c.z + OWN_REACH));
    }

    /// Fits the world box for `camera` and a sun towards `sun`, over ground at about `ground` metres.
    pub fn fit(&mut self, camera: &Camera, sun: Vec3, ground: f32) {
        let view = light_view(sun);
        let f = camera.forward();
        let level = Vec3::new(f.x, 0.0, f.z);
        let level = if level.length() > 1e-3 { level.normalized() } else { Vec3::new(0.0, 0.0, -1.0) };
        let centre = Vec3::new(camera.eye.x, ground, camera.eye.z) + level * self.ahead;
        let [_, _, w, h] = self.world.viewport;
        let (hx, hy) = (self.half, self.half * h as f32 / w as f32);
        let texel = 2.0 * hx / w as f32;
        let c = view.transform_point(centre);
        let (cx, cy) = ((c.x / texel).round() * texel, (c.y / texel).round() * texel);
        let reach = 1500.0;
        self.world.set(view, Mat4::ortho(cx - hx, cx + hx, cy - hy, cy + hy, -c.z - reach, -c.z + reach));
        // The far cascade: the same light, a wider box centred further ahead, snapped to its own texels.
        let centre = Vec3::new(camera.eye.x, ground, camera.eye.z) + level * self.far_ahead;
        let [_, _, w, h] = self.far.viewport;
        let (hx, hy) = (self.far_half, self.far_half * h as f32 / w as f32);
        let texel = 2.0 * hx / w as f32;
        let c = view.transform_point(centre);
        let (cx, cy) = ((c.x / texel).round() * texel, (c.y / texel).round() * texel);
        let reach = 2500.0;
        self.far.set(view, Mat4::ortho(cx - hx, cx + hx, cy - hy, cy + hy, -c.z - reach, -c.z + reach));
    }

    /// Where the terrain looks: the world rect, and the far one where a place is outside it.
    pub fn world_receive(&self) -> Receive {
        match (self.active, self.far_active) {
            (_, false) => self.world.receive(Mat4::IDENTITY),
            (true, true) => self.world.receive_with(&self.far, Mat4::IDENTITY),
            (false, true) => self.far.receive(Mat4::IDENTITY),
        }
    }

    /// Fits the cockpit box for a sun towards `sun_eye` (in the eye's space): a 2.4 m cube round the
    /// cockpit (the pilot in the left seat: the cabin's middle is to the eye's right).
    pub fn fit_cockpit(&mut self, sun_eye: Vec3) {
        let view = light_view(sun_eye);
        let c = view.transform_point(Vec3::new(0.25, 0.0, -0.4));
        let h = 1.2;
        // Deep towards the sun: the main rotor (2 m over the eye, 7 m blades) casts into it too.
        self.cockpit.set(view, Mat4::ortho(c.x - h, c.x + h, c.y - h, c.y + h, -c.z - 12.0, -c.z + 2.0));
    }

    /// Whether a terrain box can receive the world shadow: the rect holds something and the box is in it.
    pub fn receives(&self, lo: Vec3, hi: Vec3) -> bool {
        self.active && self.world.covers(lo, hi) || self.far_active && self.far.covers(lo, hi)
    }
}

/// The light's view: a rotation looking along -sun.
fn light_view(sun: Vec3) -> Mat4 {
    let up = if sun.y.abs() > 0.95 { Vec3::new(0.0, 0.0, -1.0) } else { Vec3::new(0.0, 1.0, 0.0) };
    Mat4::look_at(Vec3::default(), sun * -1.0, up)
}

/// `CHOPPER_DEBUG_SHADOW` paints shadows red.
pub fn debug() -> bool {
    #[cfg(feature = "std")]
    {
        static ON: crate::compat::OnceLock<bool> = crate::compat::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("CHOPPER_DEBUG_SHADOW").is_some())
    }
    #[cfg(not(feature = "std"))]
    false
}

/// A shadowed colour as bytes (red with `CHOPPER_DEBUG_SHADOW`).
pub fn shade(rgb: [f32; 3]) -> [u8; 4] {
    if debug() {
        return [255, 0, 0, 255];
    }
    let c = rgb.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    [c[0], c[1], c[2], 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The board's atlas and one twice as wide.
    const SIZES: [i32; 2] = [2048, 4096];

    /// A point's texel and depth by a rect's `receive`.
    fn at(r: &Receive, p: Vec3) -> (f32, f32, f32) {
        let f = |row: [f32; 4]| row[0] * p.x + row[1] * p.y + row[2] * p.z + row[3];
        (f(r.to_atlas[0]), f(r.to_atlas[1]), f(r.to_atlas[2]))
    }

    fn middle(v: Viewport) -> (f32, f32) {
        (v[0] as f32 + v[2] as f32 / 2.0, v[1] as f32 + v[3] as f32 / 2.0)
    }

    #[test]
    fn the_box_sits_ahead_of_the_camera_and_maps_into_its_rect() {
        let sun = Vec3::new(-0.62, 0.5, 0.6).normalized();
        let cam = Camera { eye: Vec3::new(5000.0, 300.0, 5000.0), yaw: 0.0, pitch: -0.2, roll: 0.0, fov: 1.0, aspect: 16.0 / 9.0, near: 4.0, far: 9000.0 };
        for n in SIZES {
            let mut s = ShadowMap::new(n);
            s.active = true;
            s.fit(&cam, sun, 100.0);
            let ahead = Vec3::new(5000.0, 100.0, 5000.0 - 220.0);
            let behind = Vec3::new(5000.0, 100.0, 5000.0 + 2000.0);
            let one = Vec3::new(1.0, 1.0, 1.0);
            assert!(s.world.covers(ahead - one, ahead + one) && s.receives(ahead - one, ahead + one));
            assert!(!s.world.covers(behind - one, behind + one));
            // The centre lands in the middle of the world rect (to the texel it snapped to), and a point
            // nearer the sun is nearer in depth.
            let r = s.world.receive(Mat4::IDENTITY);
            let (u, v, d0) = at(&r, ahead);
            let mid = middle(s.world.viewport);
            assert!((u - mid.0).abs() < 1.0 && (v - mid.1).abs() < 1.0, "{n}: {u} {v} {mid:?}");
            let (_, _, d1) = at(&r, ahead + sun * 50.0);
            assert!(d1 < d0 && (0.0..1.0).contains(&d0), "{d0} {d1}");
            // A point to the light's right is to the right in the atlas, one above it is higher up.
            let lv = s.world.light_view;
            let (right, up) = (Vec3::new(lv.0[0][0], lv.0[1][0], lv.0[2][0]), Vec3::new(lv.0[0][1], lv.0[1][1], lv.0[2][1]));
            assert!(at(&r, ahead + right * 10.0).0 > u && at(&r, ahead + up * 10.0).1 < v);
            // The cockpit's box holds the panel, in its rect's window.
            s.fit_cockpit(Vec3::new(0.3, 0.8, -0.5).normalized());
            let rc = s.cockpit.receive(Mat4::IDENTITY);
            let (u, v, _) = at(&rc, Vec3::new(0.0, -0.2, -0.6));
            assert!(u > rc.window[0] && u < rc.window[2] && v > rc.window[1] && v < rc.window[3], "{n}: {u} {v}");
        }
    }

    /// The far cascade reaches further than the world box and is looked in only outside it.
    #[test]
    fn the_far_cascade_carries_on_past_the_world_box() {
        let sun = Vec3::new(-0.62, 0.5, 0.6).normalized();
        let cam = Camera { eye: Vec3::new(5000.0, 300.0, 5000.0), yaw: 0.0, pitch: -0.2, roll: 0.0, fov: 1.0, aspect: 16.0 / 9.0, near: 4.0, far: 9000.0 };
        let mut s = ShadowMap::new(2048);
        (s.active, s.far_active) = (true, true);
        s.fit(&cam, sun, 100.0);
        let one = Vec3::new(1.0, 1.0, 1.0);
        let (near, far) = (Vec3::new(5000.0, 100.0, 4780.0), Vec3::new(5000.0, 100.0, 4000.0));
        assert!(s.world.covers(near - one, near + one) && s.far.covers(near - one, near + one));
        assert!(!s.world.covers(far - one, far + one) && s.far.covers(far - one, far + one) && s.receives(far - one, far + one));
        let r = s.world_receive();
        let inside = |w: [f32; 4], u: f32, v: f32| u >= w[0] && u <= w[2] + 1.0 && v >= w[1] && v <= w[3] + 1.0;
        let f = |row: [f32; 4], p: Vec3| row[0] * p.x + row[1] * p.y + row[2] * p.z + row[3];
        assert!(!inside(r.window, f(r.to_atlas[0], far), f(r.to_atlas[1], far)));
        assert!(inside(r.far_window, f(r.far_atlas[0], far), f(r.far_atlas[1], far)));
        let d = f(r.far_atlas[2], far);
        assert!((0.0..1.0).contains(&d), "{d}");
    }

    /// The own box: the helicopter in the middle of its rect, the ground under it at the same texel, and
    /// the three rects apart inside the atlas.
    #[test]
    fn the_own_box_holds_the_helicopter_in_its_rect() {
        let sun = Vec3::new(-0.62, 0.5, 0.6).normalized();
        for n in SIZES {
            let mut s = ShadowMap::new(n);
            let heli = Vec3::new(4000.0, 150.0, 3000.0);
            s.fit_own(sun, heli, 11.0);
            let r = s.own.receive(Mat4::IDENTITY);
            let (u, v, _) = at(&r, heli);
            let mid = middle(s.own.viewport);
            assert!((u - mid.0).abs() < 1.0 && (v - mid.1).abs() < 1.0, "{n}: {u} {v} {mid:?}");
            let ground = heli - sun * (140.0 / sun.y);
            let g = at(&r, ground);
            assert!((g.0 - u).abs() < 0.01 && (g.1 - v).abs() < 0.01);
            // The rect's width spans the box's 22 m across the sun.
            let lv = s.own.light_view;
            let light_x = Vec3::new(lv.0[0][0], lv.0[1][0], lv.0[2][0]);
            let got = at(&r, heli + light_x).0 - u;
            assert!((got - s.own.viewport[2] as f32 / 22.0).abs() < 0.05, "{n}: {got} texels a metre");
            let rects = [s.world.viewport, s.cockpit.viewport, s.own.viewport, s.far.viewport];
            for i in 0..4 {
                for j in i + 1..4 {
                    let (a, b) = (rects[i], rects[j]);
                    let apart = a[0] + a[2] + 2 <= b[0] || b[0] + b[2] + 2 <= a[0] || a[1] + a[3] + 2 <= b[1] || b[1] + b[3] + 2 <= a[1];
                    assert!(apart, "{a:?} {b:?}");
                }
                let [x, y, w, h] = rects[i];
                assert!(x >= 2 && y >= 2 && x + w + 2 <= n && y + h + 2 <= n / 2, "{n}: {:?}", rects[i]);
            }
        }
    }
}

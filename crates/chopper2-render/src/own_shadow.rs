//! The player's helicopter's own sharp shadow (forked from chopperfpga's `chopper-render`).
//!
//! The world shadow rect's texels are coarse: the helicopter comes out a blob and its blades a dotted
//! line. So it casts into a small rect of its own instead (`ShadowMap::own`), and the terrain under it is
//! drawn a second time as a receiver of that rect: the terrain's triangles the own box covers, clipped to
//! it, with their own colours over the same pixels (`Kind::Overlay`). Lit pixels come out as they were;
//! shadowed ones take the class's shadowed colour, as world receivers do, so nothing darkens twice
//! (ground in a hill's baked shadow already has that colour). No blending.
//!
//! Scenery and units near the patch cast into the own rect too, so their shadows on the patch (which the
//! second drawing hides) come back, sharper.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::Heightfield;
use chopper_world::math::{Mat4, Vec3};

use crate::camera::Camera;
use crate::list::{DrawList, Kind};
use crate::objects::Own;
use crate::shadow::ShadowMap;

/// Half the own box's side, metres: the helicopter from nose to tail rotor and across the rotor, at any
/// attitude, from its middle.
pub const HALF: f32 = 11.0;
/// The own shadow is drawn sharp only when its ground is nearer than this, metres (further, a screen
/// pixel covers about a world texel anyway).
pub const RANGE: f32 = 700.0;
/// The helicopter's middle in its model's space (between nose and tail rotor, at mid-height).
const MIDDLE: Vec3 = Vec3 { x: 0.0, y: 2.8, z: -2.4 };
/// Clip coordinates kept inside the box by this much (a fraction of the rect), so the 2 x 2 texels a
/// pixel weighs never reach past the rect's edge.
const MARGIN: f32 = 4.0 / 252.0;

/// Where the helicopter's middle is, and where its shadow falls: marching from it away from the sun over
/// the heightfield. `None` when that does not reach the ground within `RANGE` of the eye.
pub fn ground(own: &Own, sun: Vec3, hf: &Heightfield, eye: Vec3) -> Option<(Vec3, Vec3)> {
    let middle = own.to_world.transform_point(MIDDLE);
    let step = 4.0;
    let mut p = middle;
    for _ in 0..400 {
        let next = p - sun * step;
        if next.y <= hf.surface(next.x, next.z) {
            return ((next - eye).length() < RANGE).then_some((middle, next));
        }
        p = next;
    }
    None
}

/// The patch's triangles and colours, kept from frame to frame.
#[derive(Default)]
pub struct OwnShadow {
    pos: Vec<[f32; 3]>,
    col: Vec<[u8; 4]>,
    shade: Vec<[u8; 4]>,
    poly: Vec<(Vec3, f32, f32)>,
    tmp: Vec<(Vec3, f32, f32)>,
    /// Triangles drawn last frame.
    pub triangles: usize,
}

impl OwnShadow {
    /// Draws the patch into `list` (in the world's space, the view as its modelview): `leaves` (this
    /// frame's) the own box covers, clipped to it.
    pub fn draw<'a>(&mut self, list: &mut DrawList, patches: impl Iterator<Item = crate::terrain::Patch<'a>>, camera: &Camera, shadow: &ShadowMap) {
        self.pos.clear();
        self.col.clear();
        self.shade.clear();
        let light = shadow.own.light;
        let frustum = camera.frustum();
        for p in patches {
            if !shadow.own.covers(p.lo, p.hi) || !frustum.sees(p.lo, p.hi) {
                continue;
            }
            for tri in p.idx.chunks_exact(3) {
                let v = [0, 1, 2].map(|k| Vec3::from(p.pos[tri[k] as usize]));
                if clip_to_box(v, &light, &mut self.poly, &mut self.tmp) {
                    let at = tri[2] as usize;
                    let (c, s) = (p.col[at], p.shade[at]);
                    for k in 1..self.poly.len() - 1 {
                        for p in [self.poly[0].0, self.poly[k].0, self.poly[k + 1].0] {
                            self.pos.push(p.into());
                            self.col.push(c);
                            self.shade.push(s);
                        }
                    }
                }
            }
        }
        self.triangles = self.pos.len() / 3;
        list.receive(shadow.own.receive(Mat4::IDENTITY));
        list.plain_shaded(Kind::Overlay, &self.pos, &self.col, &self.shade);
    }
}

/// Clips triangle `tri` (world space) to the light box `light` maps to |x|, |y| <= 1 - MARGIN. The
/// result, a convex polygon in world space (with its light x, y), goes to `out`; false if nothing is left.
/// The light is orthographic, so world positions interpolate linearly with its coordinates.
pub fn clip_to_box(tri: [Vec3; 3], light: &Mat4, out: &mut Vec<(Vec3, f32, f32)>, tmp: &mut Vec<(Vec3, f32, f32)>) -> bool {
    let lim = 1.0 - MARGIN;
    out.clear();
    for v in tri {
        let q = light.transform_point(v);
        out.push((v, q.x, q.y));
    }
    // Quick tests: wholly outside one side, or wholly inside.
    let all = |f: &dyn Fn(&(Vec3, f32, f32)) -> bool| out.iter().all(f);
    if all(&|p| p.1 > lim) || all(&|p| p.1 < -lim) || all(&|p| p.2 > lim) || all(&|p| p.2 < -lim) {
        return false;
    }
    if all(&|p| p.1.abs() <= lim && p.2.abs() <= lim) {
        return true;
    }
    // Sutherland-Hodgman against the four edges: keep where s * coord <= lim.
    for (axis, s) in [(1, 1.0f32), (1, -1.0), (2, 1.0), (2, -1.0)] {
        let d = |p: &(Vec3, f32, f32)| s * if axis == 1 { p.1 } else { p.2 } - lim;
        tmp.clear();
        for i in 0..out.len() {
            let (a, b) = (out[i], out[(i + 1) % out.len()]);
            let (da, db) = (d(&a), d(&b));
            if da <= 0.0 {
                tmp.push(a);
            }
            if (da <= 0.0) != (db <= 0.0) {
                let t = da / (da - db);
                tmp.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t));
            }
        }
        core::mem::swap(out, tmp);
        if out.len() < 3 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Mat4 {
        // A box 20 m across round the origin, looking straight down.
        Mat4::ortho(-10.0, 10.0, -10.0, 10.0, -100.0, 100.0) * Mat4::look_at(Vec3::default(), Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, -1.0))
    }

    fn area(p: &[(Vec3, f32, f32)]) -> f32 {
        (1..p.len() - 1).map(|k| (p[k].0 - p[0].0).cross(p[k + 1].0 - p[0].0).length() / 2.0).sum()
    }

    #[test]
    fn clipping_keeps_what_is_inside_the_box() {
        let (mut out, mut tmp) = (Vec::new(), Vec::new());
        let l = light();
        // Inside: unchanged.
        let inside = [Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 1.0), Vec3::new(1.0, 0.0, -1.0)];
        assert!(clip_to_box(inside, &l, &mut out, &mut tmp));
        assert_eq!(out.len(), 3);
        assert!((area(&out) - 2.0).abs() < 1e-4);
        // Outside: nothing.
        let outside = [Vec3::new(20.0, 0.0, 0.0), Vec3::new(25.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 5.0)];
        assert!(!clip_to_box(outside, &l, &mut out, &mut tmp));
        // Straddling, and sloping: what is left is inside the box, on the triangle's plane, and as big
        // as the part of it inside.
        let big = [Vec3::new(-30.0, -3.0, -30.0), Vec3::new(30.0, 3.0, -30.0), Vec3::new(0.0, 0.0, 30.0)];
        assert!(clip_to_box(big, &l, &mut out, &mut tmp));
        let n = (big[1] - big[0]).cross(big[2] - big[0]).normalized();
        let lim = 1.0 - MARGIN;
        for p in &out {
            assert!(p.1.abs() <= lim + 1e-4 && p.2.abs() <= lim + 1e-4, "{p:?}");
            assert!(n.dot(p.0 - big[0]).abs() < 1e-3);
        }
        // The whole square of side 2 * 10 * lim lies inside that triangle (seen from above).
        let side = 20.0 * lim;
        let tilt = 1.0 / n.y.abs();
        assert!((area(&out) - side * side * tilt).abs() < 0.05 * side * side, "{} vs {}", area(&out), side * side * tilt);
    }
}

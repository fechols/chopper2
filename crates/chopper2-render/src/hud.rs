//! The HUD (the C64's hardware-sprite overlay, as lines): a boresight at the view's centre, brackets
//! round the targets, closing in as the seeker's lock builds, and a diamond round the locked one; and
//! (`Overlay`) lines of text and a waypoint: a chevron over it with its name
//! and range, or an arrow at the screen's edge pointing the way to it.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_world::math::Vec3;

use crate::camera::Camera;
use crate::{
    letters::{Page, Vertex},
    text::{Lang, lettering},
};

/// A target to mark: where it is (metres) and how far the seeker's lock on it has got (0 none, 1 locked).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Mark {
    pub pos: Vec3,
    pub lock: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// A line of text: where (`x` a fraction of the screen's width, `y` of its height down from the top),
/// aligned how to that point, in what colour. The top rows are laid out in reading order.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Text {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub align: Align,
    pub colour: [u8; 4],
}

/// A place to go: where (metres) and what to call it (its range is added).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Waypoint {
    pub pos: Vec3,
    pub label: String,
    pub colour: [u8; 4],
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Overlay {
    pub lang: u8,
    /// Whose names the hints give the controller's buttons (`text::pad::Pad`).
    pub pad: u8,
    pub menu: Option<[u8; 4]>,
    pub texts: Vec<Text>,
    pub waypoint: Option<Waypoint>,
}

pub const GREEN: [u8; 4] = [120, 255, 140, 255];
pub const AMBER: [u8; 4] = [255, 190, 60, 255];
pub const RED: [u8; 4] = [255, 90, 70, 255];
pub const CYAN: [u8; 4] = [110, 220, 255, 255];
/// The waypoint's arrow keeps this far inside the screen's edges (pixels at 540 lines).
const INSET: f32 = 26.0;

pub struct Hud {
    pub letters: Vec<Vertex>,
    lang: Lang,
    occupied: Vec<[f32; 4]>,
    width: f32,
    height: f32,
    pos: Vec<[f32; 2]>,
    col: Vec<[u8; 4]>,
}

impl Hud {
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            letters: Vec::new(),
            lang: Lang::EN,
            occupied: Vec::new(),
            width: width as f32,
            height: height as f32,
            pos: Vec::new(),
            col: Vec::new(),
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), c: [u8; 4]) {
        self.pos.extend([[a.0, a.1], [b.0, b.1]]);
        self.col.extend([c, c]);
    }

    /// Scale of the flight symbols (2 at 540 lines).
    fn scale(&self) -> f32 {
        (self.height / 270.0).round().max(1.0)
    }

    // Stay near the actual symbol, clearing the subtitles, instruments and
    // temporary control hints. Move only the caption, never the flight cue.
    fn waypoint_label(&mut self, text: &str, x: f32, y: f32, width: f32, em: f32, floor: f32, colour: [u8; 4]) {
        let h = self.height;
        let gap = 0.01 * h;
        let limit = h * (1. - floor) - em - gap;
        let allowed = |top: f32| {
            top >= gap
                && top <= limit
                && self.occupied.iter().all(|&[a, b, w, h]| {
                    a + w + gap <= x || x + width + gap <= a || top + em + gap <= b || b + h + gap <= top
                })
        };
        let mut target = y;
        if !allowed(y) {
            let mut distance = f32::MAX;
            for [_, top, _, size] in &self.occupied {
                for v in [top + size + gap + 1., top - em - gap - 1.] {
                    if (v - y).abs() < distance && allowed(v) {
                        target = v;
                        distance = (v - y).abs();
                    }
                }
            }
        }
        Page { out: &mut self.letters, width: self.width, height: h }.text(self.lang, text, x, target, em, colour);
    }

    /// The waypoint: a chevron over it with its label and range under; off the screen (or behind), an
    /// arrow inside the screen's edge pointing the way, the label beside it.
    fn waypoint(&mut self, camera: &Camera, wp: &Waypoint, floor: f32) {
        let (w, h) = (self.width, self.height);
        let s = self.scale();
        let range = (wp.pos - camera.eye).length() / 1000.0;
        let label = format!("{} {}", wp.label, self.lang.number(range));
        let clip = camera.projection() * camera.view();
        let c = clip.0;
        let p = wp.pos;
        let wc = c[0][3] * p.x + c[1][3] * p.y + c[2][3] * p.z + c[3][3];
        let q = clip.transform_point(p);
        let inset = INSET * s / 2.0;
        let (lo_x, hi_x, lo_y, hi_y) = (inset, w - inset, floor * h + inset, h - inset);
        let width = lettering::width(self.lang, &label).max(1.);
        let em = (h * 0.031).min((hi_x - lo_x - 1.).max(1.) / width);
        let tw = width * em;
        let (x, y) = ((q.x + 1.0) * 0.5 * w, (q.y + 1.0) * 0.5 * h);
        if wc > camera.near && (lo_x..hi_x).contains(&x) && (lo_y..hi_y).contains(&y) {
            // A chevron pointing down at it.
            let k = 3.0 * s;
            self.line((x - k, y + 2.0 * k), (x, y + k), wp.colour);
            self.line((x, y + k), (x + k, y + 2.0 * k), wp.colour);
            self.line((x - k, y + 3.0 * k), (x, y + 2.0 * k), wp.colour);
            self.line((x, y + 2.0 * k), (x + k, y + 3.0 * k), wp.colour);
            self.waypoint_label(&label, (x - tw / 2.).clamp(0., w - tw), h - (y - k).max(lo_y), tw, em, floor, wp.colour);
            return;
        }
        // Off the screen: the way to it from the screen's centre (behind: the other way), to the inset edge.
        let (mut dx, mut dy) = (q.x, q.y);
        if wc <= 0.0 {
            (dx, dy) = (-dx, -dy);
        }
        if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
            dy = -1.0;
        }
        let (cx, cy) = (w / 2.0, (lo_y + hi_y) / 2.0);
        let (dx, dy) = (dx * w, dy * h);
        let t = [(hi_x - cx) / dx, (lo_x - cx) / dx, (hi_y - cy) / dy, (lo_y - cy) / dy]
            .into_iter()
            .filter(|t| *t > 0.0)
            .fold(f32::MAX, f32::min);
        let (ax, ay) = (cx + dx * t, cy + dy * t);
        let len = (dx * dx + dy * dy).sqrt();
        let (ux, uy) = (dx / len, dy / len);
        let k = 4.0 * s;
        // An arrowhead pointing out, and a short shaft.
        let back = (ax - ux * 2.0 * k, ay - uy * 2.0 * k);
        self.line((ax - ux * 4.0 * k, ay - uy * 4.0 * k), (ax, ay), wp.colour);
        self.line((ax, ay), (back.0 - uy * k, back.1 + ux * k), wp.colour);
        self.line((ax, ay), (back.0 + uy * k, back.1 - ux * k), wp.colour);
        // The label beyond the arrow's tail (towards the screen's centre), kept on the screen.
        let (tail_x, tail_y) = (ax - ux * 5.0 * k, ay - uy * 5.0 * k);
        let lx = (tail_x - tw / 2.0 - ux * (tw / 2.0 + 2.0 * s)).clamp(lo_x, hi_x - tw);
        let ly = (tail_y + 3.0 * s - uy * 6.0 * s).clamp(lo_y + 6.0 * s, hi_y);
        self.waypoint_label(&label, lx, h - ly, tw, em, floor, wp.colour);
    }

    /// Builds the HUD for `camera`: lines to draw over everything (no depth test, no fog), a pixel wide,
    /// as pairs of points in pixels (x right, y up from the bottom) with a colour each. Marks below
    /// `floor` (a fraction of the screen's height from the bottom: the cockpit's glare shield) are hidden;
    /// the overlay's text and waypoint keep above it.
    pub fn build(&mut self, camera: &Camera, marks: &[Mark], floor: f32, overlay: &Overlay) -> (&[[f32; 2]], &[[u8; 4]]) {
        self.letters.clear();
        self.lang = Lang::at(overlay.lang as usize);
        self.pos.clear();
        self.col.clear();
        let (w, h) = (self.width, self.height);
        let (cx, cy) = (w / 2.0, h / 2.0);
        // Boresight.
        let s = (h / 60.0).round();
        self.line((cx - 2.0 * s, cy), (cx - 0.6 * s, cy), GREEN);
        self.line((cx + 0.6 * s, cy), (cx + 2.0 * s, cy), GREEN);
        self.line((cx, cy - 2.0 * s), (cx, cy - 0.6 * s), GREEN);
        self.line((cx, cy + 0.6 * s), (cx, cy + 2.0 * s), GREEN);
        // Targets: corner brackets, closing in with the lock; a diamond when locked.
        let clip = camera.projection() * camera.view();
        for m in marks {
            let c = clip.0;
            let p = m.pos;
            let wc = c[0][3] * p.x + c[1][3] * p.y + c[2][3] * p.z + c[3][3];
            if wc <= camera.near {
                continue;
            }
            let q = clip.transform_point(p);
            let (x, y) = ((q.x + 1.0) * 0.5 * w, (q.y + 1.0) * 0.5 * h);
            if !(0.0..w).contains(&x) || !(floor * h..h).contains(&y) {
                continue;
            }
            let r = s * (3.0 - 1.6 * m.lock.clamp(0.0, 1.0));
            let k = r * 0.45;
            let colour = if m.lock >= 1.0 { AMBER } else { GREEN };
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = (x + dx * r, y + dy * r);
                self.line(corner, (corner.0 - dx * k, corner.1), colour);
                self.line(corner, (corner.0, corner.1 - dy * k), colour);
            }
            if m.lock >= 1.0 {
                let d = r * 1.5;
                let pts = [(x, y + d), (x + d, y), (x, y - d), (x - d, y)];
                for i in 0..4 {
                    self.line(pts[i], pts[(i + 1) % 4], AMBER);
                }
            }
        }
        self.occupied.clear();
        let mut page = Page { out: &mut self.letters, width: w, height: h };
        let lang = self.lang;
        // The radio and the objective each have room for a second line.
        let mut shift = 0.;
        for t in &overlay.texts {
            let centre = t.align == Align::Centre;
            let wrap = centre && (t.y <= 0.09 || t.y == 0.41);
            let max = if centre { w * 0.92 } else { w * 0.35 };
            let size = h * 0.033;
            let (first, second) = if wrap { lettering::split(lang, &t.text, max / size) } else { (t.text.as_str(), "") };
            let y = t.y + if t.y < 0.32 { shift } else { 0. };
            for (i, s) in [first, second].into_iter().enumerate() {
                if s.is_empty() {
                    continue;
                }
                let units = lettering::width(lang, s).max(1.);
                let em = size.min(max / units);
                let tw = em * units;
                let x = t.x * w
                    - match t.align {
                        Align::Left => 0.,
                        Align::Centre => tw * 0.5,
                        Align::Right => tw,
                    };
                let top = ((y + 0.042 * i as f32) * h).round();
                self.occupied.push([x, top, tw, em]);
                page.text(lang, s, x.round(), top, em, t.colour);
            }
            if t.y <= 0.09 && !second.is_empty() {
                shift += 0.042
            }
        }
        if let Some(wp) = &overlay.waypoint {
            self.waypoint(camera, wp, floor);
        }
        if let Some(view) = overlay.menu {
            Page { out: &mut self.letters, width: w, height: h }.menu(lang, crate::text::pad::Pad::at(overlay.pad), view)
        }
        (&self.pos, &self.col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Key as K, TAGS};

    #[test]
    fn long_radio_moves_the_objective_and_all_menus_fit() {
        let camera =
            Camera { eye: Vec3::default(), yaw: 0., pitch: 0., roll: 0., fov: 1., aspect: 16. / 9., near: 1., far: 1000. };
        let mut hud = Hud::new(960, 540);
        for i in 0..TAGS.len() {
            let lang = Lang::at(i);
            let site = lang.fmt(K::Site, &[lang.get(K::Airfield), lang.town("CEDAR")]);
            let msg = lang.fmt(K::Attack, &[&site]);
            let first = alloc::format!("{msg} ").repeat((80. / lettering::width(lang, &msg)) as usize + 1);
            let line = |text, y| Text { text, x: 0.5, y, align: Align::Centre, colour: CYAN };
            let mut overlay =
                Overlay { lang: lang.index(), texts: vec![line(first, 0.04), line(msg, 0.085)], ..Default::default() };
            for cursor in [0, 1, 2, 3, 4 + i as u8] {
                overlay.menu = Some([cursor, i as u8 + 1, (i % 2) as u8, if i % 2 == 0 { 30 } else { 60 }]);
                hud.build(&camera, &[], 0.45, &overlay);
                assert!(hud.occupied[2][1] > hud.occupied[1][1] + hud.occupied[1][3]);
                assert!(hud.letters.len() < 4096 * 6);
                assert!(hud.letters.iter().all(|v| v.xyw[0].abs() <= 1. && v.xyw[1].abs() <= 1.));
            }
        }
    }

    #[test]
    fn the_waypoint_and_the_menus_keep_inside_a_wide_screen() {
        // 43:18 (3440 x 1440) and 32:9 at the HUD's 540 lines.
        for width in [1290, 1920] {
            let (w, h) = (width as f32, 540.);
            let camera = Camera { eye: Vec3::default(), yaw: 0., pitch: 0., roll: 0., fov: 1., aspect: w / h, near: 1., far: 9500. };
            let mut hud = Hud::new(width, 540);
            let (mut least, mut most) = (w, 0f32);
            for i in 0..TAGS.len() {
                let lang = Lang::at(i);
                let label = lang.fmt(K::Site, &[lang.get(K::Airfield), lang.town("CEDAR")]);
                for (n, dir) in [[1., 0.05, 0.1], [-1., 0.05, -0.1], [0., 0., 1.], [0., 0., -1.], [0.05, 1., 0.1], [0.05, -1., -0.1], [1., 0.2, 1.], [-1., 0.2, 1.], [1., -0.3, -1.], [-1., 0.4, -1.], [0.9, 0., -1.], [-0.9, 0., -1.]].into_iter().enumerate() {
                    let waypoint = Some(Waypoint { pos: Vec3::new(dir[0], dir[1], dir[2]) * 4000., label: label.clone(), colour: AMBER });
                    // Each controller's names for the buttons, in the hints over the flight and in the menu.
                    let pad = (n % 3) as u8;
                    let hint = |key, y| Text { text: lang.hint(key, crate::text::pad::Pad::at(pad)).into_owned(), x: 0.5, y, align: Align::Centre, colour: AMBER };
                    let texts = vec![hint(K::Retry, 0.23), hint(K::FlightHint, 0.35), hint(K::PauseHint, 0.395)];
                    let overlay = Overlay { lang: lang.index(), pad, menu: Some([i as u8 % 4, i as u8 + 1, 0, 30]), texts, waypoint };
                    let (pos, _) = hud.build(&camera, &[], 0.45, &overlay);
                    assert!(pos.iter().all(|p| (0. ..=w).contains(&p[0]) && (0. ..=h).contains(&p[1])), "{width}: a line off the screen towards {dir:?}: {:?}", &pos[8..]);
                    // (After the boresight's four lines.)
                    for p in &pos[8..] {
                        (least, most) = (least.min(p[0]), most.max(p[0]));
                    }
                    assert!(hud.letters.iter().all(|v| v.xyw[0].abs() <= 1. && v.xyw[1].abs() <= 1.), "{width}: lettering off the screen towards {dir:?}");
                }
            }
            // The arrow goes out to the screen's own edges, not those of a 16:9 picture within it.
            assert!(least < INSET * 2. && most > w - INSET * 2., "{width}: arrows from {least} to {most}");
        }
    }
}

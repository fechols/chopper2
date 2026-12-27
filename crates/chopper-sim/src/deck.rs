//! The allies' carrier group (docs/war.md, W5): the carrier, whose deck the helicopter starts on, lands
//! on and is rearmed on, and two destroyers astern. It was a unit of the C64's war; now it keeps station
//! on its own: round a fixed loop off the north-east coast (the old war's carrier route out, a leg
//! further to sea back, its corners smoothed), at a steady speed, so where it is is a matter of time
//! alone (`Fleet::at`). Deterministic, and the same on every platform but for the last bit of a heading.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use crate::compat::OnceLock;

/// The carrier's deck now: its centre (texels) and heading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deck {
    pub u: f32,
    pub v: f32,
    pub yaw: f32,
}

/// The deck's top above the sea (8.8 texels: the hull's modelled 1.2, `scene::vehicle`, times
/// `actors::UNIT_SCALE` as drawn), and the half-width and half-length one can land on (1/16 texel: 1.7
/// and 6.5 as modelled, scaled likewise).
pub const DECK_TOP: f32 = (307 * crate::actors::UNIT_SCALE as i32) as f32 / 256.0;
pub const DECK_HALF: (f32, f32) = ((27 * crate::actors::UNIT_SCALE) as f32 / 16.0, (104 * crate::actors::UNIT_SCALE) as f32 / 16.0);

/// Nobody (a listed vehicle that is not a unit: the deck).
pub const NOBODY: u16 = 0xFFFF;
/// The carrier group's ids in the near list (no unit of the war's has them: its ids stop at 0xFFE7).
pub const CARRIER_ID: u16 = 0xFFF0;

/// The old war's carrier route (texels): offshore points at bearings 270-330 degrees from the island's
/// centre (`war::routes`, before it went).
const ROUTE: [(f32, f32); 4] = [(1109.0, 49.0), (1379.0, 48.0), (1539.0, 409.0), (1753.0, 602.0)];
/// The return leg this much further out to sea (texels), kept this far inside the map's edge.
const OUT: f32 = 60.0;
const EDGE: f32 = 4.0;
/// Texels a tick (about 19 m/s).
pub const SPEED: f32 = 0.04;
/// The destroyers this far astern on the track (texels).
pub const ESCORTS: [f32; 2] = [35.0, 70.0];

pub struct Fleet {
    /// The loop, closed, finely: points and the distance along it to each.
    pts: Vec<(f32, f32)>,
    at: Vec<f32>,
    len: f32,
}

/// The largest radius a corner is rounded with (texels): the ship turns at most its speed over this (or
/// over the smaller radius a short leg allows).
const ROUND: f32 = 40.0;

/// The closed loop through `p` with each corner rounded by a circular arc (as large as `ROUND`, as the
/// legs either side allow), finely sampled.
fn smooth(p: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let n = p.len();
    let unit = |a: (f32, f32), b: (f32, f32)| {
        let (du, dv) = (b.0 - a.0, b.1 - a.1);
        let l = (du * du + dv * dv).sqrt();
        ((du / l, dv / l), l)
    };
    let mut out = Vec::new();
    for k in 0..n {
        let (a, b, c) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
        let ((d1, l1), (d2, l2)) = (unit(a, b), unit(b, c));
        let cross = d1.0 * d2.1 - d1.1 * d2.0;
        let turn = (d1.0 * d2.0 + d1.1 * d2.1).clamp(-1.0, 1.0).acos();
        if turn < 1e-3 {
            out.push(b);
            continue;
        }
        // The arc's tangent points, no further than 45% of either leg from the corner.
        let half = (turn / 2.0).tan();
        let r = ROUND.min(0.45 * l1.min(l2) / half);
        let t = r * half;
        let t1 = (b.0 - d1.0 * t, b.1 - d1.1 * t);
        // The centre, to the inside of the turn.
        let side = cross.signum();
        let centre = (t1.0 - d1.1 * r * side, t1.1 + d1.0 * r * side);
        let a0 = (t1.1 - centre.1).atan2(t1.0 - centre.0);
        // (Half a texel a chord: the heading steps by a fraction of a degree.)
        let steps = ((turn * r / 0.5).ceil() as usize).max(2);
        for s in 0..=steps {
            let ang = a0 + side * turn * s as f32 / steps as f32;
            out.push((centre.0 + r * ang.cos(), centre.1 + r * ang.sin()));
        }
    }
    // The straight legs between the arcs, sampled too (a point every few texels).
    let mut fine = Vec::new();
    for k in 0..out.len() {
        let (a, b) = (out[k], out[(k + 1) % out.len()]);
        let ((d, l), _) = (unit(a, b), ());
        let steps = ((l / 4.0).ceil() as usize).max(1);
        for s in 0..steps {
            let f = l * s as f32 / steps as f32;
            fine.push((a.0 + d.0 * f, a.1 + d.1 * f));
        }
    }
    fine
}

impl Fleet {
    fn build() -> Self {
        // Out along the route; back along it shifted out to sea (away from the island's centre).
        let mut corners: Vec<(f32, f32)> = ROUTE.to_vec();
        for &(u, v) in ROUTE.iter().rev() {
            let (du, dv) = (u - 1024.0, v - 1024.0);
            let d = (du * du + dv * dv).sqrt();
            corners.push(((u + du / d * OUT).clamp(EDGE, 2048.0 - EDGE), (v + dv / d * OUT).clamp(EDGE, 2048.0 - EDGE)));
        }
        let pts = smooth(&corners);
        let mut at = Vec::with_capacity(pts.len() + 1);
        let mut len = 0.0;
        for k in 0..pts.len() {
            at.push(len);
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            len += ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        }
        Fleet { pts, at, len }
    }

    /// The fleet (built once).
    pub fn get() -> &'static Fleet {
        static F: OnceLock<Fleet> = OnceLock::new();
        F.get_or_init(Fleet::build)
    }

    /// Where a ship `astern` texels behind the carrier is at tick `t`: position and heading.
    pub fn at(&self, t: u32, astern: f32) -> Deck {
        let s = ((t as f64 * SPEED as f64 - astern as f64).rem_euclid(self.len as f64)) as f32;
        let k = self.at.partition_point(|&a| a <= s).saturating_sub(1);
        let (a, b) = (self.pts[k], self.pts[(k + 1) % self.pts.len()]);
        let seg = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-6);
        let f = ((s - self.at[k]) / seg).clamp(0.0, 1.0);
        Deck { u: a.0 + (b.0 - a.0) * f, v: a.1 + (b.1 - a.1) * f, yaw: crate::math::heading(b.0 - a.0, b.1 - a.1) }
    }

    /// The carrier's deck at tick `t`.
    pub fn deck(&self, t: u32) -> Deck {
        self.at(t, 0.0)
    }

    /// The loop's points (texels), for tests.
    pub fn points(&self) -> &[(f32, f32)] {
        &self.pts
    }

    /// The group as listed near the player at tick `t` (the carrier, its deck, the destroyers), with
    /// their distances from (u, v): each a member of the near list.
    pub fn members(&self, t: u32, u: f32, v: f32) -> Vec<crate::state::Member> {
        use crate::actors::{ALLIED, DECK, kind, mesh_of};
        let d = |x: f32, y: f32| (((x - u).powi(2) + (y - v).powi(2)).sqrt() / 2.0).min(255.0) as u8;
        let c = self.deck(t);
        let mut out = vec![
            crate::state::Member { vid: CARRIER_ID, mesh: mesh_of(kind::CARRIER, ALLIED), yaw: c.yaw, u: c.u, v: c.v, h: 0.0, d: d(c.u, c.v) },
            crate::state::Member { vid: NOBODY, mesh: DECK, yaw: c.yaw, u: c.u, v: c.v, h: 0.0, d: d(c.u, c.v) },
        ];
        for (i, &a) in ESCORTS.iter().enumerate() {
            let e = self.at(t, a);
            out.push(crate::state::Member { vid: CARRIER_ID + 1 + i as u16, mesh: mesh_of(kind::DESTROYER, ALLIED), yaw: e.yaw, u: e.u, v: e.v, h: 0.0, d: d(e.u, e.v) });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_carrier_keeps_to_the_sea_and_turns_gently() {
        let f = Fleet::get();
        let w = crate::world::generate(1983);
        // (Shallows are sea too: a smoothed corner may cut across them.)
        for &(u, v) in f.points() {
            let t = w.texels[v as usize * 2048 + u as usize];
            assert!(t == crate::world::texel::WATER || t == crate::world::texel::SHALLOW, "land ({t:#x}) at {u},{v}");
        }
        // A second's heading change is small (riding the deck is smooth: no more than the old war's carrier
        // turned, 32/65536 of a turn a tick), and the deck moves at its speed.
        let old_rate = 60.0 * 32.0 * core::f32::consts::TAU / 65536.0;
        for t in (0..200_000).step_by(37) {
            let (a, b) = (f.deck(t), f.deck(t + 60));
            let turn = crate::math::wrap(b.yaw - a.yaw).abs();
            assert!(turn < old_rate, "tick {t}: {turn} radians in a second");
            let moved = ((b.u - a.u).powi(2) + (b.v - a.v).powi(2)).sqrt();
            assert!((moved - 60.0 * SPEED).abs() < 0.1, "tick {t}: moved {moved}");
        }
    }
}

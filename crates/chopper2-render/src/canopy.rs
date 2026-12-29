//! Crown geometry for the middle distance and skyline. Use the same scatter
//! as the close models so zoom, firebreaks and burn scars agree at every range.
use super::*;

pub(super) fn tree(form: Form) -> bool {
    matches!(form, Oak | Aspen | Spruce | Pine)
}

/// Stagger the handoff and thin the outer rows without a hard circular edge.
pub(super) fn range(a: Pose, horizon: f32) -> f32 {
    horizon * (0.58 + 0.42 * hash(a.variant, 71))
}

pub(super) fn distant(a: Pose, distance2: f32) -> bool {
    tree(a.form) && distance2 > (275. + 115. * hash(a.variant, 72)).powi(2)
}

/// A tree's height, its crown's radius and its leaves' colour.
pub(super) fn shape(a: Pose) -> (f32, f32, Colour) {
    let (height, radius, colour) = match a.form {
        Pine => (1.38, 0.51, [0.18, 0.38, 0.19]),
        Spruce => (1.59, 0.45, [0.13, 0.33, 0.26]),
        Aspen => (1.86, 0.43, [0.53, 0.65, 0.23]),
        _ => (1.0, 0.51, [0.32, 0.53, 0.17]),
    };
    let tint = 0.84 + 0.30 * hash(a.variant, 73);
    (height * a.action, radius * a.action, colour.map(|c| c * tint))
}

/// `a` as it is on the horizon (`Horizon`), placed and coloured by one part: four faces to a point
/// (`PYRAMID`), a tree's crown or a rock (twelve vertices each: the GPU makes a great many).
pub(super) fn speck(h: &Heightfield, a: Pose) -> Part {
    let sun = h.sunlit(a.p.x, a.p.z);
    let foot = a.p - UP * (a.action * 0.09);
    if a.form == Stone {
        // (As wide as the oval it is from afar, and as high over the ground. It gives way where the
        // rock itself is drawn: `ROCK_RANGE` of its size.)
        let s = a.action;
        let r = v(0.46, 0.42, 0.5) * (s * 1.15);
        return Part { spare: -s * ROCK_RANGE, ..Part::new(UP.cross(a.dir) * r.x, UP * (s * 0.63), a.dir * r.z, foot - UP * (s * 0.05), Lit::colour([0.47, 0.46, 0.43], 0.), Part::PLAIN, sun) };
    }
    let (height, radius, leaves) = shape(a);
    let (x, z) = (UP.cross(a.dir) * radius, a.dir * radius);
    // A conifer from its lower skirt, between that skirt's colour and the upper one's; any other
    // from its crown's base.
    let (base, colour) = if matches!(a.form, Pine | Spruce) { (0.075, leaves.map(|c| c * 0.9)) } else { (0.24, leaves.map(|c| c * 0.93)) };
    // (It gives way where the tree itself is drawn: `range`'s share of the dense distance.)
    Part { spare: range(a, 1.), ..Part::new(x, UP * (height * (1. - base)), z, foot + UP * (height * base), Lit::colour(colour, 0.), Part::PLAIN, sun) }
}

/// A rock is seen to this many metres for each of its size, as itself.
pub(super) const ROCK_RANGE: f32 = 97.;

impl Body<'_> {
    /// Each tree retains its own orientation and dimensions. The far shapes
    /// are solid in plan view too, for the steep view across a valley.
    pub(super) fn crown(&mut self, a: Pose, far: bool) {
        self.thing = if matches!(a.form, Pine | Spruce) { Thing::Conifer } else { Thing::Tree };
        let (height, radius, leaves) = shape(a);
        let size = a.action;
        let lean = v(0., 0., radius * (hash(a.variant, 74) - 0.5) * 0.52);
        let top = UP * height + lean;
        if !far || matches!(a.form, Oak | Aspen) {
            self.taper(
                V::default(),
                UP * (height * 0.62),
                (if far { 0.085 } else { 0.058 }) * size,
                0.,
                [0.32, 0.21, 0.12],
            );
        }
        // Alternating skirts break the straight edge of a conifer. A taller,
        // narrower upper tier distinguishes the spruce in mixed stands.
        if matches!(a.form, Pine | Spruce) {
            let bottom = if far { 0.075 } else { 0.22 };
            let split = if a.form == Spruce { 0.39 } else { 0.49 };
            let skirt = if a.form == Spruce { 0.78 } else { 0.69 };
            let lower = leaves.map(|x| x * 0.81);
            let rim = [v(1.08, 0., 0.), v(-0.47, 0., 0.97), v(-0.62, 0., -0.96)];
            for i in 0..3 {
                let l = rim[i] * radius;
                let r = rim[(i + 1) % 3] * radius;
                let root = UP * (height * bottom);
                let mid = UP * (height * split) + lean * 0.57;
                self.tri([root + l, top * 0.76, root + r], lower);
                self.tri([mid - l * skirt, top, mid - r * skirt], leaves);
            }
        } else {
            let base = UP * (height * 0.24);
            let centre = UP * (height * if a.form == Aspen { 0.55 } else { 0.62 });
            let rim = [v(1.04, 0.04, 0.), v(0., -0.12, 0.95), v(-0.96, 0.20, 0.), v(0., 0.04, -1.02)];
            for i in 0..4 {
                let p = centre + rim[i] * radius;
                let q = centre + rim[(i + 1) % 4] * radius;
                self.tri([p, top, q], leaves);
                self.tri([p, q, base], leaves.map(|x| x * 0.83));
            }
            if !far && a.form == Oak {
                self.oval(centre + v(0.44, 0.07, 0.26) * radius, v(0.65, 0.56, 0.67) * radius, leaves);
            }
        }
    }
}

/// `a` as the crown it is from afar, into `out`.
pub(super) fn far_crown(out: &mut Faces, h: &Heightfield, a: Pose) {
    let mut body = Body { at: a.p - UP * (a.action * 0.09), x: UP.cross(a.dir), y: UP, z: a.dir, shade: h.sunlit(a.p.x, a.p.z), thing: Thing::Tree, out: Sink::Faces(out) };
    body.crown(a, true);
}

impl Batch {
    pub(super) fn skyline(&mut self, h: &Heightfield, limit: usize) {
        // Keep skyline work separate from the budget for nearby life.
        if self.crowns.len() > limit {
            self.crowns.select_nth_unstable_by(limit, |a, b| a.0.total_cmp(&b.0));
            self.crowns.truncate(limit);
        }
        for &(_, a) in &self.crowns {
            let mut body = Body { at: a.p - UP * (a.action * 0.09), x: UP.cross(a.dir), y: UP, z: a.dir, shade: h.sunlit(a.p.x, a.p.z), thing: Thing::Tree, out: Sink::Parts(&mut self.parts, false) };
            body.crown(a, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canopy_has_a_separate_budget_and_follows_the_same_clearings() {
        let h = Heightfield {
            cell_m: 8.,
            cells: 64,
            grid: 65,
            height: vec![8.; 65 * 65],
            class: vec![Class::Forest; 64 * 64],
            sun: vec![1.; 65 * 65],
            max_height: 8.,
            detail: false,
        };
        let full = Density { trees: 1., ..Default::default() };
        let tile = scatter(&h, 1, 1, full, &[]);
        assert_eq!(tile.len(), SAMPLES as usize);
        let centre = tile[0].p;
        let open = scatter(&h, 1, 1, full, &[(centre, 48.)]);
        assert!(open.len() < tile.len());
        assert!(open.iter().all(|a| (a.p - centre).length() >= 48.));
        assert!(scatter(&h, 1, 1, Density { trees: 0., ..full }, &[]).is_empty());
        for &a in &tile {
            assert!(!distant(a, 170. * 170.));
            assert!(distant(a, 411. * 411.));
            assert!(range(a, 780.) > 411.);
        }
        // The same tiles as the horizon has them: a part a tree, those that stand at the least reach
        // first, `SPARSE` of them at the usual one and all of them by the reach whose square is one over it.
        let env = crate::environment::Environment::default();
        let block = Horizon::new(&h, (0, 0), full, &[], &env, 0);
        let trees: usize = (0..BLOCK).flat_map(|i| (0..BLOCK).map(move |j| (i, j))).map(|(i, j)| scatter(&h, i, j, full, &[]).len()).sum();
        assert_eq!(block.parts.len(), trees);
        assert!(block.keys.windows(2).all(|k| k[0] <= k[1]));
        let standing = block.keys.partition_point(|&k| k < 1.) as f32 / trees as f32;
        assert!((standing - crate::quality::reach::SPARSE).abs() < 0.03, "{standing}");
        assert_eq!(block.keys.partition_point(|&k| k < 1. / crate::quality::reach::SPARSE), trees);
        assert!(block.parts.iter().all(|p| p.spare > 0.57 && p.spare <= 1. && p.m.iter().flatten().all(|x| x.is_finite())));
        let mut batch = Batch::default();
        batch.crowns.extend(tile.iter().cycle().take(420).enumerate().map(|(i, &a)| (i as f32, a)));
        batch.skyline(&h, crate::quality::Detail::Minimum.profile().crowns);
        assert_eq!(batch.crowns.len(), 108);
        assert!(batch.crowns.iter().all(|(d, _)| *d < 108.));
        // The crowns are parts, none of which casts, and no vertex is built for them.
        assert!(batch.parts.verts > 0 && batch.parts.cast_verts == 0);
        assert!(batch.parts.runs.iter().all(|r| r[0].is_empty() && r[1].iter().all(|p| p.m.iter().flatten().all(|x| x.is_finite()))));
    }
}

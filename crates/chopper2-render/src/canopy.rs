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

impl Body<'_> {
    /// Each tree retains its own orientation and dimensions. The far shapes
    /// are solid in plan view too, for the steep view across a valley.
    pub(super) fn crown(&mut self, a: Pose, far: bool) {
        let (height, radius, colour) = match a.form {
            Pine => (1.38, 0.51, [0.18, 0.38, 0.19]),
            Spruce => (1.59, 0.45, [0.13, 0.33, 0.26]),
            Aspen => (1.86, 0.43, [0.53, 0.65, 0.23]),
            _ => (1.0, 0.51, [0.32, 0.53, 0.17]),
        };
        let tint = 0.84 + 0.30 * hash(a.variant, 73);
        let leaves = colour.map(|c| c * tint);
        let size = a.action;
        let height = height * size;
        let radius = radius * size;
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

impl Batch {
    pub(super) fn skyline(&mut self, h: &Heightfield, light: &Light, sun: V, limit: usize) {
        // Keep skyline work separate from the budget for nearby life.
        if self.crowns.len() > limit {
            self.crowns.select_nth_unstable_by(limit, |a, b| a.0.total_cmp(&b.0));
            self.crowns.truncate(limit);
        }
        for &(_, a) in &self.crowns {
            let mut body = Body {
                at: a.p - UP * (a.action * 0.09),
                x: UP.cross(a.dir),
                y: UP,
                z: a.dir,
                light,
                sun,
                shade: h.sunlit(a.p.x, a.p.z),
                out: &mut self.faces,
                shadow: None,
            };
            body.crown(a, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper_world::Look;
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
        let look = Look::default();
        let mut batch = Batch::default();
        batch.crowns.extend(tile.iter().cycle().take(420).enumerate().map(|(i, &a)| (i as f32, a)));
        batch.faces.add([V::default(); 3], [123; 4]);
        batch.skyline(&h, &Light::clear(&look), look.sun, crate::quality::Detail::Minimum.profile().crowns);
        assert_eq!(batch.faces.col[0], [123; 4]);
        assert_eq!(batch.crowns.len(), 108);
        assert!(batch.crowns.iter().all(|(d, _)| *d < 108.));
        assert!(batch.shadow.is_empty());
        assert!(batch.faces.pos.iter().flatten().all(|p| p.is_finite()));
    }
}

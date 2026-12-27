//! Civilian routing. Keep the road geometry (including the pad bypasses)
//! across journeys. A closure changes the shortest paths, never the terrain
//! or the war's navigation tables.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Gate {
    pub point: usize,
    site: usize,
    pub(super) edge: usize,
}

#[derive(Default)]
pub(super) struct Network {
    pub(super) centres: Vec<V>,
    pub(super) links: Vec<Vec<V>>,
    costs: Vec<f32>,
    pub(super) open: Vec<bool>,
    distance: Vec<f32>,
    via: Vec<usize>,
    pub closures: u32,
    pub reroutes: u32,
}

impl Network {
    pub fn new(centres: Vec<V>, links: Vec<Vec<V>>, mut costs: Vec<f32>) -> Self {
        for i in 0..centres.len() {
            costs[i * centres.len() + i] = 0.;
        }
        let mut net = Self { centres, open: vec![true; links.len()], links, costs, ..Self::default() };
        net.recalculate();
        net
    }
    fn recalculate(&mut self) {
        let n = self.centres.len();
        self.distance.clone_from(&self.costs);
        self.via.clear();
        for (k, d) in self.distance.iter_mut().enumerate() {
            if !self.open[k] {
                *d = f32::INFINITY;
            }
            self.via.push(if d.is_finite() { k % n } else { EMPTY });
        }
        for k in 0..n {
            for i in 0..n {
                for j in 0..n {
                    let d = self.distance[i * n + k] + self.distance[k * n + j];
                    if d < self.distance[i * n + j] {
                        self.distance[i * n + j] = d;
                        self.via[i * n + j] = self.via[i * n + k];
                    }
                }
            }
        }
    }
    pub fn inspect(&mut self, fires: &fire::Fires) {
        if !self.blocked() && fires.active() == 0 {
            return;
        }
        let mut changed = false;
        let n = self.centres.len();
        for (k, path) in self.links.iter().enumerate() {
            if path.is_empty() || k / n >= k % n {
                continue;
            }
            let clear = !path.windows(2).any(|w| {
                let a = w[0];
                let delta = w[1] - a;
                if !fires.nearby(a, 180.) {
                    return false;
                }
                let steps = (delta.length() / 12.).ceil().max(1.) as usize;
                (0..=steps).any(|i| fires.threat(a + delta * (i as f32 / steps as f32), 24.).is_some())
            });
            if self.open[k] != clear {
                self.open[k] = clear;
                self.open[(k % n) * n + k / n] = clear;
                self.closures += u32::from(!clear);
                changed = true;
            }
        }
        if changed {
            self.recalculate();
        }
    }
    pub fn blocked(&self) -> bool {
        self.open.contains(&false)
    }
    // No safe suffix at this junction. Brake before entering a closed
    // road. Vehicles already on the road can still leave it.
    pub fn hold(&self, r: &Route, start: f32, end: f32) -> Option<f32> {
        r.gates.iter().find_map(|g| {
            let s = r.along[g.point];
            (s >= start && s < end && !self.open[g.edge]).then_some(s)
        })
    }
    pub fn cost(&self, from: usize, to: usize) -> f32 {
        self.distance[from * self.centres.len() + to]
    }
    /// Append the remaining journey starting on the outside of a junction.
    fn leg(
        &self,
        pts: &mut Vec<V>,
        gates: &mut Vec<Gate>,
        mut k: usize,
        to: &Village,
        bay: Option<usize>,
    ) -> Option<()> {
        let n = self.centres.len();
        while k != to.site {
            let j = self.via[k * n + to.site];
            if j == EMPTY {
                return None;
            }
            let edge = k * n + j;
            gates.push(Gate { point: pts.len() - 1, site: k, edge });
            let road = &self.links[edge];
            arc(pts, self.centres[k], road[0]);
            pts.extend_from_slice(&road[1..]);
            k = j;
        }
        arc(pts, self.centres[k], to.street[0]);
        pts.extend_from_slice(&to.street[1..4]);
        pts.push(bay.map_or(to.street[4], |b| to.bay(b)));
        Some(())
    }
    pub fn route(&self, h: &Heightfield, a: &Village, b: &Village, bay: Option<usize>) -> Option<Route> {
        let mut pts = vec![bay.map_or(a.street[4], |k| a.bay(k ^ 4))];
        let mut gates = Vec::new();
        pts.extend_from_slice(&a.street[5..]);
        self.leg(&mut pts, &mut gates, a.site, b, bay)?;
        let stop = pts.len() - 1;
        if bay.is_none() {
            pts.extend_from_slice(&b.street[5..]);
            self.leg(&mut pts, &mut gates, b.site, a, bay)?;
        }
        Route::new(h, pts, stop, gates)
    }
    /// Keep the travelled prefix byte-for-byte. Only replace a suffix at
    /// a junction we haven't reached yet, preserving position and lane.
    pub fn detour(
        &mut self,
        h: &Heightfield,
        r: &Route,
        start: f32,
        end: f32,
        to: &Village,
        bay: Option<usize>,
    ) -> Option<Route> {
        let mut upcoming = r.gates.iter().filter(|g| r.along[g.point] >= start && r.along[g.point] < end);
        if !upcoming.clone().any(|g| !self.open[g.edge]) {
            return None;
        }
        let gate = upcoming.next()?;
        let mut pts = r.pts[..=gate.point].to_vec();
        let mut gates = Vec::new();
        self.leg(&mut pts, &mut gates, gate.site, to, bay)?;
        let last = pts.len() - 1;
        let path = Route::new(h, pts, last, gates)?;
        self.reroutes += 1;
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chopper2_render::Sky;

    fn village(site: usize, centre: V) -> Village {
        let street = [
            (0., 28.),
            (0., 48.),
            (-48., 48.),
            (-48., 120.),
            (0., 120.),
            (48., 120.),
            (48., 48.),
            (0., 48.),
            (0., 28.),
        ]
        .map(|(x, z)| centre + xz(x, z))
        .to_vec();
        Village { site, centre, street }
    }

    #[test]
    fn a_closure_keeps_the_driven_prefix_then_reopens_without_losing_scars() {
        let h = field();
        let a = village(0, xz(356., 356.));
        let b = village(1, xz(996., 356.));
        let centres = vec![a.centre, b.centre, xz(676., 836.)];
        let mut links = vec![Vec::new(); 9];
        let mut costs = vec![f32::INFINITY; 9];
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let d = centres[j] - centres[i];
            let edge: Vec<_> = (1..20).map(|k| centres[i] + d * (k as f32 / 20.)).collect();
            links[i * 3 + j] = edge.clone();
            links[j * 3 + i] = edge.into_iter().rev().collect();
            costs[i * 3 + j] = d.length();
            costs[j * 3 + i] = d.length();
        }
        let mut net = Network::new(centres, links, costs);
        let path = net.route(&h, &a, &b, None).unwrap();
        let before = net.cost(0, 1);
        let mut fires = fire::Fires::default();
        let verge = xz(676., 372.);
        assert!(fires.ignite(&h, verge, &Sky::default()));
        net.inspect(&fires);
        assert!(net.cost(0, 1) > before && net.cost(1, 0) == net.cost(0, 1));
        let s = 35.;
        let new = net.detour(&h, &path, s, path.stops[0], &b, None).unwrap();
        assert_eq!(new.lane(s), path.lane(s));
        assert_eq!(new.pts.last(), Some(&b.street[4]));
        assert!(new.pts.iter().all(|p| dist2(*p, verge) > 100. * 100.));
        assert_eq!(net.closures, 1);
        assert_eq!(net.reroutes, 1);
        assert!(fires.ignite(&h, xz(516., 596.), &Sky::default()));
        net.inspect(&fires);
        assert!(!net.cost(0, 1).is_finite());
        assert!(net.route(&h, &a, &b, Some(0)).is_none());
        assert!(net.hold(&path, s, path.stops[0]).is_some());
        fires.step(&h, 1, 1983, 1., |_| Sky { rain: 1., ..Sky::default() });
        net.inspect(&fires);
        assert_eq!(fires.area, 2);
        assert_eq!(net.cost(0, 1), before);
        assert!(net.hold(&path, s, path.stops[0]).is_none());
    }
}

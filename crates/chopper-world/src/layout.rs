//! Where the war's sites stand and how its roads run (docs/war.md).
//!
//! The island's five pads are the first five slots; the rest are found from the seed on gentle ground,
//! spread out, a few on the coast (for ports). The roads join them: a minimum spanning tree and a few
//! loops, each routed over the ground so that it climbs gently and never crosses water, later roads
//! joining earlier ones. All of it shapes the ground (pads are levelled, roads painted), which is why it
//! is worked out here and handed to the simulation as plain data. Its maths is `math::det`, so the layout
//! is the same on every platform.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use core::cmp::Reverse;
use alloc::collections::BinaryHeap;

use crate::heightfield::{hills_at, metres, mountains_at};
use crate::island::{Island, MAP, PADS, TEXEL_M};
use crate::math::det;

/// Slots wanted (the pads and the rest).
pub const SLOTS: usize = 22;
/// Of the found slots, this many on the coast.
const COASTAL: usize = 3;
/// Slots are at least this far apart, texels.
const APART: f32 = 110.0;
/// The steepest ground a slot stands on (rise over run).
const GENTLE: f32 = 0.08;
/// The routing grid: cells on a side, and texels per cell.
const GRID: usize = 256;
const CELL: usize = MAP / GRID;

/// A place a site can stand: a pad's centre (texels) and half-size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub u: usize,
    pub v: usize,
    pub half: usize,
    /// By the sea: a port can stand here.
    pub coastal: bool,
}

/// A road between slots `a` and `b`: its centre line, texels, from a's centre to b's.
#[derive(Clone, Debug, PartialEq)]
pub struct Road {
    pub a: usize,
    pub b: usize,
    pub path: Vec<(f32, f32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub slots: Vec<Slot>,
    pub roads: Vec<Road>,
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 8) as usize % n
    }
}

/// The ground's height without the mountains, metres (slots stand below the range, clear of them).
fn rolling(island: &Island, u: usize, v: usize) -> f32 {
    metres(island.elevation_at(u, v))
}

fn gentle(island: &Island, u: usize, v: usize) -> bool {
    let h0 = rolling(island, u, v);
    [(12, 0), (-12, 0), (0, 12), (0, -12), (9, 9), (-9, 9), (9, -9), (-9, -9)].iter().all(|&(du, dv): &(isize, isize)| {
        let h = rolling(island, (u as isize + du) as usize, (v as isize + dv) as usize);
        (h - h0).abs() < GENTLE * 12.0 * TEXEL_M
    })
}

fn by_the_sea(island: &Island, u: usize, v: usize) -> bool {
    (0..16).any(|k| {
        let (s, c) = det::sin_cos(k as f32 * core::f32::consts::TAU / 16.0);
        [14.0f32, 22.0].iter().any(|r| island.class_at((u as f32 + r * c) as usize, (v as f32 + r * s) as usize).is_water())
    })
}

/// The slots for `seed`: the pads, then up to `SLOTS` in all, each new one the candidate farthest from
/// those already chosen (so they spread over the island).
pub fn slots(island: &Island, seed: u32) -> Vec<Slot> {
    let mut out: Vec<Slot> = PADS.iter().map(|p| Slot { u: p.u, v: p.v, half: p.half, coastal: false }).collect();
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B1) | 1);
    let nearest = |out: &[Slot], u: usize, v: usize| out.iter().map(|s| det::length(s.u as f32 - u as f32, s.v as f32 - v as f32)).fold(f32::MAX, f32::min);
    while out.len() < SLOTS {
        let coastal = out.len() < PADS.len() + COASTAL;
        let mut best: Option<(f32, usize, usize)> = None;
        let mut found = 0;
        for _ in 0..20_000 {
            let (u, v) = (100 + rng.below(MAP - 200), 100 + rng.below(MAP - 200));
            let e = island.elevation_at(u, v);
            let level = if coastal { (0.04..0.10).contains(&e) } else { (0.05..0.36).contains(&e) };
            if !level || coastal != by_the_sea(island, u, v) || !gentle(island, u, v) {
                continue;
            }
            let d = nearest(&out, u, v);
            if d < APART {
                continue;
            }
            if best.is_none_or(|b| d > b.0) {
                best = Some((d, u, v));
            }
            found += 1;
            if found == 24 {
                break;
            }
        }
        let Some((_, u, v)) = best else { break };
        out.push(Slot { u, v, half: 6, coastal });
    }
    out
}

/// Which slots a road joins: a minimum spanning tree by distance, then the shortest other pairs whose
/// ends have fewer than three roads (loops, so that a cut road is not the only way).
fn links(slots: &[Slot]) -> Vec<(usize, usize)> {
    let n = slots.len();
    let d = |a: usize, b: usize| det::length(slots[a].u as f32 - slots[b].u as f32, slots[a].v as f32 - slots[b].v as f32);
    let mut tree = vec![false; n];
    let mut out = Vec::new();
    let mut degree = vec![0; n];
    tree[0] = true;
    for _ in 1..n {
        let mut best: Option<(f32, usize, usize)> = None;
        for a in (0..n).filter(|&a| tree[a]) {
            for b in (0..n).filter(|&b| !tree[b]) {
                if best.is_none_or(|x| d(a, b) < x.0) {
                    best = Some((d(a, b), a, b));
                }
            }
        }
        let (_, a, b) = best.unwrap();
        tree[b] = true;
        degree[a] += 1;
        degree[b] += 1;
        out.push((a, b));
    }
    let mut rest: Vec<(usize, usize)> = (0..n).flat_map(|a| (a + 1..n).map(move |b| (a, b))).filter(|p| !out.contains(p) && !out.contains(&(p.1, p.0))).collect();
    rest.sort_by(|p, q| d(p.0, p.1).total_cmp(&d(q.0, q.1)));
    let mut loops = 0;
    for (a, b) in rest {
        if loops == 5 {
            break;
        }
        if degree[a] < 3 && degree[b] < 3 {
            degree[a] += 1;
            degree[b] += 1;
            out.push((a, b));
            loops += 1;
        }
    }
    out
}

/// The cheapest way from cell `from` to cell `to`: by distance, dearer the steeper, cheaper along a road
/// already laid, never over water.
fn route(height: &[f32], land: &[bool], road: &[bool], from: usize, to: usize) -> Option<Vec<usize>> {
    let n = GRID;
    let mut cost = vec![u32::MAX; n * n];
    let mut prev = vec![u32::MAX; n * n];
    let mut heap = BinaryHeap::new();
    cost[from] = 0;
    heap.push((Reverse(0u32), from));
    while let Some((Reverse(c), k)) = heap.pop() {
        if k == to {
            break;
        }
        if c > cost[k] {
            continue;
        }
        let (i, j) = ((k % n) as isize, (k / n) as isize);
        for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1), (1, -1), (-1, -1)] {
            let (ii, jj) = (i + di, j + dj);
            if !(0..n as isize).contains(&ii) || !(0..n as isize).contains(&jj) {
                continue;
            }
            let q = jj as usize * n + ii as usize;
            if !land[q] {
                continue;
            }
            let run = if di != 0 && dj != 0 { core::f32::consts::SQRT_2 } else { 1.0 } * CELL as f32 * TEXEL_M;
            let grade = (height[q] - height[k]).abs() / run;
            let step = run * (1.0 + (grade / 0.06) * (grade / 0.06)) * if road[q] { 0.35 } else { 1.0 };
            let total = c.saturating_add((step * 4.0) as u32 + 1);
            if total < cost[q] {
                cost[q] = total;
                prev[q] = k as u32;
                heap.push((Reverse(total), q));
            }
        }
    }
    if cost[to] == u32::MAX {
        return None;
    }
    let mut cells = vec![to];
    while *cells.last().unwrap() != from {
        cells.push(prev[*cells.last().unwrap()] as usize);
    }
    cells.reverse();
    Some(cells)
}

/// Corners cut twice (Chaikin), the ends kept.
fn smooth(path: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut p = path.to_vec();
    for _ in 0..2 {
        if p.len() < 3 {
            break;
        }
        let mut q = vec![p[0]];
        for w in p.windows(2) {
            let ((au, av), (bu, bv)) = (w[0], w[1]);
            q.push((au * 0.75 + bu * 0.25, av * 0.75 + bv * 0.25));
            q.push((au * 0.25 + bu * 0.75, av * 0.25 + bv * 0.75));
        }
        q.push(*p.last().unwrap());
        p = q;
    }
    p
}

/// The roads between `slots`, over `island`'s ground (its mountains already placed; the rolling hills
/// too, as the height field has them).
pub fn roads(island: &Island, slots: &[Slot]) -> Vec<Road> {
    let n = GRID;
    let centre = |i: usize| (i as f32 + 0.5) * CELL as f32;
    let mut height = vec![0f32; n * n];
    let mut land = vec![false; n * n];
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (centre(i), centre(j));
            let e = island.elevation_at(u as usize, v as usize);
            land[j * n + i] = e > 0.012;
            let (x, z, base) = (u * TEXEL_M, v * TEXEL_M, metres(e));
            height[j * n + i] = base + hills_at(x, z, base) + mountains_at(island, x, z);
        }
    }
    let cell_of = |s: &Slot| (s.v / CELL) * n + s.u / CELL;
    let mut road = vec![false; n * n];
    let mut out = Vec::new();
    for (a, b) in links(slots) {
        let Some(cells) = route(&height, &land, &road, cell_of(&slots[a]), cell_of(&slots[b])) else { continue };
        let mut path = vec![(slots[a].u as f32, slots[a].v as f32)];
        for &k in &cells[1..cells.len().max(2) - 1] {
            road[k] = true;
            path.push((centre(k % n), centre(k / n)));
        }
        path.push((slots[b].u as f32, slots[b].v as f32));
        out.push(Road { a, b, path: smooth(&path) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island;

    #[test]
    fn the_sites_spread_and_the_roads_join_them() {
        let island = island::generate_war(1983);
        let layout = island.layout.as_ref().unwrap();
        assert!(layout.slots.len() >= 18, "{} slots", layout.slots.len());
        assert_eq!(layout.slots.iter().filter(|s| s.coastal).count(), COASTAL);
        for (k, s) in layout.slots.iter().enumerate() {
            for t in &layout.slots[..k] {
                assert!((s.u as f32 - t.u as f32).hypot(s.v as f32 - t.v as f32) >= APART, "slots {s:?} {t:?}");
            }
            assert!(!island.class_at(s.u, s.v).is_water());
        }
        // Every slot is reached from home by road.
        let mut reached = vec![false; layout.slots.len()];
        reached[0] = true;
        for _ in 0..layout.slots.len() {
            for r in &layout.roads {
                if reached[r.a] || reached[r.b] {
                    reached[r.a] = true;
                    reached[r.b] = true;
                }
            }
        }
        assert!(reached.iter().all(|&r| r), "{reached:?}");
        // No road is in the water.
        for r in &layout.roads {
            for &(u, v) in &r.path {
                assert!(!island.class_at(u as usize, v as usize).is_water(), "road {}-{} wet at {u},{v}", r.a, r.b);
            }
        }
    }

    #[test]
    fn the_layout_is_the_same_each_time() {
        let (a, b) = (island::generate_war(1983), island::generate_war(1983));
        assert!(a.layout == b.layout);
        assert!(island::generate_war(7).layout != a.layout);
    }
}

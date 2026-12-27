//! How the war's units find their way: what each 8-texel cell costs to cross for wheels, tracks (and feet)
//! and keels, and a flow field to every site for each, worked out once at the start (the ground does not
//! change and every journey ends at a site). A unit looks up its cell's way on and steers for it.
//!
//! Costs are small integers, a cell's crossing in "ticks of an open-ground walk" (4 for open ground, 1 on a
//! road for wheels); 255 is impassable.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use super::terrain::{Terrain, class};

/// Cells on a side.
pub const NAV: usize = 256;
/// Impassable.
pub const BLOCKED: u8 = 255;
/// A flow field's "here" (the destination cell) and "no way there".
pub const HERE: u8 = 254;
pub const NO_WAY: u8 = 255;

/// The eight ways out of a cell: (di, dj), orthogonals first.
pub const DIRS: [(i32, i32); 8] = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Move {
    /// Trucks: roads, gentle ground.
    Wheeled = 0,
    /// Tanks, APCs, AA, infantry.
    Tracked = 1,
    /// Boats and ships: open water.
    Boat = 2,
}
pub const MOVES: usize = 3;

#[derive(Clone)]
pub struct Nav {
    /// Texels per cell.
    pub cell: f32,
    /// Crossing cost per cell (`j * NAV + i`), by `Move`.
    pub cost: [Vec<u8>; MOVES],
    /// The destinations (texels), and per destination and `Move`, the way on from every cell (a `DIRS`
    /// index, `HERE` or `NO_WAY`): `field[site * MOVES + move]`. Empty where a site has no such way
    /// (a boat's to an inland site).
    pub sites: Vec<(f32, f32)>,
    pub field: Vec<Vec<u8>>,
    /// Journey cost from site a to site b by `Move`, `travel[move][a * sites + b]` (`u32::MAX`: none).
    pub travel: [Vec<u32>; MOVES],
    /// Per site, by sea: where ships tie up (the open water nearest it), and where its ships come in from
    /// (the edge of the map nearest it that they can sail from). None inland.
    pub docks: Vec<Option<(f32, f32)>>,
    pub gates: Vec<Option<(f32, f32)>>,
}

/// What a cell's ground is like, from 4 x 4 samples over it.
struct Ground {
    water: u32,
    road: u32,
    forest: u32,
    slope: f32,
}

fn survey(t: &Terrain, i: usize, j: usize, cell: f32) -> Ground {
    let mut g = Ground { water: 0, road: 0, forest: 0, slope: 0.0 };
    for b in 0..4 {
        for a in 0..4 {
            let (u, v) = ((i as f32 + (a as f32 + 0.5) / 4.0) * cell, (j as f32 + (b as f32 + 0.5) / 4.0) * cell);
            let c = t.class_at(u, v);
            g.water += class::is_water(c) as u32;
            g.road += class::is_road(c) as u32;
            g.forest += (c == class::FOREST) as u32;
            g.slope += t.slope(u, v);
        }
    }
    g.slope /= 16.0;
    g
}

fn cost_of(g: &Ground, m: Move) -> u8 {
    let forest = g.forest as f32 / 16.0;
    let c = match m {
        Move::Boat => return if g.water == 16 { 4 } else { BLOCKED },
        _ if g.water > 8 => return BLOCKED,
        Move::Wheeled if g.road > 0 => return 1,
        Move::Tracked if g.road > 0 => return 2,
        Move::Wheeled if g.slope > 0.35 => return BLOCKED,
        Move::Tracked if g.slope > 0.6 => return BLOCKED,
        Move::Wheeled => 4.0 + forest * 8.0 + g.slope * 24.0,
        Move::Tracked => 4.0 + forest * 4.0 + g.slope * 12.0,
    };
    (c as u32).min(BLOCKED as u32 - 1) as u8
}

/// The cheapest way to `goal` from every cell over `cost`: (way on per cell, cost per cell).
/// Diagonal steps cost 1.4 times as much and do not cut a blocked corner.
pub fn flow(cost: &[u8], goal: usize) -> (Vec<u8>, Vec<u32>) {
    use core::cmp::Reverse;
    use alloc::collections::BinaryHeap;
    let mut dist = vec![u32::MAX; NAV * NAV];
    let mut way = vec![NO_WAY; NAV * NAV];
    let mut heap = BinaryHeap::new();
    dist[goal] = 0;
    way[goal] = HERE;
    heap.push((Reverse(0u32), goal as u32));
    while let Some((Reverse(d), k)) = heap.pop() {
        let k = k as usize;
        if d > dist[k] {
            continue;
        }
        let (i, j) = ((k % NAV) as i32, (k / NAV) as i32);
        // Searching from the goal outwards: a neighbour q steps to k, the way back along DIRS[x] reversed.
        for (x, &(di, dj)) in DIRS.iter().enumerate() {
            let (ii, jj) = (i - di, j - dj);
            if !(0..NAV as i32).contains(&ii) || !(0..NAV as i32).contains(&jj) {
                continue;
            }
            let q = jj as usize * NAV + ii as usize;
            if cost[q] == BLOCKED {
                continue;
            }
            let diagonal = di != 0 && dj != 0;
            if diagonal && (cost[jj as usize * NAV + i as usize] == BLOCKED || cost[j as usize * NAV + ii as usize] == BLOCKED) {
                continue;
            }
            // Leaving q costs half of q and half of k (k's own half is free at the goal itself).
            let c = cost[q] as u32 + if cost[k] == BLOCKED { cost[q] as u32 } else { cost[k] as u32 };
            let step = if diagonal { c * 7 } else { c * 5 };
            let nd = d + step;
            if nd < dist[q] {
                dist[q] = nd;
                way[q] = x as u8;
                heap.push((Reverse(nd), q as u32));
            }
        }
    }
    (way, dist)
}

impl Nav {
    /// The costs over `t` (a map `NAV` cells on a side) and the fields to `sites` (texels). `coastal`
    /// sites also get a boat field, from the nearest open water.
    pub fn build(t: &Terrain, sites: &[(f32, f32)], coastal: &[bool]) -> Self {
        let cell = t.size() / NAV as f32;
        let grounds: Vec<Ground> = (0..NAV * NAV).map(|k| survey(t, k % NAV, k / NAV, cell)).collect();
        let cost = [Move::Wheeled, Move::Tracked, Move::Boat].map(|m| grounds.iter().map(|g| cost_of(g, m)).collect::<Vec<u8>>());
        let cell_of = |(u, v): (f32, f32)| ((v / cell) as usize).min(NAV - 1) * NAV + ((u / cell) as usize).min(NAV - 1);
        let goals: Vec<[Option<usize>; MOVES]> = sites
            .iter()
            .zip(coastal.iter().chain(core::iter::repeat(&false)))
            .map(|(&s, &coast)| {
                let land = Some(cell_of(s));
                // The nearest open water within 8 cells.
                let sea = coast
                    .then(|| {
                        let (ci, cj) = ((s.0 / cell) as i32, (s.1 / cell) as i32);
                        let mut best: Option<(i32, usize)> = None;
                        for dj in -8..=8 {
                            for di in -8..=8 {
                                let (i, j) = (ci + di, cj + dj);
                                if (0..NAV as i32).contains(&i) && (0..NAV as i32).contains(&j) {
                                    let k = j as usize * NAV + i as usize;
                                    let d = di * di + dj * dj;
                                    if cost[Move::Boat as usize][k] != BLOCKED && best.is_none_or(|b| d < b.0) {
                                        best = Some((d, k));
                                    }
                                }
                            }
                        }
                        best.map(|b| b.1)
                    })
                    .flatten();
                [land, land, sea]
            })
            .collect();
        // Every field on its own: threads for the start-up only, joined before the war begins (the result
        // does not depend on how they are shared out).
        let jobs: Vec<(usize, usize)> = (0..sites.len()).flat_map(|s| (0..MOVES).map(move |m| (s, m))).collect();
        #[cfg(not(feature = "std"))]
        let results: Vec<(Vec<u8>, Vec<u32>)> = {
            let made: Vec<chopper_nostd::OnceLock<(Vec<u8>, Vec<u32>)>> = jobs.iter().map(|_| chopper_nostd::OnceLock::new()).collect();
            chopper_nostd::for_each(jobs.len(), &|k| {
                let (s, m) = jobs[k];
                let _ = made[k].set(goals[s][m].map_or((Vec::new(), Vec::new()), |g| flow(&cost[m], g)));
            });
            made.into_iter().map(|c| c.into_inner().unwrap_or_default()).collect()
        };
        #[cfg(feature = "std")]
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len().max(1));
        #[cfg(feature = "std")]
        let mut results: Vec<(Vec<u8>, Vec<u32>)> = vec![(Vec::new(), Vec::new()); jobs.len()];
        #[cfg(feature = "std")]
        std::thread::scope(|scope| {
            let chunk = jobs.len().div_ceil(threads.max(1)).max(1);
            for (job_chunk, out_chunk) in jobs.chunks(chunk).zip(results.chunks_mut(chunk)) {
                let (cost, goals) = (&cost, &goals);
                scope.spawn(move || {
                    for (&(s, m), out) in job_chunk.iter().zip(out_chunk.iter_mut()) {
                        if let Some(g) = goals[s][m] {
                            *out = flow(&cost[m], g);
                        }
                    }
                });
            }
        });
        let n = sites.len();
        let mut travel = [vec![u32::MAX; n * n], vec![u32::MAX; n * n], vec![u32::MAX; n * n]];
        for (k, &(b, m)) in jobs.iter().enumerate() {
            let dist = &results[k].1;
            if dist.is_empty() {
                continue;
            }
            for a in 0..n {
                if let Some(from) = goals[a][m] {
                    travel[m][a * n + b] = dist[from];
                }
            }
        }
        let field: Vec<Vec<u8>> = results.into_iter().map(|r| r.0).collect();
        let centre = |k: usize| (((k % NAV) as f32 + 0.5) * cell, ((k / NAV) as f32 + 0.5) * cell);
        let docks = goals.iter().map(|g| g[Move::Boat as usize].map(centre)).collect();
        let gates = (0..n)
            .map(|s| {
                let f = &field[s * MOVES + Move::Boat as usize];
                if f.is_empty() {
                    return None;
                }
                let (su, sv) = sites[s];
                let edge = |k: usize| {
                    let (i, j) = (k % NAV, k / NAV);
                    i == 2 || j == 2 || i == NAV - 3 || j == NAV - 3
                };
                (0..NAV * NAV)
                    .filter(|&k| edge(k) && f[k] != NO_WAY)
                    .map(|k| (centre(k), k))
                    .min_by(|a, b| {
                        let d = |p: (f32, f32)| (p.0 - su) * (p.0 - su) + (p.1 - sv) * (p.1 - sv);
                        d(a.0).total_cmp(&d(b.0)).then(a.1.cmp(&b.1))
                    })
                    .map(|(p, _)| p)
            })
            .collect();
        Self { cell, cost, sites: sites.to_vec(), field, travel, docks, gates }
    }

    /// The cell under texel (u, v).
    pub fn cell_of(&self, u: f32, v: f32) -> usize {
        let i = ((u / self.cell).max(0.0) as usize).min(NAV - 1);
        let j = ((v / self.cell).max(0.0) as usize).min(NAV - 1);
        j * NAV + i
    }

    /// The centre of cell k, texels.
    pub fn centre(&self, k: usize) -> (f32, f32) {
        (((k % NAV) as f32 + 0.5) * self.cell, ((k / NAV) as f32 + 0.5) * self.cell)
    }

    pub fn passable(&self, m: Move, u: f32, v: f32) -> bool {
        self.cost[m as usize][self.cell_of(u, v)] != BLOCKED
    }

    /// The way on from (u, v) to site `site` by `m`: the point to steer for (texels), the site itself once
    /// in its cell, or `None` if there is no way.
    pub fn way(&self, site: usize, m: Move, u: f32, v: f32) -> Option<(f32, f32)> {
        let f = &self.field[site * MOVES + m as usize];
        if f.is_empty() {
            return None;
        }
        let k = self.cell_of(u, v);
        match f[k] {
            NO_WAY => None,
            HERE => Some(if m == Move::Boat { self.centre(k) } else { self.sites[site] }),
            x => {
                // Two cells on, where the second step is clear, for a smoother line.
                let (di, dj) = DIRS[x as usize];
                let next = (k as i32 + dj * NAV as i32 + di) as usize;
                // Only straight on: a turn's second cell may lie across a blocked corner.
                let ahead = if f[next] == x { (next as i32 + dj * NAV as i32 + di) as usize } else { next };
                Some(self.centre(ahead))
            }
        }
    }

    /// The journey cost from site a to site b by m, if there is a way.
    pub fn journey(&self, m: Move, a: usize, b: usize) -> Option<u32> {
        let n = self.sites.len();
        let c = self.travel[m as usize][a * n + b];
        (c != u32::MAX).then_some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square island 2048 texels on a side: land in the middle, sea round it, a wall of rock across
    /// with one gap.
    fn island() -> Terrain {
        let mut t = Terrain::flat(2048.0, 8.0, 2.0, class::GRASS);
        for j in 0..256 {
            for i in 0..256 {
                if !(32..224).contains(&i) || !(32..224).contains(&j) {
                    t.set_class(i, j, class::WATER);
                }
            }
        }
        // A cliff along j = 128 (heights 60 texels from i 32 to 200), leaving i 200..224 open.
        for i in 32..=200 {
            t.set_height(i, 128, 60.0);
        }
        t
    }

    #[test]
    fn units_go_round_the_wall_and_boats_stay_at_sea() {
        let t = island();
        let sites = [(500.0, 400.0), (500.0, 1600.0), (300.0, 300.0)];
        let nav = Nav::build(&t, &sites, &[false, false, true]);
        // From the second site to the first, tracked: follow the way and get there, through the gap.
        let (mut u, mut v) = sites[1];
        let mut went_east = false;
        for _ in 0..2000 {
            let (tu, tv) = nav.way(0, Move::Tracked, u, v).expect("a way");
            let (du, dv) = (tu - u, tv - v);
            let d = (du * du + dv * dv).sqrt();
            if d < 1.0 {
                break;
            }
            u += du / d * d.min(4.0);
            v += dv / d * d.min(4.0);
            assert!(nav.passable(Move::Tracked, u, v), "on blocked ground at {u},{v}");
            went_east |= u > 1600.0;
        }
        assert!((u - 500.0).abs() < 8.0 && (v - 400.0).abs() < 8.0, "ended at {u},{v}");
        assert!(went_east, "went round the wall's end");
        // A journey both ways costs the same.
        assert_eq!(nav.journey(Move::Tracked, 0, 1), nav.journey(Move::Tracked, 1, 0));
        // Boats only to the coastal site, and only on water.
        assert!(nav.way(0, Move::Boat, 100.0, 100.0).is_none());
        let (bu, bv) = nav.way(2, Move::Boat, 100.0, 1000.0).unwrap();
        assert!(t.water(bu, bv));
        assert!(!nav.passable(Move::Tracked, 100.0, 100.0));
    }
}

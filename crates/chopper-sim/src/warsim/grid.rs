//! Who is near whom: the war's entities sorted into 32-texel squares, rebuilt every tick (a counting
//! sort, so the order within a square is the order they were added: deterministic).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// Texels per square, and squares on a side (a 2048-texel map).
pub const SQUARE: f32 = 32.0;
pub const SIDE: usize = 64;

#[derive(Default)]
pub struct Grid {
    /// Start of each square's run in `ids` (`SIDE * SIDE + 1` of them).
    start: Vec<u32>,
    ids: Vec<u16>,
    /// Scratch: each added entity's square.
    square: Vec<u16>,
    added: Vec<u16>,
}

fn square_of(u: f32, v: f32) -> usize {
    let i = ((u / SQUARE).max(0.0) as usize).min(SIDE - 1);
    let j = ((v / SQUARE).max(0.0) as usize).min(SIDE - 1);
    j * SIDE + i
}

impl Grid {
    /// Sorts `entities` (id, u, v) into their squares.
    pub fn rebuild(&mut self, entities: impl Iterator<Item = (u16, f32, f32)>) {
        self.square.clear();
        self.added.clear();
        self.start.clear();
        self.start.resize(SIDE * SIDE + 1, 0);
        for (id, u, v) in entities {
            let s = square_of(u, v);
            self.square.push(s as u16);
            self.added.push(id);
            self.start[s + 1] += 1;
        }
        for k in 0..SIDE * SIDE {
            self.start[k + 1] += self.start[k];
        }
        self.ids.clear();
        self.ids.resize(self.added.len(), 0);
        let mut fill: Vec<u32> = self.start[..SIDE * SIDE].to_vec();
        for (&s, &id) in self.square.iter().zip(&self.added) {
            self.ids[fill[s as usize] as usize] = id;
            fill[s as usize] += 1;
        }
    }

    /// Calls `f` with every id in the squares that a circle of radius `r` round (u, v) touches (a
    /// superset: the caller checks the distance), square by square from the north-west.
    pub fn near(&self, u: f32, v: f32, r: f32, mut f: impl FnMut(u16)) {
        if self.start.is_empty() {
            return;
        }
        let lo = |x: f32| ((x - r) / SQUARE).max(0.0) as usize;
        let hi = |x: f32| (((x + r) / SQUARE).max(0.0) as usize).min(SIDE - 1);
        for j in lo(v)..=hi(v) {
            for i in lo(u)..=hi(u) {
                let k = j * SIDE + i;
                for &id in &self.ids[self.start[k] as usize..self.start[k + 1] as usize] {
                    f(id);
                }
            }
        }
    }

    /// How many entities are in the squares round (u, v) within `r` (a superset, as `near`).
    pub fn count_near(&self, u: f32, v: f32, r: f32) -> usize {
        let mut n = 0;
        self.near(u, v, r, |_| n += 1);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_finds_everyone_within_reach() {
        let pts: Vec<(u16, f32, f32)> = (0..500u16).map(|k| (k, (k as f32 * 97.3) % 2048.0, (k as f32 * 41.7) % 2048.0)).collect();
        let mut g = Grid::default();
        g.rebuild(pts.iter().copied());
        let (u, v, r) = (700.0, 900.0, 150.0);
        let mut found = Vec::new();
        g.near(u, v, r, |id| found.push(id));
        for &(id, pu, pv) in &pts {
            if (pu - u).hypot(pv - v) <= r {
                assert!(found.contains(&id), "{id} missed");
            }
        }
        assert!(found.len() < pts.len() / 4);
    }
}

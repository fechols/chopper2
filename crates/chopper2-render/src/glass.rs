//! Rain on the windscreen: the drops, worked out here a tick at a time; the backend draws each as a small
//! lens over the frame (`chopper2-gpu`'s glass pass, `shaders/drop.glsl`), only where the frame's mark
//! says the pixel is the world outside and not the cockpit.
//!
//! Drops land at random as hard as it rains (harder the faster the helicopter flies into it). Small ones
//! sit where they landed and slowly dry. One that grows heavy enough (another landing on it, or the air
//! pushing) breaks loose and runs: down the glass at the hover, up and outwards from the middle with the
//! air at speed, wandering a little, swallowing the drops in its way and leaving a trail of small ones.
//! Snowflakes land as white specks and melt into drops.
//!
//! Places are the frame's pixels, x right, y down from the top (as the frame's own).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// A drop as the backend draws it: its centre, its radius (pixels), and 0 for water or 1 for a snowflake.
pub type Shown = [f32; 4];

#[derive(Clone, Copy, Debug)]
struct Drop {
    x: f32,
    y: f32,
    r: f32,
    vx: f32,
    vy: f32,
    /// A snowflake still (it melts into a drop).
    flake: bool,
    age: u32,
    /// How far it has run since it last left a drop behind, pixels.
    run: f32,
}

/// The most drops on the glass.
const MOST: usize = 360;
/// Drops landing a tick in the heaviest rain at the hover, and flakes in the heaviest snow.
const RAIN_RATE: f32 = 0.8;
const SNOW_RATE: f32 = 0.35;
/// The pull down the glass on a drop of radius 6 (pixels a tick, each tick), and the air's push on one at
/// a metre a second.
const GRAVITY: f32 = 0.2;
const AIR: f32 = 0.006;
/// A drop breaks loose when the pull on it passes this.
const STICK: f32 = 0.11;
/// The share of its speed a running drop loses a tick.
const DRAG: f32 = 0.08;
/// The largest drop.
const LARGEST: f32 = 11.0;
/// A drop's radius lost a tick to drying.
const DRY: f32 = 0.0015;
/// A snowflake melts after this many ticks.
const MELT: u32 = 80;

/// The height of the frame the glass is worked out on: its drops' sizes, pulls and speeds are in its
/// pixels. Another frame is shown the same drops, scaled by its height (`Glass::new`; the width follows
/// the frame's shape), so they behave alike at every size and stay round.
const REFERENCE_HEIGHT: f32 = 540.0;

pub struct Glass {
    drops: Vec<Drop>,
    rng: u32,
    width: f32,
    height: f32,
    /// From the reference frame's pixels to the shown frame's.
    scale: f32,
    /// Landings owed (the rate's fraction carried from tick to tick).
    owed: [f32; 2],
}

impl Glass {
    /// A dry glass over a frame `width` x `height` pixels.
    pub fn new(width: u32, height: u32) -> Glass {
        let scale = height.max(1) as f32 / REFERENCE_HEIGHT;
        let width = width as f32 / scale;
        Glass { drops: Vec::new(), rng: 0x2F6E_2B1D, width, height: REFERENCE_HEIGHT, scale, owed: [0.0; 2] }
    }

    fn unit(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn len(&self) -> usize {
        self.drops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.drops.is_empty()
    }

    /// Wipes the glass dry.
    pub fn clear(&mut self) {
        self.drops.clear();
    }

    /// A drop lands at (x, y): on a drop already there it joins it, which may set it running.
    fn land(&mut self, x: f32, y: f32, r: f32, flake: bool) {
        if !flake {
            if let Some(d) = self.drops.iter_mut().find(|d| !d.flake && (d.x - x).powi(2) + (d.y - y).powi(2) < (d.r * 0.8).powi(2)) {
                d.r = (d.r * d.r + r * r).sqrt().min(LARGEST);
                return;
            }
        }
        if self.drops.len() < MOST {
            self.drops.push(Drop { x, y, r, vx: 0.0, vy: 0.0, flake, age: 0, run: 0.0 });
        }
    }

    /// A tick: `rain` and `snow` falling (0 to 1), the helicopter flying at `speed` metres a second.
    pub fn step(&mut self, rain: f32, snow: f32, speed: f32) {
        let speed = speed.clamp(0.0, 120.0);
        // Flying into it meets more of it.
        let meets = 1.0 + speed / 40.0;
        self.owed[0] += rain * RAIN_RATE * meets;
        self.owed[1] += snow * SNOW_RATE * meets;
        while self.owed[0] >= 1.0 {
            self.owed[0] -= 1.0;
            let (x, y, u) = (self.unit() * self.width, self.unit() * self.height, self.unit());
            self.land(x, y, 2.2 + 4.0 * u * u, false);
        }
        while self.owed[1] >= 1.0 {
            self.owed[1] -= 1.0;
            let (x, y, u) = (self.unit() * self.width, self.unit() * self.height, self.unit());
            self.land(x, y, 1.6 + 1.6 * u, true);
        }
        // The air flows up the glass and out from a point low in the middle of it.
        let focus = (self.width * 0.5, self.height * 0.72);
        let mut trail = Vec::new();
        for k in 0..self.drops.len() {
            let wander = self.unit() - 0.5;
            let d = &mut self.drops[k];
            d.age += 1;
            if d.flake {
                if d.age > MELT {
                    d.flake = false;
                    d.r *= 0.85;
                }
                continue;
            }
            let (ox, oy) = (d.x - focus.0, d.y - focus.1);
            let far = (ox * ox + oy * oy).sqrt().max(1.0);
            let weight = (d.r / 6.0).powi(2);
            let (fx, fy) = (weight * AIR * speed * ox / far, weight * (GRAVITY + AIR * speed * oy / far));
            let pull = (fx * fx + fy * fy).sqrt();
            let running = d.vx != 0.0 || d.vy != 0.0;
            if running || pull > STICK {
                d.vx += fx - DRAG * d.vx + wander * 0.12 * pull.min(0.5);
                d.vy += fy - DRAG * d.vy;
                let moved = (d.vx * d.vx + d.vy * d.vy).sqrt();
                // (Too light now to keep going: it stops.)
                if pull < STICK * 0.5 && moved < 0.05 {
                    (d.vx, d.vy) = (0.0, 0.0);
                } else {
                    d.x += d.vx;
                    d.y += d.vy;
                    d.run += moved;
                    if d.run > d.r * 1.8 + 3.0 && d.r > 2.4 {
                        d.run = 0.0;
                        trail.push((d.x - d.vx * 2.0, d.y - d.vy * 2.0, (d.r * 0.4).max(1.5)));
                        // (What it leaves behind, it loses.)
                        d.r *= 0.985;
                    }
                }
            } else {
                // Sitting: it dries, sooner in the wind.
                d.r -= DRY * (1.0 + speed / 30.0);
            }
        }
        // A running drop swallows what it runs over. (The drops in order across the glass, so each looks
        // only at those beside it.)
        let mut across: Vec<(f32, usize)> = self.drops.iter().enumerate().map(|(k, d)| (d.x, k)).collect();
        across.sort_by(|a, b| a.0.total_cmp(&b.0));
        for k in 0..self.drops.len() {
            let a = self.drops[k];
            if a.flake || (a.vx == 0.0 && a.vy == 0.0) || a.r <= 0.0 {
                continue;
            }
            let mut r2 = a.r * a.r;
            let reach = a.r * 1.5;
            let first = across.partition_point(|&(x, _)| x < a.x - reach);
            for &(x, j) in &across[first..] {
                if x > a.x + reach {
                    break;
                }
                let b = self.drops[j];
                if j == k || b.r <= 0.0 || b.r > a.r {
                    continue;
                }
                let reach = a.r + b.r * 0.5;
                if (a.x - b.x).powi(2) + (a.y - b.y).powi(2) < reach * reach {
                    r2 += b.r * b.r * if b.flake { 0.5 } else { 1.0 };
                    self.drops[j].r = 0.0;
                }
            }
            self.drops[k].r = r2.sqrt().min(LARGEST);
        }
        for (x, y, r) in trail {
            if self.drops.len() < MOST {
                self.drops.push(Drop { x, y, r, vx: 0.0, vy: 0.0, flake: false, age: 0, run: 0.0 });
            }
        }
        let (w, h) = (self.width, self.height);
        self.drops.retain(|d| d.r >= 1.2 && d.x > -LARGEST && d.x < w + LARGEST && d.y > -LARGEST && d.y < h + LARGEST);
    }

    /// The drops to draw in the frame's pixels, into `out` (cleared first): those big enough there to
    /// show (as `step` keeps them in the reference's pixels).
    pub fn show(&self, out: &mut Vec<Shown>) {
        out.clear();
        let s = self.scale;
        out.extend(
            self.drops.iter().filter(|d| d.r * s >= 1.2).map(|d| [d.x * s, d.y * s, d.r * s, if d.flake { 1.0 } else { 0.0 }]),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(g: &mut Glass, ticks: u32, rain: f32, snow: f32, speed: f32) {
        for _ in 0..ticks {
            g.step(rain, snow, speed);
        }
    }

    #[test]
    fn drops_gather_in_rain_and_dry_after_it() {
        let mut g = Glass::new(960, 540);
        run(&mut g, 600, 0.0, 0.0, 0.0);
        assert!(g.is_empty(), "no rain, no drops");
        run(&mut g, 600, 1.0, 0.0, 0.0);
        let wet = g.len();
        assert!(wet > 60 && wet <= MOST, "{wet}");
        let mut shown = Vec::new();
        g.show(&mut shown);
        assert!(shown.iter().all(|d| d[2] >= 1.2 && d[2] <= LARGEST && d[3] == 0.0));
        assert!(shown.iter().any(|d| d[2] > 5.5), "some have grown");
        run(&mut g, 4 * 60 * 60, 0.0, 0.0, 0.0);
        assert!(g.len() < wet / 10, "four minutes dry: {} of {wet} left", g.len());
    }

    /// The mean of the running drops' velocities.
    fn drift(g: &Glass) -> (f32, f32, usize) {
        let moving: Vec<&Drop> = g.drops.iter().filter(|d| d.vx != 0.0 || d.vy != 0.0).collect();
        let n = moving.len().max(1) as f32;
        (moving.iter().map(|d| d.vx).sum::<f32>() / n, moving.iter().map(|d| d.vy).sum::<f32>() / n, moving.len())
    }

    #[test]
    fn drops_run_down_at_the_hover_and_up_with_the_air_at_speed() {
        let mut g = Glass::new(960, 540);
        run(&mut g, 900, 1.0, 0.0, 0.0);
        let (_, vy, n) = drift(&g);
        assert!(n > 0 && vy > 0.2, "{n} running, {vy} down");
        // At speed: those above the middle of the glass run up it.
        let mut g = Glass::new(960, 540);
        run(&mut g, 900, 1.0, 0.0, 70.0);
        let up: Vec<&Drop> = g.drops.iter().filter(|d| d.y < 200.0 && (d.vx != 0.0 || d.vy != 0.0)).collect();
        assert!(!up.is_empty());
        assert!(up.iter().map(|d| d.vy).sum::<f32>() < 0.0, "the air carries them up");
    }

    #[test]
    fn snowflakes_land_white_and_melt() {
        let mut g = Glass::new(960, 540);
        run(&mut g, 60, 0.0, 1.0, 0.0);
        assert!(g.drops.iter().filter(|d| d.flake).count() > 10);
        run(&mut g, MELT + 2, 0.0, 0.0, 0.0);
        assert!(g.drops.iter().all(|d| !d.flake), "melted");
    }

    #[test]
    fn rain_lands_across_a_wide_glass_in_round_drops() {
        // 32:9 at 540 and at 720 lines: the same drops, as large for the frame's height.
        let (mut g, mut tall) = (Glass::new(1920, 540), Glass::new(2560, 720));
        run(&mut g, 300, 1.0, 0.0, 0.0);
        run(&mut tall, 300, 1.0, 0.0, 0.0);
        let (mut shown, mut scaled) = (Vec::new(), Vec::new());
        g.show(&mut shown);
        tall.show(&mut scaled);
        for (edge, name) in [(0.0, "left"), (1440.0, "right")] {
            assert!(shown.iter().any(|d| d[0] >= edge && d[0] < edge + 480.0), "no drops in the {name} quarter");
        }
        assert!(shown.iter().all(|d| d[0] > -LARGEST && d[0] < 1920.0 + LARGEST));
        assert!(scaled.iter().any(|d| d[0] > 1920.0) && scaled.iter().all(|d| d[0] < 2560.0 + LARGEST * 4.0 / 3.0));
    }

    #[test]
    fn the_same_rain_wets_the_glass_the_same_way() {
        let (mut a, mut b) = (Glass::new(960, 540), Glass::new(960, 540));
        run(&mut a, 500, 0.7, 0.1, 30.0);
        run(&mut b, 500, 0.7, 0.1, 30.0);
        let (mut sa, mut sb) = (Vec::new(), Vec::new());
        a.show(&mut sa);
        b.show(&mut sb);
        assert_eq!(sa, sb);
    }
}

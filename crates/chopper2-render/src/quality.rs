//! Adaptive detail belongs to the renderer. It never changes a world tick or a gameplay range.
use crate::text::menu::FrameRate;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    Minimum,
    Reduced,
    Standard,
    High,
    VeryHigh,
    Maximum,
}

use Detail::*;

#[derive(Clone, Copy, Debug)]
pub struct Quality {
    pub tier: Detail,
    pub split: f32,
    pub near: f32,
    pub scenery: f32,
    pub horizon: f32,
    pub crowns: usize,
    pub foreground: usize,
    pub caster_range: f32,
    pub casters: usize,
    pub wind_range: f32,
    /// How many times as far as its usual distance each thing is drawn (`reach`): 1 unless the frame
    /// has time to spare, and then as much as keeps it within its time.
    pub reach: f32,
}

/// How far the draw distance may grow. Nothing but the frame's time holds it back, short of where a
/// thing cannot be seen at all: past the clear sky's fog, or smaller than a pixel of a 1080-line
/// picture. These are those distances, in metres. The game hands the renderer what is within them; the
/// renderer draws what is within the frame's reach.
pub mod reach {
    /// Where the clear sky's fog ends (`scene::Atmosphere`): buildings, boats, buses, whales, the
    /// scenery and the units are seen to here.
    pub const FOG: f32 = 9000.0;
    /// A person, a bird, a small animal: under a pixel beyond.
    pub const PERSON: f32 = 1800.0;
    /// A fish.
    pub const FISH: f32 = 500.0;
    /// Cattle, cars and other bodies their size.
    pub const BODY: f32 = 4500.0;
    /// A camp's tents and lorries.
    pub const CAMP: f32 = 6000.0;
    /// The most the budget asks for, in times the usual distance: what takes the least detail's trees
    /// (seen to 600 m) to the fog.
    pub const MAX: f32 = 15.0;
    /// Trees are dense (every one drawn, each patch's crowns vertices kept on the GPU) to `DENSE` of
    /// their usual distance, times the reach as far as `TREES`. (Under 1 the forests of the middle
    /// distance are a little thinner; the horizon's trees cost too little to need paying for so.) Beyond that, to the fog, stand the
    /// horizon's: a share of each forest's trees and each mountain's rocks, each a small solid shape
    /// drawn by instancing, so that a far forest keeps its outline whatever the frame can afford.
    pub const DENSE: f32 = 1.0;
    pub const TREES: f32 = 2.0;
    /// The share of the trees beyond the dense ones that stand at the usual reach, and of the rocks,
    /// the largest first. It grows as the reach's square, to all of them at about 2.6 times it: how
    /// dense the horizon is is what spare time buys first. (At three in ten always, the usual detail
    /// was 11 to 14 ms of the Pi 5's GPU over forest, and gave way.)
    pub const SPARSE: f32 = 0.15;
    pub const ROCKS: f32 = 0.20;
    /// From how far off a block of the horizon is drawn as triangles that face the eye, metres.
    pub const FLAT: f32 = 2500.0;
    /// Near scenery models (more faces each), in times their usual distance.
    pub const NEAR: f32 = 2.0;
    /// The frame's work as a share of its time (millionths) under which the reach grows, and over
    /// which it shrinks (`limits`); between the two it stays, and the distance does not hunt.
    ///
    /// At 30 frames a second the work is the render thread's and the GPU's together (the GPU starts
    /// when the thread is done), and the limits are 21 and 24.5 ms of a frame's 33.3: on the Pi 5 no
    /// half-second window lost a frame under 22 ms of it, one in seven did at 24 to 26, one in three
    /// at 26 to 28. At 60 it is the busier of the two, and they are 9.5 and 11.5 ms of 16.7: one
    /// window in a hundred loses a frame at 7 to 9 ms of the GPU, one in seven at 10 to 11.
    pub const GROW: u64 = 630_000;
    pub const SHRINK: u64 = 735_000;
    pub const GROW_60: u64 = 570_000;
    pub const SHRINK_60: u64 = 690_000;
    pub fn limits(sixty: bool) -> (u64, u64) {
        if sixty { (GROW_60, SHRINK_60) } else { (GROW, SHRINK) }
    }
}

impl Default for Quality {
    fn default() -> Self {
        if cfg!(feature = "std") { High } else { Standard }.profile()
    }
}

const LEVELS: [Detail; 6] = [Minimum, Reduced, Standard, High, VeryHigh, Maximum];

impl Detail {
    pub fn profile(self) -> Quality {
        // The last two vertex budgets are for nearby island life and its shadows.
        let (split, near, scenery, horizon, crowns, foreground, caster_range, casters, wind_range) = match self {
            Minimum => (2., 300., 1350., 600., 108, 9100, 125., 3000, 130.),
            Reduced => (3., 550., 1950., 1120., 230, 12300, 150., 3600, 155.),
            Standard => (4., 900., 2500., 1480., 400, 17500, 170., 6300, 260.),
            High => (6., 900., 2500., 1880., 960, 32000, 170., 6300, 260.),
            VeryHigh => (7., 1150., 3200., 2100., 1200, 36000, 205., 8100, 300.),
            Maximum => (8., 1400., 4000., 2400., 1440, 40000, 240., 9900, 340.),
        };
        Quality {
            tier: self,
            split,
            near,
            scenery,
            horizon,
            crowns,
            foreground,
            caster_range,
            casters,
            wind_range,
            reach: 1.0,
        }
    }
}

impl Quality {
    pub fn full(self) -> bool {
        self.tier >= Standard
    }

    /// How much of the ground's texture and of the meshes' materials shows.
    pub fn texture(self) -> crate::weather::Texture {
        crate::weather::Texture { strength: 1.0, meshes: 1.0 }
    }

    fn blend(mut self, to: Self, fraction: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * fraction;
        self.tier = to.tier;
        self.split = mix(self.split, to.split);
        self.near = mix(self.near, to.near);
        self.scenery = mix(self.scenery, to.scenery);
        self.horizon = mix(self.horizon, to.horizon);
        self.crowns = mix(self.crowns as f32, to.crowns as f32) as usize;
        self.foreground = mix(self.foreground as f32, to.foreground as f32) as usize;
        self.caster_range = mix(self.caster_range, to.caster_range);
        self.casters = mix(self.casters as f32, to.casters as f32) as usize;
        self.wind_range = mix(self.wind_range, to.wind_range);
        self
    }
}

// Half a second normally contains 15 or 30 new pictures. Allow room for
// catch-up bursts and delayed GPU results without allocating in the loop.
struct Samples {
    values: [u32; 64],
    count: usize,
}

impl Samples {
    const EMPTY: Self = Self { values: [0; 64], count: 0 };

    fn add(&mut self, us: u64) {
        if let Some(value) = self.values.get_mut(self.count) {
            *value = us.min(u32::MAX as u64) as u32;
            self.count += 1;
        }
    }

    fn take(&mut self) -> (usize, Option<u32>) {
        let n = core::mem::take(&mut self.count);
        // Nearest rank, ceil(0.9 * n), with a zero-based index.
        (n, (n > 0).then(|| *self.values[..n].select_nth_unstable(n - 1 - n / 10).1))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Hold,
    Geometry,
    Missed,
    Cpu,
    Gpu,
    Both,
    Spare,
    /// The draw distance grew, or shrank (before any detail is given up).
    Further,
    Nearer,
    LowerResolution,
    RestoreResolution,
    DisableBicubic,
    RestoreBicubic,
}

/// Values passed to zg_frame in the Zeus renderer.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaler {
    Direct = 0,
    Bicubic = 1,
    Fsr1 = 2,
}

/// Independent active-work measurements for one presentation interval.
#[derive(Debug)]
pub struct Window {
    pub cpu_us: u32,
    pub gpu_us: Option<u32>,
    pub cpu_samples: usize,
    pub gpu_samples: usize,
    pub lost: u64,
    pub decision: Decision,
}

/// One per rendering CPU. Elapsed presentation time detects missed frames.
/// Only active CPU work and completed GPU queries measure the reserve.
pub struct FrameBudget {
    rate: FrameRate,
    fixed: Option<Detail>,
    tier: Detail,
    from: Quality,
    transition_us: u64,
    last: Option<u64>,
    elapsed: u64,
    cpu: Samples,
    gpu: Samples,
    gpu_available: bool,
    interval_fallback: bool,
    // Only the Zeus renderer has a resizable scene and independent HUD.
    full_height: u32,
    compact: bool,
    skip_bicubic: bool,
    gpu_pressure: bool,
    restore_us: u64,
    generation: u64,
    over: bool,
    frames: u64,
    missed: bool,
    good_us: u64,
    probation_us: u64,
    cooldown_us: u64,
    /// The draw distance (`Quality::reach`), the most it may be (1: it never grows) and how long it
    /// is left alone after it shrank.
    reach: f32,
    reach_max: f32,
    reach_hold_us: u64,
    /// A distance that proved too far, and how long it is not tried again.
    reach_limit: f32,
    reach_limit_us: u64,
    /// How many steps up in detail in a row were taken back: each makes the next wait twice as long
    /// (a step that fails costs a few frames).
    failed: u32,
}

impl Default for FrameBudget {
    fn default() -> Self {
        Self::new(FrameRate::Sixty)
    }
}

impl FrameBudget {
    pub fn new(rate: FrameRate) -> Self {
        let tier = if rate == FrameRate::Thirty {
            Maximum
        } else {
            Quality::default().tier
        };
        Self {
            rate,
            fixed: None,
            tier,
            from: tier.profile(),
            transition_us: 0,
            last: None,
            elapsed: 0,
            cpu: Samples::EMPTY,
            gpu: Samples::EMPTY,
            gpu_available: false,
            interval_fallback: false,
            full_height: 0,
            compact: false,
            skip_bicubic: false,
            gpu_pressure: false,
            restore_us: 0,
            generation: 1,
            over: false,
            frames: 0,
            missed: false,
            good_us: 0,
            probation_us: 0,
            cooldown_us: 0,
            reach: 1.0,
            reach_max: 1.0,
            reach_hold_us: 0,
            reach_limit: f32::MAX,
            reach_limit_us: 0,
            failed: 0,
        }
    }

    /// Benchmark a repeatable scene. Keep collecting the same timing windows
    /// and GPU queries, but never change the workload in response to them.
    pub fn with_fixed_detail(mut self, tier: Detail) -> Self {
        self.fixed = Some(tier);
        self.tier = tier;
        self.from = tier.profile();
        self
    }

    pub fn quality(&self) -> Quality {
        let to = self.tier.profile();
        let q = if self.transition_us >= 500_000 || self.from.tier == self.tier {
            to
        } else {
            self.from.blend(to, self.transition_us as f32 / 500_000.)
        };
        Quality { reach: self.reach, ..q }
    }

    /// Lets the draw distance grow to `max` times the usual while the frame has time to spare.
    pub fn with_reach(mut self, max: f32) -> Self {
        self.reach_max = max.max(1.0);
        self
    }

    /// Starts the draw distance at `reach` times the usual, not at 1 (a still to be compared).
    pub fn reaching(mut self, reach: f32) -> Self {
        self.reach = reach.clamp(1.0, self.reach_max);
        self
    }

    /// Enable scaling on Zeus. Start FSR1 at 540 -> 720, the measured
    /// safe size on the Pi. Faster GPUs can earn a larger picture.
    pub fn with_render_height(mut self, height: u32) -> Self {
        self.full_height = height;
        self.compact = self.rate == FrameRate::Thirty && height > 540;
        self
    }

    pub fn render_height(&self) -> u32 {
        if self.fixed.is_some() { self.full_height }
        else if self.compact { 540 }
        else if self.rate == FrameRate::Thirty { self.full_height.min(900) }
        else { self.full_height }
    }

    pub fn scaler(&self) -> Scaler {
        match (self.rate, self.render_height()) {
            (_, 0 | 1080..) => Scaler::Direct,
            _ if self.fixed.is_some() => Scaler::Bicubic,
            (FrameRate::Thirty, _) => Scaler::Fsr1,
            _ if self.skip_bicubic => Scaler::Direct,
            _ => Scaler::Bicubic,
        }
    }

    /// Preserve attained detail across pauses and swapchain recreation.
    pub fn reset(&mut self) {
        self.last = None;
        self.elapsed = 0;
        self.frames = 0;
        self.cpu.count = 0;
        self.gpu.count = 0;
        self.generation += 1;
        self.over = false;
        self.gpu_pressure = false;
        self.restore_us = 0;
        self.good_us = 0;
        self.missed = false;
    }

    pub fn begin(&mut self, rate: FrameRate, paused: bool) -> Quality {
        if rate != self.rate && self.fixed.is_some() {
            self.rate = rate;
            self.reset();
        } else if rate != self.rate {
            *self = Self {
                generation: self.generation + 1,
                gpu_available: self.gpu_available,
                interval_fallback: self.interval_fallback,
                reach_max: self.reach_max,
                reach: self.reach,
                ..Self::new(rate).with_render_height(self.full_height)
            };
            // (Where the distance takes up the spare time, a slower picture rate starts at the usual
            // detail too: the time it gives goes to how far is drawn, and more detail waits for that.)
            if self.reach_max > 1.0 {
                self.tier = Quality::default().tier;
                self.from = self.tier.profile();
            }
        }
        if paused {
            self.reset();
        }
        self.quality()
    }

    /// Tag every GPU submission so a late readback cannot affect a new
    /// rate, a resumed flight or a different detail level. Zero means untimed.
    pub fn gpu_tag(&self) -> u64 {
        self.generation
    }

    /// A busy presentation queue can rule out a detail increase even
    /// when the device has no GPU timer. It cannot supply a GPU sample.
    pub fn hold_detail(&mut self) {
        self.good_us = 0;
    }

    pub fn set_gpu_available(&mut self, available: bool) {
        self.gpu_available = available;
    }

    /// A host without reliable GPU timestamps may still see sustained
    /// missed frames at minimum detail. Keep those separate from GPU time.
    pub fn use_frame_intervals(&mut self, enabled: bool) {
        self.interval_fallback = enabled;
    }

    pub fn gpu_sample(&mut self, tag: u64, us: u64) {
        if tag == self.generation && us != 0 {
            self.gpu.add(us);
        }
    }

    fn change(&mut self, next: Detail) {
        self.from = self.quality();
        self.tier = next;
        self.transition_us = 0;
        self.generation += 1;
        self.over = false;
        self.missed = false;
        self.good_us = 0;
    }

    fn reduce(&mut self, limited: bool) {
        let failed = self.probation_us > 0;
        if self.tier > Minimum {
            self.change(LEVELS[self.tier as usize - 1]);
        } else {
            // Keep late GPU samples valid when the tier is unchanged.
            // Otherwise very slow frames can starve the resolution check.
            self.good_us = 0;
            self.missed = false;
            self.over = false;
        }
        if failed {
            self.failed += 1;
        }
        self.cooldown_us = if failed { 10_000_000 << (self.failed - 1).min(4) } else if limited { 10_000_000 } else { 5_000_000 };
        self.probation_us = 0;
        // Do not interpolate through an oversized scene for half a second.
        if limited {
            self.transition_us = 500_000;
        }
    }

    /// Called once per new picture. The first one after a reset establishes the clock.
    pub fn presented(&mut self, now: u64, active_us: u64, limited: bool) -> Option<Window> {
        let Some(last) = self.last.replace(now) else {
            if limited && self.fixed.is_none() {
                self.reduce(true);
            }
            return None;
        };
        let dt = now.saturating_sub(last);
        if dt > 1_000_000 || now < last {
            self.reset();
            return None;
        }
        self.transition_us = (self.transition_us + dt).min(500_000);
        if self.probation_us > 0 && self.probation_us <= dt {
            // The step up held.
            self.failed = 0;
        }
        self.probation_us = self.probation_us.saturating_sub(dt);
        self.cooldown_us = self.cooldown_us.saturating_sub(dt);
        self.reach_hold_us = self.reach_hold_us.saturating_sub(dt);
        self.reach_limit_us = self.reach_limit_us.saturating_sub(dt);
        if self.reach_limit_us == 0 {
            self.reach_limit = f32::MAX;
        }
        self.frames += 1;
        self.elapsed += dt;
        self.cpu.add(active_us);
        if self.elapsed < 495_000 && !limited {
            return None;
        }
        let fps = self.rate as u64;
        // Round to the nearest deadline so a jittery 59.94 Hz clock stays on target.
        let expected = (self.elapsed * fps + 500_000) / 1_000_000;
        let lost = expected.saturating_sub(self.frames);
        let (cpu_samples, cpu_us) = self.cpu.take();
        let (gpu_samples, gpu_us) = self.gpu.take();
        let cpu_us = cpu_us.expect("the current picture was sampled");
        let cpu = u64::from(cpu_us) * fps;
        let gpu = gpu_us.map(|us| u64::from(us) * fps);
        // A few delayed readbacks are normal. A starved timer must not
        // grant permission to increase detail on the strength of a fast frame.
        let enough = gpu_samples * 4 >= cpu_samples * 3;
        let cpu_over = cpu > 800_000;
        let gpu_over = enough && gpu.is_some_and(|cost| cost > 800_000);
        let over = cpu_over || gpu_over;
        let spare = cpu < 750_000 && (!self.gpu_available || (enough && gpu.is_some_and(|cost| cost < 750_000)));
        // The busier of the CPU and the GPU, and whether the GPU's share is known (or cannot be).
        let sixty = self.rate == FrameRate::Sixty;
        let seen = if enough { gpu.unwrap_or(0) } else { 0 };
        let load = if sixty { cpu.max(seen) } else { cpu + seen };
        let measured = !self.gpu_available || (enough && gpu.is_some());
        let elapsed = self.elapsed;
        self.elapsed = 0;
        self.frames = 0;
        if self.fixed.is_some() {
            return Some(Window {
                cpu_us, gpu_us, cpu_samples, gpu_samples, lost,
                decision: if limited { Decision::Geometry } else { Decision::Hold },
            });
        }
        // (Where the distance takes up the spare time, the frames a step up in detail costs as it is
        // made are not held against it: what it costs from then on is.)
        let (grow, nearer) = reach::limits(sixty);
        // (At 30 a second more detail is earned under the same limit as more distance: the thread
        // and the GPU each within their time is still a frame late when they are so together.)
        let spare = spare && (sixty || self.reach_max <= 1.0 || load < grow);
        let settling = self.reach_max > 1.0 && self.probation_us > 3_500_000;
        let missed = !settling && (lost >= 2 || (lost > 0 && self.missed));
        // Scenery comes down first. Never resize for one late present or
        // a partial geometry window. A single bad interval cannot sustain it.
        let intervals = self.interval_fallback && self.rate == FrameRate::Sixty;
        let pressure = !limited && self.tier == Minimum && (gpu_over || (intervals && lost >= 2));
        let sustained = pressure && self.gpu_pressure;
        let shrink = sustained && self.render_height() > 540;
        let drop_cubic = sustained && !shrink && self.scaler() == Scaler::Bicubic;
        self.gpu_pressure = pressure;
        // Allow for the larger scene AND the 720 -> 1080 output. Restore
        // one step after ten seconds at a projected cost under 75%.
        let projected_height = if self.skip_bicubic { 720 } else { self.full_height.max(810) };
        let projection = (750_000 * 540 * 540_u64).div_ceil(u64::from(projected_height).pow(2));
        let recover = (self.compact || self.skip_bicubic) && !limited && lost == 0 && spare
            && if intervals && !self.gpu_available {
                cpu < 500_000
            } else {
                enough && gpu.is_some_and(|cost| cost < projection)
            };
        self.restore_us = if recover { self.restore_us + elapsed } else { 0 };
        let mut decision = Decision::Hold;
        if shrink || drop_cubic || self.restore_us >= 10_000_000 {
            decision = if drop_cubic || self.skip_bicubic {
                self.skip_bicubic = drop_cubic;
                if drop_cubic { Decision::DisableBicubic } else { Decision::RestoreBicubic }
            } else {
                self.compact = shrink;
                if shrink { Decision::LowerResolution } else { Decision::RestoreResolution }
            };
            self.reset();
            self.cooldown_us = 5_000_000;
            self.probation_us = 0;
        } else if self.reach > 1.0 && self.probation_us == 0 && (limited || missed || load > nearer) {
            // The distance comes in before any detail is given up: at once, and by more the further
            // over the frame is. (In a new tier's probation, that tier is what is judged.)
            let cut = if limited || missed { 0.7 } else { (0.96 - (load - nearer) as f32 * 1.5e-6).max(0.75) };
            // (What it was is not tried again for a while: the same view costs the same.)
            self.reach_limit = self.reach * 0.94;
            self.reach_limit_us = 20_000_000;
            self.reach = (self.reach * cut).max(1.0);
            self.reach_hold_us = 2_000_000;
            self.missed = false;
            self.over = false;
            self.good_us = 0;
            decision = Decision::Nearer;
        } else if limited || missed || (over && self.over) {
            decision = if limited { Decision::Geometry }
                else if missed { Decision::Missed }
                else if cpu_over && gpu_over { Decision::Both }
                else if cpu_over { Decision::Cpu }
                else { Decision::Gpu };
            self.reduce(limited);
        } else {
            self.missed = lost > 0;
            self.over = over;
            self.good_us = if lost == 0 && spare {
                self.good_us.saturating_add(elapsed)
            } else {
                0
            };
            // (More than the usual detail waits until the distance is all it can be.)
            let far_enough = self.tier < Quality::default().tier || self.reach >= self.reach_max;
            if self.good_us >= 5_000_000 && self.cooldown_us == 0 && self.tier != Maximum && !recover && far_enough {
                decision = Decision::Spare;
                self.change(LEVELS[self.tier as usize + 1]);
                self.probation_us = 5_000_000;
            } else if lost == 0
                && measured
                && load < grow
                && self.reach < self.reach_max.min(self.reach_limit)
                && self.reach_hold_us == 0
                && self.probation_us == 0
                && self.tier >= Quality::default().tier
            {
                // The distance goes out a little each window, and by less the nearer the frame is to
                // its time. Detail comes first: nothing near is coarser for what is far.
                let step = ((grow - load) as f32 * 0.5e-6).min(0.04);
                self.reach = (self.reach * (1.0 + step)).min(self.reach_max.min(self.reach_limit));
                decision = Decision::Further;
            }
        }
        Some(Window { cpu_us, gpu_us, cpu_samples, gpu_samples, lost, decision })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_detail_measures_pressure_without_changing_the_scene() {
        for tier in [Standard, Reduced] {
            let mut b = FrameBudget::default().with_render_height(720).with_fixed_detail(tier);
            b.use_frame_intervals(true);
            b.set_gpu_available(true);
            for rate in [FrameRate::Sixty, FrameRate::Thirty, FrameRate::Sixty] {
                b.begin(rate, true);
                b.begin(rate, false);
                b.presented(0, 0, true);
                let report = b.presented(40_000, 25_000, true).unwrap();
                assert_eq!(report.decision, Decision::Geometry);
                for cost in [35_000, 1_000] {
                    for _ in 0..25 {
                        let w = window(&mut b, cost, Some(cost));
                        assert_eq!(w.decision, Decision::Hold);
                        assert!(w.cpu_samples > 0 && w.gpu_samples > 0);
                        assert_eq!(b.quality().tier, tier);
                        assert_eq!(b.render_height(), 720);
                        assert_eq!(b.scaler(), Scaler::Bicubic);
                    }
                }
            }
        }
    }

    /// A step up in detail that is taken back makes the next one wait twice as long, until one holds.
    #[test]
    fn steps_up_that_fail_are_tried_less_often() {
        let mut b = FrameBudget::new(FrameRate::Sixty);
        let tier = b.tier;
        let mut waits = Vec::new();
        for _ in 0..3 {
            // Spare time until the step up is taken, then too much work at once.
            while b.tier == tier {
                run(&mut b, 16_667, 6_000, 30);
            }
            run(&mut b, 16_667, 15_500, 90);
            assert_eq!(b.tier, tier);
            waits.push(b.cooldown_us / 1_000_000);
        }
        assert!(waits[0] >= 9 && waits[1] >= 2 * waits[0] - 1 && waits[2] >= 2 * waits[1] - 1, "{waits:?}");
        // One that holds through its probation starts the count again.
        while b.tier == tier {
            run(&mut b, 16_667, 6_000, 30);
        }
        run(&mut b, 16_667, 6_000, 330);
        assert_eq!(b.failed, 0);
    }

    /// The draw distance grows while the frame is under 57% of its time (9.5 ms of 16.7), stops between
    /// that and 69% (11.5 ms), and comes in over it, before any detail is given up.
    #[test]
    fn the_draw_distance_takes_what_time_is_spare_and_gives_it_back_first() {
        let mut b = FrameBudget::new(FrameRate::Sixty).with_reach(reach::MAX);
        let tier = b.tier;
        assert_eq!(b.quality().reach, 1.0);
        // 8 ms of work: it grows a window at a time (no tier is earned in 4 seconds).
        run(&mut b, 16_667, 8_000, 240);
        let grown = b.quality().reach;
        assert!(grown > 1.3 && grown < reach::MAX, "{grown}");
        assert_eq!(FrameBudget::new(FrameRate::Sixty).with_reach(reach::MAX).reaching(2.5).quality().reach, 2.5);
        // 10 to 11.2 ms: within its time, and no further out.
        run(&mut b, 16_667, 10_000, 30);
        run(&mut b, 16_667, 11_200, 90);
        assert_eq!(b.quality().reach, grown);
        // 12.5 ms: over 11.5. It comes in, and the detail stays.
        run(&mut b, 16_667, 12_500, 60);
        let cut = b.quality().reach;
        assert!(cut < grown && cut >= 1.0);
        assert_eq!(b.tier, tier);
        // Still over with nothing left to bring in: now detail goes.
        run(&mut b, 16_667, 16_000, 600);
        assert_eq!(b.quality().reach, 1.0);
        assert!(b.tier < tier);
        // Spare time under less than the usual detail earns the detail back first, and what was too
        // far is not tried again at once.
        run(&mut b, 16_667, 3_000, 240);
        assert_eq!(b.quality().reach, 1.0);
        // Long spare time: it reaches its most, and never passes it.
        run(&mut b, 16_667, 3_000, 12_000);
        assert!(b.tier >= tier);
        assert_eq!(b.quality().reach, reach::MAX);
        // A budget not given a reach keeps to the usual distance.
        let mut plain = FrameBudget::new(FrameRate::Sixty);
        run(&mut plain, 16_667, 3_000, 600);
        assert_eq!(plain.quality().reach, 1.0);
    }

    fn run(b: &mut FrameBudget, dt: u64, work: u64, count: u32) {
        let mut now = b.last.unwrap_or(0);
        if b.last.is_none() {
            b.presented(now, 0, false);
        }
        for _ in 0..count {
            now += dt;
            b.presented(now, work, false);
        }
    }

    #[test]
    fn intentional_repeats_and_pause_are_free() {
        let mut b = FrameBudget::default();
        assert_eq!(b.begin(FrameRate::Thirty, false).tier, Maximum);
        run(&mut b, 33_333, 26_000, 90);
        assert_eq!(b.tier, Maximum);
        b.begin(FrameRate::Thirty, true);
        b.presented(10_000_000, 0, false);
        assert_eq!(b.tier, Maximum);
        assert_eq!(b.begin(FrameRate::Sixty, false).tier, Quality::default().tier);
        assert!(b.last.is_none());
    }

    #[test]
    fn drops_in_stages_and_recovers_only_with_spare_time() {
        let mut b = FrameBudget::new(FrameRate::Thirty);
        run(&mut b, 50_000, 40_000, 10);
        assert_eq!(b.tier, VeryHigh);
        assert_eq!(b.quality().scenery, 4000.);
        run(&mut b, 33_334, 26_000, 180);
        assert_eq!(b.tier, VeryHigh);
        assert_eq!(b.quality().scenery, 3200.);
        run(&mut b, 33_334, 20_000, 150);
        assert_eq!(b.tier, Maximum);
        run(&mut b, 50_000, 40_000, 10);
        run(&mut b, 33_334, 20_000, 210);
        assert_eq!(b.tier, VeryHigh);
        run(&mut b, 33_334, 20_000, 90);
        assert_eq!(b.tier, Maximum);
    }

    #[test]
    fn busy_queue_defers_promotions_without_lowering_detail() {
        let mut b = FrameBudget::default();
        let tier = b.tier;
        for _ in 0..16 {
            b.hold_detail();
            window(&mut b, 8_000, None);
        }
        assert_eq!(b.tier, tier);
        run(&mut b, 16_667, 8_000, 360);
        assert!(b.tier > tier);
    }

    #[test]
    fn sixty_has_the_same_ceiling_and_a_full_list_reduces_it_immediately() {
        let mut b = FrameBudget::default();
        run(&mut b, 16_667, 9_000, 1_200);
        assert_eq!(b.quality().tier, Maximum);
        assert_eq!(b.quality().horizon, FrameBudget::new(FrameRate::Thirty).quality().horizon);
        b.reset();
        b.presented(0, 9_000, true);
        assert_eq!(b.quality().scenery, VeryHigh.profile().scenery);
    }

    #[test]
    fn p90_uses_nearest_rank_without_averaging_away_spikes() {
        let mut samples = Samples::EMPTY;
        assert_eq!(samples.take(), (0, None));
        for n in [15, 30] {
            for spikes in [n / 10, n / 10 + 1] {
                for i in 0..n {
                    samples.add(if i < spikes { 15_000 } else { 9_000 });
                }
                assert_eq!(samples.take(), (n, Some(if spikes > n / 10 { 15_000 } else { 9_000 })));
            }
        }
    }

    // Feed one half-second of timely pictures, with an independent stream
    // of completed GPU samples (which can be absent or late).
    fn window(b: &mut FrameBudget, cpu: u64, gpu: Option<u64>) -> Window {
        let dt = (1_000_000_u64).div_ceil(b.rate as u64);
        if b.last.is_none() {
            b.presented(0, 0, false);
        }
        loop {
            if let Some(us) = gpu {
                b.gpu_sample(b.gpu_tag(), us);
            }
            if let Some(w) = b.presented(b.last.unwrap() + dt, cpu, false) {
                return w;
            }
        }
    }

    #[test]
    fn reserve_is_enforced_even_when_every_picture_meets_its_deadline() {
        for rate in [FrameRate::Sixty, FrameRate::Thirty] {
            let limit = 800_000 / rate as u64;
            for (cpu, gpu, reason) in [
                (limit, limit + 1, Decision::Gpu),
                (limit + 1, limit, Decision::Cpu),
                (limit + 1, limit + 1, Decision::Both),
            ] {
                let mut b = FrameBudget::new(rate);
                b.set_gpu_available(true);
                let tier = b.tier;
                for _ in 0..2 {
                    assert_eq!(window(&mut b, limit, Some(limit)).decision, Decision::Hold);
                }
                assert_eq!(window(&mut b, cpu, Some(gpu)).decision, Decision::Hold);
                assert_eq!(b.tier, tier);
                let w = window(&mut b, cpu, Some(gpu));
                assert_eq!(w.lost, 0);
                assert_eq!(w.decision, reason);
                assert_eq!(b.tier, LEVELS[tier as usize - 1]);
            }
        }
    }

    #[test]
    fn missing_data_and_overlapping_work_do_not_fake_headroom() {
        let mut b = FrameBudget::default();
        let tier = b.tier;
        b.set_gpu_available(true);
        for _ in 0..12 {
            b.gpu_sample(b.gpu_tag(), 8_000);
            b.gpu_sample(b.gpu_tag(), 0);
            let w = window(&mut b, 10_000, None);
            assert_eq!(w.gpu_samples, 1);
            assert_eq!(w.decision, Decision::Hold);
        }
        for _ in 0..12 {
            assert_eq!(window(&mut b, 10_000, Some(12_500)).decision, Decision::Hold);
            assert_eq!(window(&mut b, 12_500, Some(10_000)).decision, Decision::Hold);
        }
        for _ in 0..9 {
            assert_eq!(window(&mut b, 12_499, Some(12_499)).decision, Decision::Hold);
        }
        assert_eq!(b.tier, tier);
        assert_eq!(window(&mut b, 12_499, Some(12_499)).decision, Decision::Spare);
    }

    #[test]
    fn resets_and_tier_changes_reject_old_queries_and_clear_pressure() {
        let mut b = FrameBudget::default();
        b.set_gpu_available(true);
        let before = b.gpu_tag();
        window(&mut b, 8_000, Some(14_000));
        b.begin(FrameRate::Sixty, true);
        b.gpu_sample(before, 100_000);
        assert_eq!(window(&mut b, 8_000, Some(14_000)).decision, Decision::Hold);
        let resumed = b.gpu_tag();
        assert_eq!(window(&mut b, 8_000, Some(14_000)).decision, Decision::Gpu);
        b.gpu_sample(resumed, 100_000);
        assert_eq!(window(&mut b, 8_000, None).gpu_us, None);
        let reduced = b.gpu_tag();
        b.begin(FrameRate::Thirty, false);
        for tag in [before, resumed, reduced] {
            b.gpu_sample(tag, 100_000);
        }
        assert_eq!(window(&mut b, 10_000, None).gpu_samples, 0);
        assert_eq!(b.tier, Maximum);
    }

    #[test]
    fn isolated_miss_is_tolerated_but_repeated_misses_reduce_detail() {
        let mut b = FrameBudget::default();
        let initial = b.tier;
        run(&mut b, 17_242, 12_000, 29);
        assert_eq!(b.tier, initial);
        run(&mut b, 17_242, 12_000, 29);
        assert!(b.tier < initial);
        run(&mut b, 33_333, 30_000, 150);
        assert_eq!(b.tier, Minimum);
        run(&mut b, 16_667, 10_000, 300);
        assert_eq!(b.tier, Reduced);
    }

    #[test]
    fn interval_fallback_needs_sustained_misses_and_recovers_in_stages() {
        let mut b = FrameBudget::default().with_render_height(720);
        b.use_frame_intervals(true);
        while b.tier > Minimum {
            run(&mut b, 25_000, 9_000, 20);
        }
        run(&mut b, 25_000, 9_000, 20);
        assert_eq!(b.render_height(), 720);
        run(&mut b, 25_000, 9_000, 20);
        assert_eq!(b.render_height(), 540);
        assert_eq!(b.scaler(), Scaler::Bicubic);
        run(&mut b, 25_000, 9_000, 40);
        assert_eq!(b.scaler(), Scaler::Direct);
        for _ in 0..20 {
            window(&mut b, 6_000, None);
        }
        assert_eq!(b.scaler(), Scaler::Bicubic);
        for _ in 0..20 {
            window(&mut b, 6_000, None);
        }
        assert_eq!(b.render_height(), 720);
        b.begin(FrameRate::Thirty, false);
        assert!(b.interval_fallback);
        assert_eq!(b.render_height(), 540);
    }

    #[test]
    fn resize_requires_gpu_pressure_at_the_floor_and_sustained_recovery() {
        let mut b = FrameBudget::default().with_render_height(720);
        b.set_gpu_available(true);
        while b.tier > Minimum {
            window(&mut b, 7_000, Some(18_000));
        }
        for _ in 0..4 {
            window(&mut b, 16_000, None);
        }
        window(&mut b, 7_000, Some(18_000));
        window(&mut b, 7_000, Some(12_000));
        window(&mut b, 7_000, Some(18_000));
        assert_eq!(b.render_height(), 720);
        let tag = b.gpu_tag();
        assert_eq!(window(&mut b, 7_000, Some(18_000)).decision, Decision::LowerResolution);
        assert_eq!(b.render_height(), 540);
        assert_ne!(tag, b.gpu_tag());
        for _ in 0..19 {
            window(&mut b, 7_000, Some(5_000));
        }
        assert_eq!(b.render_height(), 540);
        assert_eq!(window(&mut b, 7_000, Some(5_000)).decision, Decision::RestoreResolution);
        assert_eq!(b.render_height(), 720);
        for _ in 0..2 {
            window(&mut b, 7_000, Some(17_000));
        }
        assert_eq!(b.render_height(), 540);
        b.begin(FrameRate::Thirty, false);
        assert_eq!(b.render_height(), 540);
        assert_eq!(b.scaler(), Scaler::Fsr1);
    }

    #[test]
    fn scaler_tracks_rate_and_measured_gpu_headroom() {
        let mut b = FrameBudget::default().with_render_height(720);
        b.set_gpu_available(true);
        assert_eq!(b.scaler(), Scaler::Bicubic);
        while b.render_height() > 540 {
            window(&mut b, 7_000, Some(18_000));
        }
        assert_eq!(b.scaler(), Scaler::Bicubic);
        let tag = b.gpu_tag();
        window(&mut b, 7_000, Some(15_000));
        assert_eq!(window(&mut b, 7_000, Some(15_000)).decision, Decision::DisableBicubic);
        assert_ne!(b.gpu_tag(), tag);
        assert_eq!(b.scaler(), Scaler::Direct);
        for _ in 0..19 {
            window(&mut b, 7_000, Some(6_000));
        }
        assert_eq!(window(&mut b, 7_000, Some(6_000)).decision, Decision::RestoreBicubic);
        b.begin(FrameRate::Thirty, false);
        for _ in 0..25 {
            window(&mut b, 12_000, Some(24_000));
        }
        assert_eq!((b.render_height(), b.scaler()), (540, Scaler::Fsr1));
        for _ in 0..20 {
            window(&mut b, 12_000, Some(8_000));
        }
        assert_eq!((b.render_height(), b.scaler()), (720, Scaler::Fsr1));
        b.begin(FrameRate::Sixty, false);
        assert_eq!((b.render_height(), b.scaler()), (720, Scaler::Bicubic));
        assert_eq!(FrameBudget::new(FrameRate::Thirty).scaler(), Scaler::Direct);
        assert_eq!(FrameBudget::default().with_render_height(1080).scaler(), Scaler::Direct);
    }
}

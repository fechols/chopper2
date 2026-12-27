//! Where a picture's time goes, for a profile build: the drawing thread
//! laps a clock at the scene's parts. Nothing is counted until `start`
//! has been given a clock, so other builds pay one load a lap.
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

pub const PARTS: [&str; 14] = [
    "picture", "setup", "nature", "vegetation", "shadows", "cockpit", "terrain", "objects", "living", "trails",
    "effects", "clouds", "precip", "hud",
];
static CLOCK: AtomicUsize = AtomicUsize::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);
static US: [AtomicU64; PARTS.len()] = [const { AtomicU64::new(0) }; PARTS.len()];

fn now() -> Option<u64> {
    let clock = CLOCK.load(Relaxed);
    // SAFETY: zero, or the function `start` was given.
    (clock != 0).then(|| unsafe { core::mem::transmute::<usize, fn() -> u64>(clock)() })
}
/// A picture begins: time is counted from here, by `clock` (microseconds).
pub fn start(clock: fn() -> u64) {
    CLOCK.store(clock as usize, Relaxed);
    LAST.store(clock(), Relaxed);
}
/// The time since the lap before went on `part`.
pub fn lap(part: usize) {
    if let Some(now) = now() {
        US[part].fetch_add(now - LAST.swap(now, Relaxed), Relaxed);
    }
}
/// What each part took since the last asking.
pub fn take() -> [u64; PARTS.len()] {
    US.each_ref().map(|us| us.swap(0, Relaxed))
}

//! Chopper 2 on Zeus 2. One WASM instance per Turbo rank.
extern crate alloc;

/// The C library's heap, which the C half of the cartridge shares.
struct Heap;
unsafe extern "C" {
    fn aligned_alloc(align: usize, size: usize) -> *mut u8;
    fn free(p: *mut u8);
}
unsafe impl std::alloc::GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        unsafe { aligned_alloc(l.align().max(16), l.size().next_multiple_of(l.align().max(16))) }
    }
    unsafe fn dealloc(&self, p: *mut u8, _: std::alloc::Layout) {
        unsafe { free(p) }
    }
}
#[global_allocator]
static HEAP: Heap = Heap;
use std::fmt::Write;

mod aircraft;
mod baked;
mod frame;
mod island;
mod messages;
mod physics;
mod play;
mod road;
mod solver;
mod sound;
mod world_file;
pub use sues_rapier::abi as rapier2d;
pub use sues_rapier::abi as rapier3d;

unsafe extern "C" {
    fn log_line(ptr: *const u8, n: usize);
    fn micros() -> f64;
    fn role() -> u32;
    fn roles() -> u32;
    fn quit(code: i32) -> !;
    fn loading(part: f32);
}

/// Tell the console's loading bar how far start-up is. The flight rank's
/// steps are the longest path to the first picture. Each has the share
/// of that time it took on a Raspberry Pi 5.
pub fn loaded(step: &str) {
    let part = match step {
        "island" => 0.26,
        "heights" => 0.39,
        "sun" => 0.40,
        "flight ground" => 0.57,
        "navigation" => 0.58,
        "models and scenery" => 0.64,
        "ready" => 0.67,
        "preflight" => 0.87,
        _ => return,
    };
    if cpu_id() == 0 {
        // SAFETY: the host takes a number.
        unsafe { loading(part) }
    }
}

/// Where the drawing CPU's time goes, in microseconds, for a profile build:
/// receiving the view, making the list, turning it into the frame's draws,
/// encoding it for the GPU, waiting for a picture and to present, and the rest.
pub static STAGE_US: [core::sync::atomic::AtomicU64; 6] = [const { core::sync::atomic::AtomicU64::new(0) }; 6];
pub fn stage(i: usize, from: u64) -> u64 {
    let now = time_us();
    if option_env!("CHOPPER_PROFILE").is_some() {
        STAGE_US[i].fetch_add(now - from, core::sync::atomic::Ordering::Relaxed);
    }
    now
}

pub struct Console;
impl Write for Console {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        unsafe { log_line(s.as_ptr(), s.len()) };
        Ok(())
    }
}
#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => {{
        use std::fmt::Write as _;
        let _ = writeln!($crate::Console, $($arg)*);
    }};
}
fn light_island(field: &mut chopper_world::Heightfield, _: chopper_world::math::Vec3) {
    field.apply_shadow_mask(include_bytes!(concat!(env!("OUT_DIR"), "/shadows.bin")));
}
pub fn time_us() -> u64 {
    unsafe { micros() as u64 }
}
pub fn cpu_id() -> u32 {
    unsafe { role() }
}
#[unsafe(no_mangle)]
pub extern "C" fn languages() -> *mut u8 {
    static mut LANG: [u8; 128] = [0; 128];
    (&raw mut LANG).cast()
}
pub fn cpu_count() -> u32 {
    unsafe { roles() }
}
pub fn power_off(code: i32) -> ! {
    unsafe { quit(code) }
}
pub fn sleep_ms(ms: u32) {
    unsafe extern "C" { fn render_delay(ms: u32); }
    unsafe { render_delay(ms) }
}
pub fn gpu_addr<T>(p: *const T) -> u32 {
    p as u32
}
#[unsafe(no_mangle)]
pub extern "C" fn start(last_provoking_vertex: bool) {
    std::panic::set_hook(Box::new(|e| {
        let _ = writeln!(Console, "Worker {}: {e}", cpu_id());
    }));
    if option_env!("CHOPPER_SCENARIO") == Some("audio") {
        assert_eq!(cpu_count(), 1, "run the audio check with --ranks 1");
        sound::check_library();
        power_off(0);
    } else if cpu_id() == 1 {
        play::display::init(last_provoking_vertex)
    } else {
        play::run(&mut Console);
    }
}

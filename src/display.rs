//! Render at most one snapshot per Zeus 2 animation callback.
use super::*;
use std::cell::RefCell;
struct Display {
    world: World,
    gpu: Gpu,
    frames: Rx,
    life: Rx,
    feedback: Tx,
    snapshot: Option<Snapshot>,
    pending: Option<Snapshot>,
    draw_us: u64,
}
thread_local! {static SCREEN: RefCell<Option<Display>> = const { RefCell::new(None) };}
pub fn init(last_provoking_vertex: bool) {
    let (world, _) = crate::baked::load(&crate::time_us, &mut crate::Console);
    let renderer = Renderer::new(
        &world,
        Setup {
            size: crate::frame::logical_size(),
            ..Setup::default()
        },
    );
    let mut gpu = Gpu::new(renderer);
    gpu.budget.use_frame_intervals(true);
    gpu.list.last_provoking_vertex = last_provoking_vertex;
    let screen = Display {
        world,
        gpu,
        frames: Rx::new(0, FRAME, VIEW),
        life: Rx::new(if crate::cpu_count() > 3 { 3 } else { 0 }, DISTRICT, VIEW),
        feedback: Tx::new(0, DISPLAY, 64),
        snapshot: None,
        pending: None,
        draw_us: 0,
    };
    SCREEN.with(|s| *s.borrow_mut() = Some(screen));
    Tx::new(0, READY, 8).send(&true);
    // Hold the first turn until flight has finished preflight.
    Rx::acknowledge(0);
}

#[unsafe(no_mangle)]
pub extern "C" fn draw(queue_busy: bool) -> u32 {
    let entered = crate::time_us();
    SCREEN.with(|s| {
        let mut state = s.borrow_mut();
        let d = state.as_mut().unwrap();
        if let Some(snapshot) = d.life.poll() {
            d.pending = Some(snapshot);
        }
        let Some(view) = d.frames.poll::<Option<Flight>>() else {
            return 0;
        };
        let Some(view) = view else {
            Tx::new(0, READY, 8).send(&true);
            return 0;
        };
        if d.snapshot.as_ref().is_some_and(|s| s.epoch != view.epoch) {
            d.snapshot = None;
        }
        if d.pending
            .as_ref()
            .is_some_and(|s| s.epoch == view.epoch && s.tick <= view.tick)
        {
            d.snapshot = d.pending.take();
        }
        if queue_busy && view.fps == 60 {
            d.gpu.budget.hold_detail();
        }
        if option_env!("CHOPPER_SCENARIO") == Some("delay") {
            crate::sleep_ms(40);
        } else if let Some(ms) = option_env!("CHOPPER_RENDER_DELAY_MS") {
            crate::sleep_ms(ms.parse().unwrap());
        }
        let profile = option_env!("CHOPPER_PROFILE").is_some();
        let start = if profile { crate::stage(0, entered) } else { 0 };
        d.gpu.draw(&d.world, view, d.snapshot.as_ref());
        if profile {
            d.draw_us += crate::time_us() - start;
            if d.gpu.screen.frames.is_multiple_of(300) {
                crate::println!("renderer 1: {} us/picture", d.draw_us / 300);
                let us = crate::STAGE_US.each_ref().map(|s| s.swap(0, core::sync::atomic::Ordering::Relaxed) / 300);
                crate::println!("stages: receive {} list {} draws {} encode {} wait {} rest {} us/picture", us[0], us[1], us[2], us[3], us[4], us[5]);
                let parts = chopper2_render::probe::take();
                let mut line = String::new();
                for (name, us) in chopper2_render::probe::PARTS.iter().zip(parts) {
                    use core::fmt::Write as _;
                    let _ = write!(line, " {name} {}", us / 300);
                }
                crate::println!("list:{line} us/picture");
                d.draw_us = 0;
            }
        }
        d.feedback
            .offer(&(d.gpu.screen.frames, d.gpu.renderer.precip_speed()));
        d.gpu.screen.frames
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn minimum_detail() -> bool {
    SCREEN.with(|s| {
        s.borrow().as_ref().unwrap().gpu.budget.quality().tier
            == chopper2_render::quality::Detail::Minimum
    })
}

// One rank owns both the game and the surface. Advance until the SDK
// reports that this turn's input history has been drained.
type LocalFlight = Box<dyn FnMut(&mut dyn Write) -> bool>;
thread_local! { static LOCAL: RefCell<Option<LocalFlight>> = const { RefCell::new(None) }; }

pub(super) fn install(flight: LocalFlight) {
    LOCAL.with(|slot| *slot.borrow_mut() = Some(flight));
}

#[unsafe(no_mangle)]
pub extern "C" fn single_frame() {
    LOCAL.with(|slot| {
        let mut state = slot.borrow_mut();
        let tick = state.as_mut().unwrap();
        while tick(&mut crate::Console) {}
    });
}

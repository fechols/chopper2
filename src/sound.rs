//! Zeus 2 mixer. The same command stream drives local and remote audio.
use crate::messages::*;
use chopper::speech::Playback;
use chopper_audio::score::{Mood, Score};
use chopper_audio::{Frame, Mixer, SamplingMethod, TICK};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
enum Command {
    Play(Frame, Mood),
    Say(Playback),
    StopSpeech,
    Pause(bool),
    Restart,
}

unsafe extern "C" {
    fn pcm(samples: *const [i16; 2], frames: usize) -> u32;
    fn pause_audio(hold: bool);
    fn voice(ptr: *const u8, size: usize, onboard: bool);
    fn radio_squelch();
    fn stop_speech();
    fn music_tick(take: u32, fade: bool) -> bool;
    fn check_music();
    fn finish_voice_checks();
    fn check_voice(name: *const std::ffi::c_char);
}

pub fn check_library() {
    let clips = chopper::speech::all();
    for (tone, part) in &clips {
        let name = std::ffi::CString::new(chopper::speech::file(*tone, part)).unwrap();
        unsafe { check_voice(name.as_ptr()) };
    }
    unsafe { finish_voice_checks() };
    crate::println!("radio: verified {} clips", clips.len());
    unsafe { check_music() };
}

struct Local {
    mixer: Mixer,
    score: Score,
    block: [[i16; 2]; TICK],
    total: u64,
    ticks: u64,
    lost: u32,
}
impl Local {
    fn new() -> Self {
        Self { mixer: Mixer::with_method(SamplingMethod::Fast), score: Score::new(crate::time_us() as u32),
            block: [[0; 2]; TICK], total: 0, ticks: 0, lost: 0 }
    }
    fn apply(&mut self, command: Command) -> bool {
        match command {
            Command::Play(f, mood) => {
                let start = crate::time_us();
                self.mixer.push(f);
                self.mixer.render_tick(&mut self.block);
                self.total += crate::time_us() - start;
                self.ticks += 1;
                self.lost = unsafe { pcm(self.block.as_ptr(), TICK) };
                self.score.tick(mood, |take, fade| unsafe { music_tick(take, fade) });
                self.ticks.is_multiple_of(60)
            }
            Command::Pause(p) => {
                unsafe { pause_audio(p) };
                false
            }
            Command::Say(line) => {
                // The host copies the clip list before returning.
                unsafe {
                    match line {
                        Playback::Radio(s) => voice(s.as_ptr(), s.len(), false),
                        Playback::Onboard(s) => voice(s.as_ptr(), s.len(), true),
                        Playback::Squelch => radio_squelch(),
                    }
                }
                false
            }
            Command::StopSpeech => {
                unsafe { stop_speech() };
                false
            }
            Command::Restart => {
                unsafe { stop_speech() };
                self.score.restart();
                false
            }
        }
    }
    fn period(&self) -> (u64, u32) {
        (self.total / self.ticks.max(1), self.lost)
    }
}

pub fn worker() {
    let mut rx = Rx::new(0, MIX, LOCAL);
    let mut meter = Tx::new(0, METER, 64);
    let mut local = Local::new();
    Tx::new(0, READY, 8).send(&true);
    loop {
        let cmd = rx.wait();
        if local.apply(cmd) { meter.offer(&local.period()); }
    }
}

pub struct Sound {
    remote: Option<(Tx, Rx)>,
    local: Option<Box<Local>>,
    period: (u64, u32),
}
impl Sound {
    pub fn new() -> Self {
        let remote = (crate::cpu_count() > 2).then(|| {
            Rx::acknowledge(2);
            (Tx::new(2, MIX, LOCAL), Rx::new(2, METER, 64))
        });
        let local = remote.is_none().then(|| Box::new(Local::new()));
        Self { remote, local, period: (0, 0) }
    }
    pub fn pump(&mut self) {
        if let Some((_, rx)) = &mut self.remote {
            if let Some(v) = rx.poll() { self.period = v; }
        }
    }
    pub fn period(&self) -> (u64, u32) {
        self.period
    }
    fn submit(&mut self, cmd: Command) {
        if let Some((tx, _)) = &mut self.remote {
            tx.send(&cmd);
        } else if let Some(local) = &mut self.local {
            if local.apply(cmd) { self.period = local.period(); }
        }
    }
    pub fn pause(&mut self, p: bool) {
        self.submit(Command::Pause(p))
    }
    pub fn send(&mut self, f: Frame, mood: Mood) {
        self.submit(Command::Play(f, mood))
    }
    pub fn say(&mut self, message: &chopper::radio::Message, enabled: bool) {
        if let Some(line) = chopper::speech::playback(message, enabled) {
            self.submit(Command::Say(line));
        }
    }
    pub fn stop_speech(&mut self) {
        self.submit(Command::StopSpeech)
    }
    pub fn restart(&mut self) {
        self.submit(Command::Restart)
    }
}

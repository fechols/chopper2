//! North coast time trial. Flight units are 8 m texels, time is in simulation ticks.
use alloc::format;
use chopper::agent::{Agent, MODE_PLAYER};
use chopper_world::math::Vec3;
use chopper2_render::hud::{AMBER, Align, CYAN, GREEN, Overlay, Text, Waypoint};

const MARKS: [(f32, f32); 3] = [(762., 190.), (1100., 138.), (1390., 215.)];
const LIMIT: u32 = 60 * 60;

#[derive(Default)]
pub struct Course {
    next: usize,
    elapsed: u32,
    points: u32,
    pub done: bool,
}

impl Course {
    pub fn start(a: &mut Agent) -> Self {
        a.u = 520.;
        a.v = 220.;
        a.h = 18.;
        a.yaw = core::f32::consts::FRAC_PI_2;
        a.roll = 0.;
        a.pitch = 0.;
        a.deck = 0;
        a.grounded = 0;
        a.body = a.body.reset();
        a.body.hold = a.h;
        a.speed = 0.;
        a.hand_back();
        a.take_over();
        Self::default()
    }

    pub fn tick(&mut self, a: &Agent) {
        if self.done {
            return;
        }
        self.elapsed += 1;
        if a.mode != MODE_PLAYER {
            self.done = true;
            return;
        }
        let (u, v) = self.gate().unwrap();
        let d2 = (a.u - u) * (a.u - u) + (a.v - v) * (a.v - v);
        if d2 < 40. * 40. {
            self.next += 1;
            self.points += 1000;
            if self.next == MARKS.len() {
                self.points += LIMIT - self.elapsed;
                self.done = true;
            }
        }
        self.done |= self.elapsed >= LIMIT;
    }

    pub(crate) fn gate(&self) -> Option<(f32, f32)> {
        MARKS.get(self.next).copied()
    }

    pub fn report(&self) {
        crate::println!("North Coast: {}/3 in {} ticks, score {}", self.next, self.elapsed, self.points);
    }

    pub fn hud(&self, overlay: &mut Overlay) {
        overlay.texts.clear();
        overlay.waypoint = None;
        use chopper2_render::text::{Key as K, Lang, pad::Pad};
        let (lang, pad) = (Lang::at(overlay.lang as usize), Pad::at(overlay.pad));
        let mut line = |text, y, colour| overlay.texts.push(Text { text, x: 0.5, y, align: Align::Centre, colour });
        let name = lang.get(K::Coast);
        let score = lang.fmt(K::Score, &[&format!("{}", self.points)]);
        if self.done {
            line(format!("{name}   {} / 3   {score}", self.next), 0.16, GREEN);
            line(lang.hint(K::Retry, pad).into_owned(), 0.23, AMBER);
            line(lang.get(K::SaveScore).into(), 0.30, CYAN);
        } else {
            let time = lang.fmt(K::Time, &[&format!("{}", (LIMIT - self.elapsed).div_ceil(60))]);
            line(format!("{name}   {time}    {} / 3    {score}", self.next), 0.09, GREEN);
            if self.elapsed < 240 {
                line(lang.get(K::Forward).into(), 0.16, AMBER);
            }
            let (u, v) = MARKS[self.next];
            let label = lang.fmt(K::Gate, &[&format!("{}", self.next + 1)]);
            overlay.waypoint = Some(Waypoint { pos: Vec3::new(u * 8., 144., v * 8.), label, colour: CYAN });
        }
    }
}

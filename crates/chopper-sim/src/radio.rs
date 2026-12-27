//! The radio: what the HUD tells the player of the new war (docs/war.md, W3).
//!
//! `port::Game` feeds it the war's events: sites changing hands become messages on a one-line ticker (one
//! at a time, `SHOW` ticks each, a few queued, the oldest dropped), each with a sound (`sfx::patch::RADIO`,
//! `NEWS_GOOD`, `NEWS_BAD`); the player's kills score; shots at the helicopter light the threat lamp. Its
//! `Brief` is what the HUD shows. Missions (W6) will speak through it too.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use chopper_text::{Key as K, Lang, Phrase as P};
use alloc::collections::VecDeque;

use crate::warsim::entity::{ALLIED, Vid};
use crate::warsim::kinds::Kind;
use crate::warsim::weather::Kind as Sky;
use crate::warsim::{Event, War, Weather};

/// How a message sounds and is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    News,
    Good,
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Retain the English message for the voice cache and simulation logs.
    pub caption: Option<P>,
    pub text: String,
    pub tone: Tone,
}

/// Nods to Super Huey (Cosmi, 1985), the C64 helicopter this game's first player grew up on. Small, and
/// only words: its helicopter's designation as the call sign, its on-board computer's voice at the first
/// lift-off, its four missions' names as the debrief's rating (`mission::Missions::rating`), and a
/// greeting in the war of its year (`--seed 1985`).
pub mod nod {
    pub const CALL_SIGN: &str = "UH-1X";
    pub const COMPUTER: &str = "COMPUTER: ROTOR AT SPEED, ALL SYSTEMS GO";
    pub const YEAR: u32 = 1985;
    pub const GREETING: &str = "1985: A GOOD YEAR FOR A SUPER HUEY";
    /// The rating: nothing done, mostly getting about (loads and squads flown), mostly wounded lifted,
    /// mostly fighting.
    pub const RATINGS: [&str; 4] = ["FLIGHT SCHOOL", "EXPLORE", "RESCUE", "COMBAT"];
}

/// A message is shown this long (ticks).
pub const SHOW: u32 = 4 * 60;
/// At most this many wait.
const QUEUE: usize = 4;
/// A voiced radio's message waits at most this long for its words (ticks): longer than a voice takes
/// that is let run a little at a time (the Pi's), and only a voice that hangs is waited for so long.
pub const HOLD: u32 = 30 * 60;
/// The threat lamp stays lit this long after a shot at the helicopter (ticks).
const THREAT: u32 = 2 * 60;

/// Sounds asked for (`state::State::cues`, played by `sfx`).
pub mod cue {
    pub const RADIO: u8 = 1;
    pub const GOOD: u8 = 2;
    pub const BAD: u8 = 4;
}

/// What the HUD shows.
#[derive(Clone, Debug, Default)]
pub struct Brief {
    /// The message on the ticker and how long it has shown (ticks).
    pub ticker: Option<(Message, u32)>,
    pub score: u32,
    /// Under fire (the threat lamp).
    pub threat: bool,
    /// The war is over: whether the allies won, and how long ago (ticks).
    pub over: Option<(bool, u32)>,
    /// The war in a line, once it is over (`mission::Missions::debrief`).
    pub debrief: Option<String>,
    /// Where to go: (u, v, h texels, what it is).
    pub rearming: bool,
    pub waypoint: Option<(f32, f32, f32, String)>,
    /// The mission offered or in hand (`mission::Missions::line`).
    pub mission: Option<crate::mission::Line>,
    /// What the helicopter carries, in words (`None`: nothing).
    pub cargo: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Radio {
    queue: VecDeque<Message>,
    showing: Option<(Message, u32)>,
    last: Option<Message>,
    pub score: u32,
    threat_until: u32,
    /// Sounds to play (`cue` bits), taken by the game into `state::State::cues`.
    pub cues: u8,
    /// The weather it last knew of.
    sky: Option<Sky>,
    /// The radio has a voice (the game's: Piper, `chopper2-app/src/voice.rs`): a message is not
    /// received (not shown, no sound) until its words are ready to be spoken ([`Radio::ready`]), or
    /// it has waited [`HOLD`] ticks at the head of the queue.
    pub voiced: bool,
    /// The messages whose words are ready.
    ready: Vec<Message>,
    /// The message waiting at the head of the queue for its words, and since when.
    held: Option<(Message, u32)>,
}

/// Where a wind (or a front) from `from` comes from, in words (`from` as `flight::Air`'s: a compass
/// bearing of 180 degrees less it).
pub fn compass(from:f32)-> &'static str { Lang::EN.get(direction(from)) }
fn direction(from: f32) -> K {
    use core::f32::consts::{FRAC_PI_4, PI};
    const NAMES: [K; 8] = [K::North, K::NorthEast, K::East, K::SouthEast, K::South, K::SouthWest, K::West, K::NorthWest];
    NAMES[(((PI - from) / FRAC_PI_4).round() as i32).rem_euclid(8) as usize]
}

/// Points for destroying one of the enemy's.
pub fn points(kind: Kind) -> u32 {
    match kind {
        Kind::Infantry | Kind::Truck => 50,
        Kind::Apc | Kind::Aa | Kind::Radar => 100,
        Kind::Tank | Kind::Gunboat => 200,
        Kind::Bunker | Kind::Sam => 250,
        Kind::Freighter | Kind::MissileBoat => 300,
        Kind::Gunship => 400,
    }
}

impl Radio {
    pub fn say(&mut self, text: impl Into<String>, tone: Tone) {
        self.enqueue(text.into(), None, tone);
    }

    pub fn broadcast(&mut self, caption: impl Into<P>, tone: Tone) {
        let caption = caption.into();
        self.enqueue(caption.show(Lang::EN), Some(caption), tone);
    }

    fn enqueue(&mut self, text: String, caption: Option<P>, tone: Tone) {
        // Not again while it waits or shows.
        if self.queue.iter().any(|m| m.text == text) || self.showing.as_ref().is_some_and(|(m, _)| m.text == text) {
            return;
        }
        if self.queue.len() == QUEUE {
            self.queue.pop_front();
        }
        self.queue.push_back(Message { text, tone, caption });
    }

    /// The messages not yet shown, the next first: what a voice should get ready.
    pub fn waiting(&self) -> impl Iterator<Item = &Message> {
        self.queue.iter()
    }

    /// The voice has `m`'s words ready (or cannot say them): it need not wait.
    pub fn ready(&mut self, m: Message) {
        if !self.ready.contains(&m) {
            // (No more than could be waiting, and a repeat or two.)
            if self.ready.len() >= 2 * QUEUE {
                self.ready.remove(0);
            }
            self.ready.push(m);
        }
    }

    /// Whether the message at the head of the queue may be shown at `now`: with a voice, when its
    /// words are ready, or when it has waited long enough for them.
    fn received(&mut self, now: u32) -> bool {
        let Some(m) = self.queue.front() else { return false };
        if !self.voiced || self.ready.contains(m) {
            return true;
        }
        match &self.held {
            Some((held, since)) if held == m => now.wrapping_sub(*since) >= HOLD,
            _ => {
                self.held = Some((m.clone(), now));
                false
            }
        }
    }

    /// The last message again (the player asked).
    pub fn repeat(&mut self) {
        if let Some(m) = self.last.clone() {
            self.showing = None;
            self.queue.push_front(m);
        }
    }

    /// The war's event `ev` (`war` as it is after it).
    /// `now`: the game's tick (the helicopter's; the war's own clock starts again with each war).
    pub fn hear(&mut self, war: &War, ev: &Event, now: u32) {
        match *ev {
            Event::Captured { site, side, from } => {
                let name = war.sites[site as usize].caption();
                match (side, from) {
                    (Some(ALLIED), _) => self.broadcast(P::new(K::WeTook, [name]), Tone::Good),
                    (Some(_), _) => self.broadcast(P::new(K::TheyTook, [name]), Tone::Bad),
                    (None, Some(ALLIED)) => self.broadcast(P::new(K::WeLost, [name]), Tone::Bad),
                    (None, _) => self.broadcast(P::new(K::TheyLost, [name]), Tone::Good),
                }
            }
            Event::Destroyed { kind, side, by, .. } if by == Vid::PLAYER && side != ALLIED => {
                self.score += points(kind);
                if kind == Kind::Freighter {
                    self.broadcast(K::ShipSunk, Tone::Good);
                }
            }
            Event::AtPilot { .. } => self.threat_until = now + THREAT,
            // The economy: our loads lost, our ships in.
            Event::CargoLost { side: ALLIED, what, .. } => {
                let text = if what == crate::warsim::entity::what::WOUNDED { K::Ambulance } else { K::Truck };
                self.broadcast(text, Tone::Bad);
            }
            Event::Destroyed { kind: Kind::Freighter, side: ALLIED, .. } => self.broadcast(K::OurShip, Tone::Bad),
            Event::ShipArrived { site, .. } if war.sites[site as usize].owner == Some(ALLIED) => {
                self.broadcast(P::new(K::Dock, [war.sites[site as usize].caption()]), Tone::News);
            }
            Event::Struck { side, killed: true, .. } => {
                self.broadcast(if side == ALLIED { K::StrikeUs } else { K::StrikeThem }, Tone::News);
            }
            Event::Over { winner, .. } => {
                if winner == ALLIED {
                    self.score += 5000;
                    self.broadcast(K::Secured, Tone::Good);
                } else {
                    self.broadcast(K::Lost, Tone::Bad);
                }
            }
            _ => {}
        }
    }

    /// The weather's news: a front setting out across the island is told once, with what it brings, where
    /// it comes from and when it is over the helicopter (at `at`).
    pub fn weather(&mut self, w: &Weather, at: (f32, f32)) {
        let was = self.sky.replace(w.kind);
        let Some((kind, from)) = w.coming() else { return };
        if was == Some(kind) {
            return;
        }
        let what = match kind {
            Sky::Clear => K::ClearSky,
            Sky::Overcast => K::Cloud,
            Sky::Rain => K::Rain,
            Sky::Snow => K::Snow,
            Sky::Storm => K::Storm,
        };
        let when = match w.eta(at.0, at.1) {
            Some(s) if s >= 45 => P::new(K::Minutes, [P::Number((s + 30) / 60)]),
            _ => K::Now.into(),
        };
        self.broadcast(P::new(K::Weather, [what.into(), direction(from).into(), when]), if kind == Sky::Storm { Tone::Bad } else { Tone::News });
    }

    /// A tick's worth of the ticker: the next message shown when the last has had its time.
    pub fn tick(&mut self, now: u32) {
        if self.showing.as_ref().is_some_and(|(_, at)| now.wrapping_sub(*at) >= SHOW) {
            self.showing = None;
        }
        if self.showing.is_none() && self.received(now) {
            if let Some(m) = self.queue.pop_front() {
                self.held = None;
                self.cues |= match m.tone {
                    Tone::News => cue::RADIO,
                    Tone::Good => cue::GOOD,
                    Tone::Bad => cue::BAD,
                };
                self.last = Some(m.clone());
                self.showing = Some((m, now));
            }
        }
    }

    /// The message on the ticker and the tick it came at: what a voice says, once, when it comes.
    pub fn shown(&self) -> Option<(&Message, u32)> {
        self.showing.as_ref().map(|(m, at)| (m, *at))
    }

    /// Threat and the tick when the current message actually reached the pilot.
    /// The panel can read these without formatting the HUD or cloning its text.
    pub fn indicators(&self, now: u32) -> (bool, Option<u32>) {
        (now < self.threat_until, self.showing.as_ref().map(|(_, at)| *at))
    }

    pub fn brief(&self, war: Option<&War>, now: u32, need_base: bool, at: (f32, f32)) -> Brief {
        self.brief_in(war, now, need_base, at, Lang::EN)
    }
    pub fn brief_in(&self, war: Option<&War>, now: u32, need_base: bool, at: (f32, f32), lang: Lang) -> Brief {
        let ticker = self.showing.as_ref().map(|(m, t)| (m.clone(), now.wrapping_sub(*t)));
        let over = war.and_then(|w| w.outcome).map(|(winner, t, _)| (winner == ALLIED, war.unwrap().now.saturating_sub(t)));
        // Where to go: to a base to rearm if need be, else the nearest site the enemy holds.
        let waypoint = war.and_then(|w| {
            let t = &w.map.terrain;
            let near = |pred: &dyn Fn(&crate::warsim::site::Site) -> bool| {
                w.sites.iter().filter(|s| pred(s)).min_by(|a, b| {
                    let d = |s: &crate::warsim::site::Site| (s.u - at.0).powi(2) + (s.v - at.1).powi(2);
                    d(a).total_cmp(&d(b))
                })
            };
            use crate::warsim::site::SiteKind;
            let site = if need_base {
                near(&|s| s.owner == Some(ALLIED) && matches!(s.kind, SiteKind::Hq | SiteKind::Airfield))?
            } else {
                near(&|s| s.owner.is_some_and(|o| o != ALLIED))?
            };
            Some((site.u, site.v, t.surface(site.u, site.v) + 6.0, if need_base { P::new(K::Rearm, [site.caption()]) } else { site.caption() }.show(lang)))
        });
        Brief { rearming: need_base, ticker, score: self.score, threat: self.indicators(now).0, over, debrief: None, waypoint, mission: None, cargo: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ticker_shows_one_at_a_time_and_drops_the_oldest() {
        let mut r = Radio::default();
        for k in 0..6 {
            r.say(format!("M{k}"), Tone::News);
        }
        r.tick(0);
        // Four queued at most: M0 and M1 were dropped.
        assert_eq!(r.showing.as_ref().unwrap().0.text, "M2");
        assert_eq!(r.cues, cue::RADIO);
        r.tick(SHOW - 1);
        assert_eq!(r.showing.as_ref().unwrap().0.text, "M2");
        r.tick(SHOW);
        assert_eq!(r.showing.as_ref().unwrap().0.text, "M3");
        r.repeat();
        r.tick(SHOW + 1);
        assert_eq!(r.showing.as_ref().unwrap().0.text, "M3", "repeated");
    }

    /// With a voice, a message is not received until its words are ready, or the voice has had its time.
    #[test]
    fn changing_language_and_repeating_keep_the_english_utterance() {
        let mut radio = Radio { voiced: true, ..Default::default() };
        let caption = P::new(K::WeTook, [P::new(K::Site, [K::Depot.into(), P::Town("CEDAR")])]);
        radio.broadcast(caption, Tone::Good);
        let queued = radio.waiting().next().unwrap().clone();
        assert_eq!(queued.text, "WE TOOK DEPOT CEDAR");
        radio.ready(queued.clone());
        radio.tick(100);
        for locale in ["fr", "ja", "he", "ar", "hi", "en"] {
            let lang = Lang::preferred(locale);
            let (m, _) = radio.brief_in(None, 100, false, (0., 0.), lang).ticker.unwrap();
            assert_eq!(m, queued);
            let displayed = m.caption.unwrap().show(lang);
            assert!(displayed.contains(lang.town("CEDAR")));
            if lang==Lang::EN {assert_eq!(displayed,m.text)}
        }
        radio.repeat();
        assert_eq!(radio.waiting().next(), Some(&queued));
    }
    #[test]
    fn a_voiced_radio_waits_for_its_words() {
        let mut r = Radio { voiced: true, ..Default::default() };
        r.say("ONE", Tone::Good);
        r.say("TWO", Tone::News);
        assert_eq!(r.waiting().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["ONE", "TWO"]);
        r.tick(10);
        r.tick(40);
        assert!(r.showing.is_none() && r.cues == 0, "not received yet");
        // (The second's words first: it still waits its turn.)
        r.ready(Message { caption: None, text: "TWO".into(), tone: Tone::News });
        r.tick(50);
        assert!(r.showing.is_none());
        r.ready(Message { caption: None, text: "ONE".into(), tone: Tone::Good });
        r.tick(60);
        assert_eq!((r.showing.as_ref().unwrap().0.text.as_str(), r.cues), ("ONE", cue::GOOD));
        r.tick(60 + SHOW);
        assert_eq!(r.showing.as_ref().unwrap().0.text, "TWO");
        // A voice that never answers holds a message up for `HOLD` ticks, no longer.
        r.say("THREE", Tone::Bad);
        r.tick(60 + 2 * SHOW);
        assert!(r.showing.is_none());
        r.tick(60 + 2 * SHOW + HOLD - 1);
        assert!(r.showing.is_none());
        r.tick(60 + 2 * SHOW + HOLD);
        assert_eq!(r.showing.as_ref().unwrap().0.text, "THREE");
        // Said again (the player asked): its words are still ready.
        r.ready(Message { caption: None, text: "THREE".into(), tone: Tone::Bad });
        r.repeat();
        r.tick(61 + 2 * SHOW + HOLD);
        assert_eq!(r.showing.as_ref().unwrap().1, 61 + 2 * SHOW + HOLD);
    }

    /// The debrief's rating is one of Super Huey's four missions, by what the pilot did most.
    #[test]
    fn the_rating_is_one_of_four() {
        use crate::mission::{Ended, Missions};
        let rated = |titles: &[(&str, Ended)]| {
            let mut m = Missions::default();
            m.ended = titles.iter().map(|(t, e)| (t.to_string(), *e)).collect();
            m.rating()
        };
        let done = Ended::Complete;
        assert_eq!(rated(&[]), "FLIGHT SCHOOL");
        assert_eq!(rated(&[("TAKE VILLAGE ASH", Ended::Failed)]), "FLIGHT SCHOOL");
        assert_eq!(rated(&[("FLY AMMUNITION TO DEPOT ASH", done), ("LAND SQUADS AT PORT ELM", done), ("TAKE VILLAGE ASH", done)]), "EXPLORE");
        assert_eq!(rated(&[("LIFT THE WOUNDED FROM DEPOT ASH", done), ("DUSTOFF AT PORT ELM", done), ("LIFELINE TO PORT ELM", done)]), "RESCUE");
        assert_eq!(rated(&[("TAKE VILLAGE ASH", done), ("LIFT THE WOUNDED FROM DEPOT ASH", done)]), "COMBAT");
    }

    /// A front is told once, and the weather a war begins in is not news.
    #[test]
    fn a_front_is_told_once() {
        use crate::warsim::weather::Climate;
        assert_eq!((compass(-0.25 * core::f32::consts::PI), compass(0.0), compass(core::f32::consts::PI)), ("SOUTH-WEST", "SOUTH", "NORTH"));
        let mut r = Radio::default();
        let (mut said, mut fronts) = (Vec::new(), 0);
        for seed in 0..6 {
            let mut w = Weather::new(seed, Climate::Changing);
            let mut kind = w.kind;
            for _ in 0..3600 {
                w.step();
                fronts += (w.kind != kind) as usize;
                kind = w.kind;
                r.weather(&w, (1000.0, 1000.0));
                said.extend(r.queue.drain(..).map(|m| m.text));
            }
        }
        println!("{fronts} fronts: {said:?}");
        assert!(fronts > 10 && said.len() == fronts, "{} told of {fronts}", said.len());
        assert!(said.iter().all(|s| s.contains(" FROM THE ") && s.contains("HERE ")));
        assert!(said.iter().any(|s| s.starts_with("A STORM")) && said.iter().any(|s| s.contains(" MIN")));
        let mut clear = Weather::new(1, Climate::Clear);
        clear.step();
        r.weather(&clear, (1000.0, 1000.0));
        assert!(r.queue.is_empty());
    }
}

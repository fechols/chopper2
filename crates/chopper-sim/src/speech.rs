//! The radio's messages as clips to say one after another.
//!
//! A console's cartridge has no synthesizer: its radio speaks from clips made beforehand
//! (`chopper2 voice-pack`), and there are too many whole messages to keep (a site's name alone is one
//! of 260). So a message is said in parts, cut where its words change: what is fixed, a site's name,
//! a number. [`parts`] cuts a caption; [`all`] lists every part there can be, by the voice that says
//! it, which is what gets made. Both read the English of `chopper-text`, as the voice always has.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;
use alloc::collections::BTreeSet;
use chopper_text::{Key as K, Lang, Phrase as P};

use crate::radio::{Message, Tone};
use crate::warsim::site::NAMES;

/// The largest number there is a clip of.
pub const NUMBERS: u32 = 99;
/// The longest wait for weather said in one clip ("HERE IN 5 MIN").
pub const MINUTES: u32 = 30;

const KINDS: [K; 10] = [K::Hq, K::Factory, K::Barracks, K::Depot, K::AmmoDump, K::Radar, K::Airfield, K::Hospital, K::Port, K::Village];
const CARGO: [K; 4] = [K::Supplies, K::Ammo, K::Wounded, K::Squads];
const SKIES: [K; 5] = [K::ClearSky, K::Cloud, K::Rain, K::Snow, K::Storm];
const WINDS: [K; 8] = [K::North, K::NorthEast, K::East, K::SouthEast, K::South, K::SouthWest, K::West, K::NorthWest];
const RATINGS: [K; 4] = [K::School, K::Explore, K::Rescue, K::Combat];
pub const TONES: [Tone; 3] = [Tone::News, Tone::Good, Tone::Bad];

/// A part as it is kept: capitals as the HUD writes them, one space between words, no comma or
/// colon at its ends. `None` when nothing in it is said.
fn tidy(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let joined = words.join(" ");
    let cut = joined.trim_matches([' ', ',', ':', '.', '(', ')']);
    cut.chars().any(char::is_alphanumeric).then(|| cut.to_string())
}

fn flush(run: &mut String, out: &mut Vec<String>) {
    if let Some(part) = tidy(run) {
        out.push(part);
    }
    run.clear();
}

/// Words that are few are said with the words around them; a site's name, a number and a caption
/// within a caption are parts of their own.
fn walk(p: &P, run: &mut String, out: &mut Vec<String>) -> Option<()> {
    match p {
        P::Empty => {}
        P::Label(key) => run.push_str(Lang::EN.get(*key)),
        P::Town(name) => run.push_str(name),
        P::Number(n) => {
            if *n > NUMBERS {
                return None;
            }
            flush(run, out);
            out.push(n.to_string());
        }
        P::Format(K::Site, _) => {
            flush(run, out);
            out.push(tidy(&p.show(Lang::EN))?);
        }
        P::Format(K::Minutes, args) => {
            // ("1 MIN" is said "one minute": the number goes with its word.)
            let [P::Number(n)] = args[..] else { return None };
            if n == 0 || n > MINUTES {
                return None;
            }
            flush(run, out);
            out.push(tidy(&p.show(Lang::EN))?);
        }
        P::Format(key, args) => {
            let mut pieces = Lang::EN.get(*key).split('{');
            run.push_str(pieces.next().unwrap_or(""));
            for piece in pieces {
                let arg = args.get((piece.as_bytes()[0] - b'0') as usize)?;
                match arg {
                    P::Empty | P::Label(_) | P::Town(_) => walk(arg, run, out)?,
                    _ => {
                        flush(run, out);
                        walk(arg, run, out)?;
                        flush(run, out);
                    }
                }
                run.push_str(&piece[2..]);
            }
        }
    }
    Some(())
}

/// The parts of `caption`, in the order they are said; `None` when it cannot be said from clips (a
/// number there is no clip of).
pub fn parts(caption: &P) -> Option<Vec<String>> {
    let (mut run, mut out) = (String::new(), Vec::new());
    walk(caption, &mut run, &mut out)?;
    flush(&mut run, &mut out);
    (!out.is_empty()).then_some(out)
}

/// A part's name in a file's: its letters and digits, the rest hyphens.
pub fn slug(part: &str) -> String {
    let mut name = String::new();
    for c in part.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.ends_with('-') && !name.is_empty() {
            name.push('-');
        }
    }
    name.trim_end_matches('-').to_string()
}

/// The voice a tone is said in, as a directory.
pub fn voice(tone: Tone) -> &'static str {
    match tone {
        Tone::News => "news",
        Tone::Good => "good",
        Tone::Bad => "bad",
    }
}

/// The file of a part said in a tone's voice, among the cartridge's.
pub fn file(tone: Tone, part: &str) -> String {
    format!("voice/{}/{}.opus", voice(tone), slug(part))
}

/// One mixer command per message. The clip names are space-separated in playback order.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Playback {
    Radio(String),
    Onboard(String),
    Squelch,
}

/// Only the helicopter's own status reports come over the intercom. A mission
/// ordering a pickup or delivery still comes from outside the aircraft.
pub fn playback(message: &Message, enabled: bool) -> Option<Playback> {
    let onboard = matches!(
        message.caption.as_ref(),
        Some(P::Label(K::Computer | K::Idle | K::Empty) | P::Format(K::Aboard | K::Unloaded, _))
    );
    if enabled && let Some(words) = message.caption.as_ref().and_then(parts) {
        let files = words.iter().map(|p| file(message.tone, p)).collect::<Vec<_>>().join(" ");
        Some(if onboard { Playback::Onboard(files) } else { Playback::Radio(files) })
    } else {
        // A text-only incoming message still opens the receiver briefly.
        (!onboard).then_some(Playback::Squelch)
    }
}

fn site(kind: usize, town: usize) -> P {
    P::new(K::Site, [KINDS[kind].into(), P::Town(NAMES[town])])
}

/// The keys of the radio's messages that take a site's name and nothing else, by their tones.
/// (A mission's name is said when it is offered, taken, done and failed: in every voice.)
const AT_A_SITE: [(K, &[Tone]); 39] = [
    (K::WeTook, &[Tone::Good]),
    (K::TheyLost, &[Tone::Good]),
    (K::Ours, &[Tone::Good]),
    (K::Holds, &[Tone::Good]),
    (K::TheyTook, &[Tone::Bad]),
    (K::WeLost, &[Tone::Bad]),
    (K::Repelled, &[Tone::Bad]),
    (K::Fallen, &[Tone::Bad]),
    (K::Dock, &[Tone::News]),
    (K::Gather, &[Tone::News]),
    (K::Advance, &[Tone::News]),
    (K::Fight, &[Tone::News]),
    (K::Withdraw, &[Tone::News]),
    (K::Under, &[Tone::News]),
    (K::Off, &[Tone::News]),
    (K::Land, &TONES),
    (K::Attack, &TONES),
    (K::Defend, &TONES),
    (K::Ship, &TONES),
    (K::Convoy, &TONES),
    (K::Evac, &TONES),
    (K::Road, &TONES),
    (K::Eyes, &TONES),
    (K::Retake, &TONES),
    (K::Siege, &TONES),
    (K::Lifeline, &TONES),
    (K::Dustoff, &TONES),
    (K::Take, &[Tone::News]),
    (K::Hold, &[Tone::News]),
    (K::Sink, &[Tone::News]),
    (K::Stop, &[Tone::News]),
    (K::Lift, &[Tone::News]),
    (K::Pick, &[Tone::News]),
    (K::Drop, &[Tone::News]),
    (K::Guns, &[Tone::News]),
    (K::Bunkers, &[Tone::News]),
    (K::Clear, &[Tone::News]),
    // (These two take a caption, not a site: what is fixed in them is cut the same.)
    (K::Complete, &[Tone::Good]),
    (K::Failed, &[Tone::Bad]),
];
/// Those that take a cargo and a site.
const CARGO_TO_A_SITE: [(K, &[Tone]); 3] = [(K::Fly, &TONES), (K::Load, &[Tone::News]), (K::Deliver, &[Tone::News])];
/// Those that take a caption, said as news.
const OF_A_MISSION: [K; 6] = [K::Mission, K::Next, K::Without, K::Cancelled, K::Abandoned, K::Accepted];
/// Those with nothing to fill in.
const WHOLE: [(K, Tone); 14] = [
    (K::ShipSunk, Tone::Good),
    (K::Secured, Tone::Good),
    (K::Greeting, Tone::Good),
    (K::Ambulance, Tone::Bad),
    (K::Truck, Tone::Bad),
    (K::OurShip, Tone::Bad),
    (K::Lost, Tone::Bad),
    (K::StrikeUs, Tone::News),
    (K::StrikeThem, Tone::News),
    (K::Idle, Tone::News),
    (K::Empty, Tone::News),
    (K::StartWar, Tone::News),
    (K::NextWar, Tone::News),
    (K::Computer, Tone::News),
];

/// Every key [`all`] has a rule for: a test holds the radio's keys against it.
pub fn keys() -> Vec<K> {
    let mut keys: Vec<K> = AT_A_SITE.iter().map(|k| k.0).chain(CARGO_TO_A_SITE.iter().map(|k| k.0)).chain(OF_A_MISSION).chain(WHOLE.iter().map(|k| k.0)).collect();
    keys.extend([K::Aboard, K::Unloaded, K::Weather, K::Minutes, K::Now, K::Debrief, K::InStorm, K::InSnow, K::InRain, K::Site]);
    keys.extend(KINDS.iter().chain(&CARGO).chain(&SKIES).chain(&WINDS).chain(&RATINGS));
    keys
}

/// Every part there can be, with the voice that says it: each is a clip to make.
pub fn all() -> Vec<(Tone, String)> {
    let mut set = BTreeSet::new();
    let mut add = |tones: &[Tone], caption: P| {
        for part in parts(&caption).unwrap_or_default() {
            for &tone in tones {
                set.insert((tone as u8, part.clone()));
            }
        }
    };
    // A site's name, in every voice.
    for kind in 0..KINDS.len() {
        for town in 0..NAMES.len() {
            add(&TONES, site(kind, town));
        }
    }
    let here = site(0, 0);
    for (key, tones) in AT_A_SITE {
        add(tones, P::new(key, [here.clone()]));
    }
    for (key, tones) in CARGO_TO_A_SITE {
        for cargo in CARGO {
            add(tones, P::new(key, [cargo.into(), here.clone()]));
        }
    }
    for key in OF_A_MISSION {
        add(&[Tone::News], P::new(key, [here.clone(), P::Empty]));
    }
    for sky in [K::InStorm, K::InSnow, K::InRain] {
        add(&[Tone::News], P::new(K::Mission, [here.clone(), sky.into()]));
    }
    for (key, tone) in WHOLE {
        add(&[tone], key.into());
    }
    // The weather: a storm is bad news, the rest news.
    for sky in SKIES {
        let tone = [if sky == K::Storm { Tone::Bad } else { Tone::News }];
        for wind in WINDS {
            add(&tone, P::new(K::Weather, [sky.into(), wind.into(), K::Now.into()]));
            for minutes in 1..=MINUTES {
                add(&tone, P::new(K::Weather, [sky.into(), wind.into(), P::new(K::Minutes, [P::Number(minutes)])]));
            }
        }
    }
    // What is loaded and put down, and the war's end, with their numbers.
    for n in 0..=NUMBERS {
        add(&[Tone::News], P::Number(n));
    }
    for cargo in CARGO {
        add(&[Tone::News], P::new(K::Aboard, [P::Number(1), cargo.into()]));
        add(&[Tone::News], P::new(K::Unloaded, [P::Number(1), cargo.into()]));
    }
    for rating in RATINGS {
        add(&[Tone::News], P::new(K::Debrief, [P::Number(1), P::Number(1), P::Number(1), P::Number(1), P::Number(1), rating.into()]));
    }
    set.into_iter().map(|(tone, part)| (TONES[tone as usize], part)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(caption: &P) -> Vec<String> {
        parts(caption).unwrap()
    }

    #[test]
    fn onboard_reports_bypass_the_receiver_and_are_silent_with_speech_off() {
        for caption in [
            K::Computer.into(),
            K::Idle.into(),
            K::Empty.into(),
            P::new(K::Aboard, [P::Number(4), K::Wounded.into()]),
            P::new(K::Unloaded, [P::Number(2), K::Ammo.into()]),
        ] {
            let m = Message { caption: Some(caption), text: String::new(), tone: Tone::News };
            assert!(matches!(playback(&m, true), Some(Playback::Onboard(_))));
            assert_eq!(playback(&m, false), None);
        }
    }

    #[test]
    fn a_radio_call_uses_one_channel_for_the_entire_sentence() {
        let fly = P::new(K::Fly, [K::Ammo.into(), site(3, 2)]);
        for (key, tone, first) in [
            (K::Mission, Tone::News, "mission"),
            (K::Complete, Tone::Good, "mission-complete"),
            (K::Failed, Tone::Bad, "mission-failed"),
        ] {
            let caption = P::new(key, [fly.clone(), P::Empty]);
            let m = Message { caption: Some(caption), text: String::new(), tone };
            let dir = voice(tone);
            assert_eq!(playback(&m, true), Some(Playback::Radio(format!(
                "voice/{dir}/{first}.opus voice/{dir}/fly-ammunition-to.opus voice/{dir}/depot-cedar.opus"
            ))));
            assert_eq!(playback(&m, false), Some(Playback::Squelch));
        }
        let text_only = Message { caption: None, text: "INCOMING".into(), tone: Tone::Bad };
        assert_eq!(playback(&text_only, true), Some(Playback::Squelch));
    }

    #[test]
    fn a_message_is_cut_where_its_words_change() {
        let depot = site(3, 2);
        assert_eq!(said(&K::Secured.into()), ["ISLAND SECURED"]);
        assert_eq!(said(&P::new(K::WeTook, [depot.clone()])), ["WE TOOK", "DEPOT CEDAR"]);
        assert_eq!(said(&P::new(K::Ours, [depot.clone()])), ["DEPOT CEDAR", "IS OURS"]);
        assert_eq!(said(&P::new(K::Gather, [depot.clone()])), ["DEPOT CEDAR", "OUR FORCES GATHER"]);
        let fly = P::new(K::Fly, [K::Ammo.into(), depot.clone()]);
        assert_eq!(said(&fly), ["FLY AMMUNITION TO", "DEPOT CEDAR"]);
        assert_eq!(said(&P::new(K::Mission, [fly.clone(), K::InSnow.into()])), ["MISSION", "FLY AMMUNITION TO", "DEPOT CEDAR", "IN SNOW"]);
        assert_eq!(said(&P::new(K::Complete, [fly])), ["MISSION COMPLETE", "FLY AMMUNITION TO", "DEPOT CEDAR"]);
        assert_eq!(said(&P::new(K::Aboard, [P::Number(4), K::Wounded.into()])), ["4", "WOUNDED ABOARD"]);
        let soon = P::new(K::Minutes, [P::Number(1)]);
        assert_eq!(said(&P::new(K::Weather, [K::Storm.into(), K::NorthWest.into(), soon])), ["A STORM FROM THE NORTH-WEST", "HERE IN 1 MIN"]);
        assert_eq!(said(&P::new(K::Weather, [K::Rain.into(), K::East.into(), K::Now.into()])), ["RAIN FROM THE EAST, HERE NOW"]);
    }

    #[test]
    fn what_has_no_clip_is_not_said() {
        assert_eq!(parts(&P::new(K::Aboard, [P::Number(NUMBERS + 1), K::Supplies.into()])), None);
        assert_eq!(parts(&P::new(K::Minutes, [P::Number(MINUTES + 1)])), None);
        assert_eq!(parts(&P::Empty), None);
    }

    /// The parts of a message, said one after another, are its words: nothing dropped, nothing twice.
    #[test]
    fn the_parts_are_the_message() {
        let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let depot = site(3, 2);
        let fly = P::new(K::Fly, [K::Ammo.into(), depot.clone()]);
        for caption in [
            P::new(K::Mission, [fly.clone(), K::InStorm.into()]),
            P::new(K::Failed, [P::new(K::Siege, [depot.clone()])]),
            P::new(K::Debrief, [P::Number(12), P::Number(3), P::Number(5), P::Number(1), P::Number(40), K::Combat.into()]),
            P::new(K::Next, [P::new(K::Load, [K::Supplies.into(), depot.clone()])]),
        ] {
            assert_eq!(letters(&said(&caption).join(" ")), letters(&caption.show(Lang::EN)));
        }
    }

    /// A clip is a file by its words: no two parts may come to one name, and none to no name.
    #[test]
    fn no_two_clips_share_a_file() {
        let clips = all();
        let mut files: Vec<String> = clips.iter().map(|(tone, part)| file(*tone, part)).collect();
        assert!(clips.iter().all(|(_, part)| !slug(part).is_empty()));
        files.sort();
        let n = files.len();
        files.dedup();
        assert_eq!(files.len(), n);
        println!("{n} clips");
    }

    #[test]
    fn every_part_of_a_message_has_a_clip() {
        let clips = all();
        let has = |tone: Tone, caption: &P| said(caption).iter().all(|part| clips.contains(&(tone, part.clone())));
        let radar = site(5, 25);
        assert!(has(Tone::Bad, &P::new(K::Failed, [P::new(K::Fly, [K::Squads.into(), radar.clone()])])));
        assert!(has(Tone::Good, &P::new(K::Complete, [P::new(K::Dustoff, [radar.clone()])])));
        assert!(has(Tone::News, &P::new(K::Next, [P::new(K::Deliver, [K::Wounded.into(), radar.clone()])])));
        assert!(has(Tone::Bad, &P::new(K::Weather, [K::Storm.into(), K::South.into(), P::new(K::Minutes, [P::Number(MINUTES)])])));
        assert!(has(Tone::News, &P::new(K::Debrief, [P::Number(99), P::Number(0), P::Number(7), P::Number(2), P::Number(31), K::School.into()])));
        // No two parts of a voice share a file.
        let mut files: Vec<String> = clips.iter().map(|(tone, part)| file(*tone, part)).collect();
        files.sort();
        let count = files.len();
        files.dedup();
        assert_eq!(files.len(), count);
    }
}

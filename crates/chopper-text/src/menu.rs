use crate::{Lang, TAGS};
pub const UP: u16 = 1;
pub const DOWN: u16 = 2;
pub const LEFT: u16 = 4;
pub const RIGHT: u16 = 8;
pub const OK: u16 = 16;
pub const BACK: u16 = 32;

/// A display preference. Flight and simulation clocks never use the picture rate.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameRate {
    /// A frame has twice the time, and the game spends it on how far it draws.
    Thirty = 30,
    /// The usual one.
    #[default]
    Sixty = 60,
}

impl FrameRate {
    pub fn load(value: &str) -> Self {
        if value.trim() == "30" {
            Self::Thirty
        } else {
            Self::Sixty
        }
    }

    pub fn from_fps(fps: u8) -> Self {
        if fps == 30 { Self::Thirty } else { Self::Sixty }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Thirty => "30",
            Self::Sixty => "60",
        }
    }

    /// Use the same phase on native 60 Hz ticks and Zeus 120 Hz input samples.
    pub fn due(self, sample: u32, hz: u32) -> bool {
        sample.is_multiple_of(hz / self as u32)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Preference {
    Language,
    FrameRate,
    /// Whether the radio's messages are said as well as shown: "on" or "off".
    RadioVoice,
}

// First the pause rows, then Automatic and the twelve language choices.
pub const RATE_ROW: u8 = 2;
pub const VOICE_ROW: u8 = 3;
pub const PICKER: u8 = 4;
/// In a view's last byte with the picture rate: the radio's voice is off.
pub const QUIET: u8 = 0x80;
#[derive(Default, Clone, Copy)]
pub struct Menu {
    system: Lang,
    choice: u8,
    cursor: u8,
    previous: u16,
    pub rate: FrameRate,
    /// The radio's voice is off (on unless the player says so).
    quiet: bool,
    unsaved: u8,
}
impl Menu {
    pub fn new(system: &str, saved: &str, fps: &str, voice: &str) -> Self {
        Self {
            rate: FrameRate::load(fps),
            quiet: voice.trim() == "off",
            system: Lang::preferred(system),
            choice: Lang::from_tag(saved).map_or(0, |l| l.0 + 1),
            ..Self::default()
        }
    }
    pub fn lang(self) -> Lang {
        if self.choice == 0 {
            self.system
        } else {
            Lang(self.choice - 1)
        }
    }
    /// Whether the radio's messages are said, where there is a voice to say them.
    pub fn voice(self) -> bool {
        !self.quiet
    }
    pub fn view(self) -> [u8; 4] {
        [self.cursor, self.choice, self.unsaved, self.rate as u8 | if self.quiet { QUIET } else { 0 }]
    }
    pub fn open(&mut self, keys: u16) {
        self.cursor = 0;
        self.previous = keys;
    }
    /// Each preference keeps its own warning until a successful save.
    fn save(&mut self, key: Preference, value: &str, save: impl FnOnce(Preference, &str) -> bool) {
        let bit = 1 << key as u8;
        if save(key, value) {
            self.unsaved &= !bit;
        } else {
            self.unsaved |= bit;
        }
    }

    pub fn update(&mut self, keys: u16, save: impl FnOnce(Preference, &str) -> bool) -> bool {
        let pressed = keys & !self.previous;
        self.previous = keys;
        let yes = pressed & OK != 0;
        if self.cursor < PICKER {
            if pressed & BACK != 0 || (yes && self.cursor == 0) {
                return true;
            }
            if self.cursor == RATE_ROW && pressed & (OK | LEFT | RIGHT) != 0 {
                self.rate = match self.rate {
                    FrameRate::Thirty => FrameRate::Sixty,
                    FrameRate::Sixty => FrameRate::Thirty,
                };
                self.save(Preference::FrameRate, self.rate.label(), save);
            } else if self.cursor == VOICE_ROW && pressed & (OK | LEFT | RIGHT) != 0 {
                self.quiet = !self.quiet;
                self.save(Preference::RadioVoice, if self.quiet { "off" } else { "on" }, save);
            } else if yes {
                self.cursor = PICKER + self.choice;
            } else if pressed & UP != 0 {
                self.cursor = (self.cursor + PICKER - 1) % PICKER;
            } else if pressed & DOWN != 0 {
                self.cursor = (self.cursor + 1) % PICKER;
            }
        } else if pressed & BACK != 0 {
            self.cursor = 1;
        } else if yes {
            self.choice = self.cursor - PICKER;
            self.save(
                Preference::Language,
                if self.choice == 0 { "auto" } else { self.lang().tag() },
                save,
            );
            self.cursor = 1;
        } else if self.cursor == PICKER {
            if pressed & (DOWN | RIGHT) != 0 {
                self.cursor += 1;
            } else if pressed & (UP | LEFT) != 0 {
                self.cursor = PICKER + TAGS.len() as u8;
            }
        } else {
            let first = PICKER + 1;
            let n = self.cursor - first;
            self.cursor = if pressed & UP != 0 {
                if n < 3 { PICKER } else { self.cursor - 3 }
            } else if pressed & DOWN != 0 {
                if n >= 9 { PICKER } else { self.cursor + 3 }
            } else if pressed & LEFT != 0 {
                first + (n + 11) % 12
            } else if pressed & RIGHT != 0 {
                first + (n + 1) % 12
            } else {
                self.cursor
            };
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_cancel_restore_and_handle_read_only_storage() {
        let mut m = Menu::new("ja-JP", "bad", "", "");
        let mut step = |k, ok| {
            m.update(k, |_, _| ok);
            m.update(0, |_, _| ok);
            (m.lang().tag(), m.unsaved != 0)
        };
        for k in [DOWN, OK, RIGHT, RIGHT] {
            step(k, true);
        }
        assert_eq!(step(BACK, true), ("ja", false));
        for k in [OK, RIGHT, RIGHT] {
            step(k, true);
        }
        assert_eq!(step(OK, false), ("fr", true));
        for k in [OK, UP] {
            step(k, true);
        }
        assert_eq!(step(OK, true), ("ja", false));
    }

    #[test]
    fn rate_toggles_once_per_press_and_is_saved_independently() {
        let mut m = Menu::new("en", "de", "bad", "");
        assert_eq!(m.rate, FrameRate::Sixty);
        m.open(UP);
        m.update(UP, |_, _| unreachable!());
        assert_eq!(m.view()[0], 0);
        // (Up from the top is the last row, the radio's voice; up again the picture rate.)
        for _ in 0..2 {
            m.update(0, |_, _| unreachable!());
            m.update(UP, |_, _| unreachable!());
        }
        assert_eq!(m.view()[0], RATE_ROW);
        for (key, expected) in [(RIGHT, "30"), (OK, "60"), (LEFT, "30")] {
            assert!(!m.update(key, |pref, value| {
                assert_eq!((pref, value), (Preference::FrameRate, expected));
                false
            }));
            m.update(key, |_, _| unreachable!());
            assert_eq!(m.rate.label(), expected);
            m.update(0, |_, _| unreachable!());
        }
        assert_eq!(m.lang().tag(), "de");
        assert_ne!(m.unsaved, 0);
        assert!(m.update(BACK, |_, _| unreachable!()));
        assert_eq!(Menu::new("en", "", "30\n", "").rate, m.rate);
    }

    /// The radio's voice is on until the player turns it off, and its row is the last before the top.
    #[test]
    fn the_radios_voice_is_on_until_turned_off_and_is_saved() {
        let mut m = Menu::new("en", "", "", "");
        assert!(m.voice() && m.view()[3] == 60);
        m.open(0);
        for _ in 0..VOICE_ROW {
            m.update(DOWN, |_, _| unreachable!());
            m.update(0, |_, _| unreachable!());
        }
        assert_eq!(m.view()[0], VOICE_ROW);
        for (key, expected) in [(OK, "off"), (LEFT, "on"), (RIGHT, "off")] {
            assert!(!m.update(key, |pref, value| {
                assert_eq!((pref, value), (Preference::RadioVoice, expected));
                true
            }));
            m.update(0, |_, _| unreachable!());
            assert_eq!(m.voice(), expected == "on");
        }
        assert_eq!(m.view()[3], 60 | QUIET);
        m.update(DOWN, |_, _| unreachable!());
        assert_eq!(m.view()[0], 0);
        assert!(!Menu::new("en", "", "", "off\n").voice() && Menu::new("en", "", "", "on").voice());
    }

    #[test]
    fn cadence_tracks_the_selected_rate_on_both_clocks() {
        for hz in [60, 120] {
            for rate in [FrameRate::Thirty, FrameRate::Sixty] {
                assert_eq!((1..=hz).filter(|&tick| rate.due(tick, hz)).count(), rate as usize);
            }
        }
    }
}

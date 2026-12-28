//! What a hint calls the controller's buttons. The catalog names an Xbox controller's; the buttons
//! are in the same places on any, under other names (`buttons.py` bakes those the font pack lacked).
use crate::{Key, Lang, lettering::pieces};
use alloc::{borrow::Cow, string::String};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Pad {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
}

/// The catalog's lines that name a controller's buttons.
pub const HINTS: [Key; 10] = [
    Key::Choose,
    Key::PauseHint,
    Key::FlightHint,
    Key::TrialHint,
    Key::ColdHint,
    Key::SupplyHint,
    Key::Retry,
    Key::MapSelect,
    Key::Release,
    Key::MapKeys,
];

/// Keeps a name that ends in a sign beside its key in a line written from the right.
const LEFT_TO_RIGHT: char = '\u{200e}';

impl Pad {
    pub fn index(self) -> u8 {
        self as u8
    }
    pub fn at(index: u8) -> Self {
        match index {
            1 => Self::PlayStation,
            2 => Self::Nintendo,
            _ => Self::Xbox,
        }
    }
    /// The make of a controller by the name the console gives it (SDL's). One it does not know is
    /// named as an Xbox controller.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        if has(&["ps3", "ps4", "ps5", "dualshock", "dualsense", "playstation", "sony"]) {
            Self::PlayStation
        } else if has(&["nintendo", "switch", "joy-con", "joycon"]) {
            Self::Nintendo
        } else {
            Self::Xbox
        }
    }
    /// This controller's name for the button the catalog calls `xbox`.
    fn button(self, xbox: &str) -> Option<&'static str> {
        let names = match xbox {
            "A" => ["✕", "B"],
            "B" => ["○", "A"],
            "X" => ["□", "Y"],
            "Y" => ["△", "X"],
            "LB" => ["L1", "L"],
            "Start" => ["Options", "+"],
            _ => return None,
        };
        match self {
            Self::Xbox => None,
            Self::PlayStation => Some(names[0]),
            Self::Nintendo => Some(names[1]),
        }
    }
}

impl Lang {
    /// A line of the catalog with the buttons named as `pad` has them.
    pub fn hint(self, key: Key, pad: Pad) -> Cow<'static, str> {
        let line = self.get(key);
        if pad == Pad::Xbox || !HINTS.contains(&key) {
            return Cow::Borrowed(line);
        }
        let mut out = String::with_capacity(line.len() + 16);
        for piece in pieces(line) {
            match pad.button(piece) {
                Some(name) => {
                    out.push_str(name);
                    if self.rtl() && !name.ends_with(|c: char| c.is_ascii_alphanumeric()) {
                        out.push(LEFT_TO_RIGHT);
                    }
                }
                None => out.push_str(piece),
            }
        }
        Cow::Owned(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TABLE, TAGS, lettering};

    #[test]
    fn controllers_are_known_by_their_names() {
        for name in ["PS5 Controller", "PS4 Controller", "DualSense Wireless Controller", "Sony Interactive Entertainment Wireless Controller"] {
            assert_eq!(Pad::from_name(name), Pad::PlayStation, "{name}");
        }
        for name in ["Nintendo Switch Pro Controller", "Nintendo Switch Joy-Con (L/R)", "Switch Controller"] {
            assert_eq!(Pad::from_name(name), Pad::Nintendo, "{name}");
        }
        for name in ["Xbox Series X Controller", "Xbox 360 Controller", "Gamepad", ""] {
            assert_eq!(Pad::from_name(name), Pad::Xbox, "{name}");
        }
        assert_eq!([0, 1, 2, 9].map(Pad::at), [Pad::Xbox, Pad::PlayStation, Pad::Nintendo, Pad::Xbox]);
    }

    #[test]
    fn every_hint_names_each_controller_s_buttons_in_every_language() {
        // How many buttons each line names: the same in every language (no word of one is taken
        // for a button).
        let named = |l: Lang, key| pieces(l.get(key)).filter(|p| Pad::PlayStation.button(p).is_some()).count();
        assert_eq!(HINTS.map(|k| named(Lang::EN, k)), [2, 1, 1, 2, 2, 2, 3, 2, 1, 1]);
        for i in 0..TAGS.len() {
            let l = Lang::at(i);
            for key in HINTS {
                assert_eq!(named(l, key), named(Lang::EN, key), "{} {key:?}", l.tag());
                assert_eq!(l.hint(key, Pad::Xbox), l.get(key));
                for pad in [Pad::PlayStation, Pad::Nintendo] {
                    let text = l.hint(key, pad);
                    assert_ne!(text, l.get(key));
                    assert!(lettering::width(l, &text) > 0.);
                    lettering::paint(l, &text, |b, [x, y, w, h]| {
                        assert!(b.iter().all(|x| x.is_finite()));
                        assert!(x + w <= lettering::WIDTH as f32 && y + h <= lettering::HEIGHT as f32);
                    });
                }
            }
        }
        // No other line changes.
        for (k, line) in TABLE.iter().enumerate() {
            if !HINTS.iter().any(|&h| h as usize == k) {
                assert!(pieces(line[0]).all(|p| !matches!(p, "LB" | "Start")), "{}", line[0]);
            }
        }
    }

    #[test]
    fn the_buttons_read_as_the_controller_has_them() {
        assert_eq!(Lang::EN.hint(Key::TrialHint, Pad::PlayStation), "T / L1+□   North Coast time trial");
        assert_eq!(Lang::EN.hint(Key::TrialHint, Pad::Nintendo), "T / L+Y   North Coast time trial");
        assert_eq!(Lang::EN.hint(Key::Choose, Pad::Nintendo), "Enter / B   Select     Q / A   Back");
        assert_eq!(Lang::EN.hint(Key::PauseHint, Pad::PlayStation), "P / Options   Pause and settings");
        assert_eq!(Lang::EN.hint(Key::PauseHint, Pad::Nintendo), "P / +   Pause and settings");
        // Written from the right, a sign keeps to its key's side of the words.
        let he = Lang::from_tag("he").unwrap();
        assert!(he.hint(Key::Choose, Pad::PlayStation).starts_with("Enter / ✕\u{200e} "));
        assert!(he.hint(Key::TrialHint, Pad::PlayStation).starts_with("T / L1+□\u{200e} "));
        // Drawn, the cross stands where the A stood: after the stroke that follows Enter.
        let drawn = |pad, sign: fn([f32; 4]) -> bool| {
            let (mut enter, mut button) = (f32::NAN, f32::NAN);
            lettering::paint(he, &he.hint(Key::Choose, pad), |at, atlas| {
                // (The first E of the line, and the first glyph that is the button's.)
                if atlas[0] == 547. && atlas[1] == 4. && enter.is_nan() {
                    enter = at[0]
                }
                if sign(atlas) && button.is_nan() {
                    button = at[0]
                }
            });
            (button - enter) * 44.
        };
        let a = drawn(Pad::Xbox, |atlas| atlas[0] == 409. && atlas[1] == 4.);
        let cross = drawn(Pad::PlayStation, |atlas| atlas[0] == 4. && atlas[1] > 1021.);
        assert!(a > 100. && (cross - a - 1.).abs() < 0.01, "A {a} pixels after Enter, the cross {cross}");
    }
}

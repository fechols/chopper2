//! Offline translations. The simulation keeps an English rendering for voice
//! and logs. A caption can be rendered again in another language at any time.
#![no_std]
extern crate alloc;
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
type Run = (&'static str, usize, usize, u32);
include!("catalog.rs");
pub mod lettering;
pub mod menu;
pub mod pad;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Lang(u8);

impl Lang {
    pub const EN: Self = Self(0);
    pub fn index(self) -> u8 {
        self.0
    }
    pub fn at(index: usize) -> Self {
        if index < TAGS.len() { Self(index as u8) } else { Self::EN }
    }
    pub fn tag(self) -> &'static str {
        TAGS[self.0 as usize]
    }
    pub fn from_tag(tag: &str) -> Option<Self> {
        let base = tag.trim().split(['-', '_']).next()?;
        TAGS.iter().position(|t| t.eq_ignore_ascii_case(base)).map(Self::at)
    }
    pub fn preferred(languages: &str) -> Self {
        languages.split(',').find_map(Self::from_tag).unwrap_or_default()
    }
    pub fn rtl(self) -> bool {
        matches!(self.tag(), "ar" | "he")
    }
    pub fn get(self, key: Key) -> &'static str {
        TABLE[key as usize][self.0 as usize]
    }
    pub fn number(self, n: f32) -> String {
        let s = alloc::format!("{n:.1}");
        match self.tag() {
            "de" | "fr" | "es" | "pt" | "ru" => s.replace('.', ","),
            _ => s,
        }
    }
    pub fn fmt(self, key: Key, args: &[&str]) -> String {
        let mut iter = self.get(key).split('{');
        let mut result = String::from(iter.next().unwrap());
        for part in iter {
            result.push_str(args[(part.as_bytes()[0] - b'0') as usize]);
            result.push_str(&part[2..]);
        }
        result
    }
    pub fn town(self, name: &str) -> &str {
        if name == "PORT" {
            return self.get(Key::Port);
        }
        let towns = &TABLE[Key::Anvil as usize..=Key::Zephyr as usize];
        towns.iter().find(|t| t[0] == name).map_or(name, |t| t[self.0 as usize])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phrase {
    Label(Key),
    Format(Key, Vec<Phrase>),
    Number(u32),
    Town(&'static str),
    Empty,
}
impl From<Key> for Phrase {
    fn from(k: Key) -> Self {
        Self::Label(k)
    }
}
impl Phrase {
    pub fn new<const N: usize>(key: Key, args: [Self; N]) -> Self {
        Self::Format(key, Vec::from(args))
    }
    pub fn show(&self, lang: Lang) -> String {
        match self {
            Self::Label(key) => lang.get(*key).into(),
            Self::Town(name) => lang.town(name).into(),
            Self::Number(n) => n.to_string(),
            Self::Empty => String::new(),
            Self::Format(key, args) => {
                let parts: Vec<_> = args.iter().map(|a| a.show(lang)).collect();
                lang.fmt(*key, &parts.iter().map(String::as_str).collect::<Vec<_>>())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_and_names() {
        assert_eq!(Lang::preferred("it,pt-BR,en").tag(), "pt");
        assert_eq!(Lang::preferred("zh-Hans").tag(), "zh");
        assert_eq!(Lang::preferred("unknown"), Lang::EN);
        assert_eq!(Lang::preferred("fr-CA").town("CEDAR"), "CÈDRE");
        for i in 0..TAGS.len() {
            let l = Lang::at(i);
            for (j, town) in TABLE[Key::Anvil as usize..=Key::Zephyr as usize].iter().enumerate() {
                assert_eq!(town[i], l.town(town[0]));
                assert!(TABLE[Key::Anvil as usize..Key::Anvil as usize + j].iter().all(|a| a[i] != town[i]));
            }
        }
    }
}

//! The font pack contains complete HarfRust runs and their measured advances.
//! The order of runs is computed on the finished line, including numbers and key names.
use crate::{Lang, RUNS, Run};
use alloc::vec::Vec;
use unicode_bidi::{BidiInfo, Level};
include!("tokens.rs");
pub const MASK: &[u8] = include_bytes!("mask.bin");
pub const WIDTH: usize = 2048;
pub const HEIGHT: usize = MASK.len() / WIDTH;
const GLYPHS: &[u8] = include_bytes!("glyphs.bin");

fn lookup(l: Lang, word: &str) -> Option<Run> {
    let runs = RUNS[l.0 as usize];
    runs.binary_search_by_key(&word, |r| r.0).ok().map(|i| runs[i])
}

fn run(l: Lang, word: &str) -> Run {
    lookup(l, word).unwrap_or_else(|| {
        #[cfg(any(test, debug_assertions))]
        panic!("Unbaked text in {}: {word}", l.tag());
        #[cfg(not(any(test, debug_assertions)))]
        lookup(l, "?").unwrap()
    })
}

pub fn width(lang: Lang, s: &str) -> f32 {
    pieces(s).map(|p| run(lang, p).3 as f32).sum::<f32>() / (44. * 64.)
}

/// Fit a second line at a word boundary or between CJK characters.
pub fn split(lang: Lang, text: &str, max_em: f32) -> (&str, &str) {
    let total = width(lang, text);
    if total <= max_em {
        return (text, "");
    }
    let mut best = (total, 0);
    let mut left = 0.;
    let mut i = 0;
    for p in pieces(text) {
        if p == " " || p.starts_with(|c: char| ('\u{3040}'..='\u{9fff}').contains(&c)) {
            let score = (total * 0.5 - left).abs();
            if score < best.0 && i != 0 {
                best = (score, i)
            }
        }
        left += run(lang, p).3 as f32 / (44. * 64.);
        i += p.len();
    }
    if best.1 == 0 { (text, "") } else { (text[..best.1].trim_end(), text[best.1..].trim_start()) }
}

/// Emit rectangles in em units relative to the baseline, with atlas pixel coordinates.
pub fn paint(l: Lang, text: &str, mut rect: impl FnMut([f32; 4], [f32; 4])) {
    let mut x = 0.;
    let mut draw = |p: &str| {
        let (_, a, b, advance) = run(l, p);
        for glyph in GLYPHS[a..b].chunks_exact(12) {
            let n = |i: usize| i16::from_le_bytes([glyph[2 * i], glyph[2 * i + 1]]) as f32;
            rect([(x + n(4)) / 44., n(5) / 44., n(2) / 44., n(3) / 44.], [n(0), n(1), n(2), n(3)]);
        }
        x += advance as f32 / 64.;
    };
    if !l.rtl() {
        pieces(text).for_each(draw);
        return;
    }
    let info = BidiInfo::new(text, Some(Level::rtl()));
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for range in runs {
            if levels[range.start].is_rtl() {
                for word in pieces(&text[range]).collect::<Vec<_>>().into_iter().rev() {
                    draw(match word {
                        "(" => ")",
                        ")" => "(",
                        "[" => "]",
                        "]" => "[",
                        p => p,
                    });
                }
            } else {
                pieces(&text[range]).for_each(&mut draw)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_language_has_ink_and_fits_the_atlas() {
        for (i, _) in crate::TAGS.iter().enumerate() {
            let l = Lang::at(i);
            for label in crate::TABLE.iter() {
                let text =
                    (0..6).fold(alloc::string::String::from(label[i]), |s, n| s.replace(&alloc::format!("{{{n}}}"), "1234"));
                assert!(width(l, &text) > 0.);
                let mut count = 0;
                paint(l, &text, |b, [x, y, w, h]| {
                    assert!(b.iter().all(|x| x.is_finite()));
                    assert!(x + w <= WIDTH as f32 && y + h <= HEIGHT as f32);
                    count += 1;
                });
                assert!(count > 0, "{text}");
            }
        }
    }
}

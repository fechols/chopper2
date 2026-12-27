//! A stroke font for the HUD, drawn as lines (the HUD's `GL_LINES`): upper case, digits and punctuation,
//! ASCII 0x20 to 0x5F, with `^` and `_` drawn as up and down arrows.
//!
//! Each glyph is a few polylines on a 4 x 6 grid (x right, y up from the baseline): a string of points,
//! two digits each ("xy"), polylines separated by spaces. Every segment is two triangles through the GPU's
//! front end (`gpu/model/plum_geom.c`), so text is kept short.
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// Grid units across a glyph's cell (4 drawn, 2 of space), and up a line (6 drawn, 3 of space).
pub const ADVANCE: f32 = 6.0;
pub const LINE: f32 = 9.0;

/// The glyphs from ' ' (0x20) to '_' (0x5F).
const GLYPHS: [&str; 64] = [
    "",                                // ' '
    "2622 2120",                       // !
    "1615 3635",                       // "
    "1016 3036 0242 0444",             // #
    "453616050413334241301001 2026",   // $
    "0046 0516 3040",                  // %
    "4003051626353401103042",          // &
    "2625",                            // '
    "36252130",                        // (
    "16252110",                        // )
    "1135 1531 2026",                  // *
    "0343 2125",                       // +
    "2110",                            // ,
    "0343",                            // -
    "2021",                            // .
    "0046",                            // /
    "010516364541301001 0145",         // 0
    "152620 1030",                     // 1
    "05163645440040",                  // 2
    "05163645443323 334241301001",     // 3
    "30360242",                        // 4
    "460603334241301001",              // 5
    "36160501103041423303",            // 6
    "064610",                          // 7
    "13051636453313 130110304133",     // 8
    "10304145361605041343",            // 9
    "2122 2425",                       // :
    "2425 2210",                       // ;
    "450341",                          // <
    "0242 0444",                       // =
    "054301",                          // >
    "05163645442322 2120",             // ?
    "41301001051636454323223243",      // @
    "000516364540 0343",               // A
    "00063645443303 3342413000",       // B
    "4536160501103041",                // C
    "00062644422000",                  // D
    "46060040 0333",                   // E
    "460600 0333",                     // F
    "45361605011030414323",            // G
    "0006 4046 0343",                  // H
    "1636 2620 1030",                  // I
    "2646 464130100102",               // J
    "0006 460340",                     // K
    "060040",                          // L
    "0006244640",                      // M
    "00064046",                        // N
    "010516364541301001",              // O
    "00063645443303",                  // P
    "010516364541301001 2240",         // Q
    "00063645443303 2340",             // R
    "453616050413334241301001",        // S
    "0646 2620",                       // T
    "060110304146",                    // U
    "062046",                          // V
    "0600234046",                      // W
    "0046 0640",                       // X
    "062346 2320",                     // Y
    "06460040",                        // Z
    "36161030",                        // [
    "0640",                            // \
    "16363010",                        // ]
    "2026 042644",                     // ^ (an up arrow)
    "2620 022042",                     // _ (a down arrow)
];

/// The segments of character `c` (lower case drawn as upper; anything else as '?'), in grid units.
pub fn segments(c: char) -> impl Iterator<Item = ((f32, f32), (f32, f32))> {
    let c = c.to_ascii_uppercase();
    let g = if (' '..='_').contains(&c) { GLYPHS[c as usize - 0x20] } else { GLYPHS['?' as usize - 0x20] };
    g.split(' ').flat_map(|poly| {
        // Borrow adjacent coordinate pairs directly. The instrument strip and
        // HUD both use this path, with hundreds of strokes per picture.
        let point = |p: &[u8]| ((p[0] - b'0') as f32, (p[1] - b'0') as f32);
        poly.as_bytes().windows(4).step_by(2).map(move |w| (point(w), point(&w[2..])))
    })
}

/// How many segments `text` draws.
pub fn cost(text: &str) -> usize {
    text.chars().map(|c| segments(c).count()).sum()
}

/// The width of `text` at `scale` pixels a grid unit (its last glyph's trailing space not counted).
pub fn width(text: &str, scale: f32) -> f32 {
    (text.chars().count() as f32 * ADVANCE - 2.0).max(0.0) * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_on_its_grid_and_cheap() {
        for (k, g) in GLYPHS.iter().enumerate() {
            let c = (0x20 + k as u8) as char;
            for poly in g.split(' ').filter(|p| !p.is_empty()) {
                assert!(poly.len() % 2 == 0 && poly.len() >= 4, "{c:?}: polyline {poly}");
                for p in poly.as_bytes().chunks_exact(2) {
                    assert!((b'0'..=b'4').contains(&p[0]) && (b'0'..=b'6').contains(&p[1]), "{c:?}: point {}", core::str::from_utf8(p).unwrap());
                }
            }
            assert!(segments(c).count() <= 14, "{c:?}: {} segments", segments(c).count());
            if c != ' ' {
                assert!(segments(c).count() > 0, "{c:?} draws nothing");
            }
        }
    }

    #[test]
    fn text_costs_what_it_says() {
        assert_eq!(cost("A"), 6);
        assert_eq!(cost("a"), cost("A"));
        assert_eq!(cost("~"), cost("?"));
        // A typical radio line stays under a hundred segments.
        assert!(cost("WE TOOK DEPOT CEDAR") < 100, "{}", cost("WE TOOK DEPOT CEDAR"));
        assert_eq!(width("AB", 2.0), 20.0);
    }
}

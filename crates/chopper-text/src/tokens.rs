// Keep a joining word and all of its combining marks in the same shaping run.
// CJK characters, spaces, punctuation and HUD digits are independently reusable.
pub fn pieces(mut s: &str) -> impl Iterator<Item = &str> {
    fn word(c: char) -> bool {
        matches!(c, 'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{2ff}' | '\u{300}'..='\u{52f}' |
            '\u{590}'..='\u{5ea}' | '\u{620}'..='\u{65f}' | '\u{670}'..='\u{6d3}' |
            '\u{900}'..='\u{963}' | '\u{200c}' | '\u{200d}')
            && !matches!(c, '×' | '־')
    }
    core::iter::from_fn(move || {
        let ch = s.chars().next()?;
        let end = if word(ch) { s.find(|c: char| !word(c)).unwrap_or(s.len()) } else { ch.len_utf8() };
        let (part, rest) = s.split_at(end);
        s = rest;
        Some(part)
    })
}

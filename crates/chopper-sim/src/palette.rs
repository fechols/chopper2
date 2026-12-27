//! The C64's 16 colours as RGB: the stock ones (what the bakes match against), and the game's own, which
//! the C64 installs at boot where the firmware lets it (`target-c64/asm/palette.S`).
#[cfg(not(feature = "std"))]
#[allow(unused_imports)]
use chopper_nostd::prelude::*;

/// The palette impact's tooling uses (C64U-captured).
pub const PALETTE: [[u8; 3]; 16] = [
    [0, 0, 0],
    [247, 247, 247],
    [141, 47, 52],
    [106, 212, 205],
    [152, 53, 164],
    [76, 180, 66],
    [44, 41, 177],
    [239, 239, 93],
    [152, 78, 32],
    [91, 56, 0],
    [209, 103, 109],
    [74, 74, 74],
    [123, 123, 123],
    [159, 239, 147],
    [109, 106, 239],
    [178, 178, 178],
];

/// The game's palette: each stock colour's hue kept (the cockpit is baked against [`PALETTE`], and the
/// stock colours are what an older firmware shows), its saturation pulled down to a land's, a sea's and a
/// clear sky's. The sky (14) and the ground (5) are chosen as a pair: the haze is the two in a checkerboard
/// (`floor::HAZE_BYTE`), so their mean must lean blue and their brightnesses stay near, or the far ground
/// turns green and grainy. Sent as it stands (48 bytes, R G B a colour) by `asm/palette.S`; `tools/encode-splash.py`'s
/// `GAME_HEX` is the same table (`tests::splash_palette`), for the splash quantized to it.
pub const GAME: [[u8; 3]; 16] = [
    [0, 0, 0],
    [236, 236, 228],
    [132, 52, 44],
    [124, 176, 178],
    [122, 82, 128],
    [92, 128, 78],
    [38, 60, 98],
    [214, 200, 122],
    [150, 96, 52],
    [98, 78, 48],
    [186, 122, 110],
    [70, 72, 72],
    [120, 122, 120],
    [164, 208, 140],
    [120, 144, 216],
    [176, 178, 174],
];

/// [`GAME`] as a VICE palette file, which the Ultimates' file browser applies (`config/chopper.vpl`, written
/// by `chopper palette`): the same colours by hand on a firmware without the palette commands.
#[cfg(feature = "host")]
pub fn vpl() -> String {
    let mut s = String::from(
        "#\n# Chopper's palette (src/palette.rs GAME; written by `chopper palette`).\n\
         # The game sets it by itself on Ultimate firmware 3.15 and later; on an older one, apply this file\n\
         # from the file browser before starting it.\n#\n# R  G  B\n",
    );
    for c in GAME {
        s += &format!("{:02X} {:02X} {:02X}\n", c[0], c[1], c[2]);
    }
    s
}

/// Whether the host's pictures are drawn in [`GAME`] (`chopper --palette game`).
#[cfg(feature = "host")]
static SHOW_GAME: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "host")]
pub fn show_game(on: bool) {
    SHOW_GAME.store(on, core::sync::atomic::Ordering::Relaxed);
}

/// The palette the host's pictures are drawn in: the stock one, or the game's once [`show_game`] is set.
/// (The bakes always match against [`PALETTE`].)
#[cfg(feature = "host")]
pub fn shown() -> &'static [[u8; 3]; 16] {
    if SHOW_GAME.load(core::sync::atomic::Ordering::Relaxed) { &GAME } else { &PALETTE }
}

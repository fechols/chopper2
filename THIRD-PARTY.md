# Chopper 2 credits and licenses

Chopper 2 is distributed under the GNU General Public License, version 3 or later. See [LICENSE](LICENSE).

## Game and artwork

Fredric Echols developed Chopper 2 from his Chopper and DE25-Nano projects. The original Chopper simulation and island generator include MIT-licensed code (copyright 2026 Fredric Echols). Later additions are GPL-3.0-or-later. The simulation retains its C64 data formats. Live flight synthesizes the engine, rotor and cabin audio.

Chopper 3 supplied the war and logistics code, island models, smoke and flame sprites. The author created the source artwork with Ludo.ai on a paid plan, and the ground and material tiles in `assets/ground` and `assets/surface` with it likewise. The SID wrapper was adapted from IMPACT HD. The physical simulation uses the MIT-licensed Rapier bridge and ABI by Fredric Echols.

The MIT permission notice in `music/LICENSE.txt` also applies to the Chopper MIT portions, the bridge and the Zeus 2 cartridge SDK (copyright 2026 Fredric Echols). In the source tree the music notice is under `assets/music/` and the bridge notices are under `vendor/`.

## Soundtrack and speech

The ten original compositions in two takes each are copyright 2026 Fredric Echols. Created with Suno on a paid plan and released under the MIT license. The game uses 48 kHz, 128 kbps mono Ogg Opus downmixes of the author's stereo recordings.

The 1,142 English radio clips are generated speech from Piper. Bryce Beattie trained the three voices on public-domain recordings. News uses en_US-kristin-medium, good news uses en_US-bryce-medium and bad news uses en_US-norman-medium. See the voice license for attribution and the source voice index for the transcript. The clips are distributed under the game's license.

## Lettering

The glyph masks use Atkinson Hyperlegible, Noto and Noto CJK from the Zeus UI fonts under the SIL Open Font License. The three notices accompany the fonts in `crates/chopper-text` in the source tree and `fonts/` in the cartridge.

## Software

- Rapier 2D and 3D provide flight and road physics under Apache-2.0.
- resid-rs provides SID emulation under GPL-3.0-or-later.
- unicode-bidi, hashbrown, serde and postcard are available under MIT or Apache-2.0.
- bytemuck is available under Zlib, Apache-2.0 or MIT.
- zstd and zstd-safe provide build-time compression under BSD-3-Clause. zstd-sys includes Zstandard and bindings under BSD-3-Clause and BSD-2-Clause.
- Zeus 2 supplies the cartridge SDK. The player and build tools are separate from this game.

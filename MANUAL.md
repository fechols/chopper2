# Chopper 2 Flight Manual

Fly a helicopter over a living island, carry squads and supplies, and respond to radio calls as control of the island changes. The flight model runs at 120 Hz and the world updates at 60 Hz.

## The Zeus 2 Retro Game Console

[Zeus 2](https://github.com/fechols/zeus2) deliberately limits cartridge programs to 32-bit WebAssembly (`wasm32`), even on a 64-bit host. Chopper 2 uses Turbo to divide flight, rendering, audio and island simulation across the available CPU cores.

Each Turbo rank runs its own copy of the program with a private 4 GiB address space. Memory grows on demand. All ranks share one cartridge budget capped at 80% of the host's physical RAM. Chopper 2 can also run on a single rank.

## Build and play

Use matching Zeus 2 SDK and player builds that have `zeusLoadingProgress`, which the game calls to drive the console's loading bar. The SDK must also provide `<webpromise.h>` and the player the `web.v2` calls. Older releases with the synchronous SDK cannot build or play this cartridge.

1. Check out Zeus 2 next to this repository as `../zeus2`. Follow its build instructions and run `cargo build --locked --release -p zeus2` and `cargo build --locked --release -p zeus-cart --features tool` there.
2. Install Rust with rustup, [WASI SDK 35](https://github.com/WebAssembly/wasi-sdk/releases), Python 3.10 or later, and the Vulkan SDK tools `glslc` and `spirv-val`. Set `WASI_SDK` if you installed it outside the Zeus 2 SDK's default location.
3. Run the commands below from this directory on Linux or in Git Bash in a Visual Studio developer environment on Windows.

```sh
rustup toolchain install nightly-2026-11-09 --component rust-src
sh zeus2/build.sh
../zeus2/target/release/zeus2 build-zeus2/chopper2.zcart
```

Set `ZEUS2` to use another SDK checkout or `ZEUS_BIN` to select another directory containing `zeus2` and `zeus-cart`. The build bakes the island, compiles the shaders, packs the cartridge and validates it. The required art, speech, fonts and music are in ordinary Git files. No audio encoder is needed to build the game.

The twelve ground tiles in `assets/ground` are baked into `ground.ktx2`. The fifteen material tiles in `assets/surface` are baked into `surface.ktx2`. Nearby units, vehicles, buildings, trees and rocks use the material selected for each face in `crates/chopper2-render/src/surface.rs`.

The build copies both files from the checkout. After editing a tile, run `python3 assets/ground/bake.py` or `python3 assets/surface/bake.py` and rebuild. The bakers need NumPy, Pillow and the `ktx` command from [KTX-Software 4.4.2](https://github.com/KhronosGroup/KTX-Software/releases/tag/v4.4.2) on your PATH.

Each tile stores linear RGB multipliers in UASTC with nine mip levels from 256×256 to 1×1. The tiles are opaque. The manifest uses `"kind": "rgba"` to select BC7 on supported desktops and ASTC 4×4 on the Pi 5 for higher detail. The 27-layer array uses about 2.25 MiB of texture data in either format. Zeus 2 can also use ETC2 RGBA8 or uncompressed RGBA8.

The picture is 720 lines high and as wide as the display, from 16:9 through 32:9. A wider display shows more to the sides. The game reads the shape once at startup, so a window reshaped later shows the same picture inside bars.

## Controls

| Action | Keyboard | Controller |
| --- | --- | --- |
| Fly and bank | W S A D | Left stick |
| Turn and change altitude | Z C and R F | Right stick |
| Gun, missile, focus | Space, Shift, Ctrl | RT, RB, LT |
| Accept, skip, repeat radio message | E, Q, Tab | A, B, X |
| Cruise hold, autopilot | H, Backspace | Left stick click, Y |
| Night vision | N | Right stick click |
| Cockpit map | M | LB + B |
| Time trial, deck start | T, G | LB + X, LB + Y |
| Pause and settings | P | Start |

Use the pause menu to change the language, frame rate or radio speech. Settings persist between flights.

The table names an Xbox controller's buttons. The buttons are in the same places on any controller, and the hints on screen name them as the controller last used does.

| Xbox | PlayStation | Nintendo |
| --- | --- | --- |
| A, B, X, Y | ✕, ○, □, △ | B, A, Y, X |
| LB, RB | L1, R1 | L, R |
| LT, RT | L2, R2 | ZL, ZR |
| Start | Options | + |

## Audio

The score uses **20 recordings** stored as 48 kHz mono Ogg Opus at 128 kbps. Each of ten themes has two takes. Flight shuffles the first six themes. Last Stand plays when your side holds less than a quarter of the occupied sites. A win plays Victory followed by Federation. A loss plays Horror. Ending music can finish across the automatic restart.

For simulated stereo, Zeus 2 uses its HRTF panners to place two virtual speakers one meter away at ear level, 30° to the left and right of center. Both play the same recording. A quieter copy passes through a 250 Hz high-pass filter and a 10 ms delay. The mixer adds this copy to one speaker and subtracts it from the other. This keeps the bass centered and cancels the delayed sound when the channels are mixed down to mono.

The radio builds sentences from **1,142 English clips** in 48 kHz mono Opus. See the [speech index](assets/voice/index.txt) for the transcripts. The build checks the index against both the game's vocabulary and the files on disk.

Incoming calls open with a soft click. Speech is heard as it was recorded. The receiver keeps a faint hiss between words and closes with a short burst of static. Rotor status and cargo reports come through the onboard intercom without these effects. With radio speech off, incoming calls still make a quiet squelch and onboard reports are silent. The HUD shows both kinds of messages.

Rank 2 mixes the sound when at least three ranks are available. Otherwise rank 0 handles it. Zeus 2 decodes the music and radio asynchronously on a native thread that the OS schedules independently. Web Audio schedules the clips and lowers the music and effects during speech. The mixer synthesizes the rotor, turbine, weather, island sounds and SID effects as you fly.

The packer splits each recording into independently decodable Ogg streams of about half a second. It copies the Opus packets and includes 80 ms of pre-roll at each interior boundary. The decoder skips the first 75 ms of that pre-roll and the mixer uses the remaining 5 ms to crossfade between sections. Both speakers share the same decoded audio and clock. Only a few seconds of decoded music are needed at a time.

## Checks

For a repeatable Zeus rendering workload, build with
`CHOPPER_FIXED_QUALITY=standard sh zeus2/build.sh` or use `reduced`.
This produces `build-zeus2/chopper2-fixed-standard.zcart` or
`build-zeus2/chopper2-fixed-reduced.zcart`. Both use 720p with bicubic scaling
and keep the chosen detail through pauses and rate changes. Frame timing and
GPU queries still run. Discard runs reporting a benchmark geometry limit.
Use fresh saves for 60 Hz flight. Leave the variable unset for normal adaptive
play and for pipeline recording.

Run the ordinary build first. The headless tests use a Vulkan device and temporary saves. Run timing tests on an idle machine.

```sh
cargo test --locked --workspace --exclude chopper2 --lib
python3 zeus2/check.py smoke
python3 zeus2/check.py ranks

CHOPPER_SCENARIO=audio sh zeus2/build.sh
python3 zeus2/check.py audio

CHOPPER_SCENARIO=physics sh zeus2/build.sh
python3 zeus2/check.py physics

CHOPPER_SCENARIO=integration sh zeus2/build.sh
CHOPPER_SCENARIO=delay sh zeus2/build.sh
python3 zeus2/check.py integration
```

The audio check decodes every radio clip and music section in the player. It measures speech, closing static, silence and the speech-off cue from the receiver output. It also checks that the virtual speakers produce a centered signal and that the delayed sound arrives 480 samples later and cancels in mono. Integration compares the same inputs at 30, 60 and 120 FPS, then tests a slow renderer with a separate presentation rank. Reports, logs and screenshots go to `build-zeus2/`.

## License

See [LICENSE](LICENSE) and [credits and third-party notices](THIRD-PARTY.md).

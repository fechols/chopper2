"""Pack Chopper 2 with the Zeus 2 SDK."""
import argparse
import json
import os
from pathlib import Path
from soundtrack import pack_music
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parent.parent
out = root / "build-zeus2"
port = root / "zeus2"
assets = root / "assets"


def require(path):
    with path.open("rb") as source:
        header = source.read(64)
    if not header or (path.suffix == ".opus" and not (header.startswith(b"OggS") and b"OpusHead" in header)):
        raise ValueError(f"missing asset content in {path}")


def shader(name, dest):
    glslc = os.getenv("GLSLC", "glslc")
    path = port / "shaders" / name
    subprocess.run([glslc, "--target-env=vulkan1.3", "--target-spv=spv1.6", "-O", path, "-o", dest], check=True)
    subprocess.run([os.getenv("SPIRV_VAL", "spirv-val"), "--target-env", "vulkan1.3", dest], check=True)


def stage(files):
    manifest = json.loads((port / "manifest.json").read_text(encoding="utf8"))
    if manifest["version"] != 3 or not manifest["turbo"]:
        raise ValueError("Chopper 2 needs a Zeus 2 Turbo cartridge")
    for name in manifest["shaders"]:
        shader(name.removesuffix(".spv"), files / name)
    for path in [out / "main.wasm", out / "world/island-v1.zst", port / "cover.ktx2",
                 assets / "sprites/smoke.rgba", assets / "ground/ground.ktx2", assets / "surface/surface.ktx2",
                 root / "LICENSE", root / "THIRD-PARTY.md"]:
        shutil.copyfile(path, files / path.name)
    (files / "fonts").mkdir()
    for name in ("OFL.txt", "Noto-OFL.txt", "NotoCJK-OFL.txt"):
        shutil.copyfile(root / "crates/chopper-text" / name, files / "fonts" / name)
    shutil.copyfile(root / "vendor/sues-rapier/LICENSE", files / "RAPIER-BRIDGE-LICENSE.txt")
    (files / "music").mkdir()
    pack_music(assets / "music", files / "music")
    # Use the game's index so a partially populated checkout cannot
    # silently produce a cartridge with missing radio messages.
    lines = (assets / "voice/index.txt").read_text(encoding="utf8").splitlines()
    clips = sorted(assets / line.split("\t", 1)[0] for line in lines if line.startswith("voice/"))
    if len(clips) != 1142 or clips != sorted((assets / "voice").glob("*/*.opus")):
        raise ValueError("radio clips do not match assets/voice/index.txt")
    for path in clips + [assets / "voice/LICENSE.txt", assets / "music/LICENSE.txt"]:
        require(path)
        dest = files / path.relative_to(assets)
        dest.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(path, dest)
    return manifest


def build(bin_dir, record):
    player, packer = bin_dir / "zeus2", bin_dir / "zeus-cart"
    scenario = os.getenv("CHOPPER_SCENARIO")
    stem = "chopper2" + ("-" + scenario if scenario else "")
    quality = os.getenv("CHOPPER_FIXED_QUALITY")
    if quality:
        if quality not in ("standard", "reduced") or record:
            raise ValueError("use standard or reduced for benchmarks and record pipelines with the ordinary game")
        stem += "-fixed-" + quality
    if scenario and (not scenario.isalnum() or record):
        raise ValueError("record pipelines with the normal game and use simple scenario names")
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        folder = Path(tmp)
        files = folder / "game"
        files.mkdir()
        manifest = stage(files)
        cart = folder / (stem + ".zcart")
        pipelines = port / manifest.pop("pipelines")

        def pack():
            (files / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf8")
            subprocess.run([packer, "pack", files, "-o", cart], check=True)

        if record:
            pack()
            report = out / "record.json"
            subprocess.run([player, cart, "--headless", "--seconds", "10", "--data", folder / "test",
                            "--dev-saves", "--report", report, "--screenshot", out / "record.png",
                            "--record-pipelines", folder / pipelines.name], check=True, stdout=subprocess.DEVNULL)
            stats = json.loads(report.read_text())
            if stats["errors"] or not stats["presented"] or not stats["audio_peak"] or \
                    "music: playing " not in stats["log"]:
                raise RuntimeError(f"recording failed, see {report}")
            require(folder / pipelines.name)

        manifest["pipelines"] = pipelines.name
        shutil.copyfile(folder / pipelines.name if record else pipelines, files / pipelines.name)
        pack()
        subprocess.run([packer, "validate", cart], check=True)
        if record:
            (folder / pipelines.name).replace(pipelines)
        dest = out / cart.name
        cart.replace(dest)
        print(dest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("mode", nargs="?", choices=["record"])
    args = parser.parse_args()
    build(args.bin.resolve(), args.mode == "record")

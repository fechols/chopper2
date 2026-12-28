"""Exercise a packed cartridge or check a stock player's fullscreen run."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

root = Path(__file__).resolve().parent.parent
out = root / "build-zeus2"
window = re.compile(
    r"controls ([\d.]+) Hz \(\d+ manual\), world ([\d.]+) Hz, rendering ([\d.]+) fps,"
    r" SID \d+ us/tick, (\d+) PCM frames missed"
)


def check(ok, what):
    if not ok:
        raise SystemExit(f"FAIL: {what}")


def read(path, end="seconds"):
    stats = json.loads(path.read_text(encoding="utf8"))
    check(stats["end_reason"] == end and not stats["exit_status"] and not stats["error"],
          f"{path}: {stats['end_reason']} {stats['error']}")
    for key in ("errors", "undeclared_pipelines"):
        check(stats[key] == 0, f"{path}: {key} = {stats[key]}")
    return stats


flight = re.compile(
    r"flight: (\d+) solves, ([\d.]+) Hz, (\d+) us/solve, input sequence (\d+), (\d+) gaps"
)
trace = re.compile(
    r"^sample (\d+) sequence (\d+) solved (\d+) world (\d+) "
    r"pose (\[.*?\]) velocity (\[.*?\]) rate (\[.*?\])$", re.M
)


def run(player, data, name, seconds, keys="", *, variant="", ranks=None, fixed=None):
    cart = out / f"chopper2{variant}.zcart"
    report = out / f"{name}.json"
    cmd = [player, cart, "--headless", "--dev-saves", "--data", data, "--report", report]
    if fixed:
        fps, frames = fixed
        cmd.extend(["--fixed-step", str(1000 / fps), "--frames", str(frames)])
    else:
        cmd.extend(["--seconds", str(seconds)])
    if ranks:
        cmd.extend(["--ranks", str(ranks)])
    if variant not in ("-physics", "-audio") and not fixed:
        cmd.extend(["--screenshot", out / f"{name}.png"])
    if keys:
        cmd.extend(["--input", keys])
    print(f"Running {name}", flush=True)
    with (out / f"{name}.log").open("wb") as log:
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=log, check=True, timeout=120)
    end = "game_exit" if variant in ("-physics", "-audio") else "frames" if fixed else "seconds"
    stats = read(report, end)
    # The report retains only the final 2 KiB of cartridge output.
    stats["log"] = (out / f"{name}.log").read_text(encoding="utf8")
    check(stats["title"] == "Chopper 2", "cartridge title")
    check("music: late link" not in stats["log"], f"{name}: music buffer ran dry")
    n = stats["startup"]["ranks"]
    check(n >= 1 and (not ranks or n <= ranks), f"{name}: {n} ranks")
    if variant == "-audio":
        check("radio: verified 1142 clips" in stats["log"], "radio library")
        check("radio: speech " in stats["log"] and "quiet cue" in stats["log"], "radio output")
        check("music: verified 20 takes, 8894 links, 213152640 frames" in stats["log"], "soundtrack")
        check("delay 480 samples, mono residue" in stats["log"], "music speaker output")
    elif variant == "-physics":
        check("Rapier flight and traffic checks passed" in stats["log"], name)
    elif not fixed:
        check(stats["presented"] and stats["image_sha256"] and
              stats["image_sha256"] != stats["first_image_sha256"], f"{name}: no moving picture")
        check(stats["audio_peak"] > 0 and re.search(r"music: playing music/(?:0[1-9]|10)-[ab]\.opus", stats["log"]), f"{name}: audio")
        percent = 100 if n < 4 else 150 if n < 8 else 200 if n < 16 else 400
        check(f"{n} CPUs | population {percent}%" in stats["log"], f"{name}: population")
        check(f"Turbo: {n} ranks, presenter {int(n > 1)}, mixer {2 if n > 2 else 0}, input 120 Hz"
              in stats["log"], f"{name}: rank roles")
    return stats


def integration(player, data):
    def replay(name, fps, keys, frames):
        stats = run(player, data, name, None, keys, variant="-integration", ranks=1, fixed=(fps, frames))
        log = trace.findall(stats["log"])
        states = {}
        for index, seq, solved, world, *vectors in log:
            i = int(index)
            check((int(seq), int(solved), int(world)) == (i, i, i // 2), f"{name}: step {i}")
            states[i] = [json.loads(v) for v in vectors]
            check([len(v) for v in states[i]] == [6, 3, 3], f"{name}: aircraft state")
        check(set(states) == ({1, 2, 60, 120} if frames > 3 else {1, 2}), f"{name}: samples")
        if frames > 3:
            # Frame zero supplies tick one. The last frame delivers any
            # remaining ticks through the endpoint of the one-second span.
            check(stats["input_ticks"] == 121, f"{name}: input clock")
        return states

    reference = None
    # Exercise both axes. At this point in the turn the rate limiter can
    # make two different inputs equivalent on a single axis.
    for fps in (30, 60, 120):
        state = replay(f"integration-{fps}", fps, f"0:up+right,{fps//2}:", fps + 1)
        if reference is not None:
            check(state == reference, f"{fps}: trajectory changed with frame rate")
        reference = state

    idle = replay("idle", 120, "", 3)
    first = replay("first", 120, "0:up+right,1:", 3)
    second = replay("second", 120, "1:up+right,2:", 3)
    check(first[1] == reference[1] != idle[1] == second[1], "first sample must already move the aircraft")
    check(len({json.dumps(s[2]) for s in (idle, first, second, reference)}) == 4,
          "both samples must influence the second solved pose")
    print("120 solves, 60 world ticks, identical trajectories and distinct half-tick responses")

    delayed = run(player, data, "delay", 14, variant="-delay", ranks=4)
    check(delayed["startup"]["ranks"] > 1, "slow-render check needs a separate presenter")
    check_clock(delayed, "delay")
    rows = window.findall(delayed["log"])
    check(rows and all(0 < float(row[2]) < 26 for row in rows), "missing renderer delay")


def check_clock(stats, name):
    rows = flight.findall(stats["log"])
    check(rows and all(int(steps) == 600 and abs(float(hz) - 120) < 2 and int(gaps) == 0
                       for steps, hz, _, _, gaps in rows), f"{name}: flight sample loss")
    check(re.search(r"[1-9]\d* residents, \d+ homes, [1-9]\d* animals in", stats["log"]),
          f"{name}: island")


def rank_matrix(player, data):
    limit = None
    for count in (64, 1, 2, 3, 4, 8, 16):
        if limit and count >= limit:
            break
        name = f"ranks-{count}"
        stats = run(player, data, name, 12, ranks=count)
        n = stats["startup"]["ranks"]
        if limit is None:
            limit = n
        check(n == min(limit, count), f"{name}: unexpected cap {n}")
        check_clock(stats, name)
        print(next(line for line in stats["log"].splitlines() if "CPUs |" in line))


def smoke(player, data):
    stats = run(player, data, "flight", 19)
    check_clock(stats, "flight")
    log = stats["log"]
    check("radio clips decoded" in log, "radio")
    check("residents," in log and "animals in" in log, "island")
    # Timed scripts can run through their initial frames during loading.
    # Time trial, manual controls, autopilot, deck start and cockpit map.
    # Allow the trial and demo to finish rebuilding before the next input.
    # The game intentionally discards controls from the loading screen.
    modes = run(player, data, "modes", 26,
                "390:lb+x,405:,630:up+rb,665:,720:y,735:,960:lb+y,975:,1080:lb+b,1095:,"
                "1120:right,1135:,1150:a,1165:,1240:lb+b,1255:")["log"]
    check(re.findall(r"flight mode (\d+)", modes) == ["1", "3", "2"], "flight modes")
    check(re.search(r"\([1-9]\d* manual\)", modes), "manual controls")
    # Pick French, 30 FPS (the game starts at 60) and radio off, then open the menu on a fresh launch.
    menu = run(player, data, "settings", 16,
               "375:start,382:,400:down,407:,425:a,432:,450:down,457:,475:right,482:,"
               "500:a,507:,526:down,533:,550:right,557:,575:down,582:,600:right,607:")["log"]
    check("target 30 FPS" in menu, "rate selection")
    saved = run(player, data, "reloaded", 12, "360:start,370:")["log"]
    check("radio clips decoded" not in saved, "radio preference")
    check(any(24 < float(fps) < 32 for _, _, fps, _ in window.findall(saved)), "saved frame rate")
    print(f"Check the French text in {out / 'reloaded.png'}")


def measure(path, rate, desktop):
    stats = read(path)
    check(desktop or (stats["fullscreen"] and stats["output"] == [1920, 1080] and 59 <= stats["refresh_hz"] <= 61),
          f"{path}: need a fullscreen 1080p 60 Hz display")
    # The player's whole-run rate counts fresh presents after its own
    # warmup. The game's independent five-second windows count renders.
    raw = path.with_suffix(".log").read_bytes()
    log = raw.decode("utf-16" if raw.startswith(b"\xff\xfe") else "utf8")
    # PowerShell can wrap long log records. The player also appends a
    # JSON report on stderr, so only parse the game's own text.
    log = " ".join(log.split())
    rows = window.findall(log)
    solves = flight.findall(log)
    check(min(len(rows), len(solves)) >= 14, f"{path}: need 10 seconds warmup and 60 seconds of flight")
    controls, world, fps, missed = zip(*(map(float, row) for row in rows[2:14]))
    counts, rates, costs, _, gaps = zip(*(map(float, row) for row in solves[2:14]))
    skipped = gaps[-1] - int(solves[1][-1])
    mean = sum(fps) / len(fps)
    print(f"{path.stem}: {stats['startup']['ranks']} ranks, {stats['fps']:.2f} presented FPS, "
          f"{mean:.2f} rendered FPS, {min(fps):.2f} lowest window, "
          f"{stats['interval_p99_us']/1000:.2f} ms p99 interval, "
          f"{stats['audio_underruns']} underruns, {max(missed):.0f} missed PCM frames")
    print(f"  {stats['input_ticks']} input ticks, {stats['input_missed']} host misses overall, "
          f"{stats['input_interval_p95_us']/1000:.2f} ms p95 input interval. Measured minute: "
          f"{sum(counts):.0f} solves at {sum(rates)/len(rates):.2f} Hz, "
          f"{sum(costs)/len(costs):.0f} us/solve, {skipped:.0f} gaps, "
          f"world {sum(world)/len(world):.2f} Hz")
    targets = {
        "simulation rate": (all(n == 600 for n in counts) and min(rates) >= 119
                            and min(controls) >= 119 and min(world) >= 59),
        "presentation rate": abs(stats["fps"] - rate) <= rate / 120,
        "render rate": abs(mean - rate) <= rate / 120 and min(fps) >= rate * .95,
        "audio": stats["audio_underruns"] == 0 and not any(missed),
        "missed input ticks": stats["input_missed"] == 0 and skipped == 0,
    }
    failures = [name for name, passed in targets.items() if not passed]
    check(not failures, f"{path}: {', '.join(failures)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="test", required=True)
    for test in ("smoke", "physics", "integration", "ranks", "audio"):
        sub = commands.add_parser(test)
        sub.add_argument("--player", type=Path, default=Path(os.getenv(
            "ZEUS_BIN", root.parent / "zeus2/target/release")) / "zeus2")
    sub = commands.add_parser("measure")
    sub.add_argument("reports", type=Path, nargs="+")
    sub.add_argument("--fps", type=int, choices=(30, 60), default=60)
    sub.add_argument("--desktop", action="store_true", help="allow windowed or non-60 Hz displays")
    args = parser.parse_args()
    if args.test == "measure":
        failures = []
        for report in args.reports:
            try:
                measure(report, args.fps, args.desktop)
            except SystemExit as error:
                failures.append(str(error))
        if failures:
            raise SystemExit("\n".join(failures))
    else:
        with tempfile.TemporaryDirectory(dir=out) as saves:
            if args.test == "audio":
                run(args.player.resolve(), saves, "audio", 100, variant="-audio", ranks=1)
            elif args.test == "physics":
                run(args.player.resolve(), saves, "physics", 25, variant="-physics")
            else:
                test = {"integration": integration, "ranks": rank_matrix, "smoke": smoke}[args.test]
                test(args.player.resolve(), saves)
    print("Checks passed")

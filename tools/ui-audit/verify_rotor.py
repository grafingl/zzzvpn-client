"""Check disk physics and actual WGPU output in the offline Windows fixture."""
import csv
from collections import namedtuple
from itertools import groupby
from math import cos, hypot, isfinite, pi, sin
from statistics import median

from PIL import Image, ImageChops, ImageStat

# Column order is shared with the audit-only trace_dial in rotor.rs.
Frame = namedtuple("Frame", """
    frame us sample phase commands x y radius pullX pullY held cancelled enabled
    clock phase_age core tracks ticks halo sparkle hover tiltX tiltY travel rim
    stem shoe fromX fromY shock closure seal shake retry cancel pool visible
    avgX avgY tangent radial speed arc0 arc4 arc7 depth0 depth1 depth4
""")


def read_frames(folder):
    with (folder / "rotor.csv").open(encoding="utf-8") as file:
        data = [Frame(*(v if i in (2, 3) else float(v) for i, v in enumerate(row))) for row in csv.reader(file)]
    assert data and all(f.frame == n and all(isfinite(x) for x in f[4:]) for n, f in enumerate(data))
    assert all(a.us < b.us for a, b in zip(data, data[1:]))
    assert all(0 <= f.visible <= f.pool <= 65 for f in data)
    assert all(f.phase == "Connected" or not (f.seal or f.closure) for f in data)
    assert all(f.phase == "Failed" or not f.shake for f in data)
    return data


def part(data, label, phase=None):
    rows = [f for f in data if f.sample == label and (phase is None or f.phase == phase)]
    assert rows, (label, phase)
    return rows


def runs(frames, predicate):
    return [list(items) for yes, items in groupby(frames, predicate) if yes]


def check_ring(folder, key, kind, cy=265.735):
    # Sample the centreline at half-degree intervals. A real seal has no
    # gaps, including the two moving yellow indices in the upper-right gap.
    with Image.open(folder / (key + ".png")) as im:
        rgb = im.convert("RGB")
        samples = [rgb.getpixel((int(222.8 + 98.7*sin(i*pi/360)), int(cy - 98.7*cos(i*pi/360)))) for i in range(720)]
    lime = [g > 204 and b < 100 and r < 209 for r, g, b in samples]
    if kind == "sealed":
        assert all(lime), (key, sum(lime))
    elif kind == "divided":
        assert 510 < sum(lime) < 595 and sum(v and not lime[i-1] for i, v in enumerate(lime)) == 8, key
    else:
        assert not any(lime), key


def still(folder, first, second):
    with Image.open(folder / (first+".png")) as a, Image.open(folder / (second+".png")) as b:
        assert ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is None, (first, second)


def resting(folder, data):
    frames = part(data, "idle")
    assert frames[-1].us - frames[0].us >= 25_000_000
    assert all(not (f.commands or f.hover or f.arc0 or f.arc4 or f.arc7 or f.travel) for f in frames)
    assert all(f.visible >= 6 and f.speed < 17 for f in frames)
    assert len({(f.x, f.y, f.radius) for f in frames}) == 1
    assert len(runs(frames, lambda f: f.sparkle > 0.1)) == 1
    peaks = [runs(frames, lambda f: getattr(f, field) > 0.98) for field in ("core", "tracks", "ticks", "halo")]
    assert len(peaks[0]) >= 2
    for i in range(2):
        peak = [p[i][0].clock for p in peaks]
        assert peak == sorted(peak) and 0.70 < peak[-1]-peak[0] < 1.15, peak
    # One full rise, fall and dwell after the first peak.
    zeros = runs(frames, lambda f: f.core < 0.0001)
    assert len(zeros) >= 2 and zeros[0][-1].clock-zeros[0][0].clock > 1.0
    crest = max(peaks[0][1], key=lambda f: f.core).clock
    assert 3.0 < crest - zeros[0][-1].clock < 4.1
    assert 4.0 < zeros[1][0].clock - crest < 6.1
    with Image.open(folder/"crest.png") as on, Image.open(folder/"rest.png") as off:
        lit, dim = on.convert("L"), off.convert("L")
        for area, minimum in [((184, 134, 265, 154), 12),     # penumbra
                              ((148, 178, 199, 217), 6),      # grooves
                              ((196, 319, 243, 326), 18)]:    # lower bevel
            gain = ImageStat.Stat(lit.crop(area)).mean[0] - ImageStat.Stat(dim.crop(area)).mean[0]
            assert gain > minimum, (area, gain)
        box = ImageChops.difference(on.convert("RGB"), off.convert("RGB")).getbbox()
        assert box[0] > 28 and box[1] > 60 and box[2] < 420 and box[3] < 387, box


def gestures(folder, data, state):
    for key in ("base", "outside", "near", "flicked", "edge", "returned", "corner-release", "blurred"):
        state(key, "state=Disconnected", "toggles=0")
    for key, phase, count in (("starting", "Connecting", 1), ("stopped", "Disconnected", 2),
                              ("cancelled", "Disconnected", 2), ("key-on", "Connecting", 3),
                              ("key-off", "Disconnected", 4)):
        state(key, "state="+phase, f"toggles={count}")
    assert [k for k, _ in groupby(f.commands for f in data)] == [0, 1, 2, 3, 4]
    assert all(f.phase not in ("Connected", "Failed") and not f.seal for f in data)
    for key in ("starting", "stopped", "edge"):
        check_ring(folder, key, "plain")
    assert all(not (f.travel or f.held or f.shock or f.commands) for f in part(data, "corner"))
    corner = part(data, "corner-release")
    rebound = [f for f in corner if not f.held]
    assert min(f.pullY for f in rebound) < -3 and max(f.pullY for f in rebound) > 0.1
    near = part(data, "proximity")[-1]
    assert 1.1 < (350-near.x)/near.radius < 1.25 and 0.06 < near.hover < 0.5
    sweep = part(data, "sweep")
    assert max(f.tiltX for f in sweep) > 0.6 and min(f.tiltX for f in sweep) < -0.6
    cross = next(i for i, f in enumerate(sweep) if f.tiltX < 0)
    assert abs(sweep[cross].tiltX - sweep[cross-1].tiltX) < 0.18
    flick = part(data, "flick")
    slow = part(data, "returning")
    for seq in (flick, slow, part(data, "lost-focus")):
        assert any(f.cancelled and f.held for f in seq)
        assert not seq[-1].held and hypot(seq[-1].pullX, seq[-1].pullY) < 0.10
        assert not any(f.commands for f in seq)
    for seq in (flick, slow):
        peak = max(hypot(f.pullX, f.pullY) for f in seq)
        assert 6 <= peak <= 10.1, peak
    assert len(runs(flick, lambda f: f.pullX < -0.18)) == 1
    assert min(f.pullX for f in slow) > -0.18
    assert max(f.depth1 for f in flick) > 2.0 * max(f.depth4 for f in flick)
    assert 2.0 <= 2.85 * max(f.travel for f in flick) <= 4.0
    assert max(abs(f.stem-f.shoe)*0.74 for f in flick) < 1.0

    def start(name):
        return next(f.us for f in flick if getattr(f, name) >= 0.35)
    # Frame-quantised observation; the exact sub-step delay is tested in Rust.
    delay = (start("shoe") - start("stem"))/1000
    assert 20 <= delay <= 68 and start("rim") > start("travel"), delay
    assert max(f.cancel for f in part(data, "abort")) > 0.5
    keys = [f for f in part(data, "keyboard") if f.commands == 3 and f.shock > 0.1]
    assert keys and all(f.fromX == f.fromY == 0 for f in keys)


def events(folder, data, state):
    for key in ("existing", "resumed", "flash", "settled", "again"):
        state(key, "state=Connected")
        check_ring(folder, key, "sealed" if key in ("flash", "again") else "divided")
    state("stop", "state=Disconnecting")
    state("error", "state=Failed")
    state("retry", "state=Connecting")

    def warning(key):
        state(key, "state=Failed", "toggles=0")
        with Image.open(folder/(key + ".png")) as im:
            pixels = im.convert("RGB")
            red = [(x, y) for y in range(218, 316) for x in range(175, 271)
                   if pixels.getpixel((x, y))[0] > 220 and max(pixels.getpixel((x, y))[1:]) < 110]
            assert len(red) > 1600
            return [sum(coord)/len(coord) for coord in zip(*red)]
    x1, y1 = warning("held-error")
    x2, y2 = warning("relaxed-error")
    assert 0.6 < x1-x2 < 2.5 and 3.0 < y1-y2 < 5.2, (x1-x2, y1-y2)
    state("interrupted", "state=Disconnected")
    for key in ("stop", "error", "retry", "interrupted"):
        check_ring(folder, key, "plain")
    assert "tray ms=1520 frames=0" in (folder / "check.log").read_text(encoding="utf-8").splitlines()
    restored = part(data, "restored")
    assert all(not f.seal and not f.closure for f in restored)
    gaps = [(b.us-a.us, b.clock-a.clock) for a, b in zip(restored, restored[1:])]
    elapsed, animation = max(gaps)
    assert elapsed > 1_500_000 and 0 <= animation < 0.1
    assert max(f.phase_age for f in part(data, "fast", "Connecting")) < 0.22
    for stage in ("fast", "automatic"):
        online = part(data, stage, "Connected")
        assert len(runs(online, lambda f: f.closure > 0.5)) == 1
        assert max(f.closure for f in online) > 0.99
        assert online[-1].closure == online[-1].seal == 0
    failed = part(data, "dropped", "Failed")
    assert len(runs(failed, lambda f: f.shake > 0.65)) == 1
    assert all(f.phase_age < 0.24 or not f.shake for f in failed)
    assert all(f.retry and not f.shock and f.arc0 <= 0.641 for f in part(data, "automatic", "Connecting"))
    cancelled = part(data, "waiting")
    assert max(f.cancel for f in cancelled) > 0.6
    assert all(not f.closure and not f.seal and not f.shake for f in cancelled)


def prolonged(folder, data, state):
    for key in ("first", "second", "long", "reduced", "reduced-again"):
        state(key, "state=Connecting", "double=true")
    state("release", "state=Disconnecting")
    state("white", "state=Disconnected")
    for key in ("closure", "divided", "reduced-on", "reduced-still"):
        state(key, "state=Connected")
        check_ring(folder, key, "sealed" if key == "closure" else "divided", cy=238.2)
    for key in ("first", "second", "long", "reduced", "release", "white"):
        check_ring(folder, key, "plain", cy=238.2)
    wait = part(data, "starting", "Connecting")
    assert wait[-1].phase_age >= 6.5
    pulses = []
    for field in ("arc0", "arc4", "arc7"):
        groups = runs(wait, lambda f: getattr(f, field) > 0.70)
        assert len(groups) == 2, field
        first, second = [max(group, key=lambda f: getattr(f, field)).phase_age for group in groups]
        assert 0.30 < second-first < 0.42, (first, second)
        pulses.append(first)
    assert pulses[0] < pulses[1] < pulses[2] < 0.67
    cruise = [f for f in wait if f.phase_age > 1.2]
    assert all(max(f.arc0, f.arc4, f.arc7) < 0.65 and not f.shock for f in cruise)
    # Independent of colour: drift, sustained tangential flow, burst, settling.
    assert median(f.speed for f in part(data, "steady")) < 14
    assert median(f.tangent for f in cruise) > 30 and median(f.visible for f in cruise) > 15
    active = part(data, "confirmed", "Connected")
    assert max(f.radial for f in active) > 12 and active[-1].tangent < 24
    assert len(runs(active, lambda f: f.seal > 0.1)) == 1
    release = part(data, "releasing", "Disconnecting")
    assert min(f.radial for f in release) < -12 and release[0].tangent > release[-1].tangent
    assert not any(f.speed or f.closure or f.shake or f.arc0 for f in part(data, "reduced"))
    still(folder, "reduced", "reduced-again")
    still(folder, "reduced-on", "reduced-still")


def verify(case, folder, state):
    frames = read_frames(folder)
    if case == "power-rest":
        resting(folder, frames)
    elif case == "power-gesture":
        gestures(folder, frames, state)
    elif case == "power-events":
        events(folder, frames, state)
    elif case == "power-long":
        prolonged(folder, frames, state)
    elif case == "power-disabled":
        for key in ("disabled", "no-grab"):
            state(key, "state=Disconnecting", "toggles=0")
        locked = part(frames, "unavailable")
        assert all(not (f.enabled or f.held or f.shock or f.hover or f.core or f.pullX or f.pullY or f.travel)
                   for f in locked)
        for key in ("waiting", "bright", "right", "left", "edge", "back", "select", "incomplete", "exit"):
            state(key, "state=Disconnected", "toggles=0", "B=None")
        state("back", "modal=None")
        state("select", "modal=Some(Quick)")
        state("incomplete", "double=true")
        state("exit", "modal=Some(Pick(Exit))")
        assert all(not f.commands for f in frames)
        picker = part(frames, "picker", "Disconnected")
        assert all(f.enabled for f in picker)
        assert max(f.halo for f in picker) > 0.9 and max(f.core for f in picker) > 0.95
        assert max(f.visible for f in picker) > 5
        assert part(frames, "right")[-1].tiltX > 0.78 and part(frames, "left")[-1].tiltX < -0.78
        assert part(frames, "incomplete")[-1].hover > 0.98
        assert 6 <= max(hypot(f.pullX, f.pullY) for f in part(frames, "pull")) <= 10.1
        check_ring(folder, "bright", "plain")
        # Confirm actual light output in addition to the spring samples.
        with Image.open(folder/"bright.png") as on, Image.open(folder/"waiting.png") as off:
            region = (184, 134, 265, 154)
            mean = lambda pic: ImageStat.Stat(pic.convert("L").crop(region)).mean[0]
            assert mean(on) - mean(off) > 12
    elif case == "power-zoom":
        for key in ("single", "chain", "waiting", "confirmed", "day", "night", "stopping", "stopped", "saver"):
            state(key, "ppp=1.75", "light="+str(key in ("chain", "waiting", "confirmed", "day")).lower())
        state("chain", "double=true")
        state("confirmed", "state=Connected")
        state("day", "double=true")
        # A half physical pixel at 175% rounds either way across Win32 backends.
        with Image.open(folder/"day.png") as screen:
            assert abs(screen.width - 754*1.75) <= 0.5 and abs(screen.height - 558*1.75) <= 0.5
        state("night", "double=false")
        state("stopped", "state=Disconnected")
        still(folder, "saver", "still")
        assert all(f.speed == 0 and not f.travel for f in part(frames, "eco"))
        for key, x, r in (("portrait", 222.8, 107.24), ("wide", 187.5, 104.5)):
            segment = part(frames, key)
            assert abs(segment[0].x - x) < 1 and abs(segment[0].radius - r) < 1

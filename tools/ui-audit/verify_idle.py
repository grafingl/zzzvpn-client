"""Checks for the moving black hole in isolated, offline captures."""
from collections import namedtuple
import csv
from math import hypot, isfinite
from statistics import median

from PIL import Image, ImageChops
from verify_black_hole import black_core, coordinates, still_frame

Sample = namedtuple("Sample", """
    index chapter time cx cy disk_x disk_y left right boost top front
    flash_l flash_r live dust visible phase join_l join_r particles
""")
Particle = namedtuple("Particle", "generation progress x y alpha depth spark life")
Shot = namedtuple("Shot", "sample us pair x y k dpi velocity")


def read_stream(folder):
    with (folder/"motion.csv").open(encoding="utf-8") as file:
        motion = {int(r[0]): r for r in csv.reader(file)}
    with (folder/"selector.csv").open(encoding="utf-8") as file:
        geometry = {int(r[0]): r for r in csv.reader(file)}
    result = []
    with (folder/"stream.csv").open(encoding="utf-8") as file:
        for index, name, *fields in csv.reader(file):
            nums = [float(x) for x in fields]
            assert len(nums) == 18+14*8 and all(map(isfinite, nums))
            points = [Particle(*nums[i:i+8]) for i in range(18, len(nums), 8)]
            sample = Sample(int(index), name, *nums[:18], points)
            assert abs(sample.cx) <= 0.025 and abs(sample.cy) <= 0.015
            row = motion[sample.index]
            if sample.index not in geometry:
                continue
            g = geometry[sample.index]
            assert g[2] == name and row[2] == name
            assert abs(float(g[7])-sample.phase) <= 0.000002
            result.append(Shot(sample, int(row[1]), row[4] == "true", *map(float, g[8:12]), float(g[6])))
    assert result
    return result


def group(frames, name):
    seq = [r for r in frames if r.sample.chapter == name]
    assert seq, name
    return seq


def dynamics(frames):
    """Check that the particles, phases and velocity survive command changes."""
    for prev, cur in zip(frames, frames[1:]):
        a, b = prev.sample, cur.sample
        step = b.time - a.time
        assert -0.000001 <= step < 0.18
        if not (a.live and b.live and a.visible and b.visible):
            continue
        assert hypot(a.cx-b.cx, a.cy-b.cy) <= 0.021*step+0.00001
        for first, last in zip(a.particles, b.particles):
            if last.generation == first.generation:
                assert first.progress <= last.progress+0.00001
                assert last.progress-first.progress <= 2.0*step/first.life+0.00001
                if first.alpha*last.alpha > 0.001:
                    assert abs(last.x) <= abs(first.x)+0.0002
            else:
                assert last.generation == first.generation+1
                assert first.progress > 0.90 and last.progress < 0.11
        if prev.pair != cur.pair:
            assert abs(a.phase-b.phase) < 0.18
            assert abs(a.boost-b.boost) < 0.38


def color_profile(im, geom, side):
    # A quiet row above the lettering, clear of the icon and the slashes.
    x, y, k = geom
    start = x + (65 if side else -141)*k
    pixels = im.load()
    return [median(pixels[round(start+i*k), round(y-h*k)][2] for h in (12, 13, 14, 15))
            for i in range(108)]


def displacement(a, b):
    # Least squares over a family of horizontal offsets in logical pixels.
    def cost(dx):
        offsets = range(max(0, -dx), min(len(a), len(a)-dx))
        return sum((a[u]-b[u+dx])**2 for u in offsets)/len(offsets)
    return min(range(-41, 42), key=cost)


def quiet_pixels(folder, a, b):
    with Image.open(folder/(a+".png")) as before, Image.open(folder/(b+".png")) as after:
        assert ImageChops.difference(before.convert("RGB"), after.convert("RGB")).getbbox() is None, (a, b)


def default_case(folder, frames, states, state):
    clear = group(frames, "clear")
    assert all(f.sample.live and not f.sample.dust and not f.pair for f in clear)
    profiles = [[], []]
    for key in ("ordinary", "lift", "bend", "crest", "fall", "edge"):
        state(key, "double=false")
        im = still_frame(folder, key, states[key], False)
        for side in (0, 1):
            profiles[side].append(color_profile(im, coordinates(folder, key, 1.), side))
    for side, samples in enumerate(profiles):
        assert median(max(c)-min(c) for c in zip(*samples)) > (22 if side else 55)
        delta = [displacement(a, b) for a, b in zip(samples, samples[1:])]
        assert sum(d*(1 if not side else -1) > 4 for d in delta) >= 3, (side, delta)
    state("retained", "double=true", "A=Some(10) B=Some(1)")
    turn = group(frames, "interrupt")
    assert 0.2 < min(f.sample.phase for f in turn) < 0.70
    assert turn[-1].sample.phase == 1 and max(f.sample.boost for f in turn) > 0.40
    reduced = group(frames, "low-motion")
    assert {f.pair for f in reduced} == {True, False}
    assert all(f.sample.phase == float(f.pair) and not f.sample.live for f in reduced)
    for f in reduced + group(frames, "eco"):
        s = f.sample
        assert not any([s.dust, s.boost, s.cx, s.cy, s.disk_x, s.disk_y, s.flash_l, s.flash_r])
        assert all(g.alpha == 0 for g in s.particles)
    for key in ("snap", "snap-pair", "saver"):
        state(key, "double="+str(key == "snap-pair").lower())
        quiet_pixels(folder, key, key+"-still")
    # Local shading remains while all moving layers are paused.
    x, y, k = coordinates(folder, "snap", 1.)
    with Image.open(folder/"snap.png") as im:
        rgb = im.convert("RGB")
        black_core(rgb, (x, y, k), "snap")
        rim = [rgb.getpixel((round(x), round(y-h))) for h in (21, 22)]
        assert any(r > b+7 and r > 20 for r, g, b in rim), rim


def pause_case(folder, frames):
    lines = (folder/"check.log").read_text(encoding="utf-8").splitlines()
    for entry in ("minimized ms=1440 frames=0", "tray ms=1520 frames=0"):
        assert entry in lines
    for name in ("minimized", "tray", "away"):
        seq = group(frames, name)
        a, b = max(zip(seq, seq[1:]), key=lambda pair: pair[1].us-pair[0].us)
        assert b.us-a.us > 1_300_000, name
        assert b.sample.time == a.sample.time and a.sample.particles == b.sample.particles, name
    assert frames[-1].sample.time > frames[0].sample.time+1


def dpi_case(folder, states, state):
    for key in states:
        pair = key in ("pair100", "first200", "next200", "third200", "narrow-pair", "wide-pair", "wide-later")
        state(key, "double="+str(pair).lower(), "ppp=1.00" if key.endswith("100") else "ppp=2.00")
        still_frame(folder, key, states[key], pair)
    for first, last, dpi in [("first100", "next100", 1), ("first200", "next200", 2),
                             ("narrow200", "narrow-again", 2), ("wide-pair", "wide-later", 2)]:
        geom = coordinates(folder, first, dpi)
        with Image.open(folder/(first+".png")) as a, Image.open(folder/(last+".png")) as b:
            for side in (0, 1):
                u, v = [color_profile(im, geom, side) for im in (a, b)]
                assert sum(abs(l-r)>5 for l, r in zip(u, v)) > 8, (first, side)


def verify(case, folder, states, state):
    frames = read_stream(folder)
    dynamics(frames)
    if case == "black-hole-idle":
        default_case(folder, frames, states, state)
    elif case == "black-hole-pause":
        pause_case(folder, frames)
    else:
        dpi_case(folder, states, state)

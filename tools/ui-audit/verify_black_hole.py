"""Verify the painted switch, its actual hit targets and its frame clock."""
import csv
from collections import namedtuple
from itertools import groupby
from math import ceil, floor, isfinite
from statistics import median
import re

from PIL import Image


Frame = namedtuple("Frame", "index us chapter pair epoch position velocity phase x y scale dpi")


def trace(folder):
    with (folder / "selector.csv").open(encoding="utf-8") as file:
        frames = [Frame(int(i), int(t), name, pair == "true", int(epoch), *map(float, values))
                  for i, t, name, pair, epoch, *values in csv.reader(file)]
    assert frames and all(all(map(isfinite, r[5:])) and 0 <= r.phase <= 1 for r in frames)
    for a, b in zip(frames, frames[1:]):
        assert b.index > a.index and b.us > a.us
        # The target can flip on any frame. It must not teleport the fill.
        if b.chapter == "low-motion":
            assert b.phase == float(b.pair) and b.velocity == 0
        else:
            assert abs(b.phase-a.phase) <= 4.65 * (b.us-a.us)/1e6 + 0.012, (a, b)
        assert abs(a.x-b.x) < 0.02 and abs(a.scale-b.scale) < 0.002
    return frames


def coordinates(folder, key, dpi):
    lines = (folder/(key+".targets")).read_text(encoding="utf-8").splitlines()
    def target(title):
        rows = [r for r in lines if r.endswith(" "+title)]
        assert len(rows) == 1, (key, title, rows)
        return tuple(float(x)*dpi for x in rows[0].split()[:2])
    (a, y), (b, z) = target("Обычный"), target("Двойной VPN")
    assert a < b and y == z
    scale = (b-a)/207.75
    return (a+b)/2, y + 0.1*scale, scale


def moving_center(im, target, key):
    # The target list is sampled before egui presents the requested frame.
    # Measure the actual vertical position of the moving track on that frame,
    # independently of the illuminated core. Its horizontal join is fixed.
    x, y, k = target
    pixels = im.load()
    centers = []
    for side in (-1, 1):
        for i in range(ceil(62*k), floor(90*k)):
            column = round(x)+side*i
            rows = [j for j in range(round(y-26*k), round(y+26*k))
                    if pixels[column, j][0] > 170 and pixels[column, j][1] > 148 and pixels[column, j][2] < 95]
            if rows and abs(rows[-1]+1-rows[0]-38*k) <= 1.7:
                centers.append((rows[0]+rows[-1]+1)/2)
    assert len(centers) >= 5 and abs(median(centers)-y) < 7*k, (key, target, centers)
    return x, median(centers), k


def cavity(im, center, key):
    x, y, k = center
    # Deep blue facets and the cool horizon must remain distinct from the
    # luminous rim at all scales, across themes and throughout a switch.
    samples=[im.getpixel((u,v)) for u in range(ceil(x-10*k),floor(x+10*k))
             for v in range(ceil(y-10*k),floor(y+3*k))]
    assert sum(b>r+28 and b>g+5 for r,g,b in samples)>len(samples)*0.46,(key,"missing blue interior")
    assert max(g for r,g,b in samples)-min(g for r,g,b in samples)>32,(key,"flat horizon")
    shell=[im.getpixel((u,v)) for u in range(ceil(x-22*k),floor(x+22*k))
             for v in range(ceil(y-25*k),floor(y+2*k))]
    assert sum(b>132 and r>150 and g<r-22 for r,g,b in shell)>3*k*k,(key,"pink rim")
    assert sum(b>169 and g>141 and r<g-30 for r,g,b in shell)>3*k*k,(key,"cyan rim")


def bridge(im, center, left, right, key):
    """Trace one connected foreground path through the lower third."""
    x0, y0, k = center
    start, stop = round(x0+left*k), round(x0+right*k)
    top, bottom = round(y0-2*k), round(y0+17*k)
    pixels = im.load()
    # Separate the warm ribbon from the white face behind the lower return.
    lit = {(x, y) for x in range(start, stop+1) for y in range(top, bottom)
           if pixels[x, y][0] > 170 and pixels[x, y][1] > 145
           and pixels[x,y][0]-pixels[x,y][2] > 20}
    stack = [p for p in lit if p[0] == start]
    seen = set(stack)
    while stack:
        x, y = stack.pop()
        for u in range(x-1, x+2):
            for v in range(y-1, y+2):
                if (u, v) in lit and (u, v) not in seen:
                    seen.add((u, v))
                    stack.append((u, v))
    assert seen and max(x for x, _ in seen) == stop, (key, "broken stream")
    heights = [y-y0 for x, y in seen if x == round(x0)]
    assert min(heights) >= 3*k and max(heights) <= 15*k, (key, heights)


def still_frame(folder, key, info, pair):
    dpi = float(re.search(r"ppp=([0-9.]+)", info)[1])
    center = coordinates(folder, key, dpi)
    x, y, k = center
    with Image.open(folder/(key+".png")) as opened:
        im = opened.convert("RGB")
    cavity(im, center, key)
    bridge(im, center, -26 if pair else -51, 42 if pair else 26, key)
    pixels = im.load()

    def sample(l, t, r, b):
        return [pixels[u, v] for u in range(ceil(x+l*k), floor(x+r*k))
                for v in range(ceil(y+t*k), floor(y+b*k))]

    def gold(p):
        # Both the warm body and the lemon crest are selected material.
        # Neither the graphite feed nor white text has this chroma.
        return p[0] >= 212 and p[1] > 175 and p[0]-p[2] > 85

    for side, (lo, hi) in enumerate(((-141, -57), (77, 179))):
        word = sample(lo, -10, hi, 7)
        active = side == int(pair)
        paper = "light=true" in info
        contrast = sum(max(p)<100 if active else max(p)<130 if paper else min(p)>140 for p in word)
        if paper and not active:
            assert sum(min(p)>185 for p in word) > 0.35*len(word), (key,side,"dark material on light theme")
        assert contrast > len(word)*0.24, (key, side, "illegible title")
        assert (sum(map(gold, word)) > 0.39*len(word)) == active, (key, side)
    # The upper crown is now a luminous spectrum. The warm lower return
    # should stay visible underneath the cavity and the front ribbon.
    assert any(min(p)>122 for p in sample(-8,-23,8,-14)), key
    assert any(gold(p) for p in sample(-5, 16, 5, 21)), key
    # Air between the tapered point and the nearest word or icon.
    gap = sample(-50, -3, -39, 3) if pair else sample(39, -3, 44, 3)
    assert gap and not any(map(gold, gap)), (key, "tip touches content")
    if "light=false" in info:
        assert all(max(p) < 83 for p in gap), (key, "crowded gap")
    return im


def verify(case, folder, states, state, requires):
    if case == "black-hole":
        for key, epoch, double in [
            ("ordinary", 2, False), ("same", 2, False), ("crossing", 3, True),
            ("double", 3, True), ("same-pair", 3, True), ("crossing-back", 4, False),
            ("single", 4, False), ("back", 6, False), ("key-pair", 7, True), ("key-single", 8, False)
        ]:
            state(key, "double="+str(double).lower(), f"route_epoch={epoch} ", "toggles=0", "modal=None")
        for key in ("ordinary", "double", "single", "key-pair", "key-single"):
            pair = key in ("double", "key-pair")
            still_frame(folder, key, states[key], pair)
            if pair:
                requires(key, "Вход · Швеция", "Выход · Германия")
            else:
                requires(key, "Страна · Германия")
        for key in ("crossing", "crossing-back"):
            center = coordinates(folder, key, 1)
            with Image.open(folder/(key+".png")) as opened:
                im = opened.convert("RGB")
            center = moving_center(im, center, key)
            cavity(im, center, key)
            bridge(im, center, -43, 41, key)
        frames = trace(folder)
        assert [x for x, _ in groupby(f.epoch for f in frames)] == list(range(2, 9))
        for name, pair in [("forward", True), ("reverse", False)]:
            run = [f for f in frames if f.chapter == name and f.pair == pair]
            settled = next(f for f in run if f.phase == float(pair))
            duration = (settled.us - run[0].us)/1000
            assert 375 <= duration <= 520, (name, duration)
            assert all(f.phase == float(pair) for f in run if f.us >= settled.us)
        flip = [f for f in frames if f.chapter == "turn"]
        n = next(i for i, f in enumerate(flip) if f.epoch == 6)
        assert 0.3 < flip[n-1].phase < 0.65
        assert flip[n-1].velocity > flip[n].velocity > 0
        assert flip[n].phase >= flip[n-1].phase
        assert min(f.velocity for f in flip[n:]) < -0.5 and flip[-1].phase == 0
    elif case == "black-hole-sizes":
        state("beside", "double=false")
        for key in states:
            if key == "beside":
                continue
            if key.endswith(("-crossing", "-return")):
                dpi = 2 if "200" in key else 1
                state(key, "double="+str(key.endswith("-crossing")).lower(),
                      f"ppp={dpi}.00", "viewport=[364.0 524.0]")
                center = coordinates(folder, key, dpi)
                with Image.open(folder/(key+".png")) as opened:
                    im = opened.convert("RGB")
                center = moving_center(im, center, key)
                cavity(im, center, key)
                bridge(im, center, -43, 41, key)
                continue
            pair = key in ("chain", "paper", "narrow-pair", "double200", "narrow200-pair", "wide-pair")
            state(key, "double="+str(pair).lower(), "toggles=0",
                  "ppp=2.00" if "200" in key or "wide" in key else "ppp=1.00")
            if "narrow" in key:
                state(key, "viewport=[364.0 524.0]")
            still_frame(folder, key, states[key], pair)

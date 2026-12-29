"""Record the idle route switch from the isolated Windows client.
The ordinary view and slow replays use native WGPU frames. Only the two
particle close-ups have guide marks, placed from the recorded coordinates.
"""
import argparse
import csv
from itertools import groupby
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile

from PIL import Image

import capture
from motion_record import record
from verify_idle import black_core, color_profile, displacement, dynamics, group, read_stream

BG = "0x111013"
GOLD = "0xffe505"
STAGES = {
    "ordinary": "Обычный режим",
    "to-pair": "Переход на двойной VPN",
    "double": "Двойной VPN",
    "to-single": "Возврат в обычный режим",
    "interrupt": "Быстрый разворот",
}


def check_long(folder):
    """Sample actual arm colours as well as every update of the local clock."""
    data = read_stream(folder)
    dynamics(data)
    assert len(data) == len(list(folder.glob("film-*.png")))
    assert data[-1].us - data[0].us >= 60_000_000
    with (folder/"motion.csv").open(encoding="utf-8") as file:
        motion = list(csv.reader(file))
    assert len({tuple(row[12:15]) for row in motion}) == 1
    assert {row[3] for row in motion} == {"Disconnected"}
    for a, b in zip(data, data[1:]):
        dt = b.sample.time - a.sample.time
        assert 0 < dt < 0.12
        assert abs(b.us - a.us - dt*1e6) < 8000
    for name in ("ordinary", "double"):
        stage = group(data, name)
        assert stage[-1].us-stage[0].us > 30_000_000
        last, directions = None, [[], []]
        for f in stage[2:-1:10]:
            assert f.pair == (name == "double")
            assert f.sample.phase == float(f.pair)
            geo = (f.x, f.y, f.k)
            with Image.open(folder/f"film-{f.sample.index-1:05d}.png") as shot:
                assert shot.size == (448, 926)
                im = shot.convert("RGB")
                black_core(im, geo, f.sample.index)
                bands = [color_profile(im, geo, side) for side in (0, 1)]
            if last:
                # The signed motion must point toward the seam on both
                # arms. Evaluate the field rather than changes in one dot.
                shifts = []
                for i, (a, b) in enumerate(zip(last, bands)):
                    change = sum(abs(l-r) for l, r in zip(a, b))/len(a)
                    shifts.append(change)
                    if change > 3:
                        directions[i].append(displacement(a, b))
                assert max(shifts) > 1, (name, f.sample.index, shifts)
            last = bands
        dx = [statistics.median(v) for v in directions]
        assert dx[0] > 1 and dx[1] < -1, (name, dx)
        print(f"{name}, median displacement over 10 frames: {dx}")
    print(f"{len(data)} frames in {(data[-1].us-data[0].us)/1e6:.3f}s, no pauses")


def inspect(folder):
    data = read_stream(folder)
    dynamics(data)
    assert len(data) == len(list(folder.glob("film-*.png")))
    assert all(f.sample.index == i and f.dpi == 1.5 for i, f in enumerate(data))
    with (folder / "motion.csv").open(encoding="utf-8") as file:
        motion = list(csv.reader(file))
    assert len({tuple(row[12:15]) for row in motion}) == 1
    assert {row[3] for row in motion} == {"Disconnected"}
    assert [v for v, _ in groupby(f.pair for f in data)] == [False, True, False, True, False]
    for name in ("ordinary", "double"):
        stage = group(data, name)
        assert stage[-1].us - stage[0].us >= 10_000_000
        assert all(f.sample.phase == float(name == "double") for f in stage)
    turn = group(data, "interrupt")
    change = next(i for i, f in enumerate(turn) if f.pair and not turn[i+1].pair)
    assert 0.30 < turn[change].sample.phase < 0.68
    assert turn[change+1].velocity > 0 and turn[-1].sample.phase == 0
    # The screenshot request belongs to the next paint pass.
    shown = data[1:]
    intervals = [b.us-a.us for a, b in zip(shown, shown[1:])]
    assert min(intervals) > 0 and max(intervals) < 70_000
    return shown, intervals + [round(statistics.median(intervals))]


def particle_path(frames, side):
    # Prefer a complete approach from the graphite side. Demand contrast
    # against the local background all the way to the mouth of the disk.
    candidates = []
    for k in range(10+side, 14, 2):
        def key(i):
            return frames[i].sample.particles[k].generation
        for generation, batch in groupby(range(len(frames)), key):
            run = list(batch)
            if not run[0] or run[-1] == len(frames)-1:
                continue
            label = "ordinary" if side else "double"
            if any(frames[i].sample.chapter != label for i in run):
                continue
            points = [frames[i].sample.particles[k] for i in run]
            if points[0].depth < 0.5 or points[-1].progress < 0.98:
                continue
            assert all(abs(q.x) <= abs(p.x)+0.0001 for p, q in zip(points, points[1:]))
            if abs(points[-1].x) > 0.46:
                continue
            lit = [i for i in run if frames[i].sample.particles[k].alpha > 0.13]
            quality = (bool(side and points[0].spark), len(lit)/len(run), points[0].depth)
            candidates.append((quality, k, generation, lit))
    assert candidates, ("missing continuous trajectory", side)
    _, k, generation, lit = max(candidates)
    print(f"Track {side}: grain {k}/{generation} from {frames[lit[0]].us/1e6:.3f} to {frames[lit[-1]].us/1e6:.3f}")
    return k, lit


def write_reel(folder, name, segments, steps):
    """One edit list, with native timestamps. No motion interpolation."""
    rows = ["ffconcat version 1.0"]
    stamps = []
    us = 0
    for indices, multiplier in segments:
        for i in indices:
            delta = steps[i]*multiplier
            stamps.append((i, us))
            rows.append(f"file 'film-{i:05d}.png'\noption framerate 1000000\nduration {delta/1e6:.6f}")
            us += delta
    (folder/(name+".ffconcat")).write_text("\n".join(rows)+"\n", encoding="ascii")
    return stamps, us/1e6


def captions(folder, name, text, x, y, size, color="white", face="title", enable=None):
    (folder/(name+".txt")).write_text(text, encoding="utf-8")
    gate = f":enable='{enable}'" if enable else ""
    return (f"drawtext=fontfile={face}.ttf:textfile={name}.txt:fontcolor={color}:fontsize={size}"
            f":x={x}:y={y}-th/2{gate}")


def header(folder, left, title, speed, suffix):
    return [
        f"drawbox=x={left}:y=25:w=142:h=54:color={GOLD}:t=fill",
        captions(folder, suffix+"-speed", speed, f"{left+71}-tw/2", 51, 31, "black"),
        captions(folder, suffix+"-label", title, left+169, 51, 34),
        captions(folder, suffix+"-note", "Тестовый профиль", "1858-tw", 51, 24, "0xbebbc4", "body")
    ]


def inputs(name):
    return ["-f", "concat", "-safe", "0", "-i", name+".ffconcat"]


def edit_main(folder, frames, steps):
    starts = [i for i, f in enumerate(frames) if i and f.pair != frames[i-1].pair]
    cuts = [(range(len(frames)), 1)]
    for point, tail in zip(starts[:3], (765_000, 765_000, 1_025_000)):
        cuts.append(([i for i, f in enumerate(frames) if -175_000 <= f.us-frames[point].us < tail], 4))
    stamps, seconds = write_reel(folder, "route", cuts, steps)
    camera, labels = [], []
    last = None
    for j, (i, ts) in enumerate(stamps):
        f = frames[i]
        # Fixed display of the complete window, plus a magnified view
        # that follows only the position of the route control.
        y = round((f.y*f.dpi-506)*1232/672)-254
        if y != last:
            camera.append(f"{max(0,ts-500)/1e6:.6f} crop@detail y {y};")
            last = y
        label = f.sample.chapter if j < len(frames) else None
        if j >= len(frames):
            label = ["to-pair", "to-single", "interrupt"][next(n for n, (r, _) in enumerate(cuts[1:]) if i in r)]
        slow = j >= len(frames)
        if not labels or labels[-1][1:] != (label, slow):
            labels.append((ts/1e6, label, slow))
    (folder/"track.txt").write_text("\n".join(camera)+"\n", encoding="ascii")
    decoration = [f"drawbox=x=628:y=25:w=140:h=54:color={GOLD}:t=fill",
                  captions(folder, "profile", "Тестовый профиль", "1858-tw", 51, 24, "0xbebbc4", "body")]
    for n, (start, name, slow) in enumerate(labels):
        end = labels[n+1][0] if n+1 < len(labels) else seconds+1
        gate = f"gte(t,{start:.6f})*lt(t,{end:.6f})"
        decoration.append(captions(folder, f"speed{n}", "0,25×" if slow else "1×", "698-tw/2", 51, 31,
                                   "black", enable=gate))
        decoration.append(captions(folder, f"title{n}", STAGES[name], 795, 51, 34, enable=gate))
    print("Chapters", [(round(t, 3), k, slow) for t, k, slow in labels], flush=True)
    filters = [
        "[0:v]format=rgb24,split[whole][detail]",
        "[whole]fps=60:round=near,scale=484:1000:flags=lanczos,setsar=1,"
        f"pad=1920:1080:60:40:color={BG}[board]",
        "[detail]crop=672:600:0:506,scale=1232:1100:flags=lanczos,setsar=1,"
        "sendcmd=f=track.txt,crop@detail=1232:944:0:0,fps=60:round=near[zoom]",
        "[board][zoom]overlay=628:104:format=rgb:shortest=1,"+",".join(decoration)+",format=rgb24[main]"
    ]
    return filters, seconds


def timecode(us):
    ticks = round(us / 10_000)
    return f"0:{ticks//6000:02}:{ticks//100%60:02}.{ticks%100:02}"


def particle_replay(folder, frames, steps):
    """Two genuine approaches. Draw open guides only on this analysis view."""
    paths = [particle_path(frames, side) for side in (0, 1)]
    lead = max(frames[ids[-1]].us-frames[ids[0]].us for _, ids in paths) + 85_000
    ass = ["""[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Guide,Arial,24,&H0005E5FF,&H0005E5FF,&H000A090A,&H00000000,0,0,0,0,100,100,0,0,1,1.8,0,7,0,0,0,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"""]
    outline = ("m 0 11 l 0 0 11 0 11 3 3 3 3 11 0 11 "
               "m 25 0 l 36 0 36 11 33 11 33 3 25 3 25 0 "
               "m 0 25 l 3 25 3 33 11 33 11 36 0 36 0 25 "
               "m 33 25 l 36 25 36 36 25 36 25 33 33 33 33 25")
    lengths, filters = [], []
    for side, (k, tracked) in enumerate(paths):
        last = frames[tracked[-1]].us
        run = [i for i, f in enumerate(frames) if -lead <= f.us-last < 320_000]
        assert all(i in run for i in tracked)
        stamps, seconds = write_reel(folder, f"grain{side}", [(run, 4)], steps)
        lengths.append(seconds)
        first = frames[tracked[0]]
        y0, top = round(first.y * first.dpi)-61, [208, 674][side]
        assert all(abs(frames[i].y-first.y) < 0.02 for i in run)
        contrasts = []
        for i, stamp in stamps:
            if i not in tracked:
                continue
            f = frames[i]
            p = f.sample.particles[k]
            x = (f.x + p.x*f.k*38)*f.dpi
            y = (f.y + p.y*f.k*38)*f.dpi
            # Verify guide placement against pixels of the captured image.
            with Image.open(folder/f"film-{i:05d}.png") as im:
                crop = im.crop((int(x)-6, int(y)-6, int(x)+7, int(y)+7)).convert("L")
                ref = statistics.median(crop.getpixel((u, v)) for u in range(13) for v in range(13))
                extremes = crop.crop((5, 5, 8, 8)).getextrema()
                contrasts.append(max(abs(value-ref) for value in extremes))
            gx = round(56+x*1808/672)-18
            gy = round(top+(y-y0)*328/122)-18
            tags = r"{\an7\p1\pos("+str(gx)+","+str(gy)+")}"
            ass.append(f"Dialogue: 0,{timecode(stamp)},{timecode(stamp+4*steps[i])},Guide,,0,0,0,,{tags}{outline}")
        assert statistics.median(contrasts) > 40 and sum(v > 16 for v in contrasts) > 0.75*len(contrasts)
        print(f"Track {side}: {len(contrasts)} samples, median local contrast {statistics.median(contrasts):.1f}")
        filters.append(f"[{1+side}:v]format=rgb24,crop=672:122:0:{y0},fps=60:round=near,"
                       f"scale=1808:328:flags=lanczos,setsar=1[arm{side}]")
    (folder/"guides.ass").write_text("\n".join(ass)+"\n", encoding="utf-8")
    labels = header(folder, 56, "Рамки следуют за частицами", "0,25×", "markers")
    labels += [
        captions(folder, "left", "Слева · за дальнюю дугу", 56, 167, 30),
        captions(folder, "leftmode", "Двойной VPN", "1864-tw", 167, 27, "0xbebbc4", "body"),
        captions(folder, "right", "Справа · вдоль передней ленты", 56, 633, 30),
        captions(folder, "rightmode", "Обычный режим", "1864-tw", 633, 27, "0xbebbc4", "body"),
    ]
    filters += [
        f"[arm0]pad=1920:1080:56:208:color={BG}[pair]",
        "[pair][arm1]overlay=56:674:format=rgb:shortest=1,"+",".join(labels)+",ass=guides.ass,format=rgb24[paths]"
    ]
    return filters, min(lengths)


def encode(folder, target, ffmpeg):
    frames, steps = inspect(folder)
    fonts = capture.REPO/"crates/app/assets/fonts"
    shutil.copyfile(fonts/"russoone.ttf", folder/"title.ttf")
    shutil.copyfile(fonts/"golostext.ttf", folder/"body.ttf")
    normal, main = edit_main(folder, frames, steps)
    paths, track = particle_replay(folder, frames, steps)
    print(f"Particle replay starts at {main:.3f}s for {track:.3f}s", flush=True)
    filters = normal + paths + [
        "[main][paths]concat=n=2:v=1:a=0,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p[out]"
    ]
    cmd = [ffmpeg, "-y", "-hide_banner", "-loglevel", "error", "-filter_complex_threads", "5"]
    target = target.resolve()
    target.parent.mkdir(exist_ok=True, parents=True)
    subprocess.run(cmd + inputs("route") + inputs("grain0") + inputs("grain1") + [
        "-filter_complex", ";".join(filters), "-map", "[out]", "-an", "-c:v", "libx264",
        "-crf", "12", "-preset", "fast", "-threads", "6", "-movflags", "+faststart",
        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
        "-metadata", "title=ZZZvpn · Чёрная дыра в простое", "-metadata", "comment=Тестовый профиль", str(target)
    ], cwd=folder, check=True)
    decode = subprocess.run([ffmpeg, "-v", "error", "-xerror", "-i", str(target), "-map", "0:v",
                             "-progress", "pipe:1", "-f", "null", "-"], capture_output=True, check=True, text=True)
    count = int([s.split("=")[1] for s in decode.stdout.splitlines() if s.startswith("frame=")][-1])
    assert abs(count/60 - main - track) < 0.13, (count, main, track)
    print(f"{target.name}: {count} frames, {count/60:.3f}s at 60 fps")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--out", type=Path, default=capture.OUT/"ZZZvpn-Idle.mp4")
    parser.add_argument("--frames", type=Path)
    parser.add_argument("--check-long", action="store_true", help="Verify a one-minute capture at 100% scale")
    args = parser.parse_args()
    if not args.check_long and not args.ffmpeg:
        parser.error("Pass --ffmpeg PATH")

    def finish(source):
        if args.check_long:
            check_long(source)
        else:
            encode(source, args.out, args.ffmpeg)

    if args.frames:
        finish(args.frames)
    else:
        exe = capture.build(release=True)
        script = "idle-long.txt" if args.check_long else "idle-video.txt"
        with tempfile.TemporaryDirectory(prefix="idle-", dir=capture.OUT) as tmp:
            finish(record(exe, Path(tmp), script))

"""Record the actual window and replay its two route changes at quarter speed."""
import argparse
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile

from PIL import Image

import capture
from motion_record import record
from verify_black_hole import black_core, bridge, trace


def inspect(folder):
    frames = trace(folder)
    assert len(frames) == len(list(folder.glob("film-*.png")))
    assert all(f.index == i and f.dpi == 1.5 for i, f in enumerate(frames))
    assert {f.epoch for f in frames} == {2, 3, 4}
    # egui executes the screenshot request during the following paint pass.
    # Align to that pass, including the vertical movement of the two cards.
    shown = frames[1:]
    changes = [i for i in range(1, len(shown)) if shown[i].pair != shown[i-1].pair]
    assert len(changes) == 2 and not shown[0].pair and not shown[-1].pair
    samples = [b.us-a.us for a, b in zip(shown, shown[1:])]
    assert 0 < min(samples) <= max(samples) < 70_000, "Recording interrupted"
    median = round(statistics.median(samples))
    intervals = samples + [median]
    runs = [list(range(len(shown)))]
    for i in changes:
        start = shown[i].us
        run = [n for n, f in enumerate(shown) if -175_000 <= f.us-start < 755_000]
        assert shown[run[-1]].phase == float(shown[i].pair)
        for n in run:
            f = shown[n]
            origin = f.x*f.dpi, f.y*f.dpi, f.scale*f.dpi
            with Image.open(folder/f"film-{n:05d}.png") as shot:
                assert shot.size == (672, 1389)
                rgb = shot.convert("RGB")
                black_core(rgb, origin, n)
                if 0.38 < f.phase < 0.62:
                    bridge(rgb, origin, -43, 41, n)
        runs.append(run)
    return shown, intervals, runs


def encode(folder, target, ffmpeg):
    frames, intervals, runs = inspect(folder)
    fonts = capture.REPO / "crates/app/assets/fonts"
    shutil.copyfile(fonts/"russoone.ttf", folder/"title.ttf")
    shutil.copyfile(fonts/"golostext.ttf", folder/"body.ttf")
    (folder/"test.txt").write_text("Тестовый профиль", encoding="utf-8")
    headings = ["Смена режима", "Переход на двойной VPN", "Возврат в обычный режим"]
    filters = []
    cmd = [ffmpeg, "-y", "-hide_banner", "-loglevel", "error", "-filter_complex_threads", "4"]
    duration = 0
    for i, run in enumerate(runs):
        slow = i > 0
        speed = 4 if slow else 1
        stamps = ["ffconcat version 1.0"]
        camera = []
        clock = 0
        last = None
        for n in run:
            dt = intervals[n]*speed
            stamps.append(f"file 'film-{n:05d}.png'\noption framerate 1000000\nduration {dt/1e6:.6f}")
            f = frames[n]
            # Follow only the vertical layout in the close-up. The switch
            # itself is neither interpolated nor animated by the encoder.
            y = round((f.y*f.dpi - 520)*1536/672) - 330
            if slow and y != last:
                camera.append(f"{max(clock-500, 0)/1e6:.6f} crop@view{i} y {y};")
                last = y
            clock += dt
        print(f"{i+1}: {len(run)} captured frames, {clock/1e6:.3f}s", flush=True)
        duration += clock
        (folder/f"part{i}.ffconcat").write_text("\n".join(stamps)+"\n", encoding="ascii")
        cmd += ["-f", "concat", "-safe", "0", "-i", f"part{i}.ffconcat"]
        if slow:
            (folder/f"camera{i}.txt").write_text("\n".join(camera)+"\n", encoding="ascii")
            filters.append(
                f"[{i}:v]format=rgb24,crop=672:595:0:520,scale=1536:1360:flags=lanczos,setsar=1,"
                f"sendcmd=f=camera{i}.txt,crop@view{i}=1536:1178:0:0,fps=60:round=near,"
                f"pad=1600:1344:32:133:color=0x111013[base{i}]")
        else:
            filters += [
                "[0:v]fps=60:round=near,format=rgb24,split[win][strip]",
                "[win]scale=616:1274:flags=lanczos,setsar=1,pad=1600:1344:36:35:color=0x111013[matte]",
                "[strip]crop=672:898:0:157,scale=876:1170:flags=lanczos,setsar=1[detail]",
                "[matte][detail]overlay=688:138:format=rgb:shortest=1[base0]",
            ]
        x = 32 if slow else 688
        (folder/f"speed{i}.txt").write_text("0,25×" if slow else "1×", encoding="utf-8")
        (folder/f"caption{i}.txt").write_text(headings[i], encoding="utf-8")
        filters.append(
            f"[base{i}]drawbox=x={x}:y=37:w=150:h=64:color=0xffe505:t=fill,"
            f"drawtext=fontfile=title.ttf:textfile=speed{i}.txt:fontcolor=black:fontsize=36:x={x}+75-tw/2:y=68-th/2,"
            f"drawtext=fontfile=title.ttf:textfile=caption{i}.txt:fontcolor=white:fontsize=40:x={x+178}:y=68-th/2,"
            f"drawtext=fontfile=body.ttf:textfile=test.txt:fontcolor=0xbbb9c0:fontsize=26:x=1564-tw:y=68-th/2,"
            f"setsar=1,format=rgb24[chapter{i}]")
    filters.append("[chapter0][chapter1][chapter2]concat=n=3:v=1:a=0,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p[out]")
    target = target.resolve()
    target.parent.mkdir(exist_ok=True, parents=True)
    subprocess.run(cmd + [
        "-filter_complex", ";".join(filters), "-map", "[out]", "-an", "-c:v", "libx264",
        "-crf", "13", "-preset", "medium", "-threads", "6", "-movflags", "+faststart",
        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
        "-metadata", "title=ZZZvpn · Смена режима", "-metadata", "comment=Тестовый профиль", str(target)
    ], cwd=folder, check=True)
    decode = subprocess.run([ffmpeg, "-v", "error", "-xerror", "-i", str(target), "-map", "0:v",
                             "-progress", "pipe:1", "-f", "null", "-"], capture_output=True, check=True, text=True)
    count = int([s.split("=")[1] for s in decode.stdout.splitlines() if s.startswith("frame=")][-1])
    assert abs(count/60 - duration/1e6) < 0.14, (duration, count)
    print(f"{target.name}: {count} frames, {count/60:.3f}s at 60 fps")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--out", type=Path, default=capture.OUT/"ZZZvpn-Black-Hole.mp4")
    parser.add_argument("--frames", type=Path)
    args = parser.parse_args()
    if not args.ffmpeg:
        parser.error("Pass --ffmpeg PATH")
    if args.frames:
        encode(args.frames, args.out, args.ffmpeg)
    else:
        exe = capture.build(release=True)
        with tempfile.TemporaryDirectory(prefix="switch-", dir=capture.OUT) as tmp:
            source = record(exe, Path(tmp), "black-hole-video.txt")
            encode(source, args.out, args.ffmpeg)

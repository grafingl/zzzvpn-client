"""Record the actual WGPU surface with synthetic input and the offline controller.

Run python tools/ui-audit/motion_record.py --ffmpeg PATH from the project root.
The frame timeline uses elapsed microseconds. The video contains no generated
motion, desktop pixels, audio, private profiles or live connection requests.
"""
import argparse
import csv
from pathlib import Path
import math
import os
import shutil
import subprocess
import tempfile

import capture


SECTIONS = {
    "idle": "В покое",
    "stretch": "Растяжение и отскок",
    "mode": "Выбор режима",
    "proxy": "Переход на прокси",
    "tun": "Возврат к TUN",
    "kill-picker": "Меню Kill Switch",
    "kill-confirm": "Включение защиты",
    "kill-active": "Защита включена",
    "kill-release": "Выключение защиты",
    "pair": "Двойной VPN",
    "exchange": "Обмен серверов",
    "one": "Обычный режим",
    "chain": "Возврат к паре",
    "start": "Подключение",
    "wave": "Волна подключения",
    "stop": "Отключение",
    "tabs": "Вкладки",
    "groups": "Сворачивание и раскрытие",
    "menu": "Меню сортировки",
    "favorites": "Избранное и настройки",
    "settings": "Разделы настроек",
    "finish": "Главная",
}
NOTICE = "Сетевые состояния демонстрационные"


def record(exe, output, script="motion-video.txt"):
    old_out = capture.OUT
    previous = os.environ.get("ZZZVPN_AUDIT_RECORD_MOTION")
    try:
        capture.OUT = output
        os.environ["ZZZVPN_AUDIT_RECORD_MOTION"] = "1"
        return capture.capture(exe, capture.HERE / script)
    finally:
        capture.OUT = old_out
        if previous is None:
            del os.environ["ZZZVPN_AUDIT_RECORD_MOTION"]
        else:
            os.environ["ZZZVPN_AUDIT_RECORD_MOTION"] = previous


def timeline(folder):
    with (folder / "motion.csv").open(encoding="utf-8") as file:
        data = list(csv.reader(file))
    times = [int(row[1]) for row in data]
    assert len(data) == len(list(folder.glob("film-*.png")))
    starts = {}
    for i, row in enumerate(data):
        assert int(row[0]) == i
        chapter = "wave" if row[2] == "start" and row[3] == "Connected" else row[2]
        starts.setdefault(chapter, (times[i] - times[0]) / 1e6)
        assert (folder / f"film-{i:05}.png").is_file()
    assert list(starts) == list(SECTIONS)
    assert {"Connecting", "Connected", "Disconnecting", "Disconnected"} == {row[3] for row in data}
    assert max(math.hypot(*map(float, row[9:11])) for row in data if row[2] == "stretch") > 6.
    assert not any(int(row[11]) for row in data if row[2] == "stretch")
    assert "Свернуть · ⚡️ Север" in (folder / "open.targets").read_text(encoding="utf-8")
    assert {round(float(row[8])) for row in data} == {0, 1, 2, 3}
    marks = {r.split()[1]: r for r in (folder / "check.log").read_text(encoding="utf-8").splitlines() if r.startswith("mark ")}
    for key, text in {
        "picker": "mode_menu=true mode_epoch=0", "mode-held": "mode_menu=true mode_epoch=0",
        "proxy": "mode_menu=false mode_epoch=1", "tun": "mode_menu=false mode_epoch=2",
        "start": "double=false", "double": "A=Some(10) B=Some(1) double=true",
        "swapped": "A=Some(1) B=Some(10) double=true", "single": "double=false",
        "working": "state=Connecting", "connected": "state=Connected", "offline": "state=Disconnected",
        "open": "folds={}", "menu": "sort=Some(0)", "zone": "section=Some(Zone)", "finish": "page=Главная",
    }.items():
        assert text in marks[key], (key, marks[key])
    for key in ("picker", "mode-held", "proxy", "tun"):
        assert "page=Главная modal=None state=Disconnected" in marks[key]
        assert (" mode=Proxy " if key == "proxy" else " mode=Tun ") in marks[key]
    for key, state in {
        "kill-off": "true kill_confirm=false protection=Off",
        "pull-kill": "true kill_confirm=false protection=Off",
        "kill-warning": "true kill_confirm=true protection=Off",
        "protected": "false kill_confirm=false protection=Blocked",
        "kill-on": "true kill_confirm=false protection=Blocked",
        "released": "false kill_confirm=false protection=Off",
    }.items():
        assert "page=Главная modal=None state=Disconnected" in marks[key]
        assert "kill_menu="+state in marks[key], (key,marks[key])
    return frame_timing(folder, times, starts)


def frame_timing(folder, times, starts):
    gaps = [b - a for a, b in zip(times, times[1:])]
    assert min(gaps) > 0
    assert max(gaps) < 100_000, "Recording interrupted"
    median = sorted(gaps)[len(gaps) // 2]
    with (folder / "frames.ffconcat").open("w", encoding="ascii") as file:
        print("ffconcat version 1.0", file=file)
        for i, us in enumerate(gaps + [median]):
            print(f"file 'film-{i:05}.png'\noption framerate 1000000\nduration {us/1e6:.6f}", file=file)
    seconds = (times[-1] - times[0] + median) / 1e6
    print(f"{len(times)} WGPU frames in {seconds:.3f}s at {len(times)/seconds:.2f} fps, max gap {max(gaps)/1000:.2f} ms")
    return starts, seconds


def encode(folder, output, ffmpeg, *, timings=timeline, sections=SECTIONS):
    starts, seconds = timings(folder)
    fonts = capture.REPO / "crates/app/assets/fonts"
    shutil.copyfile(fonts / "russoone.ttf", folder / "caption.ttf")
    shutil.copyfile(fonts / "golostext.ttf", folder / "body.ttf")
    (folder / "notice.txt").write_text(NOTICE, encoding="utf-8")
    filters = [
        "fps=60:round=near",
        "format=rgb24",
        "pad=768:1536:(ow-iw)/2:22:color=0x141316",
        "drawbox=x=48:y=1442:w=7:h=34:color=0xfff405:t=fill",
        "drawtext=fontfile=body.ttf:textfile=notice.txt:fontcolor=0xd4d2d7:fontsize=24:x=75:y=1494",
    ]
    ends = [*list(starts.values())[1:], seconds + 1.]
    for n, (name, start) in enumerate(starts.items()):
        (folder / f"caption-{n}.txt").write_text(sections[name], encoding="utf-8")
        filters.append(
            f"drawtext=fontfile=caption.ttf:textfile=caption-{n}.txt:fontcolor=white:fontsize=32:x=74:y=1443:"
            f"enable='gte(t,{start:.6f})*lt(t,{ends[n]:.6f})'"
        )
    filters += ["scale=out_color_matrix=bt709:out_range=tv", "format=yuv420p"]
    output.parent.mkdir(exist_ok=True, parents=True)
    subprocess.run([
        ffmpeg, "-y", "-hide_banner", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", "frames.ffconcat",
        "-vf", ",".join(filters), "-an", "-c:v", "libx264", "-threads", "6", "-preset", "medium", "-crf", "13",
        "-colorspace", "bt709", "-color_trc", "bt709", "-color_primaries", "bt709", "-movflags", "+faststart",
        "-metadata", "title=ZZZvpn · Анимации Windows", "-metadata", "comment=" + NOTICE, str(output.resolve())
    ], cwd=folder, check=True)
    check = subprocess.run([ffmpeg, "-v", "error", "-xerror", "-i", str(output), "-map", "0:v",
                            "-progress", "pipe:1", "-f", "null", "-"], capture_output=True, check=True, text=True)
    frames = int([s.split("=")[1] for s in check.stdout.splitlines() if s.startswith("frame=")][-1])
    assert abs(frames/60 - seconds) < 0.045, (frames, seconds)
    print(f"{output} | {frames} frames at 60 fps, 1x")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--out", type=Path, default=capture.OUT / "ZZZvpn-Motion.mp4")
    parser.add_argument("--frames", type=Path, help="Reuse a previous WGPU capture")
    args = parser.parse_args()
    if not args.ffmpeg:
        parser.error("Pass --ffmpeg PATH")
    if args.frames:
        encode(args.frames, args.out, args.ffmpeg)
    else:
        exe = capture.build(release=True)
        with tempfile.TemporaryDirectory(prefix="motion-", dir=capture.OUT) as tmp:
            encode(record(exe, Path(tmp)), args.out, args.ffmpeg)

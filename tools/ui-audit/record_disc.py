"""Record the actual power control with synthetic pointer input at native speed.

python tools/ui-audit/record_disc.py --ffmpeg PATH
"""
import argparse
from math import hypot
from pathlib import Path
import shutil
import tempfile

import capture
from motion_record import encode, frame_timing, record
from verify_rotor import part, read_frames, runs


TITLES = {
    "still": "Свет в покое",
    "approach": "Наведение и наклон",
    "pull": "Захват и отпускание края",
    "request": "Обычное подключение",
    "cancel": "Отмена подключения",
    "attempt": "Новая попытка",
    "failure": "Сервер не отвечает",
    "retry": "Повторное подключение",
    "online": "Соединение подтверждено",
    "stop": "Отключение",
    "pair": "Двойной VPN",
    "dual": "Два импульса · Вход и выход",
    "joined": "Соединение подтверждено",
    "detach": "Отключение",
}


def timeline(folder):
    frames = read_frames(folder)
    assert len(frames) == len(list(folder.glob("film-*.png")))
    starts = {}
    for i, f in enumerate(frames):
        assert (folder / f"film-{i:05}.png").is_file()
        title = f.sample
        if f.phase == "Connected":
            title = {"retry": "online", "dual": "joined"}.get(f.sample, title)
        starts.setdefault(title, (f.us - frames[0].us)/1e6)
    assert list(starts) == list(TITLES), starts
    still = part(frames, "still")
    assert still[-1].us - still[0].us >= 25_000_000
    assert len(runs(still, lambda f: f.core < 0.01)) >= 2 and max(f.sparkle for f in still) > 0.9
    assert not any(f.hover or f.commands for f in still)
    pull = part(frames, "pull")
    assert 6 < max(hypot(f.pullX, f.pullY) for f in pull) < 10.1
    assert not any(f.commands for f in pull)
    assert hypot(pull[-1].pullX, pull[-1].pullY) < 0.1
    assert all(f.phase != "Connected" for f in frames if f.sample in ("request", "cancel", "attempt", "failure"))
    assert len(runs(frames, lambda f: f.closure > 0.95)) == 2
    assert len(runs(part(frames, "dual", "Connecting"), lambda f: f.arc0 > 0.7)) == 2
    records = (folder/"check.log").read_text(encoding="utf-8").splitlines()
    marks = {r.split()[1]: r for r in records if r.startswith("mark ")}
    for label, phase, commands in [
        ("base", "Disconnected", 0), ("rested", "Disconnected", 0), ("released", "Disconnected", 0),
        ("requested", "Connecting", 1), ("cancelled", "Disconnected", 2), ("failed", "Failed", 3),
        ("retrying", "Connecting", 4), ("online", "Connected", 4), ("offline", "Disconnected", 5),
        ("pair", "Disconnected", 5), ("dual-start", "Connecting", 6), ("dual-on", "Connected", 6),
        ("finish", "Disconnected", 7)
    ]:
        assert "state="+phase in marks[label] and f"toggles={commands}" in marks[label].split(), label
        assert (" double=true " if label in ("pair", "dual-start", "dual-on", "finish") else " double=false ") in marks[label]
    return frame_timing(folder, [int(f.us) for f in frames], starts)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--out", type=Path, default=capture.OUT/"ZZZvpn-Power.mp4")
    parser.add_argument("--frames", type=Path, help="Reuse a previous WGPU capture")
    args = parser.parse_args()
    if not args.ffmpeg:
        parser.error("Pass --ffmpeg PATH")
    if args.frames:
        encode(args.frames, args.out, args.ffmpeg, timings=timeline, sections=TITLES)
    else:
        exe = capture.build(release=True)
        with tempfile.TemporaryDirectory(prefix="disc-", dir=capture.OUT) as tmp:
            source = record(exe, Path(tmp), "power-video.txt")
            encode(source, args.out, args.ffmpeg, timings=timeline, sections=TITLES)

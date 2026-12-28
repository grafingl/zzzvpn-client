"""Record only the disposable demo's wgpu surface. Nothing is installed."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

from power_trace import change, instrument

repo = Path(__file__).resolve().parents[2]
work = repo / 'target' / 'button-physics'
root = work / 'recording'
target = Path(os.environ.get('CARGO_TARGET_DIR', work / 'artifacts')).resolve()


def build():
    root.mkdir(exist_ok=True, parents=True)
    for name in ['Cargo.toml', 'Cargo.lock']:
        shutil.copyfile(repo / name, root / name)
    shutil.copytree(repo / 'crates', root / 'crates', dirs_exist_ok=True, copy_function=shutil.copy2)
    src = root / 'crates/app/src'
    change(src.parent / 'Cargo.toml', 'name = "zzzvpn-app"', 'name = "zzzvpn-power-record"')
    change(src / 'instance.rs', '.Show', '.ButtonReview.Show')
    change(src / 'main.rs', 'mod controller;', 'mod controller; mod power_record;')
    shutil.copyfile(repo / 'tools/ui-audit/power_record.rs', src / 'power_record.rs')
    w = src / 'window.rs'
    change(w, '.with_title(title)', '.with_title("ZZZvpn Demo · local capture").with_active(false).with_mouse_passthrough(true).with_window_level(WindowLevel::AlwaysOnBottom)')
    change(w, '.with_inner_size(crate::layout::preferred(prefs.vertical))',
           '.with_inner_size(if std::env::var_os("QA_MOVIE").is_some(){vec2(1568.,980.)}else{vec2(1120.,700.)})')
    change(w, 'fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {',
           'fn raw_input_hook(&mut self,ctx:&Context,input:&mut RawInput){ self.bench_input(ctx,input);')
    change(w, '        self.keys(ui, v);', '        self.keys(ui, v);\n        crate::power_record::modal(self.popup.is_some());')
    change(w, '        self.wave.draw(&d.p, screen);', '        self.wave.draw(&d.p, screen);\n        self.bench_pointer(ui.ctx());')
    # Only replace the cursor source, never the existing window-motion calculation.
    native = src / 'physics.rs'
    change(native, 'GetCursorPos, GetWindowRect,', 'GetWindowRect,')
    content = native.read_text(encoding="utf-8").replace('unsafe { GetCursorPos(&mut cursor) }', 'crate::power_record::cursor(&mut cursor)')
    content = content.replace('GetCursorPos(&mut cursor)', 'crate::power_record::cursor(&mut cursor)')
    assert content.count('crate::power_record::cursor(')==2
    native.write_text(content,encoding="utf-8")
    change(native, '        let f = self.motion.sample(',
           '        crate::power_record::physical_position(rect.left,rect.top);\n        let f = self.motion.sample(')
    change(src / 'accents.rs', '    pub fn power(&self, d: &Canvas, ink: Ink) {',
           '    pub fn power(&self, d: &Canvas, ink: Ink) {\n        crate::power_record::measure(d,ink,self.wave,self.power_offsets);')
    instrument(src)
    subprocess.run(['cargo','build','--manifest-path',str(root/'Cargo.toml'),'--target-dir',str(target),
                    '-p','zzzvpn-power-record','--offline','--features','demo-only','--release'],check=True,cwd=repo)


def run(movie, ffmpeg):
    folder = work / ('movie' if movie else 'verify')
    profile = folder / 'profile/ZZZvpn'
    profile.mkdir(exist_ok=True, parents=True)
    (profile / 'demo.json').write_text(json.dumps({'mute':True,'light':False,'decor':0.66 if movie else 0.0,
        'physics':True,'eco':False,'demo_double':False,'reduced':False,'vertical':False,'demo_server':1}),encoding='utf-8')
    exe = target / 'release/zzzvpn-power-record.exe'
    env = dict(os.environ, LOCALAPPDATA=str(profile.parent), QA_POWER_TRACE='1')
    env.pop("QA_MOVIE",None)
    if movie:
        if not ffmpeg:raise ValueError("Provide FFmpeg with --ffmpeg")
        env.update(QA_MOVIE='1', QA_FFMPEG=str(Path(ffmpeg).resolve()))
    subprocess.run([str(exe),'--demo'],cwd=folder,env=env,check=True,timeout=140)
    if any((profile/file).exists() for file in ('servers.dat','ui.json')):
        raise RuntimeError("Unexpected client profile")
    print(folder.name,'rendered',len((folder/'frames.csv').read_text().splitlines())-1,'frames',flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('mode',choices=['build','verify','movie','both'],default='verify',nargs='?')
    parser.add_argument('--ffmpeg',default=shutil.which("ffmpeg"))
    parser.add_argument('--no-build',action='store_true')
    args=parser.parse_args()
    if not args.no_build:build()
    if args.mode in ('verify','both'):run(False,args.ffmpeg)
    if args.mode in ('movie','both'):run(True,args.ffmpeg)

"""Build an isolated internal test client and verify fresh WGPU captures.

The fixture uses the same Window and controllers for layout, input and rendering.
Only the offline data source is enabled. No installed client, OS proxy, timezone,
VPN service, real server, clipboard or user profile is needed.
"""
from pathlib import Path
import argparse
import json
import os
import shutil
import subprocess
from verify import verify

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
OUT = REPO / 'target' / 'ui-review'


def build(release=False):
    mode = ['--release'] if release else []
    subprocess.run(['cargo', 'build', '--locked', '--offline', '-p', 'zzzvpn-app',
                    '--features', 'ui-audit', *mode], cwd=REPO, check=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', REPO / 'target'))
    binary = target / os.environ.get('CARGO_BUILD_TARGET', '') / ('release' if release else 'debug') / 'zzzvpn-app.exe'
    exe = OUT / 'internal-audit.exe'
    exe.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(REPO / binary, exe)
    # Leave only the ordinary client at the standard Cargo executable path.
    subprocess.run(['cargo','build','--locked','--offline','-p','zzzvpn-app',*mode],cwd=REPO,check=True)
    return exe


def capture(exe, case):
    folder = OUT / case.stem
    profile = folder / 'profile' / 'ZZZvpn'
    profile.mkdir(parents=True, exist_ok=True)
    prefs = {'mute': True, 'stars': [1, 3], 'grain': True}
    if case.stem.startswith('legacy-wide'):
        prefs.update(vertical=False, expanded=True, pinned=True, bounds=[
            {'x':3500, 'y':-500, 'w':1120, 'h':700, 'dpi':96}, None])
    if case.stem.startswith('legacy-tall'):
        prefs.update(vertical=True, bounds=[None, {'x':55, 'y':40, 'w':364, 'h':524,'dpi':96}])
    (profile/'demo.json').write_text(json.dumps(prefs), encoding='utf-8')
    shutil.copyfile(case, folder / 'sequence.txt')
    env = dict(os.environ, LOCALAPPDATA=str(profile.parent), ZZZVPN_AUDIT_LOCAL='1')
    if case.stem.startswith('profile'):
        env["QA_LOCAL_PROFILE"]="1"
        for name in ('servers.dat','servers.new'):
            (profile/name).unlink(missing_ok=True)
    if case.stem.startswith('stress'):
        env["QA_LONG_DIRECTORY"] = "1"
    expected = [folder / (line.split()[1] + '.png') for line in case.read_text(encoding='utf-8').splitlines() if line.startswith("shot ")]
    stale = {f:f.stat().st_mtime_ns for f in expected if f.is_file()}
    log = folder/'check.log'
    log.write_text('', encoding='utf-8')
    for chunk in case.read_text(encoding="utf-8").split("\nrestart\n"):
        (folder/"sequence.txt").write_text(chunk,encoding="utf-8")
        subprocess.run([str(exe), '--internal-ui-audit'], env=env, cwd=folder, check=True, timeout=220)
    result = log.read_text(encoding='utf-8')
    missing = [f.name for f in expected if not f.is_file() or f.stat().st_mtime_ns == stale.get(f)]
    if missing or 'MISSING ' in result or not result:
        raise RuntimeError(f'{case.stem}: missing frames {missing}\n{result[-2000:]}')
    verify(case,folder)
    print(case.stem, len(expected), 'fresh screenshots', flush=True)
    return folder


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--release', action='store_true')
    parser.add_argument('cases', nargs='*')
    args = parser.parse_args()
    cases = sorted((HERE/'cases').glob('*.txt'))
    unknown=set(args.cases)-{f.stem for f in cases}
    if unknown:
        raise ValueError(unknown)
    exe=build(args.release)
    for case in cases:
        if not args.cases or case.stem in args.cases:
            capture(exe, case)

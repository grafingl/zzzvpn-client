"""Build the private demo separately. Never replace the public client with a test binary."""
import json
import os
from pathlib import Path
import shutil
import subprocess
from capture import OUT, REPO

def run():
    target = Path(os.environ.get("CARGO_TARGET_DIR",REPO/"target"))
    exe = target / "ui-review-private" / "ZZZvpn-Demo.exe"
    exe.parent.mkdir(parents=True,exist_ok=True)
    subprocess.run(["cargo","build","--locked","--offline","--release","-p","zzzvpn-app","--features","demo-only"],check=True,cwd=REPO)
    try:
        shutil.copyfile(target/os.environ.get("CARGO_BUILD_TARGET","")/"release"/"zzzvpn-app.exe",exe)
    finally:
        subprocess.run(["cargo","build","--locked","--release","--workspace","--offline"],check=True,cwd=REPO)
    d=OUT/"demo"
    profile=d/"profile"/"ZZZvpn"
    profile.mkdir(exist_ok=True,parents=True)
    (profile/"demo.json").write_text(json.dumps({"mute":True,"stars":[1,3],"grain":True}),encoding="utf-8")
    (d/"preview.png").unlink(missing_ok=True)
    subprocess.run([str(exe.resolve()),"--demo","--capture"],cwd=d,env=dict(os.environ,LOCALAPPDATA=str(profile.parent)),check=True,timeout=40)
    assert (d/"preview.png").stat().st_size>10000 and not (profile/"ui.json").exists() and not (profile/"servers.dat").exists()
    print(exe.resolve(), "offline demo checked")

if __name__=="__main__":
    run()

"""Capture actual preview frames, one process at a time. Never run application maintenance."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
from PIL import Image
from capture import OUT, REPO

# All invocations pass --preview before any other arguments.
SCENES = {
    'new': '--new --vertical --dark',
    'update': '--update --vertical --dark',
    'repair': '--repair --horizontal --light',
    'data': '--data --vertical --light',
    'confirm': '--data --confirm --vertical --dark',
    'remove-wide': '--update --horizontal --dark --confirm',
    'remove-small': '--update --vertical --small --light --confirm',
    'new-wide': '--new --horizontal --dark',
    'new-small': '--new --vertical --small --light',
    'repair-tall': '--repair --vertical --dark',
    'update-wide': '--update --horizontal --light',
    'update-small': '--update --small --horizontal --dark',
    'success': '--new --success --vertical --dark',
    'error': '--update --failed --vertical --light',
    'cancelled': '--update --cancelled --horizontal --dark',
    'cleanup': '--data --busy --removing --stage=4 --vertical --dark',
    'removed': '--data --success --removing --horizontal --light',
    'cleanup-error': '--update --failed --removing --small --vertical --light',
}
for dpi in (125,150,200):
    SCENES[f'portrait-{dpi}'] = f'--new --vertical --dark --dpi-{dpi}'
    SCENES[f'wide-{dpi}'] = f'--repair --horizontal --light --dpi-{dpi}'
    SCENES[f'minimum-{dpi}'] = f'--data --confirm --vertical --light --small --dpi-{dpi}'
for n in range(6):
    SCENES[f'progress-{n+1}'] = f'--update --busy --stage={n} --vertical --dark'
    SCENES[f'clean-{n+1}'] = f'--update --busy --removing --stage={n} --horizontal --light'
REMOVAL = {
    'removal': '--update --confirm --vertical --dark',
    'removal-wide': '--data --confirm --horizontal --light',
    'removal-busy': '--update --busy --stage=2 --vertical --dark',
    'removal-error': '--update --failed --horizontal --dark',
    'removal-ready': '--data --success --vertical --light',
}

def local_build(role):
    env=dict(os.environ)
    env.pop('ZZZVPN_PACKAGE',None)
    env.pop('ZZZVPN_HELPER',None)
    target=Path(env.get('CARGO_TARGET_DIR',REPO/'target')) / env.get('CARGO_BUILD_TARGET','')
    subprocess.run(['cargo','build','--locked','--offline','-p','zzzvpn-app',
                    '--features',role+',ui-audit'],cwd=REPO,check=True,env=env)
    exe=OUT/(role+'-preview.exe')
    OUT.mkdir(exist_ok=True,parents=True)
    shutil.copyfile(REPO/target/'debug'/'zzzvpn-app.exe',exe)
    subprocess.run(['cargo','build','--locked','--offline','-p','zzzvpn-app'],cwd=REPO,check=True,env=env)
    return exe

def preview(exe, name, flags):
    folder=OUT/('setup-'+name)
    folder.mkdir(exist_ok=True,parents=True)
    picture=folder/'preview.png'
    picture.unlink(missing_ok=True)
    subprocess.run([str(exe.resolve()),'--preview',*flags.split(),'--capture'],cwd=folder,
                   env=dict(os.environ,LOCALAPPDATA=str(folder/'profile')),check=True,timeout=40)
    assert picture.stat().st_size>10000 and not (folder/'profile'/'ZZZvpn').exists(),name
    if '--horizontal' in flags:
        logical=(694,430) if '--small' in flags else (928,574)
    else:
        logical=(325,430) if '--small' in flags else (448,790)
    scale=next((x/100 for x in (125,150,200) if f'--dpi-{x}' in flags),1.)
    with Image.open(picture) as image:
        assert all(abs(n-target*scale)<=1 for n,target in zip(image.size,logical)),(name,image.size,logical,scale)
        print(name,*image.size,flush=True)
        image.verify()

def exercise(exe):
    for name,args in [('update',['--update']),('absent',['--new']),('high-dpi',['--update','--dpi-150'])]:
        folder=OUT/('controls-'+name)
        folder.mkdir(exist_ok=True,parents=True)
        result=folder/'review.txt'
        result.unlink(missing_ok=True)
        env=dict(os.environ,LOCALAPPDATA=str(folder/'profile'),ZZZVPN_PREVIEW_INPUT_TEST='1')
        subprocess.run([str(exe.resolve()),'--preview','--vertical','--dark',*args],cwd=folder,
                       env=env,check=True,timeout=40)
        assert not (folder/'profile'/'ZZZvpn').exists()
        text=result.read_text(encoding="utf-8")
        assert "preview=true" in text and "portrait=true confirm=false task=false" in text
        print(name,text,flush=True)

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--installer',type=Path)
    parser.add_argument('--uninstaller',type=Path)
    parser.add_argument('--controls',action='store_true')
    args=parser.parse_args()
    if args.controls:
        exercise(local_build('installer'))
    else:
        for exe, scenes,role in [(args.installer,SCENES,'installer'),(args.uninstaller,REMOVAL,'uninstaller')]:
            binary=exe if exe else local_build(role)
            for name,flags in scenes.items():
                preview(binary,name,flags)
        for group in ('progress','clean'):
            import hashlib
            frames={hashlib.sha256((OUT/f'setup-{group}-{i}'/'preview.png').read_bytes()).digest() for i in range(1,7)}
            assert len(frames)==6,group
        print(len(SCENES)+len(REMOVAL),'preview states verified')

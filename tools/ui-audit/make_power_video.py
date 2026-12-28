"""Edit the real demo recording, using only frame times and measured HWND movement.
FFmpeg supplies a plain matte, two camera moves and the final silent encode.
"""
from pathlib import Path
import argparse
import csv
import shutil
import subprocess

parser=argparse.ArgumentParser()
parser.add_argument('--ffmpeg',default=shutil.which("ffmpeg"))
parser.add_argument('--output',type=Path)
args=parser.parse_args()
if not args.ffmpeg:parser.error("FFmpeg is required")
root=Path(__file__).resolve().parents[2]
work=root/'target/button-physics/movie'
out=(args.output or work/'ZZZvpn-Button.mp4').resolve()
out.parent.mkdir(parents=True,exist_ok=True)
data=list(csv.DictReader((work/"frames.csv").open()))
video=[r for r in data if int(r["repeat"])>0]
duration=sum(int(r["repeat"]) for r in video)/60
assert 18.5<duration<18.7 and {r["width"]for r in video}=={"1568"} and {r["height"]for r in video}=={"980"}
assert max(int(r['x'])for r in video)-min(int(r['x'])for r in video)>260
assert all(int(r['mark0'])*int(r['mark1'])*int(r['mark2']) for r in video)
dx0,dy0=int(video[0]['x']),int(video[0]['y'])
moves=[]
last=(176,50)
for r in video:
    x=176+int(r['x'])-dx0
    y=50+int(r['y'])-dy0
    if (x,y)==last:continue
    stamp=max(0.,(int(r['clip_frame'])-0.25)/60.)
    moves.append(f"{stamp:.6f} [enter] overlay@desk x {x}, [enter] overlay@desk y {y};")
    last=(x,y)
assert last==(176,50) and len(moves)>25
(work/"drag.txt").write_text('\n'.join(moves)+'\n',encoding="ascii")
def ease(a,b):
    return f"(0.5-0.5*cos(PI*clip((on-{round(a*60)})/{round((b-a)*60)},0,1)))"
zoom=f"1+1.765*({ease(0.82,1.88)}-{ease(8.42,9.34)}+{ease(13.13,14.18)}-{ease(16.79,17.92)})"
graph=(f"color=c=0x24252a:s=1920x1080:r=60:d={duration:.6f},format=rgb24,sendcmd=f=drag.txt[canvas];"
       "[0:v]settb=expr=1/60,setpts=N,format=rgb24[full];"
       "[canvas][full]overlay@desk=x=176:y=50:eval=frame:format=rgb:shortest=0,"
       "scale=out_color_matrix=bt709:flags=lanczos+accurate_rnd,format=yuv444p,"
       f"zoompan=z='{zoom}':x='(iw-iw/zoom)*0.5204':y='(ih-ih/zoom)*0.236':d=1:s=1920x1080:fps=60,"
       "format=yuv420p[output]")
subprocess.run([args.ffmpeg,"-nostdin","-loglevel","error","-y","-i","base.mkv",
    "-filter_complex",graph,"-map","[output]","-an","-c:v","libx264","-preset","fast",
    "-threads","5","-crf","15","-x264-params","colorprim=bt709:transfer=bt709:colormatrix=bt709","-color_primaries","bt709","-colorspace","bt709","-color_trc","bt709",
    "-movflags","+faststart",str(out)],cwd=work,check=True)
# Count decoded pictures as well as requested frame times.
probe=subprocess.run([args.ffmpeg,"-nostdin","-loglevel","error","-nostats","-progress","pipe:1","-i",str(out),"-f","null","-"],check=True,capture_output=True,text=True)
fields=dict(row.split("=",1)for row in probe.stdout.splitlines()if "=" in row)
assert int(fields["frame"])==round(duration*60) and fields["dup_frames"]==fields["drop_frames"]=="0",fields
print(out.name,fields["frame"],"frames",round(duration,3),"seconds",len(moves),"position changes",out.stat().st_size,"bytes")


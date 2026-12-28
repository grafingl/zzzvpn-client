"""Read-only checks of native screenshots, egui scenarios and captured demo frames.
Requires Pillow and NumPy. No GUI automation or network access in this checker.
"""
import argparse
import csv
import hashlib
import math
from pathlib import Path
import numpy as np
from PIL import Image

ROOT=Path(__file__).resolve().parents[2]
QA=ROOT/"target/ui-audit"
WORK=ROOT/"target/button-physics"

def rows(p):
    with p.open(encoding="utf-8-sig",newline="") as src:
        return list(csv.DictReader(src))

def png(p):
    with Image.open(p) as im:
        return np.asarray(im.convert("RGB"),dtype=np.int16)

def components(binary,k):
    points=set(zip(*np.where(binary)))
    dots=lines=0
    while points:
        y,x=points.pop()
        todo=[(y,x)]
        y0=y1=y;x0=x1=x
        count=0
        while todo:
            y,x=todo.pop()
            count+=1
            y0=min(y0,y);y1=max(y1,y);x0=min(x0,x);x1=max(x1,x)
            for dy in (-1,0,1):
                for dx in (-1,0,1):
                    q=(y+dy,x+dx)
                    if q in points:
                        points.remove(q)
                        todo.append(q)
        span=math.hypot(y1-y0,x1-x0)/k
        dots+=span<5.5 and count>0
        lines+=span>10 and count>=7
    return int(dots),int(lines)

def area(image,x,y,k):
    # Return masks for the interior, full-power icon, relief and strokes.
    size=math.ceil(121*k)
    patch=image[y-size:y+size,x-size:x+size]
    b,a=np.mgrid[-size:size,-size:size]
    a=(a+0.5)/k;b=(b+0.5)/k
    radius=np.hypot(a,b)
    band=(radius>=52)&(radius<79)&~((abs(a)<21)&(b>51))&~((abs(a)<16)&(b< -35))
    glyph=((abs(a)<4)&(b> -48)&(b< -14))|((abs(np.hypot(a,b+3)-38.5)<2.5)&(b> -28))
    housing=(radius>84)&(radius<116)
    return patch,a,b,radius,band,glyph,housing

def idle_pixels(images,x,y,k,title):
    samples=[]
    dust=[];ribbons=[];neutral=[];body=[];emblem=[];hi=[]
    for p in images:
        patch,a,b,radius,band,glyph,housing=area(png(p),x,y,k)
        light=(patch[:,:,1]>65)&band
        n,m=components(light,k)
        dust.append(n);ribbons.append(m);hi.append(int(light.sum()))
        r,g,blue=patch[radius<=80].T
        neutral.append(int(((g>r+22)&(g>blue+45)).sum()))
        score=lambda values:hashlib.sha256(values.tobytes()).digest()
        samples.append(score(patch[band]))
        body.append(score(patch[housing]))
        emblem.append(score(patch[glyph]))
    print(title,"frames",len(images),"different annulus",len(set(samples)),
          "small clusters min/median",min(dust),np.median(dust),
          "long clusters min/median",min(ribbons),np.median(ribbons),
          "bright pixels min",min(hi),"lime max",max(neutral),"body/icon",len(set(body)),len(set(emblem)))
    assert len(set(samples))==len(images) and len(set(body))==len(set(emblem))==1
    assert min(dust)>=2 and np.median(dust)>=4 and np.median(ribbons)>=1 and min(hi)>12
    assert max(neutral)==0

def static_pixels(images,x,y,k):
    frames=[]
    for img in images:
        patch,_,_,rad,*_=area(png(img),x,y,k)
        frames.append(patch[rad<81])
    assert all(np.array_equal(frames[0],arr) for arr in frames[1:]),"reduced changed"
    print("static",images[0].name,"identical frames",len(frames))

def phase_log(name):
    folder=QA/"screens"/name
    data=rows(folder/"motion.csv")
    ids=[int(r["frame"])for r in data]
    assert len(set(ids))==len(ids) and all(a<b for a,b in zip(ids,ids[1:]))
    events=[]
    fields=["press","seal","fault","side"]
    prev=[0,0,0,0]
    for r in data:
        counts=[int(r[f])for f in fields]
        for field,x,y in zip(fields,prev,counts):
            if y!=x:
                assert y==x+1
                events.append((field,r))
        prev=counts
    print(name,len(data),"frames · press, seal, fault, side",*prev)
    if name=="power-physics":
        assert prev==[7,2,0,0]
        points=[(float(v["last_x"]),float(v["last_y"])) for event,v in events if event=="press"]
        assert points[0][0]<-70 and points[1][0]>70 and points[6][0]<-70
        assert all(math.hypot(*p)<80.3 for p in points) and all(p==(0.,0.) for p in points[3:6])
        assert all(r["actual"]=="Connected" for e,r in events if e=="seal")
        print("origins",points)
        values=[float(r["wake"]) for r in data]
        assert max(values)>100 and min(values)< -100
        assert any(r["held"]=="true" for r in data)
        print("wake min/max",min(values),max(values))
    elif name=="power-guard":
        assert prev==[0,0,0,0]
        static_pixels([folder/"frozen-1.png",folder/"frozen-2.png"],578,220,1.)
        frozen=[r for r in data if r["reduced"]=="true"]
        assert len({r["tick"]for r in frozen})==1
        assert len(frozen)>1 and any(r["physics"]=="false" for r in data)
        assert not any(r["held"]=="true" for r in data)
        assert data[-1]["allowed"]=="false"
    elif name=="power-focus":
        assert prev==[8,1,0,0]
        assert any(r["focus"]=="true"for r in data)
        presses=[r for field,r in events if field=="press"]
        assert all(float(presses[n]["last_x"])==float(presses[n]["last_y"])==0. for n in (0,1,2,3,5,7))
        assert float(presses[4]["origin_x"])>640 and float(presses[4]["last_x"])< -70
        assert float(presses[6]["scale"])<0.82 and float(presses[6]["last_x"])>70
    elif name=="power-modes":
        assert prev==[2,7,1,5]
        for field,r in events:
            if field=="fault":
                assert r["actual"]=="Failed" and float(r["last_x"])>70 and float(r["last_y"])<0
            if field=="side":assert r["actual"]=="Connecting"
            if field=="press":assert float(r["last_x"])==float(r["last_y"])==0.
    return data

def screenshots():
    for name,prefix,count,x,y,k,static in [
        ("power","idle",32,578,220,1.,["reduced","reduced2","reduced3"]),
        ("idle-eco","eco",24,224,300,0.782,["static-1","static-2","static-3"])]:
        path=QA/"screens"/name
        idle_pixels([path/f"{prefix}-{i}.png" for i in range(count)],x,y,k,name)
        static_pixels([path/f"{n}.png"for n in static],x,y,k)
        for stage in (["hover","hold","hold2"] if name=="power" else ["hover","hold"]):
            # The ROI is smaller than the uncompressed housing. Its centre may
            # drift with the original hover spring. No lime is allowed anywhere in it.
            patch,_,_,rad,*_=area(png(path/(stage+".png")),x,y,k)
            red,green,blue=patch[rad<93].T
            assert not np.any((green>red+22)&(green>blue+45)),(name,stage)
        print(name,"hover/hold colours neutral")
        trace=phase_log(name)
        frames=[r for r in trace if r["reduced"]=="true"]
        assert len({r["tick"]for r in frames})==1
        assert int(trace[-1]["motes"])==(43 if name=="idle-eco"else 90)
    for name in ["power-guard","power-modes","power-physics","power-focus"]:
        phase_log(name)


def recorded():
    for label in ('verify','movie'):
        folder=WORK/label
        frames=rows(folder/'frames.csv')
        stats={r['frame']:r for r in rows(folder/'motion.csv')}
        assert frames and len({r['frame']for r in frames})==len(frames)
        assert all(int(r['frame'])-int(r['request'])==1 for r in frames)
        marks=[min(int(r[f'mark{i}']) for i in range(3))for r in frames]
        assert min(marks)>=3, "missing foreground stroke"
        palette={tuple(int(r[k])for k in ('r','g','b')) for r in frames}
        wanted={(255,255,255),(255,132,0),(178,255,0)}
        if label=="verify":wanted.add((255,52,67))
        assert palette==wanted
        stage=[stats[r['frame']] for r in frames]
        for r,state in zip(frames,stage):
            color=tuple(int(r[k])for k in ('r','g','b'))
            assert color==dict(Disconnected=(255,255,255),Connecting=(255,132,0),Connected=(178,255,0),
                            Disconnecting=(255,132,0),Failed=(255,52,67))[state['phase']]
        print(label,"frames",len(frames),"min mark pixels",min(marks),"frame lag 1 confirmed")
        if label=='verify':
            idle=[r for r in frames if float(r["render_s"])<15.2]
            assert float(idle[-1]['render_s'])-float(idle[0]['render_s'])>=15
            hashes=[len({r[key]for r in idle})for key in ("face_hash","body_hash","icon_hash","label_hash")]
            assert hashes==[len(idle),1,1,1],hashes
            assert min(int(r['bright']) for r in idle)>55
            print("No background · idle hashes [annulus, housing, icon, caption]",hashes)
        else:
            assert sum(int(r["repeat"])for r in frames)==1116
            assert len([r for r in frames if int(r["repeat"])>1])<=15
            print("video frames",sum(int(r["repeat"])for r in frames),
                  "duplicates",sum(max(0,int(r["repeat"])-1)for r in frames))
        x=[int(r['x'])for r in frames]
        assert max(x)-min(x)>260 and x[-1]==x[0]
        shift=15.32 if label=='verify' else 0
        def drift(a,b):
            return [float(s['pan_x'])for r,s in zip(frames,stage) if a<float(r["render_s"])-shift<b]
        start=min(drift(10.36,10.58))
        brake=max(drift(10.59,10.94))
        rest=abs(drift(12.73,12.85)[-1])
        print("window span",max(x)-min(x),"right drag",round(start,3),"brake",round(brake,3),"end",round(rest,3))
        assert start< -0.5 and brake>0.5 and rest<0.6
        counts=tuple(int(stage[-1][k])for k in ['press','seal','fault'])
        assert counts==((3,2,1)if label=="verify"else(2,1,0)),counts
        for sign,t0 in [(-1,4.73),(1,14.78)]:
            active=[s for r,s in zip(frames,stage) if t0<float(r["render_s"])-shift<t0+0.83 and s["last"]=="press"]
            assert active and float(active[0]["last_x"])*sign>70
            assert min(float(s["radius"]) for s in active)<14
            assert max(float(s["radius"]) for s in active)>154

def native():
    root=QA/'button-frames'
    for mode in ('client','demo','demo-reduced','setup','setup-reduced'):
        folder=root/mode
        files=[folder/f"frame-{i:03}.png" for i in range(9 if mode.endswith('reduced')else 43)]
        stamps=[float(r['milliseconds'])/1000 for r in rows(folder/'frames.csv')]
        assert len(files)==len(stamps)
        if not mode.startswith('setup'):
            height,width=png(files[0]).shape[:2]
            if height>width:
                k=min(width/448,1.55,height/505)
                center=(round(width/2),round(300*k),0.782*k)
            else:
                k=min(width/1120,height/700)
                center=(round(width/2+18*k),round(height/2-130*k),k)
            if mode.endswith('reduced'):static_pixels(files,*center)
            else:idle_pixels(files,*center,mode)
        samples=[]
        dial=[]
        for name in files:
            frame=png(name)
            if mode.startswith('setup'):
                # The setup preview is deliberately unchanged. Inspect the two
                # triplets on both the normal action and disabled remove button.
                assert frame.shape[:2]==(694,422)
                dial.append(hashlib.sha256(frame[170:330,132:289].tobytes()).digest())
                coords=[]
                for base in (545,617):
                    for left in (54,341):
                        y,x=np.mgrid[base-15:base+15,left-11:left+34]
                        pixels=frame[y,x]
                        key=pixels[:,:,1]<65 if base<570 else pixels[:,:,1]>120
                        for i in range(3):
                            mask=key&(abs(x+.55*(y-base)-(left+i*9.36))<=4.2)
                            assert mask.sum()>=12,(name,left,base,i)
                            coords.append(float((y[mask]+0.5).mean()))
            else:
                assert frame.shape[:2]==(height,width)
                data,a,b,_,_,_,_=area(frame,*center)
                coords=[]
                for mid in [-9,0,9]:
                    mask=(abs(a-mid)<3.5)&(abs(b-64)<6.8)&(data.min(axis=2)>215)
                    assert mask.sum()>=5,(mode,mid,mask.sum())
                    coords.append(float(b[mask].mean())*center[2]+center[1])
            samples.append(coords)
        signal=np.asarray(samples,dtype=float)
        if 'reduced' in mode:
            assert np.ptp(signal,axis=0).max()<0.00001
            print(mode,'static',len(samples),'frames, no mark displacement')
        else:
            t=np.asarray(stamps)
            def fit(period):
                phase=t*math.tau/period
                basis=np.column_stack([np.ones_like(t),np.sin(phase),np.cos(phase)])
                coef=np.linalg.lstsq(basis,signal,rcond=None)[0]
                return float(np.mean((basis@coef-signal)**2)),coef
            period=min(np.arange(2.90,3.38,0.001),key=lambda p:fit(p)[0])
            assert abs(period-math.pi)<0.05,(mode,period)
            coef=fit(period)[1]
            amplitude=np.hypot(coef[1],coef[2])
            angles=np.arctan2(-coef[2],-coef[1]).reshape(-1,3)
            delays=(-np.diff(angles,axis=1))%math.tau*period/math.tau
            print(mode,'fitted period',round(period,4),'s · mean delay',round(float(delays.mean()),4),'s · min/max amplitude',round(amplitude.min(),3),round(amplitude.max(),3))
            if not mode.startswith('setup'):
                assert np.max(abs(amplitude/center[2]-2.85))<0.35 and np.max(abs(delays-0.35))<0.07
        if mode.startswith('setup'):
            assert len(set(dial))==1, "setup dial should not acquire the new effect"
        dest=WORK/f'{mode}-native.csv'
        with dest.open('w',newline='',encoding="utf-8")as f:
            writer=csv.writer(f)
            writer.writerow(['t_s']+[f'y_{i+1}'for i in range(signal.shape[1])])
            for t,values in zip(stamps,samples):writer.writerow([t]+[round(y,4)for y in values])

if __name__=="__main__":
    cli=argparse.ArgumentParser()
    cli.add_argument('checks',nargs='*')
    opts=cli.parse_args()
    checks={"screens":screenshots,"record":recorded,"native":native}
    for check in opts.checks or checks:
        checks[check]()


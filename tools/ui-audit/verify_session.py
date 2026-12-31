"""Verify the painted spring on each side and real elapsed time in the UI."""
import re
from PIL import Image


def grip(folder, state, controls):
    def centroid(key, side, yellow):
        name = ("Обычный", "Двойной VPN")[side]
        cx, cy = next((float(x), float(y)) for x, y, label in
                      (row.split(" ", 2) for row in controls(key)) if label == name)
        x0, x1 = [(9, 176), (275, 446)][side]
        with Image.open(folder / (key + ".png")) as picture:
            img = picture.convert("RGB")
            points = []
            for x in range(x0, x1):
                for y in range(round(cy)-35, round(cy)+36):
                    r, g, b = img.getpixel((x, y))
                    if r > 154 and g > 154 and (b < 90 if yellow else b > 148):
                        points.append((x, y))
        assert len(points) > 400, (key, name, len(points))
        # A fixed crop cuts the inboard part of a moving face. Measure the
        # outboard edge (and vertical centroid), not the cropped X centroid.
        xs, ys = zip(*points)
        return (max(xs) if side else min(xs)), sum(ys)/len(ys)

    def shift(before, after, side, active):
        x, y = centroid(before, side, active)
        a, b = centroid(after, side, active)
        return a-x, b-y

    def check(before, after, side, active, dx, dy):
        x, y = shift(before, after, side, active)
        assert dx*x >= 2 and dy*y > 3 and x*x+y*y < 14**2, (after, x, y)
        assert max(map(abs, shift(before, after, 1-side, not active))) < 0.6
        assert controls(before) == controls(after), (before, after, "hit targets moved")

    check("pair", "right-pulled", 1, True, 1, 1)
    check("pair", "left-pulled", 0, False, -1, -1)
    check("single", "yellow-left", 0, True, -1, 1)
    check("single", "gray-right", 1, False, 1, -1)
    for side in [0, 1]:
        assert max(map(abs, shift("pair", "held-mode", side, side==1))) < 0.45
        assert max(map(abs, shift("single", "single-back", side, side==0))) < 0.45
    for key in ("pair", "restored", "held-mode", "returned", "click"):
        state(key, "double=true", "A=Some(10) B=Some(1)")
    for key in ("single", "single-back", "final"):
        state(key, "double=false")


def timer(state, labels):
    def reading(key):
        state(key, "state=Connected")
        matches = [re.fullmatch(r"Время подключения · (\d{2,}):([0-5]\d):([0-5]\d)", s) for s in labels(key)]
        values = [tuple(map(int, m.groups())) for m in matches if m]
        assert len(values)==1, (key,"missing or duplicate connection timer")
        h, m, s = values[0]
        return h*3600+m*60+s
    for key in ("off", "pending", "settings", "stopping", "stopped", "failed"):
        assert not any(s.startswith("Время подключения") for s in labels(key)), key
    assert reading("later") >= reading("connected")+1
    assert reading("home") >= reading("later")+2
    assert reading("wake") >= reading("home")+2
    assert reading("wide-settings") >= reading("wide") >= reading("wake")
    assert reading("double") <= 2
    assert reading("small") >= reading("double")
    assert reading("reduced-again") > reading("reduced")


def marks(folder, labels):
    from math import atan2, degrees
    samples=["start"]+["drift"+str(i) for i in range(1,7)]
    data=[]
    for key in samples+["quiet","quiet-next"]:
        rows=(folder/(key+".targets")).read_text(encoding="utf-8").splitlines()
        def center(target):
            return next((float(x),float(y)) for x,y,title in (row.split(" ",2) for row in rows) if title.startswith(target))
        cx,cy=center("Отключить")
        ax,ay=center("Время подключения")
        with Image.open(folder/(key+".png")) as opened:
            image=opened.convert("RGB")
            angle=[]
            pins=[]
            for x in range(round(cx)+45,round(cx)+85):
                for y in range(round(cy)-97,round(cy)-45):
                    a=degrees(atan2(x+0.5-cx,cy-y-0.5))
                    r,g,b=image.getpixel((x,y))
                    if 32<a<50 and r>205 and g>160 and b<88 and r>g*0.94:
                        angle.append(a)
            for x in range(round(ax)+50,round(ax)+80):
                for y in range(round(ay)-8,round(ay)+9):
                    r,g,b=image.getpixel((x,y))
                    if g>155 and g>r*1.1 and b<80:
                        pins.append(x)
            assert len(angle)>19 and len(pins)>62, (key,len(angle),len(pins))
            data.append((sum(angle)/len(angle),sum(pins)/len(pins)))
    for i,element in enumerate(("disc","timer")):
        values=[p[i] for p in data[:-2]]
        assert max(values)-min(values)>2.0,(element,"stalled",values)
        assert abs(data[-1][i]-data[-2][i])<0.25,(element,"motion disabled",data[-2:])
    for key,reading in [(k,"00:00:08") for k in samples]+[
        ("before-hour","00:59:59"),("hour","01:00:00"),("hundred","100:00:00"),
        ("quiet","00:59:49"),("quiet-next","00:59:50")]:
        assert "Время подключения · "+reading in labels(key), (key,reading)


def light(folder, states, labels):
    from PIL import ImageStat
    for key in ["paper","pair","working","live","wide","failure","dark"]:
        ppp=float(re.search(r"ppp=([0-9.]+)",states[key])[1])
        bright="light=true" in states[key]
        targets=(folder/(key+".targets")).read_text(encoding="utf-8").splitlines()
        def find(prefix):
            return next((float(x)*ppp,float(y)*ppp) for x,y,title in
                         (row.split(" ",2) for row in targets) if title.startswith(prefix))
        with Image.open(folder/(key+".png")) as opened:
            img=opened.convert("L")
            ox,oy=find("Обычный")
            dx,dy=find("Двойной VPN")
            k=(dx-ox)/207.75
            x,y=(ox,oy) if "double=true" in states[key] else (dx,dy)
            def value(x,y,w,h):
                return ImageStat.Stat(img.crop((round(x-w*k),round(y-h*k),round(x+w*k),round(y+h*k)))).mean[0]
            button=value(x,y,54,13)
            assert (button>155 if bright else button<128),(key,"mode surface",button)
            # Sample the actual gaps between the glyph and outer scale.
            px,py=find("Подключить" if key in ("paper","pair","failure") else "Отключить")
            base=value(px-69*k,py,8,7)
            assert (base>140 if bright else base<96),(key,"disc surface",base)
            if key in ("live","wide","dark"):
                cx,cy=find("Время подключения")
                timer_plate=value(cx,cy,44,10)
                assert (timer_plate>130 if bright else timer_plate<127),(key,"time surface",timer_plate)
                assert "Время подключения · 00:12:34" in labels(key)
    assert "double=true" in states["grip"]


def shake(folder, state, controls):
    """Match actual WGPU pixels to their resting position, not to the hit boxes."""
    import csv
    from math import hypot
    from PIL import ImageChops, ImageStat

    with (folder/"window.csv").open(encoding="utf-8") as file:
        trajectory = list(csv.reader(file))
    for segment in ("move", "both", "quiet"):
        path = [(float(r[3]), float(r[4])) for r in trajectory if r[2] == segment]
        assert path and all(max(axis)-min(axis)>50 for axis in zip(*path)), segment

    def position(key, label):
        return next((float(x), float(y)) for x, y, name in
                    (row.split(" ", 2) for row in controls(key)) if name.startswith(label))

    def locate(reference, frame, point, half_width, half_height):
        x,y = map(round, point)
        box = (x-half_width, y-half_height, x+half_width, y+half_height)
        pattern = reference.crop(box)

        def score(dx,dy):
            crop = frame.crop((box[0]+dx,box[1]+dy,box[2]+dx,box[3]+dy))
            return ImageStat.Stat(ImageChops.difference(pattern,crop)).mean[0]

        grid = range(-15,16,3)
        _,ix,iy = min((score(x,y),x,y) for x in grid for y in grid)
        _,ix,iy = min((score(x,y),x,y) for x in range(ix-2,ix+3) for y in range(iy-2,iy+3))
        return ix,iy

    for rest,prefix,paired in [("single","s",False),("double","d",True)]:
        with Image.open(folder/(rest+".png")) as opened:
            reference = opened.convert("L")
        left = position(rest,"Обычный")
        right = position(rest,"Двойной VPN")
        core = ((left[0]+right[0])/2,left[1])
        moves=[]
        for key in [prefix+str(i) for i in range(1,7)]+[rest+"-rest"]:
            state(key, "double="+str(paired).lower(), "toggles=0")
            assert controls(rest)==controls(key), (key, "interaction target shifted")
            with Image.open(folder/(key+".png")) as opened:
                frame=opened.convert("L")
            a=locate(reference,frame,left,70,23)
            b=locate(reference,frame,right,77,23)
            c=locate(reference,frame,core,24,24)
            card=locate(reference,frame,position(rest,"Вход ·" if paired else "Страна ·"),65,28)
            assert all(max(abs(u-v) for u,v in zip(item,c))<=1 for item in (a,b)), (key,a,c,b)
            if paired:
                timer=locate(reference,frame,position(rest,"Время подключения"),76,15)
                status=locate(reference,frame,position(rest,"Сведения о подключении"),95,13)
                assert all(abs(u-v)<=1 for u,v in zip(timer,status)), (key,timer,status)
            if key.endswith("-rest"):
                assert a==b==c==card==(0,0), (key,"not settled")
            else:
                moves.append((a,card))
        assert max(hypot(*p) for _,p in moves)>3, (rest,"no reference motion")
        assert 3<max(hypot(*p) for p,_ in moves)<=13, (rest,"strip is stuck",moves)
        for axis in (0,1):
            values=[p[axis] for p,_ in moves]
            assert min(values)<0<max(values), (rest,"no reversal",values)
    for key in ("both-held","both-rest"):
        state(key,"double=true","state=Connected","toggles=0")
        assert controls(key)==controls("double"), key
    with Image.open(folder/"double.png") as original, Image.open(folder/"both-rest.png") as returned:
        ref=original.convert("L")
        end=returned.convert("L")
        for label in ("Обычный","Двойной VPN","Время подключения"):
            assert locate(ref,end,position("double",label),58,15)==(0,0), label
    for key in ("still-moving","still-end"):
        state(key,"double=true","toggles=0")
        with Image.open(folder/"still.png") as at_rest, Image.open(folder/(key+".png")) as current:
            assert ImageChops.difference(at_rest.convert("RGB"),current.convert("RGB")).getbbox() is None, key

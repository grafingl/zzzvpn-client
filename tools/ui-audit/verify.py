"""Verify the current run's states and hit targets. No golden screenshots."""
import json
import re
import struct


def verify(case, folder):
    lines = (folder/'check.log').read_text(encoding="utf-8").splitlines()
    states = {l.split()[1]: l for l in lines if l.startswith(("mark ", "shot "))}
    expected = [l.split()[1] for l in case.read_text(encoding='utf-8').splitlines() if l.startswith(("shot ", "mark "))]
    assert list(states) == expected, (case.stem, list(states), expected)

    def state(key, *parts):
        for part in parts:
            assert part in states[key], (key, part, states[key])

    def controls(name):
        return (folder / f'{name}.targets').read_text(encoding="utf-8").splitlines()

    def labels(key):
        return [s.split(" ", 2)[2] for s in controls(key)]

    def requires(key, *names):
        current = labels(key)
        for name in names:
            assert any(line.startswith(name) for line in current), (case.stem, key, name, current)

    def picture(key):
        return (folder/f'{key}.png').read_bytes()

    for name in expected:
        # The four navigation destinations have the same baseline on every screen.
        items = controls(name)
        bar = [item.split(" ", 2) for item in items[-4:]]
        assert [item[2] for item in bar] == ['Главная', 'Серверы', 'Избранное', 'Настройки'], (name, bar)
        assert len({item[1] for item in bar}) == 1, (name, bar)
        line = states[name]
        if line.startswith("shot "):
            w, h = struct.unpack('>II', picture(name)[16:24])
            scale = float(re.search(r'ppp=([0-9.]+)', line)[1])
            assert all(0 <= float(x) * scale < w and 0 <= float(y) * scale < h for x, y, _ in bar), name
            assert not any(token in picture(name) for token in [b"example.invalid", b"fixture@"])

    stem = case.stem
    if stem in {"session-shake", "session-shake-wide"}:
        import verify_session
        verify_session.shake(folder, state, controls)
    if stem == "session-light":
        import verify_session
        verify_session.light(folder,states,labels)
    if stem == "session-marks":
        import verify_session
        verify_session.marks(folder,labels)
    if stem in {"session-grip", "session-timer"}:
        import verify_session
        if stem == "session-grip":
            verify_session.grip(folder, state, controls)
        else:
            verify_session.timer(state, labels)
    if stem in {"profile-hover", "hover-controls"}:
        import verify_hover
        verify_hover.verify(stem, folder, state, controls)
    if stem in {"black-hole-idle", "black-hole-pause", "black-hole-dpi"}:
        import verify_idle
        verify_idle.verify(stem, folder, states, state)
    if stem in {"black-hole", "black-hole-sizes"}:
        import verify_black_hole
        verify_black_hole.verify(stem, folder, states, state, requires)
    if stem in {"route-apps", "route-apps-wide"}:
        def apps(key, total, active, protection="Off"):
            state(key, " protection="+protection+" ", f" apps={total} app_enabled={active}")
        if stem=="route-apps":
            for key in ("library","empty","cleared"):
                apps(key,0,0)
            requires("library","Приложения","Установить профиль","RoscomVPN")
            requires("empty","Добавить EXE")
            apps("dropped",1,1)
            requires("dropped","Убрать internal-audit.exe")
            for key in ("added","expanded"):
                apps(key,3,3)
                requires(key,"Studio.exe","Launcher.exe","PLAYER.exe","Отключить все")
            requires("expanded","Скопировать путь")
            assert "Скопировать путь" not in labels("added")
            apps("paused",3,2)
            for key in ("removed","duplicate","connected","first"):
                apps(key,2,1)
            assert "PLAYER.exe" not in labels("removed")
            apps("live",2,2)
            state("live","state=Connected","active_mode=Some(Tun)")
            apps("all-off",2,0)
            state("all-off","state=Connected")
            for key in ("direct","protected"):
                apps(key,2,1,"DirectOnly")
                state(key,"state=Disconnected")
            apps("blocked",2,0,"RoutedBlocked")
            apps("strict",3,0,"Blocked")
            requires("strict","Убрать Сервис.exe")
            assert "Studio.exe" not in labels("strict")
            apps("off",3,0)
        else:
            from PIL import Image
            for key in ("pair","lower"):
                apps(key,2,2)
            for key in ("second","long","small","summary"):
                apps(key,2,1)
            requires("summary","Приложения")
            requires("long","Скопировать путь")
            state("small","ppp=1.50","light=false")
            for key in ("pair","second"):
                state(key,"light=true")
                buttons=[(float(x),float(y)) for x,y,title in
                         (row.split(" ",2) for row in controls(key)) if title=="Tool.exe"]
                assert len(buttons)==2 and buttons[0][1]<buttons[1][1]
                delete=next(float(line.split()[0]) for line in controls(key) if "Убрать Tool.exe" in line)
                with Image.open(folder/(key+".png")) as im:
                    def on(pos):
                        y=round(pos[1])
                        region=im.crop((round(delete-56),y-6,round(delete-21),y+6)).convert("RGB")
                        return sum(r>220 and g>195 and b<80 for r,g,b in region.getdata())>50
                    assert on(buttons[0]) and on(buttons[1])==(key=="pair"), (key,buttons)
    if stem in {"kill-routed", "kill-routed-keys"}:
        from PIL import Image

        def policy(key, status, page="Главная", opened=False, confirm=False):
            state(key, "page="+page, "kill_menu="+str(opened).lower(), "kill_confirm="+str(confirm).lower(),
                  " protection="+status+" ", "applying=false")
            badge={"Off":"Выкл.", "Blocked":"Сеть закрыта", "RoutedBlocked":"Сеть закрыта",
                   "RoutedGuarded":"Маршруты", "DirectOnly":"Только прямые"}[status]
            requires(key, "Kill Switch · "+badge)
            if status=="DirectOnly":
                state(key,"state=Disconnected","active_mode=None")
            if confirm:
                requires(key,"Отмена","Проверить в демо")
            if opened and not confirm:
                requires(key,"Выбрать Вкл.","Выбрать Выкл.")

        def chosen(key, routed):
            options=("Строгий", "С маршрутизацией")
            requires(key,*options)
            scale=float(re.search(r"ppp=([0-9.]+)",states[key])[1])
            pos={item:(round(float(x)*scale),round(float(y)*scale)) for x,y,item in
                 (line.split(" ",2) for line in controls(key))}
            a,b=[pos[label] for label in options]
            assert a[0]<b[0] and a[1]==b[1]
            with Image.open(folder/(key+".png")) as im:
                def yellow(p):
                    x,y=p
                    dx,dy=round(35*scale),round(7*scale)
                    assert 0<x-dx<x+dx<im.width and 0<y-dy<y+dy<im.height
                    return sum(r>220 and g>195 and b<80 for r,g,b in
                               im.crop((x-dx,y-dy,x+dx,y+dy)).convert("RGB").getdata())
                active,other=(b,a) if routed else (a,b)
                assert yellow(active)>100 and yellow(other)<15,(key,active,other)

        if stem == "kill-routed":
            policy("default","Off",opened=True,confirm=True)
            policy("routing-choice","Off",opened=True,confirm=True)
            policy("cancel","Off")
            policy("strict","Blocked","Настройки")
            policy("quick","Blocked","Настройки",True)
            policy("change","Blocked","Настройки",True,True)
            policy("compatible","RoutedBlocked","Настройки")
            requires("compatible","Установить и включить")
            for key in ("direct","settings"):
                policy(key,"DirectOnly","Настройки")
            policy("connected","RoutedGuarded")
            state("connected","state=Connected","active_mode=Some(Tun)")
            policy("offline","DirectOnly",opened=True)
            policy("proxy","DirectOnly")
            state("proxy"," mode=Proxy ")
            policy("no-profile","RoutedBlocked","Настройки")
            policy("strict-choice","RoutedBlocked","Настройки")
            policy("restored","Blocked","Настройки")
            policy("off","Off","Настройки")
            for key in ("default","quick","strict-choice"):
                chosen(key,False)
            for key in ("routing-choice","change","offline","settings"):
                chosen(key,True)
        else:
            policy("small-routed","Off",opened=True,confirm=True)
            policy("applied","RoutedBlocked")
            policy("restored","RoutedBlocked",opened=True)
            policy("back","RoutedBlocked",opened=True,confirm=True)
            policy("cancelled","RoutedBlocked")
            policy("off","Off")
            chosen("small-routed",True)
            chosen("restored",True)
            chosen("back",False)
    if stem in {"kill-picker", "kill-live", "kill-input", "kill-sizes", "profile-kill-unknown"}:
        from PIL import Image, ImageChops

        def kill(key, status, opened=False, confirm=False, page="Главная"):
            state(key, "page="+page, "kill_menu="+str(opened).lower(), "kill_confirm="+str(confirm).lower(),
                  " protection="+status+" ", "applying=false")
            current = labels(key)
            badge = {"Off": "Выкл.", "Guarded": "Вкл.", "Blocked": "Сеть закрыта", "Unknown": "Нет данных"}[status]
            requires(key, "Kill Switch · "+badge)
            for option in ("Выбрать Вкл.", "Выбрать Выкл."):
                assert (option in current) == (opened and not confirm and status!="Unknown"), (key,option)
            if opened:
                state(key, "mode_menu=false")
                assert not any(n in current for n in ("Выбрать TUN","Выбрать Прокси"))
            if confirm:
                assert status=="Off" and opened
                requires(key,"Отмена","Проверить в демо")
            if not (opened and states[key].startswith("shot ")):
                return
            coords={item: (float(x),float(y)) for x,y,item in (s.split(" ",2) for s in controls(key))}
            if status=="Unknown":
                assert "Проверить в демо" not in current
                return
            a,b=[coords[n] for n in (("Отмена","Проверить в демо") if confirm else ("Выбрать Вкл.","Выбрать Выкл."))]
            x,y=coords["Kill Switch · "+badge]
            assert a[0]<b[0] and a[1]==b[1] and 33 < y-a[1]<85, (key,a,b,x,y)
            if not confirm:
                assert a[0]<x<b[0]
            scale=float(re.search(r"ppp=([0-9.]+)",states[key])[1])
            with Image.open(folder/(key+".png")) as im:
                def yellow(p):
                    x,y=map(lambda v:round(v*scale),p)
                    dx,dy=round(30*scale),round(7*scale)
                    assert 0<x-dx<x+dx<im.width and 0<y-dy<y+dy<im.height
                    return sum(1 for u in range(x-dx,x+dx) for v in range(y-dy,y+dy)
                               if im.getpixel((u,v))[0]>225 and im.getpixel((u,v))[1]>199 and im.getpixel((u,v))[2]<65)
                active,inactive=(b,a) if status=="Off" else (a,b)
                assert yellow(active)>125 and yellow(inactive)<10, (key,status)

        if stem=="kill-picker":
            for key in expected:
                state(key,"state=Disconnected","modal=None","mode=Tun")
                kill(key, "Blocked" if key in ("blocked","on","same-on","restored") else "Off",
                     key in ("off","pulled","released","warning","on","double-press"), key in ("warning","double-press"))
            assert controls("off")==controls("pulled")==controls("released")
            with Image.open(folder/"off.png") as at_rest, Image.open(folder/"pulled.png") as pulled:
                def edge(im):
                    return min(range(174,186),key=lambda x:im.getpixel((x,747))[0])
                assert 3<=edge(at_rest)-edge(pulled)<=7
        elif stem=="kill-live":
            for key in expected:
                state(key,"modal=None","A=Some(10) B=Some(1) double=true"," mode=Proxy ")
            for key in ("still-connecting","connected","same-off","switching","normal","stopped"):
                kill(key,"Off")
            kill("before-accept","Off",True,True)
            kill("reconnect","Blocked")
            for key in ("guarded","active","same-on","outside"):
                kill(key,"Guarded",key=="active")
            for key in ("connected","same-off","before-accept","guarded","active","same-on","outside","normal"):
                state(key,"state=Connected","active_mode=Some(Proxy)")
            for key in ("still-connecting","reconnect","switching"):
                state(key,"state=Connecting")
            state("stopped","state=Disconnected")
        elif stem=="kill-input":
            for key in ("left","left-again"):
                state(key,"mode_menu=true","kill_menu=false","kill_confirm=false","protection=Off")
                requires(key,"Выбрать TUN","Выбрать Прокси")
            for key in ("right","fresh","reopened","fast"):
                kill(key,"Off",True)
            for key in ("warning","confirm-key"):
                kill(key,"Off",True,True)
            kill("default-safe","Off")
            kill("accepted","Blocked")
            kill("servers","Blocked",True,page="Серверы")
            kill("server-off","Off",page="Серверы")
            for key in ("list","picker"):
                kill(key,"Off")
                state(key,"modal=Some(Quick)")
            for key in ("shortcut","settings","finished"):
                kill(key,"Off",page="Настройки")
            requires("settings","Отмена","Проверить в демо")
            assert "Проверить в демо" not in labels("finished")
        elif stem=="kill-sizes":
            for key,dpi in (("small",1.),("small-confirm",1.),("tall125",1.25),("wide150",1.5),
                            ("still200",2.),("confirm200",2.),("eco200",2.),("wide-confirm",2.)):
                state(key,f"ppp={dpi:.2f}","state=Disconnected")
                kill(key,"Blocked" if key=="wide150" else "Off",True,"confirm" in key)
            for key in ("still200","confirm200","eco200"):
                with Image.open(folder/(key+".png")) as im, Image.open(folder/(key+"-next.png")) as later:
                    assert ImageChops.difference(im.convert("RGB"),later.convert("RGB")).getbbox() is None
            for key in ("dismissed","done"):
                kill(key,"Off")
        else:
            for key in ("unknown","untouched","closed"):
                kill(key,"Unknown",key!="closed")
                state(key,"state=Disconnected","modal=None")
    if stem in {"mode-picker", "mode-live", "mode-sizes"}:
        from PIL import Image, ImageChops

        def mode(key, selected, epoch, opened=False, page="Главная"):
            state(key, "page=" + page, " mode=" + selected + " ", f"mode_epoch={epoch} ",
                  "mode_menu=" + str(opened).lower())
            badge = "Режим соединения · " + ("TUN" if selected == "Tun" else "Прокси")
            requires(key, badge)
            for option in ("Выбрать TUN", "Выбрать Прокси"):
                assert (option in labels(key)) == opened, (key, option)
            if not opened or not states[key].startswith("shot "):
                return
            coords = {title: (float(x), float(y)) for x,y,title in
                      (line.split(" ", 2) for line in controls(key))}
            a, b = [coords[title] for title in ("Выбрать TUN", "Выбрать Прокси")]
            assert a[0] < b[0] and a[1] == b[1] and 35 < coords[badge][1] - a[1] < 78
            scale = float(re.search(r"ppp=([0-9.]+)", states[key])[1])
            with Image.open(folder/(key + ".png")) as im:
                def yellow(p):
                    x, y = [round(v*scale) for v in p]
                    dx, dy = round((b[0]-a[0])*scale*0.36), round(10*scale)
                    assert 0 < x-dx < x+dx < im.width and 0 < y-dy < y+dy < im.height
                    return sum(r>220 and g>204 and blue<65 for r,g,blue,*_
                               in im.crop((x-dx,y-dy,x+dx,y+dy)).getdata())
                active, other = (a,b) if selected == "Tun" else (b,a)
                assert yellow(active)>180 and yellow(other)<10, (key, selected)

        if stem == "mode-picker":
            for key in expected:
                state(key,"state=Disconnected","modal=None")
            for key in ["initial", "badge-drag", "tun", "stretched", "option-drag"]:
                mode(key, "Tun", 0, key in ("tun", "stretched", "option-drag"))
            for key in ["proxy-closed","proxy","same","toggled","outside","escape","blurred","blank"]:
                mode(key, "Proxy", 1, key=="proxy")
            mode("reversed","Proxy",1,True)
            mode("shortcut","Tun",3,page="Серверы")
            mode("restored", "Proxy", 0)
            mode("keyboard", "Tun", 1)
            mode("reopened", "Tun", 1, True)
            mode("tabbed", "Proxy", 2)
            mode("in-settings", "Proxy", 2, page="Настройки")
            mode("from-settings", "Tun", 3, page="Настройки")
            mode("finished", "Tun", 3)
            assert controls("tun")==controls("stretched")==controls("option-drag")
            with Image.open(folder/"tun.png") as at_rest, Image.open(folder/"stretched.png") as pulled:
                def edge(im):
                    return min(range(263,277),key=lambda x:im.getpixel((x,747))[0])
                assert 3 <= edge(pulled)-edge(at_rest) <= 7
        elif stem=="mode-live":
            for key in expected:
                state(key, "A=Some(10) B=Some(1) double=true")
            for key in ("still-connecting","connected","unchanged"):
                mode(key,"Tun",0)
            state("still-connecting","state=Connecting")
            for key in ("connected","unchanged"):
                state(key,"state=Connected","active_mode=Some(Tun)")
            for key in ("switching","confirmed","still-connected","stopped"):
                mode(key,"Proxy",1)
            state("switching","state=Connecting")
            for key in ("confirmed","still-connected"):
                state(key,"state=Connected","active_mode=Some(Proxy)")
            state("stopped","state=Disconnected")
            mode("on-servers","Tun",2,page="Серверы")
            mode("pick","Tun",2)
            mode("after-escape","Tun",2)
            mode("pick-proxy","Proxy",3)
            for key in ("pick","after-escape","pick-proxy"):
                state(key,"modal=Some(Pick(Entry))")
            mode("home","Proxy",3)
            state("home","modal=None")
        else:
            for name,selected,epoch,dpi in [
                ("small","Tun",0,1.0),("wide","Proxy",1,1.0),("tall125","Proxy",1,1.25),
                ("wide150","Tun",2,1.5),("quiet200","Tun",2,2.),("eco200","Proxy",3,2.)
            ]:
                mode(name,selected,epoch,True)
                state(name,f"ppp={dpi:.2f}","state=Disconnected")
            for key in ("quiet200","eco200"):
                with Image.open(folder/(key+".png")) as im, Image.open(folder/(key+"-next.png")) as later:
                    assert ImageChops.difference(im.convert("RGB"),later.convert("RGB")).getbbox() is None
            mode("chosen","Proxy",3)
            mode("closed","Proxy",3)
            mode("final","Tun",4)
    if stem == "motion-wide":
        from PIL import Image, ImageChops

        def emitters(frame):
            return {(x, y) for x in range(83, 293) for y in range(111, 321)
                    if 92**2 < (x-187.5)**2 + (y-216.)**2 < 100**2 and max(frame.getpixel((x, y))) < 100}

        for key in expected:
            state(key, "light=true", "viewport=[754.0 558.0]", "state=Disconnected")
            assert controls(key)[5:7] == controls("initial")[5:7]
        requires("pair", "Вход · Выбрать страну", "Выход · Германия")
        requires("back", "Страна · Германия")
        requires("armed-pair", "Вход · Швеция", "Выход · Германия")
        with Image.open(folder/"initial.png") as original:
            first = original.convert("RGB")
            mask = emitters(first)
            # Dark recessed arcs on a light machined disc. The former
            # white-lamp mask also picked up the new enamel outside the arcs.
            assert 2750 < len(mask) < 3890
            assert min(first.getpixel((122, 216))) > 140
            for key in ("half", "pair", "back"):
                with Image.open(folder/(key + ".png")) as current:
                    frame = current.convert("RGB")
                    diff = ImageChops.difference(first, frame)
                    if key == "back":
                        assert diff.getbbox() is None
                    else:
                        # With a frozen clock, even an incomplete pair keeps
                        # the same live picker. Nothing on the left may dim.
                        assert diff.crop((0, 0, 378, 558)).getbbox() is None
                        assert emitters(frame) == mask
                        right = diff.crop((378, 0, 754, 558)).getbbox()
                        assert right and right[1] > 45 and right[3] < 430, right
        assert controls("initial") == controls("back")
        # For a complete pair there must be no change at all on the left,
        # including while the right column is still sliding.
        with Image.open(folder/"armed.png") as original:
            for key in ("armed-half", "armed-pair"):
                with Image.open(folder/(key + ".png")) as current:
                    box = ImageChops.difference(original.convert("RGB"), current.convert("RGB")).getbbox()
                    assert box and box[0] >= 378 and box[1] > 45 and box[3] < 430, box
    if stem == "motion-hidden":
        from PIL import Image, ImageChops
        for key in ("covered","closed","reversed"):
            state(key,"page=Серверы","modal=None","folds={101}","B=Some(1)")
            assert not any(line.startswith(("🇩🇪 Frankfurt · Германия · ⚡️","FI Хельсинки")) for line in labels(key))
        state("restored", "folds={}", "page=Серверы")
        requires("restored", "FI Хельсинки")
        with Image.open(folder/"still.png") as original:
            for key in ("still-again","restored"):
                with Image.open(folder/(key+".png")) as current:
                    assert ImageChops.difference(original.convert("RGB"),current.convert("RGB")).getbbox() is None
        assert controls("still")==controls("restored")
    if stem in {"motion-edge", "motion-reverse", "motion-cancel"}:
        import csv
        from PIL import Image, ImageChops
        with (folder/"motion.csv").open(encoding="utf-8") as file:
            frames = list(csv.reader(file))
        assert frames and all(len(row)==15 and int(row[0])==n for n,row in enumerate(frames))
        assert all(int(b[1])>=int(a[1]) for a,b in zip(frames, frames[1:]))
        if stem == "motion-edge":
            for key in ["rest","stretched","returned","blurred","closed"]:
                state(key,"state=Disconnected","modal=None")
            state("opened","modal=Some(Quick)")
            held = [row for row in frames if row[2]=="held" and row[-1]=="true"]
            assert 6.0<=max((float(row[9])**2 + float(row[10])**2)**0.5 for row in held)<=10.
            assert max(int(row[11]) for row in frames)==1
            assert all(int(row[11])==0 for row in frames if row[2]!="returned")
            def contour(im):
                # Locate the local outline minimum, not a pure-black pixel.
                # A specular highlight can brighten the bevel under the grab.
                def edge(lo,hi,sample):
                    value,where=min((sample(i),i) for i in range(lo,hi))
                    assert value+8 < min(sample(lo),sample(hi-1)), (where,value)
                    return where
                x1=edge(10,25,lambda x: im.getpixel((x,575))[0])
                x2=edge(422,446,lambda x: im.getpixel((x,575))[0])
                bottom=edge(611,632,lambda y: im.getpixel((380,y))[0])
                return x1,x2,bottom
            with Image.open(folder/"rest.png") as rest, Image.open(folder/"stretched.png") as pulled, Image.open(folder/"returned.png") as returned:
                assert pulled.getpixel((219,608))[0] > rest.getpixel((219,608))[0] + 8
                a,b,c=contour(rest)
                x,y,z=contour(pulled)
                assert abs(x-a)<=1 and 4<=y-b<=7 and 4<=z-c<=8, (a,b,c,x,y,z)
                assert ImageChops.difference(rest.convert("RGB"),returned.convert("RGB")).getbbox() is None
            assert controls("rest")==controls("stretched")==controls("returned")
        if stem == "motion-reverse":
            early=[row for row in frames if row[2]=="base"]
            peak=max(float(row[5]) for row in early)
            assert 0.1<peak<0.97 and float(early[-1][5])==0.,peak
            # At rest the tip already extends beyond the centre. Both ends
            # must actually move in the interrupted transition and return.
            for k in (6, 7):
                edge = [float(row[k]) for row in early]
                assert max(edge) - min(edge) > 1.0 and abs(edge[-1]-edge[0]) < 0.02
            assert [int(early[-1][11]),int(frames[-1][11])]==[2,9]
            for a,b in zip(early,early[1:]):
                delta=(int(b[1])-int(a[1]))/1e6
                assert abs(float(a[5])-float(b[5]))<=9.*delta+0.02
            state("returned","double=false","A=None B=Some(1)")
            state("expanded","double=true","A=None B=Some(1)")
            requires("expanded","Вход · Выбрать страну","Выход · Германия")
            state("collapsed","double=false","A=None B=Some(1)")
            assert controls("folded")==controls("folded-again")
            state("reopened","section=Some(Zone)")
        if stem == "motion-cancel":
            for key,phase in [("active","Connecting"),("aborting","Disconnecting"),("stopped","Disconnected"),
                              ("quiet","Disconnected"),("failed","Failed"),("still-failed","Failed")]:
                state(key,"state="+phase,"A=Some(10) B=Some(1)")
            assert not any(row[3]=="Connected" for row in frames)
            for name in ("active","aborting","stopped","failed"):
                with Image.open(folder/(name+".png")) as im:
                    rim = [im.getpixel((x,y))[:3] for y in range(124,354) for x in range(109,338)
                           if 86**2<(x-223)**2+(y-238)**2<109**2]
                    assert not any(g>215 and b<55 and r<208 for r,g,b in rim), name
                    if name=="stopped":
                        assert sum(min(rgb)>224 for rgb in rim)>950
                        assert sum(r>204 and 70<g<176 and b<82 for r,g,b in rim)<5
    if stem in {"power-gesture", "power-events", "power-long", "power-rest", "power-disabled", "power-zoom"}:
        import verify_rotor
        verify_rotor.verify(stem, folder, state)
    if stem=="power-size":
        from PIL import Image
        for key in ("outside","wide-outside"):
            state(key,"state=Disconnected","modal=None")
        for key in ("started","wide-started"):
            state(key,"state=Connecting","modal=None")
        for key in ("portrait","double","wide","wide-double"):
            wide=key.startswith("wide")
            state(key,"double="+str("double" in key).lower(),"state=Disconnected")
            target=next(line for line in controls(key) if line.endswith(" Подключить"))
            cx,cy=map(float,target.split()[:2])
            with Image.open(folder/(key+".png")) as im:
                assert im.size==((754,558) if wide else (448,926))
                # A floating speck can be as bright as a light pipe. Measure
                # only contiguous emitters and require all eight distinct arcs.
                points={(x,y) for y in range(int(cy)-115,int(cy)+116) for x in range(int(cx)-115,int(cx)+116)
                        if (x-cx)**2+(y-cy)**2>85**2 and min(im.getpixel((x,y))[:3])>180}
                arcs=[]
                while points:
                    todo=[points.pop()]
                    component=[]
                    while todo:
                        x,y=todo.pop()
                        component.append((x,y))
                        for q in [(x+1,y),(x-1,y),(x,y+1),(x,y-1)]:
                            if q in points:
                                points.remove(q)
                                todo.append(q)
                    if len(component)>40:
                        arcs.append(component)
                assert len(arcs)==8 and min(map(len,arcs))>145, (key,list(map(len,arcs)))
                xs,ys=zip(*(p for arc in arcs for p in arc))
            assert abs((max(xs)+min(xs))/2-cx)<3 and abs((max(ys)+min(ys))/2-cy)<3
            # White arc outer edges sit 112 of 119 design units from centre.
            expected_diameter=209 if wide else 214
            for axis in (xs,ys):
                span=max(axis)-min(axis)+1
                assert abs(span-expected_diameter*112/119)<=4,(key,span)
    if stem=="window-sizes":
        for key in ("original","returned","key-tall","restarted-tall","restored","final"):
            state(key,"viewport=[413.0 783.0]")
        state("first-wide","viewport=[944.0 636.0]")
        for key in ("custom-wide","key-wide","restarted-wide","after-max"):
            state(key,"viewport=[754.0 558.0]")
        for key in ("original","returned","custom-wide"):
            state(key,"section=Some(Appearance)")
        prefs=json.loads((folder/"profile"/"ZZZvpn"/"demo.json").read_text(encoding="utf-8"))
        assert [(prefs[k]["w"],prefs[k]["h"]) for k in ("bounds","alternate_bounds")]==[(413,783),(754,558)]
    if stem=="scrollbars":
        from PIL import Image
        def thumb(key,x,y):
            with Image.open(folder/(key+".png")) as im:
                return [im.getpixel((x,j))[:3] for j in range(y-8,y+9)]
        for base,held,x,y in [("hovered","held",422,202),("settings-hover","settings-held",443,148),
                            ("light-hover","light-held",422,331)]:
            colors=thumb(held,x,y)
            assert all(max(c)<55 if base=="light-hover" else min(c)>215 for c in colors), (held,colors)
            assert colors==thumb(base,x,y),held
        assert min(thumb("dragged",422,331)[0])>215 and max(thumb("dragged",422,185)[0])<65
    if stem=="diagnostic-view":
        for key in ("all","diagnostics"):
            state(key,"section=Some(Diagnostics)","modal=None")
            items=labels(key)
            assert "Маршрутизация" not in items[items.index("Диагностика")+1:]
        requires("all","Маршрутизация")
        requires("diagnostics","Скопировать команду")
    if stem=="grouping":
        for key in ("subscriptions","restored","favorites","quick","entry","exit","fresh"):
            requires(key,"По подпискам","Свернуть · ⚡️ Север")
            assert "По странам" not in labels(key)
        for key in ("countries","favorite-countries","quick-countries","remember-session"):
            requires(key,"По странам","Германия ·")
            assert "По подпискам" not in labels(key)
    if stem=="dimming":
        import csv
        from collections import defaultdict
        values=defaultdict(list)
        with (folder/'dimming.csv').open(encoding="utf-8") as file:
            for _,_,name,page,menu in csv.reader(file):
                values[name].append((float(page),float(menu)))
        def check(name,index,low,high):
            samples=[pair[index] for pair in values[name]]
            assert samples[0]==low and samples[-1]==high, (name,samples)
            assert len(set(samples))>=5, (name,samples)
            assert samples==sorted(samples,reverse=low>high), (name,samples)
        check("enter",0,0.,0.27)
        check("leave",0,0.27,0.)
        check("popup",0,0.,0.27)
        check("dismiss",0,0.27,0.)
        check("menu",1,0.,0.18)
        check("close-menu",1,0.18,0.)
        assert set(values["base"])=={(0.,0.)}
        assert set(values["steady"])=={(0.27,0.)}
        assert all(page==0.27 for page,_ in values["menu"]+values["close-menu"])
        reverse=[page for page,_ in values["reverse"]]
        assert reverse[0]==reverse[-1]==0. and 0.<max(reverse)<0.27
        assert set(values["reduced"])=={(0.,0.),(0.27,0.)}
        state('servers','page=Серверы')
        state('home','page=Главная')
        state('picker','modal=Some(Quick)')
        state('final','page=Главная','modal=None')
    if stem=="faults":
        state("scenarios","modal=Some(Demo)")
        for key in ("offline","lost","timeout"):
            state(key,"state=Failed","modal=None")
            requires(key,"Подробнее об ошибке")
        state("explanation","modal=Some(Fault)")
        state("diagnosis","page=Настройки","section=Some(Diagnostics)")
        state("fault-return","modal=Some(Fault)")
        state("choose","page=Серверы")
    if stem=="extras":
        state("look","section=Some(Appearance)","light=false")
        state("day","light=true")
        state("rotated","viewport=[944.0 636.0]","light=true","section=Some(Appearance)")
        state("closed","section=None")
        for key in ("add","invalid"):
            state(key,"section=Some(Routing)","modal=None","viewport=[448.0 926.0]")
            requires(key,"Из файла","Проверить и посмотреть")
        state("info","modal=Some(Details(4))")
    if stem=="reference":
        assert controls("reference")[-1].endswith("Настройки")
        assert struct.unpack('>II',picture('reference')[16:24])==(872,1802)
        state("reference","state=Disconnected","double=false","B=Some(1)","mode=Tun","light=false")
        requires("reference","Страна · Германия","Режим соединения · TUN","Kill Switch · Выкл.")
    if stem=="landscape":
        state("wide","viewport=[944.0 636.0]")
        state("pair","double=true","A=None B=Some(1)")
        state("selected","A=Some(10) B=Some(1)")
        requires("end","Швеция")
        state("servers","page=Серверы")
        state("stars","page=Избранное")
        state("settings","page=Настройки")
        state("back","viewport=[448.0 926.0]","A=Some(10) B=Some(1)","page=Настройки","light=true")
    if stem=="landscape-dpi":
        for key in expected:
            pct=int(key.rsplit("-",1)[1])
            state(key,f"ppp={pct/100:.2f}","A=Some(10) B=Some(1)")
            if states[key].startswith("shot "):
                w,h=struct.unpack('>II',picture(key)[16:24])
                sw,sh=(696,524) if key.startswith("mini") else (944,636)
                assert abs(w-sw*pct/100)<=1 and abs(h-sh*pct/100)<=1,(key,w,h)
        for pct in ("100","125","150","200"):
            state("picker-"+pct,"modal=Some(Pick(Entry))")
            state("details-"+pct,"modal=Some(Details(1))")
            state("star-"+pct,"page=Избранное")
            state("routing-"+pct,"section=Some(Routing)")
            state("folded-"+pct,"section=None")
            state("exit-"+pct,"modal=Some(Pick(Exit))")
    if stem=="restore-view":
        state("restored","viewport=[944.0 636.0]","double=true")
        state("tall","viewport=[448.0 926.0]","double=true")
    if stem=="accordion-arrows":
        base=controls("all-folded")
        for group in ("Connection","Routing","Login","Zone","Diagnostics","Appearance","About"):
            for n in range(3):
                state(f"show-{group}-{n}",f"section=Some({group})","modal=None")
                close=f"hide-{group}-{n}"
                state(close,"section=None","modal=None")
                assert controls(close)==base,(group,n)
        assert controls("closed")==base
    if stem in ("accordion","accordion-small"):
        headers = ["Соединение","Маршрутизация","Автозапуск и подключение","Часовой пояс",
                   "Диагностика","Оформление, движение и звук","О программе"]
        base="closed" if stem=="accordion" else "small-closed"
        for key in expected:
            if key.endswith("-closed") or key in ("closed","small-again"):
                state(key,"section=None","modal=None")
                requires(key,*headers)
                assert controls(key)==controls(base), (key,controls(key))
                assert not any(name in labels(key) for name in
                    ["TUN","Прокси","Светлая тема","Восстанавливать маршрут","Выйти","Часовой пояс по IP выхода"]),key
        for key,panel in [("login","Login"),("zone","Zone"),("about","About"),("route","Routing"),("diagnostics","Diagnostics")]:
            state(key,"section=Some("+panel+")","modal=None")
        # Repeated clicks at the same coordinates must always close the current group.
        for view, active in [('route',1), ('login', 2), ('zone', 3), ('diagnostics',4), ('appearance', 5), ('about', 6), ('connection', 0)]:
            if stem=="accordion-small":
                view={"connection":"small-open", "appearance":"small-appearance"}.get(view,view)
            for line in controls(base):
                if line.split(" ", 2)[2] in headers[:active+1]:
                    assert line in controls(view), (view,line)
        if stem=="accordion":
            state("shortcut","page=Настройки","section=None","modal=None","kill_menu=true","kill_confirm=false")
            requires("shortcut","Выбрать Вкл.","Выбрать Выкл.")
            for key in ("initial","connection","reenter"):
                state(key,"section=Some(Connection)")
                requires(key,"TUN","Прокси","Kill Switch")
            state("appearance","section=Some(Appearance)")
            requires("appearance","Светлая тема")
            state("switch","section=Some(Login)","modal=None")
            requires("switch","Восстанавливать маршрут")
        else:
            state("small-appearance","section=Some(Appearance)","light=true")
            requires("small-appearance","Светлая тема")
            state("small-open","section=Some(Connection)")
            requires("small-open","TUN","Прокси")
    if stem == "drag":
        state('dragged','order=[102, 101, 103, 104]')
        state('unchanged','order=[102, 101, 103, 104]')
    if stem == "background":
        from PIL import Image
        def edges(key):
            with Image.open(folder/(key+".png")) as im:
                return [im.getpixel((x,y)) for x in [*range(6,54),*range(394,442)] for y in range(63,487) if (x-224)**2+(y-285)**2 > 228**2]
        assert edges('moving')!=edges('moving-next')
        assert edges('left')==edges('right')==edges('over-power')
        assert edges('later')!=edges('left')
    if stem == "keys":
        state('servers','page=Серверы')
        state('stars','page=Избранное')
        state('settings','page=Настройки','section=Some(Connection)')
        state('unchanged','page=Настройки','section=Some(Connection)','modal=None','viewport=[448.0 926.0]')
        state('home','page=Главная')
        state('starting','state=Connecting')
        state('cancelled','state=Disconnected')
    if stem == "journey":
        state('partial', 'A=None B=Some(1) double=true')
        state('ready', 'A=Some(10) B=Some(1) double=true')
        state('swapped', 'A=Some(1) B=Some(10)')
        state('cancelled', 'modal=None', 'A=Some(1) B=Some(10)')
        state('returned', 'A=None B=Some(1) double=false')
        state('restored', 'A=Some(10) B=Some(1) double=true')
        state('connecting', 'state=Connecting')
        state('connected', 'state=Connected')
        state('disconnect', 'state=Disconnecting')
        state('failed', 'state=Failed', 'modal=None')
        state('fault', 'modal=Some(Fault)')
        requires('german-nodes','🇩🇪 Frankfurt · Германия · ⚡️ Север','🇩🇪 Frankfurt · Германия · Орбита')
    if stem == "parity":
        commands = ['Сортировка', 'Фильтр по стране', 'Избранные', 'Все', 'Добавить подписку или сервер',
                    'Убрать из избранного', 'Проверить пинг', 'Сведения о сервере', 'Проверить все серверы',
                    'Обновить подписку', 'Управление подпиской', 'Свернуть · ⚡️ Север', '🇩🇪 Frankfurt · Германия · ⚡️ Север']
        for key in ('servers','favorites','quick','entry','exit','city','de','russian'):
            requires(key, *commands)
        for key in ('details', 'favorite-detail', 'quick-detail', 'search-detail', 'entry-detail', 'exit-detail'):
            state(key, 'modal=Some(Details(1))')
            requires(key, 'Проверить пинг', 'Убрать из избранного', 'Управление подпиской', 'Удалить сервер')
        for key in ('quick','entry','exit'):
            assert controls(key) == controls(key+'-return'), key
            requires(key+'-manage', 'Показать ссылку', 'Вернуть имя', 'Сохранить', 'Сохранить и обновить',
                     'Happ для Windows', 'Выше', 'Ниже', 'Удалить подписку')
        requires('protocol', 'NL Амстердам')
    if stem == "live-edit":
        for key in ('staged','changed-exit'):
            state(key, 'state=Connected', 'A=None', 'staged=true')
        state('reconnect', 'state=Connecting', 'A=Some(10) B=Some(2)')
        for key in ('ready','browsing','sorted','manage','returned','same'):
            state(key,'state=Connected', 'A=Some(10) B=Some(2)')
    if stem == "scroll":
        assert controls('after') == controls('before') == controls('after-manage')
        requires('last', '👩🏽‍💻 Тест')
    if stem == 'motion':
        assert picture('quiet')==picture('quiet-next')
        assert picture('eco')==picture('eco-next')
        requires('starred','Убрать из избранного')
        requires('all','Добавить в избранное')
    if stem == "settings-keyboard":
        for key in ("focus","reopened"):
            state(key,"section=Some(Connection)","modal=None")
            requires(key,"TUN","Прокси","Kill Switch")
        state("closed","section=None","modal=None")
        assert "TUN" not in labels("closed")
        from PIL import Image
        for key, x in (("focus-tun", 131), ("focus-proxy", 315), ("selected-proxy", 315)):
            state(key, "mode=Proxy" if key == "selected-proxy" else "mode=Tun")
            # The track must not cover the orange focus ring of either half.
            frame = Image.open(folder / f"{key}.png").convert("RGB")
            for y in (215, 255):
                band = frame.crop((x - 60, y - 3, x + 60, y + 3))
                pixels = (band.getpixel((i, j)) for i in range(band.width) for j in range(band.height))
                assert sum(r > 210 and 75 < g < 185 and b < 70 for r, g, b in pixels) > 90, key
    if stem == "settings-actions":
        for key in ("protection","cancelled"):
            state(key,"section=Some(Connection)","modal=None")
        requires("protection","Отмена")
        assert "Отмена" not in labels("cancelled")
        state("catalog","section=Some(Routing)","modal=None")
        requires("catalog","Назад к профилям","DEFAULT")
        for key in ("closed","route-closed"):
            state(key,"section=None","modal=None")
        state("library","section=Some(Routing)","modal=None")
        requires("library","Установить профиль")
        assert "Назад к профилям" not in labels("library")
        for key in ("sound","reset","reset-cancelled"):
            state(key,"section=Some(Appearance)","modal=None")
        requires("reset","Сбросить","Отмена")
        assert "Отмена" not in labels("reset-cancelled")
        state("diagnostic-shortcut","page=Настройки","section=Some(Diagnostics)","modal=None")
        state("returned","page=Главная","modal=None")
    if stem == "folds-retry":
        for key in ("locked","saved","restored"):
            state(key,"folds={101}")
            requires(key,"Развернуть · ⚡️ Север")
    if stem == "folds":
        for key in ("collapsed","refreshed","favorites","search","by-country","quick","entry","exit","moved","again"):
            state(key,"folds={101}")
            requires(key,"Развернуть · ⚡️ Север")
            assert not any(" · ⚡️ Север" in title and not title.startswith("Развернуть ·") for title in labels(key))
        for key in ("moved","again","restored"):
            state(key,"order=[102, 101, 103, 104]")
        for key in ("hit","clear","favorite-open","restored"):
            state(key,"folds={}")
            requires(key,"Свернуть · ⚡️ Север")
        requires("hit","FI Хельсинки")
        requires("favorite-open","🇩🇪 Frankfurt")
        assert "compact_collapsed" not in json.loads((folder/"profile"/"ZZZvpn"/"demo.json").read_text(encoding="utf-8"))
    if stem == "profile-routing-import":
        state("incoming", "page=Серверы", "modal=Some(Import)", "masked=true")
        requires("incoming", "Маршрутизация")
        for key in ("input", "parsed", "actions", "saved", "restored"):
            state(key, "page=Настройки", "section=Some(Routing)", "modal=None")
        requires("input", "Из файла", "Проверить и посмотреть")
        requires("parsed", "Показать правила и DNS")
        requires("actions", "Установить", "Установить и включить")
        for key in ("saved", "restored"):
            requires(key, "Правила", "Заменить", "Включить", "Удалить")
            assert labels(key).count("Правила") == 1
        data = (folder/"profile"/"ZZZvpn"/"servers.dat").read_bytes()
        assert data
        for output in (data, (folder/"check.log").read_bytes(), *(folder.joinpath(f"{key}.targets").read_bytes() for key in expected)):
            assert all(value not in output for value in (b"synthetic-private-reference", b"metadata.invalid", b"direct.example"))
    if stem in {"profile-wireguard", "profile-conf-files", "profile-keepalive"}:
        # Only the disposable profile may be persisted. Neither UI labels
        # nor errors or the encrypted store may echo any of the test keys.
        storage = (folder/"profile"/"ZZZvpn"/"servers.dat").read_bytes()
        assert storage
        output = [storage, (folder/"check.log").read_bytes(),
                  (folder/"profile"/"ZZZvpn"/"demo.json").read_bytes()]
        for key in expected:
            output.append((folder/f"{key}.targets").read_bytes())
            state(key, "groups=0", "toggles=0", "revealed=false")
        for value in (b"ERERERERER", b"IyMjIyMjIy", b"MDAwMDAwMD", b"QEBAQEBAQE", b"not-a-real-key",
                      b"192.0.2.7", b"de.example.invalid"):
            assert all(value not in data for data in output)
        if stem == "profile-keepalive":
            state("rejected", "rows=0", "modal=Some(Import)")
            requires("rejected", "Выбрать другой файл")
            for key in ("added", "restored", "duplicate"):
                state(key, "rows=1", "modal=None", "content_chars=0")
                requires(key, "amneziawg-v3 ·", "Свернуть · Мои серверы")
            state("paste", "rows=1", "modal=Some(Import)")
            requires("paste", "Показать конфигурацию", "Добавить")
        elif stem == "profile-wireguard":
            for key in ("open", "light"):
                requires(key, "Из файла", "Из буфера", "Добавить", "Happ для Windows")
            for key in ("pasted", "local"):
                requires(key, "Показать конфигурацию", "Добавить")
                assert "Happ для Windows" not in labels(key)
                assert "content_chars=0 " not in states[key]
            state("wireguard", "rows=1", "modal=None", "B=Some(1)", "content_chars=0")
            for key in ("amnezia", "duplicate", "restored", "pasted-awg"):
                state(key, "rows=2", "modal=None", "content_chars=0")
                requires(key, "WireGuard ·", "AmneziaWG ·", "Свернуть · Мои серверы")
            state("standard", "modal=Some(Details(1))")
            state("awg", "modal=Some(Details(2))")
            for key in ("standard", "awg"):
                requires(key, "Показать адрес", "Переименовать сервер")
            state("invalid", "rows=2", "modal=Some(Import)")
            requires("invalid", "Выбрать другой файл")
        else:
            state("small", "viewport=[364.0 524.0]", "rows=0")
            state("mixed", "modal=Some(Import)", "rows=0")
            state("wide", "viewport=[902.0 602.0]")
            for key in ("small", "wide", "wide-paste"):
                requires(key, "Из файла", "Из буфера", "Добавить")
            requires("mixed", "Выбрать другой файл")
            for key in ("batch", "wide-list"):
                state(key, "rows=2", "modal=None")
                requires(key, "WireGuard ·", "AmneziaWG ·")
    if stem == "profile-address-small":
        state("small","revealed=false","viewport=[364.0 524.0]")
        state("visible","revealed=true","viewport=[364.0 524.0]","light=true")
        requires("small","Показать адрес")
        requires("visible","Скрыть адрес")
        # No scrolling is allowed after reveal. Check the visible IPv6 row
        # including its right end above the fixed network bar.
        from PIL import Image
        button=next(float(line.split()[1]) for line in controls("visible") if line.endswith("Скрыть адрес"))
        bottom=next(float(line.split()[1]) for line in controls("visible") if "Kill Switch ·" in line)-20
        assert button+78 < bottom
        with Image.open(folder/"visible.png") as im:
            for x1,x2 in [(21,60),(290,330)]:
                assert sum(1 for x in range(x1,x2) for y in range(int(button)+49,int(button)+67)
                           if max(im.getpixel((x,y))[:3])<130) > 18
        for key in ("renamed","reopened"):
            requires(key,"🇸🇪 Личный узел номер два 👩🏽‍💻 · Проверка длинной строки · Швеция")
            state(key,"B=Some(1)","rows=1","revealed=false")
    if stem == "profile-personal":
        for key in ("masked","masked-again","blurred","reopened-masked","renamed"):
            requires(key,"Показать адрес","Переименовать сервер")
            state(key,"revealed=false","modal=Some(Details(1))")
        for key in ("revealed","hostname"):
            requires(key,"Скрыть адрес")
            state(key,"revealed=true")
        for key in ("edit","unsafe"):
            state(key,"modal=Some(RenameManual(Some(1)))","revealed=false")
            requires(key,"Сохранить","Вернуть исходное имя","Отмена")
            assert "Готово" not in labels(key)
        for key in ("named","duplicate","reopened","by-group","by-node","cancelled"):
            state(key,"B=Some(1)","rows=1","favorites={1, 3}","revealed=false")
            requires(key,"Свернуть · ⚡️ Личные","👩🏽‍💻 Дом · Германия · ⚡️ Личные · Выбран","Переименовать группу")
        requires("new-country","🇸🇪 Лето · Швеция · ⚡️ Личные · Выбран")
        state("new-country","B=Some(1)","rows=1","favorites={1, 3}")
        requires("restored","Свернуть · Мои серверы","🇩🇪 Frankfurt · Германия")
        state("personal-folded","folds={0}","rows=2","revealed=false")
        requires("personal-folded","Развернуть · Мои серверы")
        requires("both","🇩🇪 Frankfurt","Резерв")
        for key in expected:
            assert all("192.0.2.24" not in label and "manual.invalid" not in label and "fixture" not in label for label in labels(key))
        data=(folder/"profile"/"ZZZvpn"/"demo.json").read_text(encoding="utf-8")
        assert not any(s in data for s in ("192.0.2.24","manual.invalid","Дом","Личные","fixture"))
    if stem == "profile-happ":
        state("happ-mode","groups=0 rows=0","modal=Some(Import)")
        for key in ("added","refreshed","folded","restarted","expanded","reimported"):
            state(key,"modal=None","client=Some(Happ)","groups=1 rows=6","content_chars=0")
            if key in ("folded","restarted"):
                state(key,"folds={1}")
                requires(key,"Развернуть · ⚡️ Север · JSON")
            else:
                requires(key,"Свернуть · ⚡️ Север · JSON","🇩🇪 Frankfurt","🇸🇪 Стокгольм 🚀","🇯🇵 Токио")
        state("provider-node","modal=Some(Details(2))")
        assert not {"Переименовать сервер","Показать адрес"}.intersection(labels("provider-node"))
        state("standard","groups=1 rows=3","client=Some(Standard)","modal=None","B=None")
        requires("standard","Свернуть · ⚡️ Север")
        for key in ("added","refreshed","restarted","expanded"):
            state(key,"B=Some(2)")
    if stem == "profile-retry":
        for key in ("unsupported","rejected-again"):
            state(key,"modal=Some(Import)","result=Some(true)")
            requires(key,"Попробовать стандартный профиль","Повторить","Показать ссылку")
        state("unsupported","groups=0 rows=0")
        for key in ("accepted","rejected-again","preserved","updated"):
            state(key,"groups=1 rows=3","client=Some(Standard)","B=Some(2)")
        requires("updated","Свернуть · ⚡️ Север")
    if stem == "profile-chain":
        state('imported-empty','modal=Some(Pick(Entry))','A=None B=None double=true','rows=3')
        state('first-entry','A=Some(3) B=None double=true')
        state('entry-restart','A=Some(3) B=None double=true')
        state('both-selected','A=Some(3) B=Some(2) double=true')
        state('reversed','A=Some(2) B=Some(3) double=true')
        state('only-b','A=None B=Some(3) double=false')
        state('single-restart','A=None B=Some(3) double=false')
        state('pair-restart','A=Some(2) B=Some(3) double=true')
    if stem == "profile":
        state('imported','groups=1 rows=3')
        state('refreshed','groups=1 rows=3')
        state('reopened','groups=1 rows=4')
        for key in ('before-reopen','reopened','scrolling','scrolling-later'):
            requires(key,'Свернуть · ⚡️ Север','🇩🇪 Frankfurt','🇸🇪 Стокгольм 🚀','👩🏽‍💻 Тест')
        assert controls('before-reopen') == controls('reopened')
        assert picture('scrolling') != picture('scrolling-later')
        data=(folder/'profile'/'ZZZvpn'/'servers.dat').read_bytes()
        assert all(word.encode() not in data for word in ('fixture@','Стокгольм','Север','feed.invalid'))
    if stem == "library":
        state('star','favorites={1, 3, 4}', 'B=Some(1)')
        state('ping','B=Some(1)', 'token=Some(1)')
        state('running','checked=true')
        state('cancelled','checked=false')
        state('reordered','order=[102, 101, 103, 104]')
        requires('shown-link','Скрыть ссылку')
    if stem == "compatibility":
        for key in ('initial','rejected','same-node'):
            state(key,'A=Some(3) B=Some(9)')
        state('same-country','A=Some(1) B=Some(8)')
        state('same-reversed','A=Some(8) B=Some(1)')
    if stem == "editing":
        state('hidden-running','checked=true')
        requires('hidden-running','Развернуть · ⚡️ Север')
        requires('name-saved','Свернуть · ⚡️ Переименованная подписка')
        requires('reset-name','Свернуть · ⚡️ Север')
        for key in ('preserved-node','preserved-feed'):
            state(key,'groups=4 rows=10')
    if stem == "empty":
        state('empty-pair','A=None B=None double=true','rows=0')
        requires('empty-picker','Добавить подписку или сервер')
        state('return','modal=Some(Pick(Entry))')
        state('single-pick','modal=Some(Quick)')
    if stem == "protection":
        state('blocked','mode=Proxy', 'state=Disconnected')
        requires('blocked','Kill Switch · Сеть закрыта')
        requires('guarded','Kill Switch · Вкл.')
        requires('released','Kill Switch · Выкл.')
    if stem == "stress":
        state('found','rows=500')
        requires('found','Местоположение неизвестно · Узел 498')
        state('all','из 492', 'checked=true')
        state('cancelled','checked=false')
        assert any(re.fullmatch(r'minimized ms=\d{4,} frames=0', l) for l in lines)
    if stem == 'search':
        requires('zwj','👩🏽‍💻 Тест')
        requires('flag','🇩🇪 Frankfurt')
        requires('subscription','Свернуть · ⚡️ Север')
        requires('fi','FI Хельсинки')
        state('restored','query_chars=2')
    if stem == 'dpi':
        for name in expected:
            pct = 125 if '125' in name else 150 if '150' in name else 200
            state(name, f'ppp={pct/100:.2f}')
            width,height = (364,524) if name.endswith('-min') else (448,926)
            w,h=struct.unpack('>II',picture(name)[16:24])
            assert abs(w-width*pct/100)<=1 and abs(h-height*pct/100)<=1, (name,w,h)
    if stem.startswith('legacy-'):
        size = '448.0 926.0' if stem == 'legacy-wide' else '364.0 524.0'
        state('migrated', f'viewport=[{size}]', 'favorites={1, 3}')
        prefs = json.loads((folder/'profile'/'ZZZvpn'/'demo.json').read_text(encoding='utf-8'))
        assert all(k not in prefs for k in ('vertical','pinned','expanded'))
        assert isinstance(prefs['bounds'],dict)
        if stem=='legacy-wide':
            state('restored', f'viewport=[{size}]')
    if stem=='happ-incy':
        requires('selected-incy','Включить','Отключить','Правила','Удалить')

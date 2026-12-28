from pathlib import Path
import shutil
import os
if __name__ != '__main__':
    raise RuntimeError("Run as a standalone tool")
repo=Path(__file__).resolve().parents[2]
os.chdir(repo)
root=repo/'target'/'ui-audit'/'fixture'
root.parent.mkdir(parents=True,exist_ok=True)
root.mkdir(exist_ok=True)
for path in ('Cargo.toml','Cargo.lock'):shutil.copyfile(path,root/path)
shutil.copytree('crates',root/'crates',dirs_exist_ok=True,copy_function=shutil.copy2)
app=root/'crates/app'
p=app/'Cargo.toml';p.write_text(p.read_text().replace('name = "zzzvpn-app"','name = "zzzvpn-qa-review"'))
src=app/'src'
p=src/'main.rs';s=p.read_text()

p.write_text(s.replace('mod controller;', 'mod controller; mod fixture;'))
shutil.copyfile('tools/ui-audit/fixture.rs',src/'fixture.rs')
p=src/'instance.rs';p.write_text(p.read_text().replace('.Show','.Audit.Show'))
p=src/'window.rs';s=p.read_text().replace('pub struct Window {','pub struct Window {pub qa:crate::fixture::Fixture,')
s=s.replace('Ok(Self {','Ok(Self {qa:crate::fixture::Fixture::start(),').replace('.with_title(title)', '.with_title("ZZZvpn Audit").with_active(false).with_mouse_passthrough(true).with_window_level(WindowLevel::AlwaysOnBottom)')
s=s.replace('fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {','fn raw_input_hook(&mut self,ctx:&Context,input:&mut RawInput){self.inject(ctx,input);')
s=s.replace('let dt = (now - self.last)','self.qa.frames+=1;let dt = (now - self.last)')
p.write_text(s.replace('    shared: SharedView','    pub shared: SharedView').replace('pub enum Popup', '#[derive(Debug)] pub enum Popup'))


p=src/'demo.rs';s=p.read_text()
where=s.index('    let shared = SharedView::default();')
s=s[:where]+'''    if std::env::var_os("QA_NAMES").is_some(){
        for n in Arc::make_mut(&mut v.rows){
            if n.id==1||n.id==8 {n.name="DE Франкфурт · Основной вход с очень длинным названием · Выбор маршрута (запад)".into();}
        }
        v.groups[0].name="Север · Международная подписка с длинным названием · Домашняя сеть".into();
    }
    if std::env::var_os("QA_LONG_DIRECTORY").is_some(){
        let sample=v.rows[0].clone();
        for n in 11..=420{
            let mut item=sample.clone();
            item.id=n;item.version=n;
            item.subscription=Some(101);
            item.is_selected=false;
            item.name=format!("{} · Узел {n:03} · Дополнительное отделение",["DE Франкфурт","RU Москва","KR Сеул","Местоположение неизвестно","NL Амстердам"][n as usize%5]);
            Arc::make_mut(&mut v.rows).push(item);
        }
    }
''' +s[where:]
p.write_text(s)
p=src/'routing_ui.rs'
p.write_text(p.read_text()+'''
impl Panel{
pub fn fixture(&mut self,v:&View,code:&str){
    if code=="catalog"{self.cards=demo_cards();self.format=Format::Happ;self.go(Page::Catalog);return}
    if code=="add"{self.go(Page::Add);return}
    let card=demo_cards()[code.parse::<usize>().unwrap()].clone();
    self.preview(demo_load("",Some(&card)).unwrap(),v,false);
}
}
''')

# Test-only monitoring. No sampling or logging code in the distributed application.
if (src/"power_fx.rs").exists():
    from power_trace import instrument
    instrument(src)
import subprocess,sys,json
target=root.parent/"artifacts"
subprocess.run(["cargo","build","--manifest-path",str(root/"Cargo.toml"),"--target-dir",str(target),"-p","zzzvpn-qa-review","--features","demo-only","--offline"],check=True)
exe=target/"debug/zzzvpn-qa-review.exe"
if not exe.is_file():
    raise RuntimeError("Expected Windows demo-only build")
scenarios=sorted((repo/"tools/ui-audit/cases").glob("*.txt"))
requested=set(sys.argv[1:])
known={s.stem for s in scenarios}
if requested-known: raise ValueError("Choose one of "+", ".join(sorted(known)))
for case in scenarios:
    if requested and case.stem not in requested: continue
    folder=root.parent/"screens"/case.stem
    folder.mkdir(parents=True,exist_ok=True)
    profile=folder/"profile"/"ZZZvpn"
    profile.mkdir(parents=True,exist_ok=True)
    prefs={"mute":True,"stars":[1,3]}
    # Existing coordinate scripts are authored against the wide viewport.
    # The first-run case intentionally has no saved layout.
    if case.stem!="portrait-default":
        prefs["vertical"]=False
    (profile/"demo.json").write_text(json.dumps(prefs))
    shutil.copyfile(case,folder/"sequence.txt")
    env=dict(os.environ,LOCALAPPDATA=str(profile.parent),QA_NAMES="1")
    if case.stem in ("power","idle-eco","flow","power-physics","power-modes","power-guard","power-focus"):
        env["QA_POWER_TRACE"]="1"
    if case.stem=="portrait-default":env.pop("QA_NAMES",None)
    if case.stem=="stress":env["QA_LONG_DIRECTORY"]="1"
    # Do not count frames left behind by a previous version of a scenario.
    expected={folder/(line.split()[1]+".png") for line in case.read_text().splitlines() if line.startswith("shot ")}
    previous={f:f.stat().st_mtime_ns for f in expected if f.is_file()}
    subprocess.run([str(exe),"--demo"],env=env,cwd=folder,check=True,timeout=240)
    missing=[f.name for f in expected if not f.is_file() or f.stat().st_mtime_ns==previous.get(f)]
    if missing:raise RuntimeError("Missing or stale demo frames: "+", ".join(sorted(missing)))
    print(case.stem,"captured",len(expected),flush=True)

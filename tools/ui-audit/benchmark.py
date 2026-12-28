from pathlib import Path
import shutil,sys,os
import subprocess
repo=Path(__file__).resolve().parents[2]
os.chdir(repo)
power="--power-fx" in sys.argv
if power:sys.argv.remove("--power-fx")
root=repo/("target/button-physics/measurement" if power else "target/ui-audit/measurement")
root.mkdir(parents=True,exist_ok=True)
kind=sys.argv[1] if len(sys.argv)>1 else "after"
if kind not in ("before","after"):raise ValueError("before / after")
src=Path(sys.argv[2]).resolve() if kind=="before" else repo
dst=root/("bench-"+kind)
dst.mkdir(exist_ok=True)
for path in ('Cargo.toml','Cargo.lock'):shutil.copyfile(src/path,dst/path)
shutil.copytree(src/'crates',dst/'crates',dirs_exist_ok=True,ignore=shutil.ignore_patterns('*.mp3'))
engine=root/"egui-wgpu"
if not engine.is_dir():
 x=next((Path(os.environ.get("CARGO_HOME",Path.home()/".cargo"))/'registry/src').glob('*/egui-wgpu-0.38.1'))
 shutil.copytree(x,engine)
 p=engine/'src/winit.rs';t=p.read_text()
 t=t.replace("        vsync_sec\n    }","        crate::bench::submit(vsync_sec);\n        vsync_sec\n    }")
 assert 'crate::bench::submit' in t
 p.write_text(t)
 with (engine/'src/lib.rs').open('a') as f:f.write('''
pub mod bench {
    use std::{sync::{Mutex,LazyLock,atomic::{AtomicU64, Ordering::SeqCst}},time::Instant};
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    static ROWS: Mutex<Vec<(f64,f32,u64,u64,u64,u64)>> = Mutex::new(Vec::new());
    pub static SWP: AtomicU64 = AtomicU64::new(0);
    pub static COST: AtomicU64 = AtomicU64::new(0);
    pub static DRAG: AtomicU64 = AtomicU64::new(0);
    pub static WAIT: AtomicU64 = AtomicU64::new(0);
    pub fn t()-> f64 { START.elapsed().as_secs_f64() }
    pub fn submit(wait:f32){
        ROWS.lock().unwrap().push((t(),wait*1000.,SWP.swap(0,SeqCst),COST.swap(0,SeqCst),DRAG.swap(0,SeqCst),WAIT.swap(0,SeqCst)));
    }
    pub fn save(){
        use std::io::Write;
        let mut f=std::fs::File::create(std::env::var_os("QA_OUT").unwrap()).unwrap();
        for row in ROWS.lock().unwrap().iter() {writeln!(f,"{:.7},{:.5},{},{},{},{}",row.0,row.1,row.2,row.3,row.4,row.5).unwrap();}
    }
}
''')
p=dst/'Cargo.toml';p.write_text(p.read_text()+'\n[patch.crates-io]\negui-wgpu = {path="../egui-wgpu"}\n')
a=dst/'crates/app';p=a/'Cargo.toml';p.write_text(p.read_text().replace('name = "zzzvpn-app"',f'name = "zzzvpn-audit-{kind}"'))
app=a/'src'
p=app/'instance.rs';p.write_text(p.read_text().replace('.Show','.BenchReview.Show'))
p=app/'physics.rs'
t=p.read_text().replace('GetCursorPos(&mut cursor)','bench_cursor(&mut cursor)')
if "if changed_bounds(&rect" in t:
 i=t.index("SetWindowPos(",t.index("if changed_bounds(&rect"))
 j=t.index(") != 0",i)
 t=t[:i]+'let perf=std::time::Instant::now();let outcome='+t[i:j+1]+';bench_cost(perf);outcome'+t[j+1:]
 t=t.replace('if let Some(g) = &mut self.drag {','if let Some(g) = &mut self.drag { eframe::egui_wgpu::bench::DRAG.store(1,std::sync::atomic::Ordering::SeqCst);')
else:
 t=t.replace('                    SetWindowPos(', '                    let perf = std::time::Instant::now();let _outcome = SetWindowPos(')
 i=t.index(');',t.index('let _outcome = SetWindowPos('))
 t=t[:i+2]+'\n                    bench_cost(perf);'+t[i+2:]
 t=t.replace('if let Some(g) = &self.drag {','if let Some(g) = &self.drag { eframe::egui_wgpu::bench::DRAG.store(1,std::sync::atomic::Ordering::SeqCst);')
assert 'bench_cost(perf)' in t
t+='''
fn bench_cursor(c:&mut POINT)->i32{
 let x=(eframe::egui_wgpu::bench::t()-4.).rem_euclid(16.);
 let t=(x-8.).clamp(0.,4.);
 c.x=760+(t*std::f64::consts::PI).sin().mul_add(120.,0.).round() as i32;
 c.y=360+(t*std::f64::consts::TAU).sin().mul_add(36.,0.).round() as i32;
 1
}
fn bench_cost(p:std::time::Instant){
 use eframe::egui_wgpu::bench;
 use std::sync::atomic::Ordering::SeqCst;
 bench::COST.fetch_add(p.elapsed().as_micros() as u64,SeqCst);
 bench::SWP.fetch_add(1,SeqCst);
}
'''
p.write_text(t)
p=app/'window.rs';t=p.read_text().replace('.with_title(title)', '.with_title("ZZZvpn Render QA").with_active(false).with_mouse_passthrough(true).with_window_level(WindowLevel::AlwaysOnBottom)')
t=t.replace('fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {','''fn raw_input_hook(&mut self,ctx:&Context,input:&mut RawInput) {
        use eframe::egui_wgpu::bench;
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        static DOWN:AtomicBool=AtomicBool::new(false);
        static INIT:AtomicBool=AtomicBool::new(false);
        let t=bench::t();
        let phase=(t-4.).rem_euclid(16.);
        let down=t>=4. && (4. .. 12.).contains(&phase);
        input.focused=true;
        if let Some(v)=input.viewports.get_mut(&ViewportId::ROOT){v.minimized=Some(false);v.focused=Some(true);}
        input.events.retain(|e| !matches!(e,Event::PointerMoved(_)|Event::PointerButton{..}|Event::PointerGone|Event::WindowFocused(_)));
        if !INIT.swap(true,SeqCst){input.events.push(Event::PointerMoved(pos2(468.,26.)));}
        if DOWN.swap(down,SeqCst)!=down{
            input.events.push(Event::PointerMoved(pos2(468.,26.)));
            input.events.push(Event::PointerButton{pos:pos2(468.,26.),button:PointerButton::Primary,pressed:down,modifiers:Default::default()});
        }
        if t>=52. && !self.requests.quit.load(SeqCst){bench::save();self.quit(ctx);}
''')
assert 'bench::save' in t
t=t.replace('ui.ctx().request_repaint_after(Duration::from_millis(ms));','eframe::egui_wgpu::bench::WAIT.store(ms,std::sync::atomic::Ordering::SeqCst);ui.ctx().request_repaint_after(Duration::from_millis(ms));')
if power:
    # The test cursor is a Rust function, not the native unsafe import.
    native=app/"physics.rs"
    native.write_text(native.read_text().replace("GetCursorPos, GetWindowRect,","GetWindowRect,")
                      .replace("unsafe { bench_cursor(&mut cursor) }","bench_cursor(&mut cursor)"))
    # Time the shared home view in addition to the actual presentation intervals.
    a=app/"home.rs"
    home=a.read_text()
    assert "let phase = if (self.pending_mode" in home
    home=home.replace("        let phase = if (self.pending_mode", "        let started_at = std::time::Instant::now();\n        let phase = if (self.pending_mode",1)
    home=home.replace("        self.footer(ui, d, v);","        self.footer(ui, d, v);\n        super::window::time_home(started_at);",1)
    assert "super::window::time_home" in home
    a.write_text(home)
    t=t.replace("bench::save();self.quit(ctx);","bench::save();save_home();self.quit(ctx);")
    t+="""
static HOME_COST:std::sync::Mutex<Vec<(f64,u64)>>=std::sync::Mutex::new(Vec::new());
pub fn time_home(start:std::time::Instant){
    let micros=start.elapsed().as_nanos() as u64;
    HOME_COST.lock().unwrap().push((eframe::egui_wgpu::bench::t(),micros));
}
fn save_home(){
    use std::io::Write;
    let mut f=std::fs::File::create(std::env::var_os("QA_HOME").unwrap()).unwrap();
    for (t,nanos) in HOME_COST.lock().unwrap().iter(){
        writeln!(f,"{t:.7},{nanos}").unwrap();
    }
}
"""
p.write_text(t)

import json
target=root/"artifacts"
subprocess.run(["cargo","build","--manifest-path",str(dst/"Cargo.toml"),"--target-dir",str(target),"-p","zzzvpn-audit-"+kind,"--features","demo-only","--offline","--release"],check=True)
profile=root/kind/"ZZZvpn";profile.mkdir(parents=True,exist_ok=True)
(profile/"demo.json").write_text(json.dumps({"mute":True,"light":False,"decor":0.88,"reduced":False,"eco":False,"vertical":False}))
env=dict(os.environ,LOCALAPPDATA=str(profile.parent),QA_OUT=str(root/(kind+".csv")),QA_HOME=str(root/("home-"+kind+".csv")))
subprocess.run([str(target/"release"/("zzzvpn-audit-"+kind+".exe")),"--demo"],cwd=root,env=env,check=True,timeout=120)

import csv,statistics

def metrics(f):
 data=[[float(c) for c in r] for r in csv.reader(f.open())]
 intervals=[]
 for label,state in enumerate(["free","held","moving","released"]):
  group=[[(now[0]-prev[0])*1000,*now[1:]] for prev,now in zip(data,data[1:]) if now[0]>=4 and .20<(now[0]-4)%16-4*label<3.80]
  d,w,c,cost,drag,planned=zip(*group)
  med=statistics.median
  p=statistics.quantiles(d,n=100,method='inclusive')
  row=[f.stem,state,len(d),round(1000/med(d),2),round(p[94],2),round(p[98],2),round(1000/statistics.mean(d),2),round(med(w),2),int(sum(c)),round(med(cost),1),int(sum(drag)),int(max(planned))]
  if power:
   home=[[float(x) for x in line] for line in csv.reader((root/("home-"+f.stem+".csv")).open())]
   us=[nanos/1000 for t,nanos in home if t>=4 and .20<(t-4)%16-4*label<3.80]
   if state=="moving" and (sum(c)<20 or sum(drag)<20):raise RuntimeError("The test window did not move")
   row.extend([round(med(d),3),round(med(us),2),round(statistics.quantiles(us,n=100,method='inclusive')[94],2)])
  intervals.append(row)
 return intervals
allrows=[]
for f in root.glob('*.csv'):
 if not f.stem.startswith(('before','after')):continue
 rows=metrics(f);allrows.extend(rows)
 print(*rows,sep='\n')
with (root/'summary.csv').open('w',newline='') as f:
 w=csv.writer(f);w.writerow(['build','phase','intervals','median_fps','p95_frame_ms','p99_frame_ms','mean_fps','median_wgpu_wait_ms','SetWindowPos_count','median_SetWindowPos_us','drag_frames','max_requested_wait_ms']+(['median_frame_ms','median_home_us','p95_home_us'] if power else []));w.writerows(allrows)

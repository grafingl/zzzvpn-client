"""Instrument the disposable demo harness only. Production stays unmodified."""

def change(path, old, new):
    text = path.read_text(encoding="utf-8")
    if text.count(old) != 1:
        raise ValueError(f"{path.name}: expected a single occurrence of {old!r}")
    path.write_text(text.replace(old, new), encoding="utf-8")


def instrument(src):
    model = src / "power_fx/model.rs"
    change(model, "pub(super) struct Simulation {",
           "pub(super) struct Simulation {\n    pub counts:[u32;4],")
    change(model, "            ticks: 0,", "            counts:[0;4],ticks:0,")
    change(model, "self.water.trigger(kind, at, s.bounce);", """
            self.counts[match kind{Kind::Press=>0,Kind::Seal=>1,Kind::Break=>2}]+=1;
            self.water.trigger(kind,at,s.bounce);""")
    change(model, "self.water.lateral.v = (self.water.lateral.v",
           "self.counts[3]+=1; self.water.lateral.v = (self.water.lateral.v")
    with model.open("a",encoding="utf-8") as file:
        file.write("""
impl Water {
    pub fn bench_sample(&self)->(f32,f32,f32,f32){
        (self.pan.p.x,self.pan.p.y,self.lateral.x,self.cursor_v.x)
    }
}
""")
    controller = src / "power_fx.rs"
    change(controller, "self.accents.set_power_offsets(self.power_fx.sim.offsets());",
           """self.accents.set_power_offsets(self.power_fx.sim.offsets());
        ui.ctx().data_mut(|a|a.insert_temp(eframe::egui::Id::unique("power-fixture-id"),hit.res.id));
        self.power_fx.record_input(d,phase,input,v,force);""")
    with controller.open("a",encoding="utf-8") as file:
        file.write(r"""
impl PowerFx{
    fn record_input(&self,d:&Canvas,phase:Phase,input:Pointer,v:&View,force:Vec2){
        use std::{sync::{Mutex,OnceLock},fs::File,io::Write};
        static TRACE:OnceLock<Option<Mutex<File>>>=OnceLock::new();
        let log=TRACE.get_or_init(||{
            std::env::var_os("QA_POWER_TRACE")?;
            let mut f=File::create("motion.csv").unwrap();
            writeln!(f,"frame,t,dt,phase,actual,tick,origin_x,origin_y,scale,allowed,held,focus,x,y,vx,force_x,pan_x,pan_y,kick,press,seal,fault,side,last,last_x,last_y,radius,marks0,marks1,marks2,motes,wake,trail,eco,reduced,physics,route_epoch,mode_epoch").unwrap();
            Some(Mutex::new(f))
        });
        let Some(file)=log else{return};
        let t=d.p.ctx().input(|i|i.time);
        let id=self.frame.id.unwrap_or_default();
        let [a,b,c,e]=self.sim.counts;
        let [m0,m1,m2]=self.sim.offsets();
        let (dx,dy,kick,vx)=self.sim.water.bench_sample();
        let p=input.pos.unwrap_or(Vec2::splat(-999.));
        let (wave,x,y,radius)=self.sim.water.waves.last().map(|w|{
            let label=match w.kind{Kind::Press=>"press",Kind::Seal=>"seal",Kind::Break=>"fault"};
            (label,w.origin.x,w.origin.y,w.radius())
        }).unwrap_or(("-",0.,0.,0.));
        let wake=self.sim.water.wakes.iter().map(|w|w.intensity*w.v.x).sum::<f32>();
        let trail=self.sim.visible_motes().map(|m|m.trail.length()).fold(0.,f32::max);
        writeln!(file.lock().unwrap(),"{id},{t:.6},{:.6},{phase:?},{:?},{},{:.4},{:.4},{:.5},{},{},{},{:.4},{:.4},{vx:.4},{:.4},{dx:.5},{dy:.5},{kick:.5},{a},{b},{c},{e},{wave},{x:.3},{y:.3},{radius:.4},{m0:.4},{m1:.4},{m2:.4},{},{wake:.3},{trail:.4},{},{},{},{},{}",
            self.frame.dt,v.status.phase,self.sim.ticks,d.o.x,d.o.y,d.k,input.enabled,self.held.is_some(),input.focus,p.x,p.y,force.x,self.sim.visible_motes().count(),self.sim.eco,self.sim.reduced,self.sim.physics,v.route_epoch,v.mode_epoch).unwrap();
    }
}
""")

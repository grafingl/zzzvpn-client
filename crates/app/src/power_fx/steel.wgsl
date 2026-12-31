// Distances in the rotor plane, positive y points down. Albedos are in
// display space, like egui's Color32. Only the return path depends on the
// native surface format. All edges share one device-pixel footprint.
struct Material {
    view: vec4f,       // viewport in local coordinates
    bounds: vec4f,     // safe area for stray light
    shifts: vec4f,     // carrier and plunger
    edge: vec4f,       // stretch vector and picked side
    tilt: vec4f,       // aim, proximity, plunger depth
    press: vec4f,      // pressure centre, rim travel, rotation
    glyph: vec4f,      // bar, bow, latch and point scale
    state: vec4f,      // phase, age, confirmation clock and motion
    lamp: vec4f,       // core, tracks, scale and escaping light
    flags: vec4f,      // light theme, pixel width, enabled, lighting fade
    drift: vec4f,      // independent slow optical phases
    spark: vec4f,      // contact bearing, energy and fault
    wave: vec4f,       // pressure radius, intensity, seal flash, closure
    tint: vec4f,       // user-visible phase colour, sRGB surface
    action: vec4f,     // impulse, release, pointer bearing
    pins: vec4f,       // paired sweep along the recess and reflections
    arcs: array<vec4f,8>,
    grains: array<vec4f,178>,
}
@group(0) @binding(0) var<uniform> u: Material;
const TAU=6.28318530718;
const PI=3.14159265359;
const PETROL=vec3f(0.984,0.986,1.0);

struct Fragment {
    @builtin(position) clip:vec4f,
    @location(0) local:vec2f,
}
@vertex fn face_vertex(@builtin(vertex_index) idx:u32)->Fragment {
    let v=vec2f(f32((idx<<1u)&2u),f32(idx&2u));
    return Fragment(vec4f(2.*v.x-1.,1.-2.*v.y,0.,1.),u.view.xy+v*u.view.zw);
}

fn bell(v:f32,s:f32)->f32 {
    let q=v/s;
    return exp(-q*q);
}
fn soft(x:f32)->f32 {return clamp(x,0.,1.);}
fn unit(p:vec2f)->vec2f {return p/max(length(p),0.0001);}
fn square(v:f32)->f32 {return v*v;}
fn lens(power:f32,sharpness:f32)->f32 {return exp2((min(1.,power)-1.)*sharpness);}
fn ink(c:vec3f,alpha:f32)->vec4f {
    var rgb=clamp(c,vec3f(0.),vec3f(1.))*alpha;
    if u.tint.a>0.5 {
        rgb=select(pow((rgb+0.055)/1.055,vec3f(2.4)),rgb/12.92,rgb<=vec3f(0.04045));
    }
    return vec4f(rgb,alpha);
}
fn cover(sd:f32)->f32 {
    let h=0.58*u.flags.y;
    return 1.-smoothstep(-h,h,sd);
}
fn rect_dist(p:vec2f,b:vec2f,r:f32)->f32 {
    let q=abs(p)-b+vec2f(r);
    return min(max(q.x,q.y),0.)+length(max(q,vec2f(0.)))-r;
}
fn angle(p:vec2f)->f32 {
    let a=atan2(p.x,-p.y);
    return select(a,a+TAU,a<0.);
}
fn grain(p:vec2f)->f32 {
    let b=fract(vec3f(p.x,p.y,p.x)*vec3f(0.1031,0.1099,0.1319));
    let q=b+dot(b,b.zyx+33.33);
    return fract((q.x+q.y)*q.z)-0.5;
}
fn press_axis()->vec2f {
    return u.press.xy/max(length(u.press.xy),42.);
}
fn elastic(p:vec2f)->vec2f {
    let a=u.edge.zw;
    let f=dot(p/119.,a/max(length(a),0.35));
    return u.edge.xy*smoothstep(-1.,1.,f);
}
fn margin(p:vec2f)->f32 {
    // At short window heights truncate the falloff, not the shape. Blend
    // out before reaching the caption, title or the neighbouring column.
    let room=min(p-u.bounds.xy,u.bounds.zw-p);
    let at_border=smoothstep(0.7,29.,min(room.x,room.y));
    let r=length(p);
    let south=max(0.,p.y/max(r,0.01));
    let end=198.-69.*south*south;
    return at_border*(1.-smoothstep(min(158.,end-29.),end,r));
}
fn pick_arc(a:f32)->u32 {
    if a<0.719948 {return 0u;}
    if a<1.457350 {return 1u;}
    if a<2.321288 {return 2u;}
    if a<PI {return 3u;}
    if a<3.979351 {return 4u;}
    if a<4.834562 {return 5u;}
    if a<5.497787 {return 6u;}
    return 7u;
}
fn arc_depth(a:f32,index:u32)->f32 {
    let s=u.arcs[index];
    let span=max(s.y-s.x,0.1);
    let w=smoothstep(-0.15,1.15,(a-s.x)/span);
    return 0.60*s.z + 0.40*mix(u.arcs[(index+7u)%8u].z,u.arcs[(index+1u)%8u].z,w);
}
fn release_clock()->f32 {
    return select(0.,smoothstep(0.,0.88,u.state.y),u.state.x==3. && u.state.w>0.);
}
fn phase_glow()->vec3f {
    let white=mix(PETROL,vec3f(1.),0.45);
    return select(u.tint.rgb,white,u.state.x==0.);
}
fn rotor_offset(p:vec2f)->vec2f {
    return u.shifts.xy+elastic(p)+vec2f(0.,u.press.z*0.92);
}

// The dark, stationary well shows through when the metal moves. Its
// contact shadow thins under the finger and opens on the opposite lip.
fn socket(p:vec2f,q:vec2f,r:f32)->vec4f {
    let n=unit(q);
    let contact=dot(n,press_axis());
    let height=u.press.z;
    let edge=max(0.,r-117.);
    let shelter=soft(1.-0.78*height*max(contact,0.));
    let under=p-vec2f(0.,4.7-1.6*height);
    let hole=length(under);
    let edge_shade=0.56*bell(max(hole-117.,0.),4.2+1.9*shelter);
    let occlusion=0.31*bell(max(hole-118.,0.),14.4+3.*shelter)*soft(0.7+0.52*n.y);
    let aperture=cover(hole-118.2);
    let shadow=soft(aperture+edge_shade+occlusion)*mix(1.,0.58,u.flags.x);
    let sky=soft(0.55-0.44*n.y-0.12*n.x);
    let bottom=smoothstep(0.06,1.,n.y);
    let axial=(0.24+0.76*sky)*(1.-0.82*bottom);
    let focus=lens(dot(n,u.action.zw),14.)*sqrt(u.tilt.z);
    let opposite=height*lens(-contact,7.);
    let bounce=0.95*u.lamp.w+0.21*opposite;
    let foot=edge*(1.+0.94*bottom);
    let broad=bell(foot,33.)*0.20+exp(-foot/21.)*0.43+bell(edge,5.)*0.054;
    // The local reflection follows the hand around the entire circumference.
    // The stationary overhead light keeps its own direction and rhythm.
    let rim_light=focus*(0.23*bell(edge,9.)+0.16*bell(edge,24.));
    let halo=(broad*bounce+0.025*u.flags.z*exp(-edge/26.))*axial+rim_light;
    let slit=opposite*bell(edge-2.,1.45)*0.43;
    let v=margin(p);
    let s=shadow*v;
    let hit=bell(edge-1.,2.)*u.spark.z*lens(dot(n,u.spark.xy),57.)*(1.-u.tilt.z);
    let hue=phase_glow();
    let strength=(halo+slit+hit*0.48)*v;
    var glow=mix(hue,vec3f(1.),select(0.08,0.33,u.state.x==0.))*strength;
    if u.flags.x>0.5 {
        // On paper the light is seen against a neutral penumbra.
        glow=glow*0.64;
    }
    let a=soft(s+(1.-s)*strength*mix(0.65,0.88,u.flags.x));
    return vec4f(vec3f(0.022)*s+glow,a);
}

fn vinyl(p:vec2f,r:f32,n:vec2f,shine:f32,shock:f32)->vec3f {
    let pix=u.flags.y;
    let arm=vec2f(-0.691,-0.723);
    let across=dot(n,vec2f(-arm.y,arm.x));
    let along=dot(n,arm);
    let zone=smoothstep(58.,63.,r)*(1.-smoothstep(94.,103.,r));
    // Three independently moving streaks. The broad anisotropic reflection
    // is interrupted by fine concentric cuts, not painted over the cuts.
    let bend=0.061*u.tilt.x+0.038*u.tilt.y;
    let top=across+0.077*u.drift.x+bend+0.002*(r-79.);
    let low=across+0.060*u.drift.y+bend-0.0014*(r-78.);
    let skew=select(low,top,along>0.);
    let spec=0.56*bell(skew,0.171)+0.26*bell(skew,0.36)+0.21*bell(skew,0.073);
    let annulus=bell(r-76.,21.);
    let broad=(0.32*spec+0.14*bell(skew,0.55))*annulus;
    let pitch=2.24;
    let wave=(r-61.5)*TAU/pitch;
    let filter_gain=1.-smoothstep(1.00,2.24,pix);
    let cut=0.5+0.5*cos(wave+0.08*u.drift.y+0.018*skew);
    let ridge=mix(0.31,cut*cut*mix(1.,cut,filter_gain),filter_gain*0.88);
    let grains=grain(floor(p*1.35));
    let line=0.5+0.5*cos(wave+1.14);
    let reflection=u.lamp.y;
    let lead=soft((reflection-0.08)*1.24-(r-62.)*0.0085);
    let core_color=vec3f(0.046,0.045,0.049);
    var c=core_color+vec3f(0.009*grains+0.004*line);
    c+=vec3f(0.012+0.014*reflection)*ridge;
    let first=bell(r-69.8,2.0)*bell(skew+0.11*u.drift.z,0.071);
    let second=bell(r-82.8,2.6)*bell(skew+0.16*u.drift.w,0.12);
    let third=bell(r-91.3,1.95)*bell(skew+0.14*u.drift.y,0.129);
    let slip=first*0.38+second*0.43+third*0.23;
    let press=0.55*dot(n,press_axis())*u.press.z;
    let work=0.31*shine+0.18*shock+0.08*max(-press,0.);
    let envelope=0.42+lead*0.76+0.10*u.tilt.z;
    let reflected=broad*(0.33+0.29*ridge)+(0.60*spec+slip)*ridge*annulus;
    c+=PETROL*(reflected*envelope+work*(0.20+0.70*ridge))*zone;
    let wake=bell(r-mix(61.,102.,u.lamp.x),5.2)*reflection;
    c+=phase_glow()*zone*(0.045*wake*(0.34+ridge)+0.017*u.lamp.w+0.13*shock);
    // Fine engraved index pattern just below the dial scale.
    let notch=0.5+0.5*cos(120.*angle(p+u.tilt.xy*0.7));
    c+=vec3f(0.025)*bell(r-90.6,1.14)*notch*notch;
    if u.flags.x>0.5 {
        // Pearl aluminium keeps the same grooves, reflection lobes and
        // contact response. Tight dark cuts remain visible on a light face.
        let brush=0.821+0.060*ridge-0.049*line+0.012*grains;
        let lobe=0.049*(-n.y-0.35*n.x)+0.19*reflected*envelope+0.27*work;
        let finish=brush+lobe*zone-0.15*bell(r-61.,4.)-0.075*bell(r-90.6,1.17)*notch*notch;
        let tracing=vec3f(finish,finish+0.004,finish+0.027);
        let rim=vec3f(0.935-0.078*n.y)+vec3f(0.,0.,0.018);
        c=mix(tracing,rim,smoothstep(90.5,93.8,r));
        c+=phase_glow()*zone*(0.073*wake+0.155*shock+0.10*shine);
    }
    let extraction=bell(r-mix(103.,59.,release_clock()),3.9);
    if u.state.x==3. && u.state.w>0. {
        c+=phase_glow()*extraction*(0.21+0.38*ridge)*sin(release_clock()*PI);
    }
    return c;
}

// Tick marks and the eight light pipes are machined into the same carrier.
// Work in angular coordinates so a depressed segment cannot invade a gap.
fn carrier(base:vec3f,p:vec2f,r:f32,n:vec2f,a:f32,index:u32,shine:f32,shock:f32)->vec3f {
    var c=base;
    let spec=soft(0.39-0.47*n.y-0.31*n.x);
    let lamp=phase_glow();
    let sealed=u.wave.w;
    let phase=u.state.x;
    let power=u.lamp.z;
    let avail=u.flags.z;
    let silver=smoothstep(0.,1.,spec);
    let ridge=0.037+0.078*silver+0.009*grain(floor(p*1.35));
    if r>100. {
        c=mix(c,vec3f(0.026),smoothstep(100.,102.3,r));
        c+=vec3f(0.028*bell(r-101.6,0.42));
        c+=vec3f(ridge)*smoothstep(102.,105.,r)*(1.-smoothstep(113.8,117.7,r));
        if u.flags.x>0.5 {
            let rim=0.74+0.20*spec+0.016*grain(floor(p));
            let polished=vec3f(rim,rim+0.003,rim+0.020)+PETROL*(0.12+0.2*shine)*bell(r-115.9,1.4);
            let grooves=0.44*bell(r-102.35,0.82)+0.19*bell(r-114.6,0.71);
            c=mix(base,polished,smoothstep(100.,102.9,r))*(1.-grooves);
            c=mix(c,vec3f(0.049,0.045,0.059),smoothstep(116.7,118.35,r));
        }
    }

    let face_angle=a+0.0025*u.tilt.x;
    let k=round(face_angle*48./TAU);
    let mark=vec2f(sin(k*TAU/48.),-cos(k*TAU/48.));
    let major=u32(k+0.01)%4u==0u;
    let half=select(vec2f(0.398,2.31),vec2f(1.09,3.98),major);
    let center=select(97.74,96.27,major);
    let q=vec2f((face_angle-k*TAU/48.)*r,r-center);
    let ds=rect_dist(q,half,0.11);
    let metal=select(0.405,0.67,major)+0.145*power+0.030*spec;
    let zoom=soft((u.flags.y-0.7)*0.45);
    let dMark=dot(mark,u.spark.xy);
    let hit=u.spark.z*lens(dMark,92.)*(1.-u.tilt.z);
    let success=bell(r-(66.+143.*u.state.z),8.8)*u.wave.z;
    let local=lens(dot(mark,u.action.zw),34.)*sqrt(u.tilt.z);
    let reflected=0.16*shine+0.64*local+0.82*hit+0.41*shock;
    var metal_color=vec3f(metal+zoom*0.08)+lamp*reflected;
    if phase==2. {
        metal_color=mix(metal_color,lamp,select(0.24,0.80,major))+lamp*success*0.80;
    }
    if phase==1. || phase==3. {
        metal_color=mix(metal_color,lamp,0.30+0.53*u.arcs[index].w);
    }
    if u.flags.x>0.5 {
        let etch=select(0.31,0.082,major);
        metal_color=vec3f(etch,etch,etch+0.019)+0.13*reflected;
        if phase==2. && major {metal_color=vec3f(0.145,0.33,0.012);}
    }
    c+=lamp*bell(r-96.,5.)*(0.058*reflected+0.21*success);
    let index_shadow=select(0.72,0.18,u.flags.x>0.5);
    c=mix(c,vec3f(0.009),index_shadow*cover(rect_dist(q-vec2f(0.4,-0.36),half+0.31,0.12)));
    c=mix(c,metal_color,cover(ds));

    if r>100. {
        let arc=u.arcs[index];
        let h=0.5*(arc.y-arc.x);
        let location=vec2f((a-arc.x-h)*109.,r-109.55);
        let thickness=2.94+0.36*arc.w+0.16*sealed;
        let size=vec2f(109.*h,thickness);
        let sd=rect_dist(location,size,1.58);
        let gap=smoothstep(0.,2.8,sd);
        let filament=cover(sd);
        let hot=arc.w;
        let glow=(0.105+0.10*power+0.075*shine+0.26*hot+0.16*shock+0.22*u.wave.z)*mix(0.68,1.,avail);
        var light=lamp;
        if phase==1. {
            light=mix(vec3f(0.74,0.295,0.046),lamp,0.30+0.70*soft(hot*2.15));
            light=mix(light,vec3f(1.,0.88,0.51),0.84*hot*hot);
        } else if phase==3. {
            light=lamp*vec3f(1.-0.29*arc.z,1.-0.32*arc.z,1.);
        } else if phase==4. && (index==2u || index==6u) {
            light=vec3f(0.30,0.052,0.065);
        } else if phase==2. {
            light=mix(light,vec3f(0.90,1.,0.49),0.50*u.wave.z);
        }
        let relight=0.76+0.24*smoothstep(0.,1.,u.flags.w);
        let metal_lip=bell(r-116.,2.1);
        c+=vec3f(0.036+0.037*silver)*metal_lip;
        let bleed=exp(-max(0.,sd)*0.59)*(1.-gap*0.48);
        c+=light*(glow*bleed+0.010*bell(sd,5.5));
        c+=light*bell(sd-0.54,0.85)*(0.085+0.111*power);
        if u.flags.x>0.5 {
            // Dark inset channels make the changing state visible on white.
            let wall=cover(sd-1.11);
            c=mix(c,vec3f(0.07,0.064,0.082),wall);
            if phase==0. {
                light=vec3f(0.12,0.11,0.141)+PETROL*(0.053*spec+0.42*shine+0.29*shock+0.064*power);
            }
        }
        c=mix(c,light*relight,filament);
        if sealed>0. {
            let beam=cover(abs(r-109.55)-thickness);
            c=mix(c,light,beam*smoothstep(0.55,0.99,sealed));
        }

        // The small pair rides along the arc. Work in angular coordinates
        // so the pins follow tilt and pressure without detaching from the rim.
        if a>0.54 && a<0.90 {
            let angles=vec2f(0.678,0.756)+0.051*u.pins.xy;
            let dx=abs(a-angles)*r;
            let shimmer=select(u.pins.z,u.pins.w,dx.y<dx.x);
            let pin=rect_dist(vec2f(min(dx.x,dx.y),r-110.2),vec2f(1.78,4.42+0.61*shimmer),0.38);
            let pin_color=select(vec3f(1.,0.89+0.074*shimmer,0.015+0.10*shimmer),u.tint.rgb,phase==4.);
            let visible=1.-smoothstep(0.40,0.96,sealed);
            c=mix(c,vec3f(0.018),cover(pin-0.94)*visible);
            c+=pin_color*bell(max(pin,0.),2.1)*shimmer*visible*0.15;
            c=mix(c,pin_color*(0.93+0.07*power)+vec3f(0.,0.,0.12*shine),cover(pin)*visible);
        }
        c+=PETROL*bell(r-117.75,0.58)*(0.046+0.13*silver+0.52*shine);
        c+=lamp*bell(r-118.36,0.61)*power*0.17;
        c+=lamp*bell(r-104.9,1.5)*max(0.,u.action.x)*0.25;
        c+=PETROL*bell(r-116.,1.4)*shine*0.092;
    }
    return c;
}

fn bow_distance(p:vec2f)->f32 {
    let v=vec2f(abs(p.x),p.y);
    let end=vec2f(0.668,-0.7442)*31.65;
    let path=select(abs(length(v)-31.65),length(v-end),v.y < -1.114*v.x);
    return path-7.12;
}
fn bar_distance(p:vec2f)->f32 {
    let q=vec2f(p.x,p.y-clamp(p.y,-37.4,-2.5));
    return length(q)-6.99;
}
fn glyph(base:vec3f,p:vec2f)->vec3f {
    let cs=cos(u.press.w);
    let sn=sin(u.press.w);
    let q=vec2f(p.x*cs+p.y*sn,p.y*cs-p.x*sn);
    let stem=q-vec2f(0.,0.74*u.glyph.x-0.97*u.glyph.z);
    let bow=q-vec2f(0.,3.7+0.74*u.glyph.y);
    let a=bar_distance(stem);
    let b=bow_distance(bow);
    let sd=min(a,b);
    let phase=u.state.x;
    let tex=grain(floor(p*1.35))*0.009;
    let white=vec3f(0.939,0.939,0.937)+vec3f(tex-0.00072*p.y);
    var face=select(white,u.tint.rgb,phase==1. || phase==3.);
    face+=vec3f(0.025*u.tilt.z+0.020*u.lamp.x);
    if u.flags.x>0.5 && (phase==0. || phase==2.) {
        let graphite=0.087+tex-0.00076*p.y+0.030*u.tilt.z+0.010*u.lamp.x;
        face=vec3f(graphite,graphite,graphite+0.015);
    }
    let z=soft(u.tilt.w/u.glyph.w);
    let blade_shadow=bar_distance(stem-vec2f(0.2,2.70-1.42*z-0.34*u.glyph.x));
    let bow_shadow=bow_distance(bow-vec2f(0.24,3.45-1.82*z-0.34*u.glyph.y));
    let ao=soft(0.72*cover(blade_shadow)+0.82*cover(bow_shadow)+0.35*bell(min(blade_shadow,bow_shadow),2.9));
    var c=base*(1.-ao*select(1.,0.51,u.flags.x>0.5));
    let warm_rim=bell(sd-1.,1.65)*(0.010+0.103*u.lamp.x+0.033*u.tilt.z);
    c+=phase_glow()*warm_rim;
    if phase==2. {
        c=mix(c,phase_glow(),cover(sd-0.84)*(0.48+0.31*u.wave.z));
    }
    let lip=min(bar_distance(stem+vec2f(0.,0.79)),bow_distance(bow+vec2f(0.,0.79)));
    face+=vec3f(clamp(lip-sd,-1.,1.)*(-0.12))*bell(sd+0.45,0.61);
    return mix(c,face,cover(sd));
}

fn plunger(v:vec2f,base:vec3f,shine:f32,shock:f32)->vec3f {
    // Chamfer and contact line of the convex button move separately from
    // the record. The fine crescent on the underside rests on the vinyl.
    let z=u.tilt.w;
    let q=v-u.shifts.zw;
    let at=q-vec2f(0.,3.25);
    let n=unit(at);
    let r=length(at);
    let pix=u.flags.y;
    let generator=u.lamp.x;
    let projected=dot(n,u.tilt.xy);
    let skirt=59.6+0.63*projected-0.44*u.press.z;
    let d=r-skirt;
    let sky=lens(dot(n,vec2f(-0.49,-0.872)),6.);
    let under=lens(dot(n,vec2f(0.06,0.998)),5.4);
    let centered=u.tilt.z*(1.-smoothstep(0.,0.43,length(u.tilt.xy)));
    let cross_light=0.042+0.22*sky+0.25*under+0.42*shine+0.16*centered;
    let time_light=generator*(0.065+0.48*sky+0.62*under);
    let color=phase_glow();
    let hole=0.76*bell(d,2.4)+0.13*bell(d-1.6,4.);
    var out=base*(1.-hole);
    let rise=(0.055+0.091*generator)*under;
    out+=color*(rise*bell(d-3.,5.6)+0.033*generator*bell(d,6.5));
    let iris=cross_light+time_light+0.29*shock+0.13*shine+0.35*u.wave.z;
    out+=mix(PETROL,color,0.72)*iris*bell(d-0.62,0.72+pix*0.29);
    out+=color*iris*bell(d+0.27,2.1)*0.20;
    let face_height=soft(r/skirt);
    let lobe=0.044*square(soft(0.5-0.45*n.y-0.13*n.x))*face_height;
    let material=0.076+0.016*bell(r,40.)+lobe+0.006*grain(floor(q*1.53));
    let relief=1.-0.74*smoothstep(0.84,1.,face_height);
    var cap=vec3f(material,material,material+0.004)*relief;
    cap+=PETROL*(0.025+0.27*sky+0.14*under+0.21*shine)*bell(d+1.79,1.28);
    cap+=PETROL*(0.014+0.13*sky+0.035*shine)*bell(d+3.6,3.8);
    cap+=color*(0.025*generator+0.023*shock+0.08*u.wave.z)*bell(d+5.,8.);
    if u.flags.x>0.5 {
        let enamel=0.962-0.056*at.y/skirt-0.029*at.x/skirt+0.008*grain(floor(q*1.53));
        let bevel=0.29*smoothstep(0.86,1.,face_height);
        let edge=0.22*bell(d+2.7,1.4)*(0.35+0.65*sky);
        cap=vec3f(enamel-bevel+edge)+vec3f(0.,0.,0.012);
        cap+=PETROL*(shine*0.14+sky*0.05)*bell(d+6.,9.);
        cap+=color*(0.07*shock+0.09*u.wave.z)*bell(d+5.,8.);
        let shadow=0.42*bell(d-1.7,3.8)*soft(0.48+0.54*n.y);
        out*=1.-shadow;
    }
    cap*=1.-0.18*soft(z)*bell(r,47.);
    out=mix(out,cap,cover(d+1.06));
    if u.state.x!=4. && r<55. {out=glyph(out,q);}
    return out;
}

@fragment fn face_fragment(f:Fragment)->@location(0) vec4f {
    let v=f.local;
    let near=v-rotor_offset(v);
    let a=angle(near);
    let i=pick_arc(a);
    let normal=unit(near);
    let load=arc_depth(a,i);
    let height=1.52*dot(normal,u.tilt.xy)*u.tilt.z-load*1.26-0.25*u.press.z;
    let p=near-normal*height*smoothstep(30.,105.,length(near));
    let r=length(p);
    let rim_sd=r-119.;
    let outer=socket(v,p,r);
    if rim_sd>u.flags.y {return ink(outer.rgb/max(outer.a,0.001),outer.a);}
    let spot=lens(dot(normal,u.action.zw),20.)*sqrt(u.tilt.z);
    let glint=u.spark.z*lens(dot(normal,u.spark.xy),40.)*(1.-u.tilt.z);
    let strength=spot+glint;
    let shock=bell(length(p-u.press.xy)-u.wave.x,7.2)*u.wave.y;
    let vp=p+u.tilt.xy*0.56+vec2f(0.,0.44*u.press.z);
    var c=vinyl(vp,length(vp),unit(vp),strength,shock);
    c=carrier(c,p,r,normal,a,i,strength,shock);
    c=plunger(v,c,strength,shock);
    // Specular energy travels from the cap to the scale on confirmation.
    if u.wave.z>0. && r>60. {
        c+=phase_glow()*bell(r-(62.+146.*u.state.z),4.6)*u.wave.z*0.37;
    }
    let coverage=cover(rim_sd);
    let alpha=mix(outer.a,1.,coverage);
    let rgb=mix(outer.rgb,c,coverage)/max(alpha,0.001);
    return ink(rgb,alpha);
}

struct AirVertex {
    @builtin(position) clip:vec4f,
    @location(0) point:vec2f,
    @location(1) offset:vec2f,
    @location(2) data:vec4f,
    @location(3) trace:vec4f,
}
@vertex fn dust_vertex(@builtin(vertex_index) i:u32,@builtin(instance_index) index:u32)->AirVertex {
    let g=u.grains[index*2u];
    let track=u.grains[index*2u+1u];
    let corners=array<vec2f,6>(vec2f(-1.,-1.),vec2f(1.,-1.),vec2f(1.,1.),
        vec2f(-1.,-1.),vec2f(1.,1.),vec2f(-1.,1.));
    let dx=corners[i]*(max(g.z*4.8,3.2*u.flags.y)+length(track.xy));
    let p=g.xy+rotor_offset(g.xy)+dx;
    let coord=(p-u.view.xy)/u.view.zw;
    return AirVertex(vec4f(2.*coord.x-1.,1.-2.*coord.y,0.,1.),p,dx,g,track);
}

@fragment fn dust_fragment(f:AirVertex)->@location(0) vec4f {
    let r=length(f.data.xy+f.offset);
    let pix=u.flags.y;
    let strength=f.data.w;
    let depth=f.trace.z;
    let mist=0.65+0.35*depth;
    let radius=max(f.data.z,0.56*pix);
    let dist=length(f.offset);
    let v=f.trace.xy;
    let w=soft(-dot(f.offset,v)/max(dot(v,v),0.01));
    let near=length(f.offset+v*w);
    let flare=bell(dist,radius*2.65)*0.107;
    let center=bell(dist,radius*0.94);
    let line=bell(near,radius*0.80)*(1.-w)*smoothstep(0.18,1.85,length(v))*(1.-0.74*u.action.y);
    let rim=smoothstep(118.,122.,r);
    let inside=smoothstep(67.,74.,r)*(1.-smoothstep(94.,102.,r));
    let suspended=smoothstep(0.82,1.,depth);
    let floating=0.18*suspended*bell(r-102.,4.);
    let visible=soft(rim+0.48*inside+floating);
    let opacity=soft((center+flare+0.43*line)*strength*mist*visible*margin(f.point)*1.28);
    let light=select(phase_glow(),PETROL,u.state.x==0.);
    let dust=mix(light,vec3f(1.),0.18+0.18*depth);
    let back=vec3f(0.22,0.22,0.27);
    let tint=select(dust,back,u.flags.x>0.5 && r>119. && u.state.x==0.);
    return ink(tint,opacity);
}

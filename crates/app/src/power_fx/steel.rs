//! One egui paint callback, two draws. The same transform and physical pixel
//! footprint drive the lathed surface and the instanced feathered dust.
use super::{PowerFx, air::COUNT, rig::BREAKS};
use crate::{
    art::{Canvas, Icon},
    physics::Pose,
    theme::Ink,
};
use eframe::egui::{self, Rect, Vec2, vec2};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor, wgpu as gpu};
use zzzvpn_core::ipc::Phase;

const HEADER: usize = 16;
const DUST: usize = HEADER + 8;
const FLAKES: usize = 24;
const SIZE: usize = DUST + 2 * (COUNT + 1 + FLAKES);
const BYTES: usize = SIZE * 16;

struct Packet {
    format: gpu::TextureFormat,
    values: [[f32; 4]; SIZE],
    dust: u32,
}

struct DialGpu {
    surface: gpu::RenderPipeline,
    motes: gpu::RenderPipeline,
    uniforms: gpu::Buffer,
    group: gpu::BindGroup,
}

impl DialGpu {
    fn new(device: &gpu::Device, format: gpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
            label: Some("ZZZvpn power surface"),
            source: gpu::ShaderSource::Wgsl(include_str!("steel.wgsl").into()),
        });
        let uniforms = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("Power surface and air"),
            size: BYTES as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&gpu::BindGroupLayoutDescriptor {
            label: Some("Power material"),
            entries: &[gpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: gpu::ShaderStages::VERTEX_FRAGMENT,
                ty: gpu::BindingType::Buffer {
                    ty: gpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(BYTES as u64),
                },
                count: None,
            }],
        });
        let group = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("Power optics"),
            layout: &layout,
            entries: &[gpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let layout = device.create_pipeline_layout(&gpu::PipelineLayoutDescriptor {
            label: Some("Power surface layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let build = |entry, fragment| {
            device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: gpu::VertexState {
                    module: &shader,
                    entry_point: Some(entry),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(gpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(gpu::ColorTargetState {
                        format,
                        blend: Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: gpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            surface: build("face_vertex", "face_fragment"),
            motes: build("dust_vertex", "dust_fragment"),
            uniforms,
            group,
        }
    }
}

impl CallbackTrait for Packet {
    fn prepare(
        &self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        _: &ScreenDescriptor,
        _: &mut gpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<gpu::CommandBuffer> {
        if resources.get::<DialGpu>().is_none() {
            resources.insert(DialGpu::new(device, self.format));
        }
        let state = resources.get::<DialGpu>().unwrap();
        let mut bytes = [0u8; BYTES];
        for (f, dst) in self.values.iter().flatten().zip(bytes.as_chunks_mut::<4>().0) {
            dst.copy_from_slice(&f.to_le_bytes());
        }
        queue.write_buffer(&state.uniforms, 0, &bytes);
        Vec::new()
    }
    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut gpu::RenderPass<'static>, resources: &CallbackResources) {
        let Some(state) = resources.get::<DialGpu>() else {
            return;
        };
        pass.set_pipeline(&state.surface);
        pass.set_bind_group(0, &state.group, &[]);
        pass.draw(0..3, 0..1);
        if self.dust > 0 {
            pass.set_pipeline(&state.motes);
            pass.draw(0..6, 0..self.dust);
        }
    }
}

pub(crate) struct Layers {
    pub skin: Pose,
    pub core: Pose,
    pub depth: f32,
    pub unlock: f32,
    pub impact: f32,
    pub units: f32,
}

fn xy(a: Vec2, b: Vec2) -> [f32; 4] {
    [a.x, a.y, b.x, b.y]
}

impl PowerFx {
    pub(crate) fn draw_disc(&self, d: &Canvas, phase: Phase, ink: Ink, l: Layers) -> bool {
        let Some(format) = self.format else {
            return false;
        };
        let rig = &self.rig;
        let ppp = d.p.ctx().pixels_per_point();
        let bounds = d.p.clip_rect().intersect(d.p.ctx().viewport_rect());
        let target = d.rect(-202., -202., 404., 344.).intersect(bounds);
        if !target.is_positive() || d.k <= 0. {
            return true;
        }
        let snap = |p: egui::Pos2| (p * ppp).round() / ppp;
        let rect = Rect::from_min_max(snap(target.min), snap(target.max));
        let mut u = [[0.; 4]; SIZE];
        let mode = match phase {
            Phase::Disconnected => 0.,
            Phase::Connecting => 1.,
            Phase::Connected => 2.,
            Phase::Disconnecting => 3.,
            Phase::Failed => 4.,
        };
        let pull = l.skin.pull * l.units;
        let tilt = rig.tilt;
        let rim = l.skin.delta * l.units * 0.52 + vec2(rig.shake() * l.units, 0.);
        let depth = l.depth.clamp(-0.15, 1.10) * l.units;
        let cap =
            (l.core.delta * 0.56 + l.skin.delta * 0.20) * l.units + pull * 0.24 + tilt * 1.27 + vec2(0., 2.85 * depth);
        let angle = l.core.angle * 0.55;
        u[0] = xy((rect.min - d.o) / d.k, rect.size() / d.k);
        u[1] = xy((bounds.min - d.o) / d.k, (bounds.max - d.o) / d.k);
        u[2] = xy(rim, cap);
        u[3] = xy(pull, l.skin.anchor);
        u[4] = [tilt.x, tilt.y, rig.hover.x.clamp(0., 1.), depth];
        u[5] = [rig.pressure.x, rig.pressure.y, l.skin.press, angle];
        u[6] = [
            rig.stem.x.clamp(-0.04, 1.18) * l.units,
            rig.shoe.x.clamp(-0.04, 1.18) * l.units,
            if rig.moving { l.unlock } else { 0. },
            l.units,
        ];
        u[7] = [mode, rig.age.min(20.), rig.wave().min(9.), f32::from(rig.moving)];
        u[8] = [rig.light.core, rig.light.grooves, rig.light.ticks, rig.power];
        u[9] = [f32::from(d.c.light), 1. / (d.k * ppp), f32::from(rig.enabled), rig.easing];
        if rig.enabled || phase != Phase::Disconnected {
            u[10] = [rig.drift(9.8, 0.2), rig.drift(13.5, 2.1), rig.drift(7.7, 3.8), rig.drift(11.9, 1.6)];
        }
        let strike = rig.breath.reflection();
        u[11] = [strike.x, strike.y, rig.light.glint, rig.fault()];
        u[12] = [rig.shock_age * 455., rig.shock(), rig.success(), rig.closure()];
        u[13] = [ink.r() as f32 / 255., ink.g() as f32 / 255., ink.b() as f32 / 255., f32::from(format.is_srgb())];
        u[14] = [if rig.moving && rig.seal { l.impact } else { 0. }, rig.escaping(), rig.aim.x, rig.aim.y];
        u[15] = rig.rim_ticks();
        for i in 0..8 {
            let end = if i == 7 { 360. } else { BREAKS[i + 1] };
            let closure = 1. - rig.closure();
            let loosen = rig.release(i);
            let start = BREAKS[i] + ((if i == 1 { 8.5 } else { 4.9 }) + loosen * 2.65) * closure;
            let finish = end - ((if i == 0 { 8.6 } else { 4.9 }) + loosen * 2.65) * closure;
            u[HEADER + i] =
                [start.to_radians(), finish.to_radians(), rig.segments[i].x + loosen * 0.78, rig.impulse(i)];
        }
        let mut dust = self.air.write(rig, &mut u[DUST..]);
        // The fixed-step water solver carries tiny inclusions between the
        // tracks. Retain its local wakes and ribbon forces without drawing
        // long trails or allowing particles to float over the symbol.
        if !rig.quiet && rig.enabled {
            let gain = match phase {
                Phase::Disconnected => 0.12 + 0.16 * rig.light.grooves,
                Phase::Connecting => 0.91,
                Phase::Connected => 0.52,
                Phase::Disconnecting => 0.29,
                Phase::Failed => 0.15,
            };
            for m in self.sim.visible_motes().filter(|m| m.depth > 0.45).take(FLAKES) {
                let p = m.body.at(self.sim.mix);
                let r = p.length();
                let intensity = super::model::smooth(14., 42., r) * gain * m.intensity;
                if intensity < 0.015 {
                    continue;
                }
                let pos = p.normalized() * (72. + r * 0.32);
                let tail = super::model::cap(m.body.v * 0.014, 1.58);
                let k = DUST + dust as usize * 2;
                u[k] = [pos.x, pos.y, m.width * 0.51, intensity];
                u[k + 1] = [tail.x, tail.y, m.depth, 0.];
                dust += 1;
            }
        }
        d.p.add(Callback::new_paint_callback(rect, Packet { format, values: u, dust }));
        if phase == Phase::Failed {
            // The error insignia is painted from the client's vector icon.
            // Use the very same pose and contact depth as the power sign.
            d.icon(Icon::Warn, cap.x, cap.y + 3.25, 77., ink, angle);
        }
        true
    }
}

#[test]
fn shader_contract() {
    use gpu::naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };
    let source = include_str!("steel.wgsl");
    let module = wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let ty = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("Material")).unwrap().1;
    let gpu::naga::TypeInner::Struct { span, .. } = ty.inner else { panic!() };
    assert_eq!(span as usize, BYTES);
}

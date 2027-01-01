use eframe::egui::*;
#[cfg(target_os = "linux")]
use std::sync::Arc;

/// Apply CSS brightness, contrast and saturation in sRGB, preserving premultiplied alpha.
#[derive(Default)]
pub struct Filter {
    #[cfg(not(target_os = "linux"))]
    pipeline: Option<wgpu::RenderPipeline>,
    #[cfg(target_os = "linux")]
    program: Arc<std::sync::OnceLock<Option<opengl::Program>>>,
}
impl Filter {
    pub fn image(
        &mut self,
        frame: &eframe::Frame,
        p: &Painter,
        id: TextureId,
        (r, bottom): (Rect, CornerRadius),
        uv: Rect,
        [light, contrast, saturation]: [f32; 3],
    ) {
        let light = light.clamp(0., 1.5);
        if light > 1. || contrast != 1. || saturation != 1. {
            // A paint callback has a rectangular viewport. Map its pixels back to the card.
            let part = if bottom == CornerRadius::ZERO {
                r
            } else {
                r.intersect(p.clip_rect())
            };
            if !part.is_positive() {
                return;
            }
            let uv = emath::RectTransform::from_to(r, uv).transform_rect(part);
            let limit = r.size().min_elem() * 0.5;
            let f = [
                uv.min.x,
                uv.min.y,
                uv.max.x,
                uv.max.y,
                light,
                contrast.clamp(0., 2.),
                saturation.clamp(0., 2.),
                p.ctx().pixels_per_point(),
                part.left() - r.left(),
                part.top() - r.top(),
                part.width(),
                part.height(),
                r.width(),
                r.height(),
                f32::from(bottom.sw).min(limit),
                f32::from(bottom.se).min(limit),
            ];
            if self.paint(frame, p, id, part, f) {
                return;
            }
        }
        let tint = Color32::from_gray((light * 255.) as u8);
        if bottom == CornerRadius::ZERO {
            p.image(id, r, uv, tint);
        } else {
            p.add(epaint::RectShape::filled(r, bottom, tint).with_texture(id, uv));
        }
    }
}
#[cfg(not(target_os = "linux"))]
mod native_wgpu {
    use super::*;
    use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait};
    use wgpu::util::DeviceExt;
    const WGSL: &str = r#"
    struct Values { uv:vec4f, fx:vec4f, part:vec4f, card:vec4f }
    @group(0) @binding(0) var photo:texture_2d<f32>;
    @group(0) @binding(1) var linear_sampler:sampler;
    @group(0) @binding(2) var<uniform> values:Values;
    struct Vertex { @builtin(position) pos:vec4f,@location(0) uv:vec2f,@location(1) local:vec2f }
    @vertex fn vs(@builtin(vertex_index) i:u32)->Vertex{
        let xy=vec2f(f32((i<<1u)&2u),f32(i&2u));
        return Vertex(vec4f(xy*vec2f(2.,-2.)+vec2f(-1.,1.),0.,1.),mix(values.uv.xy,values.uv.zw,xy),
                      values.part.xy+xy*values.part.zw);
    }
    @fragment fn fs(v:Vertex)->@location(0) vec4f{
        let c=textureSample(photo,linear_sampler,v.uv);
        let rgb=(c.rgb*values.fx.x-0.5*c.a)*values.fx.y+0.5*c.a;
        let y=dot(rgb,vec3f(0.2126,0.7152,0.0722));
        let color=vec4f(clamp(mix(vec3f(y),rgb,values.fx.z),vec3f(0.),vec3f(c.a)),c.a);
        let r=select(values.card.z,values.card.w,v.local.x>values.card.x*0.5);
        let d=vec2f(min(v.local.x,values.card.x-v.local.x),values.card.y-v.local.y);
        if max(d.x,d.y)<r {
            return color*clamp(0.5+(r-length(vec2f(r)-d))*values.fx.w,0.,1.);
        }
        return color;
    }"#;
    #[test]
    fn terminal_background_shader_is_valid() {
        use wgpu::naga::{front::wgsl, valid::*};
        let module = wgsl::parse_str(WGSL).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap();
    }
    struct Draw(wgpu::RenderPipeline, wgpu::BindGroup);
    impl CallbackTrait for Draw {
        fn paint(
            &self,
            _: PaintCallbackInfo,
            pass: &mut wgpu::RenderPass<'static>,
            _: &CallbackResources,
        ) {
            pass.set_pipeline(&self.0);
            pass.set_bind_group(0, &self.1, &[]);
            pass.draw(0..3, 0..1);
        }
    }
    impl Filter {
        pub fn paint(
            &mut self,
            frame: &eframe::Frame,
            p: &Painter,
            id: TextureId,
            r: Rect,
            f: [f32; 16],
        ) -> bool {
            let Some(state) = frame.wgpu_render_state() else {
                return false;
            };
            let Some(texture) = state
                .renderer
                .read()
                .texture(&id)
                .and_then(|t| t.texture.clone())
            else {
                p.ctx().request_repaint();
                return false;
            };
            let device = &state.device;
            let pipeline = self.pipeline.get_or_insert_with(|| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("CanvasTTY extras"),
                    source: wgpu::ShaderSource::Wgsl(WGSL.into()),
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("CanvasTTY color"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some("vs"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: state.target_format,
                            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview: None,
                    cache: None,
                })
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            let view = texture.create_view(&Default::default());
            let data: [u8; 64] = f.map(f32::to_ne_bytes).as_flattened().try_into().unwrap();
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("CanvasTTY appearance"),
                contents: &data,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: buffer.as_entire_binding(),
                    },
                ],
            });
            p.add(Callback::new_paint_callback(
                r,
                Draw(pipeline.clone(), group),
            ));
            true
        }
    }
}
#[cfg(target_os = "linux")]
mod opengl {
    use super::*;
    use eframe::{
        egui_glow,
        glow::{self, HasContext},
    };
    pub struct Program {
        shader: glow::Program,
        array: glow::VertexArray,
    }
    impl Program {
        fn new(gl: &glow::Context) -> Option<Self> {
            let version = if gl.version().is_embedded {
                "#version 300 es\nprecision highp float;\n"
            } else {
                "#version 330 core\n"
            };
            let vertex = r#"
            uniform vec4 crop,part;out vec2 uv,local;
            void main(){
                vec2 xy=vec2((gl_VertexID<<1)&2,gl_VertexID&2);
                gl_Position=vec4(xy*vec2(2.,-2.)+vec2(-1.,1.),0.,1.);
                uv=mix(crop.xy,crop.zw,xy);
                local=part.xy+xy*part.zw;
            }"#;
            let fragment = r#"
            uniform sampler2D photo;uniform vec4 fx,card;in vec2 uv,local;out vec4 color;
            void main(){
                vec4 c=texture(photo,uv);
                vec3 a=(c.rgb*fx.x-.5*c.a)*fx.y+.5*c.a;
                color=vec4(clamp(mix(vec3(dot(a,vec3(.2126,.7152,.0722))),a,fx.z),0.,c.a),c.a);
                float r=local.x>card.x*0.5 ? card.w : card.z;
                vec2 d=vec2(min(local.x,card.x-local.x),card.y-local.y);
                if(max(d.x,d.y)<r) color*=clamp(0.5+(r-length(vec2(r)-d))*fx.w,0.,1.);
            }"#;
            // egui_glow invokes this in the owning GL context on its render thread.
            unsafe {
                let shader = gl.create_program().ok()?;
                for (ty, body) in [
                    (glow::VERTEX_SHADER, vertex),
                    (glow::FRAGMENT_SHADER, fragment),
                ] {
                    let stage = gl.create_shader(ty).ok()?;
                    gl.shader_source(stage, &format!("{version}{body}"));
                    gl.compile_shader(stage);
                    if !gl.get_shader_compile_status(stage) {
                        gl.delete_shader(stage);
                        gl.delete_program(shader);
                        return None;
                    }
                    gl.attach_shader(shader, stage);
                    gl.delete_shader(stage);
                }
                gl.link_program(shader);
                if !gl.get_program_link_status(shader) {
                    gl.delete_program(shader);
                    return None;
                }
                Some(Self {
                    shader,
                    array: gl.create_vertex_array().ok()?,
                })
            }
        }
    }
    impl Filter {
        pub fn paint(
            &mut self,
            frame: &eframe::Frame,
            p: &Painter,
            id: TextureId,
            r: Rect,
            f: [f32; 16],
        ) -> bool {
            if frame.gl().is_none() || self.program.get().is_some_and(|p| p.is_none()) {
                return false;
            }
            let handle = self.program.clone();
            let ctx = p.ctx().clone();
            p.add(PaintCallback {
                rect: r,
                callback: Arc::new(egui_glow::CallbackFn::new(move |_, renderer| {
                    let gl = renderer.gl();
                    let Some(program) = handle.get_or_init(|| Program::new(gl)) else {
                        ctx.request_repaint();
                        return;
                    };
                    let Some(texture) = renderer.texture(id) else {
                        return;
                    };
                    // The painter restores its bindings after the callback.
                    unsafe {
                        gl.use_program(Some(program.shader));
                        gl.bind_vertex_array(Some(program.array));
                        gl.active_texture(glow::TEXTURE0);
                        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                        let location = |name: &str| gl.get_uniform_location(program.shader, name);
                        gl.uniform_4_f32_slice(location("crop").as_ref(), &f[..4]);
                        gl.uniform_4_f32_slice(location("fx").as_ref(), &f[4..8]);
                        gl.uniform_4_f32_slice(location("part").as_ref(), &f[8..12]);
                        gl.uniform_4_f32_slice(location("card").as_ref(), &f[12..]);
                        gl.uniform_1_i32(location("photo").as_ref(), 0);
                        gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    }
                })),
            });
            true
        }
        pub fn destroy(&self, gl: &glow::Context) {
            if let Some(Some(p)) = self.program.get() {
                // Called by eframe::on_exit before the renderer goes away.
                unsafe {
                    gl.delete_vertex_array(p.array);
                    gl.delete_program(p.shader);
                }
            }
        }
    }
}

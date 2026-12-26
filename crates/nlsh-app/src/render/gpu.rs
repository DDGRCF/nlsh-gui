use crate::render::atlas::{GlyphAtlas, ATLAS_SIZE};
use crate::render::theme::rgba_hex;
use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use wgpu::util::DeviceExt;
use winit::window::Window;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct RectInstance {
    pub rect: [f32; 4],              // x, y, w, h (逻辑像素)
    pub fill_color: [f32; 4],        // rgba (顶部色)
    pub border_color: [f32; 4],      // rgba
    pub fill_color_bottom: [f32; 4], // rgba (底部色，用于垂直渐变)
    pub radius: f32,
    pub border_width: f32,
    pub softness: f32,      // >0: SDF 柔和投影/光晕; 0: 常规抗锯齿圆角矩形
    pub top_highlight: f32, // >0: 顶边 1px 细腻内高光 alpha
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GlyphInstance {
    pub rect: [f32; 4], // x, y, w, h (逻辑像素)
    pub uv: [f32; 4],   // u0, v0, u1, v1
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct GlobalsUniform {
    screen_size: [f32; 2], // 逻辑宽高
    scale_factor: f32,
    _pad: f32,
}

#[derive(Default)]
pub struct DrawLayer {
    pub scissor: Option<[u32; 4]>,
    pub rects: Vec<RectInstance>,
    pub glyphs: Vec<GlyphInstance>,
}

impl DrawLayer {
    pub fn push_rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill: [f32; 4]) {
        self.push_rounded_rect(x, y, w, h, 0.0, fill, 0.0, [0.0; 4]);
    }

    pub fn push_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: [f32; 4],
        border_width: f32,
        border_color: [f32; 4],
    ) {
        self.push_gradient_rect(
            x,
            y,
            w,
            h,
            radius,
            fill,
            fill,
            border_width,
            border_color,
            0.0,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_gradient_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top_fill: [f32; 4],
        bottom_fill: [f32; 4],
        border_width: f32,
        border_color: [f32; 4],
        top_highlight: f32,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.rects.push(RectInstance {
            rect: [x, y, w, h],
            fill_color: top_fill,
            border_color,
            fill_color_bottom: bottom_fill,
            radius,
            border_width,
            softness: 0.0,
            top_highlight,
        });
    }

    /// 精确矢量关闭叉号，避免文本字形在不同字号/DPI 下偏移或线宽不一致。
    pub fn push_cross(&mut self, cx: f32, cy: f32, half: f32, thickness: f32, color: [f32; 4]) {
        let steps = (half * 4.0).ceil().max(6.0) as i32;
        let t = thickness.max(1.0);
        for i in -steps..=steps {
            let d = (i as f32 / steps as f32) * half;
            self.push_rect(cx + d - t * 0.5, cy + d - t * 0.5, t, t, color);
            self.push_rect(cx + d - t * 0.5, cy - d - t * 0.5, t, t, color);
        }
    }

    pub fn push_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        softness: f32,
        color: [f32; 4],
    ) {
        self.push_drop_shadow(x, y, w, h, radius, softness, 0.0, color);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_drop_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        softness: f32,
        offset_y: f32,
        color: [f32; 4],
    ) {
        if w <= 0.0 || h <= 0.0 || softness <= 0.0 {
            return;
        }
        let pad = softness;
        self.rects.push(RectInstance {
            rect: [x - pad, y + offset_y - pad, w + pad * 2.0, h + pad * 2.0],
            fill_color: color,
            border_color: [0.0; 4],
            fill_color_bottom: color,
            radius: radius + pad * 0.65,
            border_width: 0.0,
            softness,
            top_highlight: 0.0,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_text(
        &mut self,
        atlas: &mut GlyphAtlas,
        text: &str,
        x: f32,
        y: f32,
        font_size: f32,
        color_hex: u32,
        alpha: f32,
        mono: bool,
        bold: bool,
        max_w: Option<f32>,
    ) -> f32 {
        let sf = atlas.scale_factor.max(1.0);
        let (glyphs, total_w) = atlas.shape_line(text, font_size, mono, bold, false, max_w);
        let fg = rgba_hex(color_hex, alpha);
        for g in glyphs {
            let color = if g.entry.is_color {
                [1.0, 1.0, 1.0, alpha]
            } else {
                fg
            };
            self.glyphs.push(GlyphInstance {
                rect: [
                    ((x + g.x) * sf).round() / sf,
                    ((y + g.y) * sf).round() / sf,
                    g.w,
                    g.h,
                ],
                uv: g.entry.uv,
                color,
            });
        }
        total_w
    }

    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn push_text_rgba(
        &mut self,
        atlas: &mut GlyphAtlas,
        text: &str,
        x: f32,
        y: f32,
        font_size: f32,
        color: [f32; 4],
        mono: bool,
        bold: bool,
        italic: bool,
    ) -> f32 {
        let sf = atlas.scale_factor.max(1.0);
        let (glyphs, total_w) = atlas.shape_line(text, font_size, mono, bold, italic, None);
        for g in glyphs {
            let c = if g.entry.is_color {
                [1.0, 1.0, 1.0, color[3]]
            } else {
                color
            };
            self.glyphs.push(GlyphInstance {
                rect: [
                    ((x + g.x) * sf).round() / sf,
                    ((y + g.y) * sf).round() / sf,
                    g.w,
                    g.h,
                ],
                uv: g.entry.uv,
                color: c,
            });
        }
        total_w
    }
}

#[derive(Default)]
pub struct DrawList {
    pub layers: Vec<DrawLayer>,
}

impl DrawList {
    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.layers.clear();
    }

    pub fn add_layer(&mut self, scissor: Option<[u32; 4]>) -> &mut DrawLayer {
        self.layers.push(DrawLayer {
            scissor,
            ..Default::default()
        });
        self.layers.last_mut().unwrap()
    }
}

const RECT_WGSL: &str = r#"
struct Globals {
    screen_size: vec2<f32>,
    scale_factor: f32,
    _pad: f32,
};
@group(0) @binding(0) var<uniform> globals: Globals;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) rect: vec4<f32>,
    @location(2) fill_color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) fill_color_bottom: vec4<f32>,
    @location(5) radius: f32,
    @location(6) border_width: f32,
    @location(7) softness: f32,
    @location(8) top_highlight: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) fill_color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) fill_color_bottom: vec4<f32>,
    @location(5) radius: f32,
    @location(6) border_width: f32,
    @location(7) softness: f32,
    @location(8) top_highlight: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let px = in.rect.xy + in.pos * in.rect.zw;
    let ndc = vec2<f32>(
        (px.x / globals.screen_size.x) * 2.0 - 1.0,
        1.0 - (px.y / globals.screen_size.y) * 2.0
    );
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.half_size = in.rect.zw * 0.5;
    out.local_pos = in.pos * in.rect.zw - out.half_size;
    out.fill_color = in.fill_color;
    out.border_color = in.border_color;
    out.fill_color_bottom = in.fill_color_bottom;
    out.radius = min(in.radius, min(out.half_size.x, out.half_size.y));
    out.border_width = in.border_width;
    out.softness = in.softness;
    out.top_highlight = in.top_highlight;
    return out;
}

fn sdf_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

fn ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d = sdf_rounded_box(in.local_pos, in.half_size, in.radius);
    let dither = (ign(in.clip_pos.xy) - 0.5) / 255.0;
    if (in.softness > 0.001) {
        let falloff = 1.0 - smoothstep(-in.softness, 0.0, d);
        if (falloff <= 0.001) {
            discard;
        }
        let a = clamp(in.fill_color.a * falloff * falloff + dither, 0.0, 1.0);
        return vec4<f32>(in.fill_color.rgb, a);
    }
    let aa = 0.75 / max(globals.scale_factor, 1.0);
    let outer_alpha = 1.0 - smoothstep(-aa, aa, d);
    if (outer_alpha <= 0.001) {
        discard;
    }
    let grad_t = clamp((in.local_pos.y + in.half_size.y) / max(in.half_size.y * 2.0, 1.0), 0.0, 1.0);
    var col = mix(in.fill_color, in.fill_color_bottom, grad_t);
    col = vec4<f32>(clamp(col.rgb + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), col.a);
    if (in.top_highlight > 0.001) {
        let top_dist = in.local_pos.y + in.half_size.y - in.border_width;
        let rim = (1.0 - smoothstep(0.0, 1.35, abs(top_dist)))
            * step(0.0, top_dist + 0.6)
            * (1.0 - smoothstep(-in.border_width - 1.5, -in.border_width + 0.2, d));
        let edge_fade = smoothstep(0.0, in.radius * 0.85 + 6.0, in.half_size.x - abs(in.local_pos.x));
        let hl = in.top_highlight * rim * edge_fade;
        col = vec4<f32>(mix(col.rgb, vec3<f32>(1.0, 1.0, 1.0), hl), max(col.a, hl * 0.65));
    }
    if (in.border_width > 0.0) {
        let border_mix = smoothstep(-in.border_width - aa, -in.border_width + aa, d);
        var bcol = in.border_color;
        // 顶部受光、底部背光的渐变描边，赋予容器真实物理厚度感。
        if (in.top_highlight > 0.001) {
            let top_lit = mix(
                min(bcol.rgb + vec3<f32>(in.top_highlight * 1.6), vec3<f32>(1.0)),
                bcol.rgb * 0.82,
                grad_t,
            );
            bcol = vec4<f32>(top_lit, bcol.a * mix(1.0, 0.86, grad_t));
        }
        col = mix(col, bcol, border_mix);
    }
    return vec4<f32>(col.rgb, col.a * outer_alpha);
}
"#;

const GLYPH_WGSL: &str = r#"
struct Globals {
    screen_size: vec2<f32>,
    scale_factor: f32,
    _pad: f32,
};
@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var atlas_tex: texture_2d<f32>;
@group(1) @binding(1) var atlas_samp: sampler;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) rect: vec4<f32>,
    @location(2) uv_rect: vec4<f32>,
    @location(3) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let px = in.rect.xy + in.pos * in.rect.zw;
    let ndc = vec2<f32>(
        (px.x / globals.screen_size.x) * 2.0 - 1.0,
        1.0 - (px.y / globals.screen_size.y) * 2.0
    );
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = mix(in.uv_rect.xy, in.uv_rect.zw, in.pos);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(atlas_tex, atlas_samp, in.uv);
    let col = t * in.color;
    if (col.a <= 0.002) {
        discard;
    }
    return col;
}
"#;

struct PipelineResources {
    device: wgpu::Device,
    queue: wgpu::Queue,
    quad_vbuf: wgpu::Buffer,
    globals_buf: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    atlas_tex: wgpu::Texture,
    atlas_bg: wgpu::BindGroup,
    rect_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    rect_vbuf: wgpu::Buffer,
    rect_cap: usize,
    glyph_vbuf: wgpu::Buffer,
    glyph_cap: usize,
}

impl PipelineResources {
    fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target_format: wgpu::TextureFormat,
        lw: f32,
        lh: f32,
        sf: f32,
    ) -> Self {
        let quad_verts: [[f32; 2]; 6] = [
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        let quad_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("quad-vbuf"),
            contents: bytemuck::cast_slice(&quad_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let globals = GlobalsUniform {
            screen_size: [lw, lh],
            scale_factor: sf,
            _pad: 0.0,
        };
        let globals_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("globals-ubuf"),
            contents: bytemuck::bytes_of(&globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bg"),
            layout: &globals_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buf.as_entire_binding(),
            }],
        });

        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph-atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atlas-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let atlas_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas-bg"),
            layout: &atlas_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&atlas_samp),
                },
            ],
        });

        let quad_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<[f32; 2]>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x2,
            }],
        };

        let rect_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rect-shader"),
            source: wgpu::ShaderSource::Wgsl(RECT_WGSL.into()),
        });
        let rect_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rect-pl-layout"),
            bind_group_layouts: &[&globals_bgl],
            push_constant_ranges: &[],
        });
        let rect_inst_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<RectInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 48,
                    shader_location: 4,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 64,
                    shader_location: 5,
                    format: wgpu::VertexFormat::Float32,
                },
                wgpu::VertexAttribute {
                    offset: 68,
                    shader_location: 6,
                    format: wgpu::VertexFormat::Float32,
                },
                wgpu::VertexAttribute {
                    offset: 72,
                    shader_location: 7,
                    format: wgpu::VertexFormat::Float32,
                },
                wgpu::VertexAttribute {
                    offset: 76,
                    shader_location: 8,
                    format: wgpu::VertexFormat::Float32,
                },
            ],
        };
        let rect_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rect-pipeline"),
            layout: Some(&rect_layout),
            vertex: wgpu::VertexState {
                module: &rect_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[quad_layout.clone(), rect_inst_layout],
            },
            fragment: Some(wgpu::FragmentState {
                module: &rect_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let glyph_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glyph-shader"),
            source: wgpu::ShaderSource::Wgsl(GLYPH_WGSL.into()),
        });
        let glyph_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glyph-pl-layout"),
            bind_group_layouts: &[&globals_bgl, &atlas_bgl],
            push_constant_ranges: &[],
        });
        let glyph_inst_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GlyphInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x4,
                },
                wgpu::VertexAttribute {
                    offset: 32,
                    shader_location: 3,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        };
        let glyph_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glyph-pipeline"),
            layout: Some(&glyph_layout),
            vertex: wgpu::VertexState {
                module: &glyph_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[quad_layout, glyph_inst_layout],
            },
            fragment: Some(wgpu::FragmentState {
                module: &glyph_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let rect_cap = 1024;
        let glyph_cap = 16384;
        let rect_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rect-ibuf"),
            size: (rect_cap * std::mem::size_of::<RectInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glyph_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glyph-ibuf"),
            size: (glyph_cap * std::mem::size_of::<GlyphInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            device,
            queue,
            quad_vbuf,
            globals_buf,
            globals_bg,
            atlas_tex,
            atlas_bg,
            rect_pipeline,
            glyph_pipeline,
            rect_vbuf,
            rect_cap,
            glyph_vbuf,
            glyph_cap,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_frame(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        atlas: &mut GlyphAtlas,
        list: &DrawList,
        clear_rgb: [f64; 3],
        sw: u32,
        sh: u32,
        sf: f32,
    ) {
        if atlas.dirty && !atlas.pixels.is_empty() {
            let rows = atlas.pixels.len() as u32 / (ATLAS_SIZE * 4);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &atlas.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ATLAS_SIZE * 4),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            atlas.dirty = false;
        }

        let total_rects: usize = list.layers.iter().map(|l| l.rects.len()).sum();
        let total_glyphs: usize = list.layers.iter().map(|l| l.glyphs.len()).sum();

        if total_rects > self.rect_cap {
            self.rect_cap = total_rects.next_power_of_two();
            self.rect_vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rect-ibuf"),
                size: (self.rect_cap * std::mem::size_of::<RectInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if total_glyphs > self.glyph_cap {
            self.glyph_cap = total_glyphs.next_power_of_two();
            self.glyph_vbuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("glyph-ibuf"),
                size: (self.glyph_cap * std::mem::size_of::<GlyphInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        // Write each layer directly into the GPU queue's mapped staging view.
        // Avoid a second flattened copy of every instance on the Rust heap.
        fn upload<'a, T: Pod>(
            queue: &wgpu::Queue,
            target: &wgpu::Buffer,
            count: usize,
            layers: impl Iterator<Item = &'a [T]>,
        ) {
            let bytes = count * std::mem::size_of::<T>();
            let Some(len) = wgpu::BufferSize::new(bytes as u64) else { return };
            let mut view = queue.write_buffer_with(target, 0, len);
            let mut offset = 0;
            for layer in layers.filter(|slice| !slice.is_empty()) {
                let src = bytemuck::cast_slice(layer);
                if let Some(dst) = &mut view {
                    dst[offset..offset + src.len()].copy_from_slice(src);
                } else {
                    queue.write_buffer(target, offset as u64, src);
                }
                offset += src.len();
            }
        }
        upload(&self.queue, &self.rect_vbuf, total_rects, list.layers.iter().map(|l| l.rects.as_slice()));
        upload(&self.queue, &self.glyph_vbuf, total_glyphs, list.layers.iter().map(|l| l.glyphs.as_slice()));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nlsh-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear_rgb[0],
                        g: clear_rgb[1],
                        b: clear_rgb[2],
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });

        let sw = sw.max(1);
        let sh = sh.max(1);
        let sf = sf.max(1.0);

        let (mut r, mut g) = (0, 0);
        for layer in &list.layers {
            let scissor = layer.scissor;
            let r_range = r..r + layer.rects.len() as u32;
            let g_range = g..g + layer.glyphs.len() as u32;
            r = r_range.end;
            g = g_range.end;
            if let Some([lx, ly, lw, lh]) = scissor {
                let sx = ((lx as f32) * sf).floor().max(0.0) as u32;
                let sy = ((ly as f32) * sf).floor().max(0.0) as u32;
                let scw = ((lw as f32) * sf).ceil().max(1.0) as u32;
                let sch = ((lh as f32) * sf).ceil().max(1.0) as u32;
                let cx = sx.min(sw.saturating_sub(1));
                let cy = sy.min(sh.saturating_sub(1));
                let cw = scw.min(sw.saturating_sub(cx)).max(1);
                let ch = sch.min(sh.saturating_sub(cy)).max(1);
                pass.set_scissor_rect(cx, cy, cw, ch);
            } else {
                pass.set_scissor_rect(0, 0, sw, sh);
            }

            if r_range.start < r_range.end {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_vertex_buffer(0, self.quad_vbuf.slice(..));
                pass.set_vertex_buffer(1, self.rect_vbuf.slice(..));
                pass.draw(0..6, r_range);
            }
            if g_range.start < g_range.end {
                pass.set_pipeline(&self.glyph_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_bind_group(1, &self.atlas_bg, &[]);
                pass.set_vertex_buffer(0, self.quad_vbuf.slice(..));
                pass.set_vertex_buffer(1, self.glyph_vbuf.slice(..));
                pass.draw(0..6, g_range);
            }
        }
    }
}

pub struct WgpuRenderer {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    scale_factor: f32,
    res: PipelineResources,
}

impl WgpuRenderer {
    pub fn new(window: Arc<Window>) -> Result<Self> {
        let sf = (window.scale_factor() as f32).clamp(1.0, 4.0);
        let size = window.inner_size();
        let w = size.width.max(1);
        let h = size.height.max(1);
        let lw = w as f32 / sf;
        let lh = h as f32 / sf;

        let vk_desc = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        };
        let (instance, surface, adapter) = {
            let inst = wgpu::Instance::new(&vk_desc);
            let surf_res = inst.create_surface(Arc::clone(&window));
            let adp_opt = surf_res.as_ref().ok().and_then(|s| {
                pollster_block(inst.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: Some(s),
                    force_fallback_adapter: false,
                }))
            });
            match (surf_res, adp_opt) {
                (Ok(s), Some(a)) => (inst, s, a),
                _ => {
                    let fallback_inst = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
                    let fallback_surf = fallback_inst
                        .create_surface(Arc::clone(&window))
                        .context("创建 wgpu Surface 失败")?;
                    let fallback_adp = pollster_block(fallback_inst.request_adapter(
                        &wgpu::RequestAdapterOptions {
                            power_preference: wgpu::PowerPreference::LowPower,
                            compatible_surface: Some(&fallback_surf),
                            force_fallback_adapter: false,
                        },
                    ))
                    .context("未找到兼容 wgpu GPU 适配器")?;
                    (fallback_inst, fallback_surf, fallback_adp)
                }
            }
        };
        let _ = instance;

        let (device, queue) = pollster_block(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("nlsh-gui-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        ))
        .context("请求 wgpu Device 失败")?;

        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, w, h)
            .context("Surface 不支持默认配置")?;
        // 优先选择非 sRGB swapchain 格式，确保暗色 Hex 值零二次伽马过亮偏差
        if let Some(linear_fmt) = caps.formats.iter().copied().find(|f| !f.is_srgb()) {
            config.format = linear_fmt;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);

        let res = PipelineResources::new(device, queue, config.format, lw, lh, sf);
        Ok(Self {
            surface,
            config,
            scale_factor: sf,
            res,
        })
    }

    pub fn resize(&mut self, phys_width: u32, phys_height: u32, scale_factor: f32) {
        if phys_width == 0 || phys_height == 0 {
            return;
        }
        let sf = scale_factor.clamp(1.0, 4.0);
        self.scale_factor = sf;
        self.config.width = phys_width;
        self.config.height = phys_height;
        self.surface.configure(&self.res.device, &self.config);
        let globals = GlobalsUniform {
            screen_size: [phys_width as f32 / sf, phys_height as f32 / sf],
            scale_factor: sf,
            _pad: 0.0,
        };
        self.res
            .queue
            .write_buffer(&self.res.globals_buf, 0, bytemuck::bytes_of(&globals));
    }

    #[allow(dead_code)]
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn render(&mut self, atlas: &mut GlyphAtlas, list: &DrawList, clear_rgb: [f64; 3]) -> Result<()> {
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.res.device, &self.config);
                return Ok(());
            }
            Err(e) => return Err(anyhow::anyhow!("获取表面帧失败: {e:?}")),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .res
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nlsh-frame-encoder"),
            });

        self.res.encode_frame(
            &mut encoder,
            &view,
            atlas,
            list,
            clear_rgb,
            self.config.width,
            self.config.height,
            self.scale_factor,
        );

        self.res.queue.submit(Some(encoder.finish()));
        frame.present();
        Ok(())
    }
}

/// 无窗口 GPU 离屏渲染，产出物理像素 RGBA8 缓冲（复用正式渲染着色器与字体图集）
pub fn render_offscreen_rgba(
    logical_w: u32,
    logical_h: u32,
    scale_factor: f32,
    atlas: &mut GlyphAtlas,
    list: &DrawList,
    clear_rgb: [f64; 3],
) -> Result<(u32, u32, Vec<u8>)> {
    let sf = scale_factor.clamp(1.0, 4.0);
    let phys_w = ((logical_w as f32) * sf).round().max(1.0) as u32;
    let phys_h = ((logical_h as f32) * sf).round().max(1.0) as u32;

    let vk_inst = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..Default::default()
    });
    let adapter = pollster_block(vk_inst.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .or_else(|| {
        let all_inst = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        pollster_block(all_inst.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
    })
    .context("离屏渲染未找到可用 GPU 适配器")?;

    let (device, queue) = pollster_block(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("nlsh-offscreen-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                .using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
        },
        None,
    ))
    .context("离屏渲染请求 wgpu Device 失败")?;

    let mut res = PipelineResources::new(
        device,
        queue,
        wgpu::TextureFormat::Rgba8Unorm,
        logical_w as f32,
        logical_h as f32,
        sf,
    );

    let tex = res.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen-target"),
        size: wgpu::Extent3d {
            width: phys_w,
            height: phys_h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

    let unpadded_bpr = phys_w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bpr = unpadded_bpr.div_ceil(align) * align;

    let readback = res.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen-readback"),
        size: (padded_bpr as u64) * (phys_h as u64),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mut encoder = res
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("offscreen-encoder"),
        });

    atlas.dirty = true;
    res.encode_frame(
        &mut encoder,
        &view,
        atlas,
        list,
        clear_rgb,
        phys_w,
        phys_h,
        sf,
    );

    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
                rows_per_image: Some(phys_h),
            },
        },
        wgpu::Extent3d {
            width: phys_w,
            height: phys_h,
            depth_or_array_layers: 1,
        },
    );

    res.queue.submit(Some(encoder.finish()));

    let slice = readback.slice(..);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = done_tx.send(r);
    });
    res.device.poll(wgpu::Maintain::Wait);
    done_rx
        .recv()
        .context("接收离屏缓冲映射结果失败")?
        .context("映射离屏像素缓冲失败")?;

    let mapped = slice.get_mapped_range();
    let mut out = Vec::with_capacity((phys_w * phys_h * 4) as usize);
    for row in 0..phys_h as usize {
        let start = row * padded_bpr as usize;
        out.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
    }
    drop(mapped);
    readback.unmap();

    Ok((phys_w, phys_h, out))
}

pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let py = r#"
import sys, struct, zlib
w, h, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
raw = sys.stdin.buffer.read()
stride = w * 4
scanlines = b"".join(b"\x00" + raw[y * stride : (y + 1) * stride] for y in range(h))
def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(scanlines, 6))
    + chunk(b"IEND", b"")
)
with open(out, "wb") as fh:
    fh.write(png)
"#;
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(py)
        .arg(width.to_string())
        .arg(height.to_string())
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .context("调用 python3 编码 PNG 失败")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(rgba)?;
    }
    let status = child.wait()?;
    if !status.success() {
        anyhow::bail!("PNG 编码退出异常: {status}");
    }
    Ok(())
}

fn pollster_block<F: std::future::Future>(fut: F) -> F::Output {
    use std::pin::pin;
    use std::task::{Context as TaskCtx, Poll, RawWaker, RawWakerVTable, Waker};
    fn dummy_raw() -> RawWaker {
        fn no_op(_: *const ()) {}
        fn clone(_: *const ()) -> RawWaker {
            dummy_raw()
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, no_op, no_op, no_op);
        RawWaker::new(std::ptr::null(), &VTABLE)
    }
    let waker = unsafe { Waker::from_raw(dummy_raw()) };
    let mut cx = TaskCtx::from_waker(&waker);
    let mut pinned = pin!(fut);
    loop {
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

//! WGPU compositor. Renders the same layer plans as the CPU path (`crate::render`) with a WGSL shader and
//! reads the result back as RGBA. Construction fails cleanly when no usable adapter exists, and callers
//! fall back to the CPU path.
// shortcut: frames are decoded to RGBA on the CPU, uploaded and read back every frame; move YUV→RGB
// conversion to the GPU and display the texture in Slint directly once preview uses a shared device.

use crate::space::MAX_LIGHTS;
use crate::{
    FrameSource, Layer, OFFLINE, Source, canvas_height, colour_tables, decode_box, decoded, fit, nested_size, radii,
};
use yarumi_timeline::{BlendMode, Look, MaskOp, MaskStack, MatteMode};

/// Masks of one layer: the clip's own and its crop.
const SHAPES: usize = MaskStack::MAX + 1;
/// Numbers of a mask outline.
const POLY: usize = 2 * yarumi_timeline::Outline::MAX_POLYGON;

pub struct GpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// LUTs uploaded last, newest at the end.
    luts: std::cell::RefCell<Vec<(std::sync::Arc<crate::lut::Lut3d>, wgpu::TextureView)>>,
    opaque: Pipes,
    transparent: Pipes,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target: Option<Target>,
    fx: Fx,
    /// Particles covering what is behind them, and adding their light.
    dots: [wgpu::RenderPipeline; 2],
    /// Draws a bent picture (puppet.wgsl).
    puppet: wgpu::RenderPipeline,
    /// Adds a layer's pictures at several moments (moments.wgsl).
    moments: wgpu::RenderPipeline,
    /// This frame's finished pictures by layer: what only moves, or is used by several nodes, is made once.
    made: std::cell::RefCell<Vec<Made>>,
    /// Pipelines of custom shader effects, by their parameters and code.
    custom: std::cell::RefCell<std::collections::HashMap<String, Result<wgpu::ComputePipeline, String>>>,
    /// Adapter name and backend, for honest status reporting.
    pub adapter: String,
}

/// One effects compute pass: pipeline, uniforms, then the source, LUT, table and second-image views; returns
/// the output view.
type Pass<'a> = dyn FnMut(
        &wgpu::ComputePipeline,
        [f32; 24],
        &wgpu::TextureView,
        &wgpu::TextureView,
        &wgpu::TextureView,
        &wgpu::TextureView,
    ) -> wgpu::TextureView
    + 'a;

/// How layers are drawn on one kind of canvas; the pipelines of a list run one after the other.
struct Pipes {
    /// One list per blend mode, in `BlendMode::ALL` order.
    modes: Vec<Vec<wgpu::RenderPipeline>>,
    adjustment: Vec<wgpu::RenderPipeline>,
}

/// A layer ready to draw.
type Draw<'a> = (&'a [wgpu::RenderPipeline], wgpu::BindGroup);

/// What layers are drawn on: the opaque main picture, or a transparent, premultiplied one for a nested sequence
/// or a matte.
#[derive(Clone, Copy)]
struct Canvas<'a> {
    w: u32,
    h: u32,
    texture: &'a wgpu::Texture,
    view: &'a wgpu::TextureView,
    transparent: bool,
}

/// Compute pipelines for per-layer effects (effects.wgsl) and stand-ins for unused bindings.
struct Fx {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    colour: wgpu::ComputePipeline,
    blur: wgpu::ComputePipeline,
    sharpen: wgpu::ComputePipeline,
    edge: wgpu::ComputePipeline,
    flatten: wgpu::ComputePipeline,
    /// Draws a pattern (pattern.wgsl).
    pattern: wgpu::ComputePipeline,
    no_lut: wgpu::TextureView,
    no_image: wgpu::TextureView,
}

struct Target {
    w: u32,
    h: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    padded_row: u32,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Transparent canvases hold premultiplied colour, which 8 bits would coarsen where they are nearly clear.
const CLEAR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

impl GpuCompositor {
    pub fn new() -> Result<Self, String> {
        let adapter = yarumi_gpu::adapter().map_err(|e| format!("no GPU adapter: {e}"))?;
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu {
            return Err(format!("only a software adapter is available ({})", info.name));
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("yarumi compositor"),
            ..Default::default()
        }))
        .map_err(|e| format!("GPU device request failed: {e}"))?;

        let shader = device.create_shader_module(wgpu::include_wgsl!("composite.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("layer"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("layer"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        use wgpu::BlendFactor as F;
        let pipeline = |entry, format, (src, dst), (src_alpha, dst_alpha)| {
            let part = |src_factor, dst_factor| wgpu::BlendComponent {
                src_factor,
                dst_factor,
                operation: wgpu::BlendOperation::Add,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("layer"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: part(src, dst),
                            alpha: part(src_alpha, dst_alpha),
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        // On the opaque main canvas fixed-function blending covers every mode (same maths as `blend_over`), and
        // the canvas stays opaque, like the CPU "over".
        let on_opaque = |entry, colour| vec![pipeline(entry, FORMAT, colour, (F::Zero, F::One))];
        let normal = || on_opaque("fs", (F::SrcAlpha, F::OneMinusSrcAlpha));
        let opaque = Pipes {
            modes: BlendMode::ALL
                .iter()
                .map(|m| match m {
                    BlendMode::Multiply => on_opaque("fs_multiply", (F::Dst, F::Zero)),
                    BlendMode::Screen => on_opaque("fs_light", (F::OneMinusDst, F::One)),
                    BlendMode::Add => on_opaque("fs_light", (F::One, F::One)),
                    // The shader has already mixed the others with what is below.
                    _ => normal(),
                })
                .collect(),
            adjustment: normal(),
        };
        // The same maths with a transparent, premultiplied canvas. Multiply and adjustments need two steps.
        // shortcut: Add is limited to white instead of the canvas's own coverage until the canvas is read, so
        // layers over an overexposed, half-transparent Add can come out lighter than on the CPU.
        let on_clear = |entry, colour, alpha| pipeline(entry, CLEAR_FORMAT, colour, alpha);
        let join = (F::OneMinusDstAlpha, F::One);
        let over = (F::One, F::OneMinusSrcAlpha);
        let transparent = Pipes {
            modes: BlendMode::ALL
                .iter()
                .map(|m| match m {
                    BlendMode::Multiply => vec![
                        on_clear("fs_multiply", (F::Dst, F::Zero), (F::Zero, F::One)),
                        on_clear("fs_light", join, join),
                    ],
                    BlendMode::Screen => vec![on_clear("fs_light", (F::OneMinusDst, F::One), join)],
                    BlendMode::Add => vec![on_clear("fs_light", (F::One, F::One), join)],
                    _ => vec![on_clear("fs_light", over, over)],
                })
                .collect(),
            adjustment: vec![
                on_clear(
                    "fs_fade",
                    (F::Zero, F::OneMinusSrcAlpha),
                    (F::Zero, F::OneMinusSrcAlpha),
                ),
                on_clear("fs_light", (F::One, F::One), (F::One, F::One)),
            ],
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("layer"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let fx = Fx::new(&device);
        let dots = [false, true].map(|add| dot_pipeline(&device, add));
        let puppet = puppet_pipeline(&device);
        let moments = moments_pipeline(&device);
        Ok(Self {
            device,
            queue,
            luts: Default::default(),
            opaque,
            transparent,
            layout,
            sampler,
            target: None,
            fx,
            dots,
            puppet,
            moments,
            made: Default::default(),
            custom: Default::default(),
            adapter: format!("{} ({:?})", info.name, info.backend),
        })
    }

    fn target(&mut self, w: u32, h: u32) {
        if !self.target.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("canvas"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let padded_row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: (padded_row * h) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let view = texture.create_view(&Default::default());
            self.target = Some(Target {
                w,
                h,
                texture,
                view,
                buffer,
                padded_row,
            });
        }
    }

    fn upload(&self, w: u32, h: u32, rgba: &[u8]) -> wgpu::TextureView {
        self.texture(w, h, FORMAT, wgpu::TextureDimension::D2, 1, 4, rgba)
            .create_view(&Default::default())
    }

    /// The LUT as a 3D texture, uploaded once while it is in use (a 65³ LUT is 4.4 MB).
    fn lut_view(&self, l: &std::sync::Arc<crate::lut::Lut3d>) -> wgpu::TextureView {
        let mut luts = self.luts.borrow_mut();
        if let Some(i) = luts.iter().position(|(k, _)| std::sync::Arc::ptr_eq(k, l)) {
            let hit = luts.remove(i);
            luts.push(hit);
        } else {
            let texels: Vec<u8> = l.texels().iter().flat_map(|v| v.to_ne_bytes()).collect();
            let n = l.size as u32;
            let (format, dim) = (wgpu::TextureFormat::Rgba32Float, wgpu::TextureDimension::D3);
            let view = self
                .texture(n, n, format, dim, n, 16, &texels)
                .create_view(&Default::default());
            if luts.len() == 8 {
                luts.remove(0);
            }
            luts.push((l.clone(), view));
        }
        luts.last().expect("pushed above").1.clone()
    }

    /// A texture holding `data` (`bpp` bytes a texel), for sampling and as a copy target.
    #[allow(clippy::too_many_arguments)]
    fn texture(
        &self,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        dimension: wgpu::TextureDimension,
        depth: u32,
        bpp: u32,
        data: &[u8],
    ) -> wgpu::Texture {
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: depth,
        };
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("layer"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            tex.as_image_copy(),
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpp * w),
                rows_per_image: Some(h),
            },
            size,
        );
        tex
    }

    /// Draws the queued layers onto the canvas, clearing it first when `clear`.
    fn draw(&self, enc: &mut wgpu::CommandEncoder, canvas: Canvas<'_>, queue: &[Draw<'_>], clear: bool) {
        let empty = if canvas.transparent {
            wgpu::Color::TRANSPARENT
        } else {
            wgpu::Color::BLACK
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: canvas.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(empty)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        for (pipelines, group) in queue {
            pass.set_bind_group(0, group, &[]);
            for p in *pipelines {
                pass.set_pipeline(p);
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// Draws particles alone on a transparent canvas (particles.wgsl).
    fn particles(&self, enc: &mut wgpu::CommandEncoder, canvas: Canvas<'_>, p: &crate::particles::Picture) {
        let look = Look::ALL.iter().position(|l| *l == p.look).unwrap_or(0) as f32;
        let numbers = p.dots.iter().flat_map(|d| {
            let ([x, y], [ux, uy], [vx, vy], [r, g, b, a]) = (d.at, d.u, d.v, d.colour);
            [
                x,
                y,
                ux,
                uy,
                vx,
                vy,
                r,
                g,
                b,
                a,
                canvas.w as f32,
                canvas.h as f32,
                look,
                0.0,
            ]
        });
        let bytes: Vec<u8> = numbers.flat_map(f32::to_ne_bytes).collect();
        let sprite = p.sprite.as_ref().map(|f| self.upload(f.width, f.height, &f.rgba));
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles"),
            layout: &self.dots[p.add as usize].get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(sprite.as_ref().unwrap_or(&self.fx.no_image)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: bytes.len().max(4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, &bytes);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particles"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: canvas.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        if !p.dots.is_empty() {
            pass.set_pipeline(&self.dots[p.add as usize]);
            pass.set_bind_group(0, &group, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, 0..p.dots.len() as u32);
        }
    }

    /// A texture for a transparent canvas.
    fn clear_texture(&self, w: u32, h: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nested canvas"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CLEAR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    /// The pictures of a `Source::Moments` put together. They are drawn one after another into the same texture, so
    /// their number does not decide how much memory they need.
    fn over_time(
        &self,
        enc: &mut wgpu::CommandEncoder,
        pictures: &[Option<Layer>],
        how: &crate::Mixing,
        source: &mut dyn FrameSource,
        (w, h): (u32, u32),
    ) -> Result<wgpu::TextureView, String> {
        let textures = [(); 3].map(|()| self.clear_texture(w, h));
        let views = textures.each_ref().map(|t| t.create_view(&Default::default()));
        let canvas = |i: usize| Canvas {
            w,
            h,
            texture: &textures[i],
            view: &views[i],
            transparent: true,
        };
        let (one, second, sum) = (canvas(0), canvas(1), canvas(2));
        let mut errors = Vec::new();
        let n = pictures.len();
        let other = match how {
            crate::Mixing::Even => None,
            crate::Mixing::Guided(l) => Some(&**l),
            crate::Mixing::Alike(_) => pictures[n / 2].as_ref(),
        };
        self.compose(
            enc,
            other.map_or(&[][..], std::slice::from_ref),
            source,
            second,
            &mut errors,
        );
        for (i, l) in pictures.iter().enumerate() {
            let l = l.as_ref().map_or(&[][..], std::slice::from_ref);
            self.compose(enc, l, source, one, &mut errors);
            let bytes: Vec<u8> = crate::moments::pass(how, i, n)
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("moments"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &bytes);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("moments"),
                layout: &self.moments.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(one.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(second.view),
                    },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("moments"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: sum.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: match i {
                            0 => wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            _ => wgpu::LoadOp::Load,
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.moments);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        Ok(self.flatten(enc, sum, None))
    }

    /// Draws `flat` (colours multiplied by alpha) bent by `mesh`.
    fn bend(&self, enc: &mut wgpu::CommandEncoder, canvas: Canvas<'_>, flat: &wgpu::TextureView, mesh: &crate::Mesh) {
        let numbers = mesh
            .triangles()
            .flatten()
            .flat_map(|(at, uv)| [at[0], at[1], uv[0], uv[1]]);
        let bytes: Vec<u8> = numbers.flat_map(f32::to_ne_bytes).collect();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("puppet"),
            layout: &self.puppet.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(flat),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("puppet"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, &bytes);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("puppet"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: canvas.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.puppet);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..(bytes.len() / 16) as u32, 0..1);
    }

    /// Draws what is queued, then returns a copy of the canvas for an adjustment layer to work on.
    fn canvas_copy(
        &self,
        enc: &mut wgpu::CommandEncoder,
        canvas: Canvas<'_>,
        queue: &[Draw<'_>],
        clear: bool,
    ) -> wgpu::TextureView {
        self.draw(enc, canvas, queue, clear);
        if canvas.transparent {
            return self.flatten(enc, canvas, None);
        }
        let size = canvas.texture.size();
        let copy = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas copy"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        enc.copy_texture_to_texture(canvas.texture.as_image_copy(), copy.as_image_copy(), size);
        copy.create_view(&Default::default())
    }

    /// The transparent canvas as an ordinary picture, cut out by a matte's canvas (`None` in the pair: the matte
    /// shows nothing).
    fn flatten(
        &self,
        enc: &mut wgpu::CommandEncoder,
        canvas: Canvas<'_>,
        matte: Option<(Option<&wgpu::TextureView>, MatteMode)>,
    ) -> wgpu::TextureView {
        let mut u = [0.0f32; 24];
        u[11] = match matte {
            None => 0.0,
            Some((_, MatteMode::Alpha)) => 1.0,
            Some((_, MatteMode::AlphaInverted)) => 2.0,
            Some((_, MatteMode::Luma)) => 3.0,
            Some((_, MatteMode::LumaInverted)) => 4.0,
        };
        let (none3, none2) = (&self.fx.no_lut, &self.fx.no_image);
        let matte = matte.and_then(|m| m.0).unwrap_or(none2);
        let views = [canvas.view, none3, none2, matte];
        self.compute(enc, &self.fx.flatten, u, (canvas.w, canvas.h), views)
    }

    /// Draws `layers` on a new transparent canvas and hands it to `then`.
    fn on_transparent<T>(
        &self,
        enc: &mut wgpu::CommandEncoder,
        layers: &[Layer],
        source: &mut dyn FrameSource,
        (w, h): (u32, u32),
        then: impl FnOnce(&Self, &mut wgpu::CommandEncoder, Canvas<'_>, &mut dyn FrameSource) -> Result<T, String>,
    ) -> Result<T, String> {
        let texture = self.clear_texture(w, h);
        let canvas = Canvas {
            w,
            h,
            texture: &texture,
            view: &texture.create_view(&Default::default()),
            transparent: true,
        };
        let mut errors = Vec::new();
        self.compose(enc, layers, source, canvas, &mut errors);
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        then(self, enc, canvas, source)
    }

    /// A layer's picture before its effects, and the picture's size. The GPU version of `crate::decoded`.
    fn input(
        &self,
        enc: &mut wgpu::CommandEncoder,
        layer: &Layer,
        source: &mut dyn FrameSource,
        w: u32,
        h: u32,
    ) -> Result<(wgpu::TextureView, (u32, u32)), String> {
        match &layer.source {
            // Filter plugins need the pixels on the CPU.
            _ if !layer.filters.is_empty() => {}
            // A shader effect covers the whole layer; the colour is the same everywhere.
            Source::Matte(c) => return Ok((self.upload(1, 1, c), decode_box(&layer.xform, w, h))),
            Source::Pattern(look) => {
                let (w, h) = decode_box(&layer.xform, w, h);
                let (none3, none2) = (&self.fx.no_lut, &self.fx.no_image);
                let u = look.uniforms(w, h);
                let view = self.compute(enc, &self.fx.pattern, u, (w, h), [none2, none3, none2, none2]);
                return Ok((view, (w, h)));
            }
            Source::Particles(swarm) => {
                let size = decode_box(&layer.xform, w, h);
                let picture = swarm.picture(source, size.0, size.1)?;
                let view = self.on_transparent(enc, &[], source, size, |g, enc, canvas, _| {
                    g.particles(enc, canvas, &picture);
                    Ok(g.flatten(enc, canvas, None))
                })?;
                return Ok((view, size));
            }
            Source::Nested { layers, width, height } => {
                let size = nested_size(layer, *width, *height, w, h);
                let view =
                    self.on_transparent(enc, layers, source, size, |g, enc, c, _| Ok(g.flatten(enc, c, None)))?;
                return Ok((view, size));
            }
            Source::Moments { pictures, how } => {
                let size = decode_box(&layer.xform, w, h);
                let view = self.over_time(enc, pictures, how, source, size)?;
                return Ok((view, size));
            }
            Source::Puppet { flat, mesh } => {
                let [small, large] = mesh.sizes(&layer.xform, w, h);
                let flat = std::slice::from_ref(&**flat);
                let view = self.on_transparent(enc, flat, source, small, |g, enc, flat, source| {
                    g.on_transparent(enc, &[], source, large, |g, enc, canvas, _| {
                        g.bend(enc, canvas, flat.view, mesh);
                        Ok(g.flatten(enc, canvas, None))
                    })
                })?;
                return Ok((view, large));
            }
            Source::Matted { fill, matte, mode } => {
                let size = decode_box(&layer.xform, w, h);
                let fill = std::slice::from_ref(&**fill);
                let view = self.on_transparent(enc, fill, source, size, |g, enc, fill, source| match matte {
                    None => Ok(g.flatten(enc, fill, Some((None, *mode)))),
                    Some(m) => g.on_transparent(enc, std::slice::from_ref(&**m), source, size, |g, enc, m, _| {
                        Ok(g.flatten(enc, fill, Some((Some(m.view), *mode))))
                    }),
                })?;
                return Ok((view, size));
            }
            _ => {}
        }
        let f = decoded(layer, source, w, h)?;
        Ok((self.upload(f.width, f.height, &f.rgba), (f.width, f.height)))
    }

    /// One compute pass of effects.wgsl over a `w`×`h` picture. `views`: source, LUT, tables, second image.
    fn compute(
        &self,
        enc: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        u: impl AsRef<[f32]>,
        (w, h): (u32, u32),
        [src, lut, tables, second]: [&wgpu::TextureView; 4],
    ) -> wgpu::TextureView {
        let out = self
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("effect"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bytes: Vec<u8> = u.as_ref().iter().flat_map(|v| v.to_ne_bytes()).collect();
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effect"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, &bytes);
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }];
        let views = [src, &out, lut, tables, second];
        entries.extend(views.iter().enumerate().map(|(i, v)| wgpu::BindGroupEntry {
            binding: i as u32 + 1,
            resource: wgpu::BindingResource::TextureView(v),
        }));
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("effect"),
            layout: &self.fx.layout,
            entries: &entries,
        });
        let mut cp = enc.begin_compute_pass(&Default::default());
        cp.set_pipeline(pipeline);
        cp.set_bind_group(0, &group, &[]);
        cp.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        drop(cp);
        out
    }

    /// The picture after the layer's shader effects; one that cannot run is left out and reported.
    fn shaders(
        &self,
        enc: &mut wgpu::CommandEncoder,
        input: wgpu::TextureView,
        (w, h): (u32, u32),
        layer: &Layer,
        errors: &mut Vec<String>,
    ) -> wgpu::TextureView {
        let (none3, none2) = (&self.fx.no_lut, &self.fx.no_image);
        layer
            .shaders
            .iter()
            .fold(input, |view, s| match self.shader_pipeline(s) {
                Ok(p) => self.compute(enc, &p, s.uniforms(w, h), (w, h), [&view, none3, none2, none2]),
                Err(e) => {
                    errors.push(format!("{} is left out: {e}", s.name));
                    view
                }
            })
    }

    /// The compiled pipeline of a shader effect, kept for the next frames.
    fn shader_pipeline(&self, s: &crate::shader::ShaderPass) -> Result<wgpu::ComputePipeline, String> {
        let ids: Vec<&str> = s.params.iter().map(|p| p.0.as_str()).collect();
        let key = format!("{}\n{}", ids.join(" "), s.code);
        let mut made = self.custom.borrow_mut();
        if let Some(p) = made.get(&key) {
            return p.clone();
        }
        let built = crate::shader::checked(&s.code, &ids).and_then(|source| {
            // The check above uses the same compiler, but a driver may still refuse; that must not end the program.
            let scopes =
                [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::Internal].map(|f| self.device.push_error_scope(f));
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("custom"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pipeline = self.fx.pipeline(&self.device, &module, "yr_main");
            let failed = scopes
                .into_iter()
                .rev()
                .filter_map(|scope| pollster::block_on(scope.pop()))
                .last();
            failed.map_or(Ok(pipeline), |e| Err(format!("the graphics driver refused it: {e}")))
        });
        // Editing a shader makes many versions; the old ones are not needed.
        if made.len() >= 64 {
            made.clear();
        }
        made.insert(key, built.clone());
        built
    }

    /// `input` (`fw`×`fh`) after the layer's key, LUT, colour tables, blur and sharpen, run as compute passes
    /// with the same maths as the CPU reference (`crate::effects`).
    fn effects(
        &self,
        enc: &mut wgpu::CommandEncoder,
        input: wgpu::TextureView,
        (fw, fh): (u32, u32),
        layer: &Layer,
        w: u32,
        h: u32,
    ) -> Result<wgpu::TextureView, String> {
        let tables = colour_tables(layer);
        let lut = layer.lut.as_deref().map(crate::lut::load).transpose()?;
        let (blur_px, sharpen_px) = radii((fw, fh), layer, w, h);
        let blur_sigma = (layer.blur > 0.0).then_some(blur_px / 3.0).filter(|s| *s >= 0.3);
        if layer.key.is_none() && lut.is_none() && tables.is_none() && blur_sigma.is_none() && layer.sharpen <= 0.0 {
            return Ok(input);
        }
        let mut pass = |pipeline: &wgpu::ComputePipeline,
                        u: [f32; 24],
                        src: &wgpu::TextureView,
                        lut: &wgpu::TextureView,
                        tables: &wgpu::TextureView,
                        blurred: &wgpu::TextureView| {
            self.compute(enc, pipeline, u, (fw, fh), [src, lut, tables, blurred])
        };
        let (none3, none2) = (&self.fx.no_lut, &self.fx.no_image);
        let mut cur = input;
        if let Some(k) = &layer.key {
            let p = crate::key::params(k);
            let mut u = [0.0f32; 24];
            u[..8].copy_from_slice(&[p.by, p.dir[0], p.dir[1], p.klen, p.t0, p.t1, p.spill, p.dom as f32]);
            cur = pass(&self.fx.colour, u, &cur, none3, none2, none2);
            let px = canvas_height((fw, fh), layer, w, h) / 1080.0;
            let (grow, sigma, show) = crate::key::edge_steps(k, px);
            // What `edge` does, its reach or sigma, and its direction.
            let mut steps = Vec::new();
            for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
                steps.extend((grow != 0).then_some((1.0, grow as f32, dx, dy)));
            }
            for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
                steps.extend(sigma.map(|s| (2.0, s, dx, dy)));
            }
            steps.extend(show.then_some((3.0, 0.0, 0.0, 0.0)));
            for (what, size, dx, dy) in steps {
                let mut u = [0.0f32; 24];
                u[20..].copy_from_slice(&[size, dx, dy, what]);
                cur = pass(&self.fx.edge, u, &cur, none3, none2, none2);
            }
            if show {
                return Ok(cur);
            }
        }
        if lut.is_some() || tables.is_some() {
            let mut u = [0.0f32; 24];
            let lut_view = lut.as_ref().map(|l| {
                let (min, max) = l.domain();
                u[8] = 1.0;
                u[9] = l.size as f32;
                u[12..15].copy_from_slice(&min);
                u[16..19].copy_from_slice(&max);
                self.lut_view(l)
            });
            let table_view = tables.map(|t| {
                u[10] = 1.0;
                let rgba: Vec<u8> = (0..256).flat_map(|v| [t[0][v], t[1][v], t[2][v], 255]).collect();
                self.upload(256, 1, &rgba)
            });
            cur = pass(
                &self.fx.colour,
                u,
                &cur,
                lut_view.as_ref().unwrap_or(none3),
                table_view.as_ref().unwrap_or(none2),
                none2,
            );
        }
        let gaussian = |pass: &mut Pass<'_>, src: &wgpu::TextureView, sigma: f32| {
            let mut u = [0.0f32; 24];
            u[20] = sigma;
            u[21] = 1.0;
            let mid = pass(&self.fx.blur, u, src, none3, none2, none2);
            u[21] = 0.0;
            u[22] = 1.0;
            pass(&self.fx.blur, u, &mid, none3, none2, none2)
        };
        if let Some(sigma) = blur_sigma {
            cur = gaussian(&mut pass, &cur, sigma);
        }
        if layer.sharpen > 0.0 {
            // Same 3 px floor as `blur::unsharp`.
            let blurred = gaussian(&mut pass, &cur, sharpen_px.max(3.0) / 3.0);
            let mut u = [0.0f32; 24];
            u[23] = layer.sharpen;
            cur = pass(&self.fx.sharpen, u, &cur, none3, none2, &blurred);
        }
        Ok(cur)
    }

    /// Same contract as [`crate::render`], or [`crate::render_clear`] when `clear`.
    pub fn render(
        &mut self,
        layers: &[Layer],
        source: &mut dyn FrameSource,
        w: u32,
        h: u32,
        clear: bool,
    ) -> Result<(Vec<u8>, Vec<String>), String> {
        self.target(w, h);
        let t = self.target.as_ref().expect("created");
        let own = clear.then(|| self.clear_texture(w, h));
        let own_view = own.as_ref().map(|t| t.create_view(&Default::default()));
        let canvas = Canvas {
            w,
            h,
            texture: own.as_ref().unwrap_or(&t.texture),
            view: own_view.as_ref().unwrap_or(&t.view),
            transparent: clear,
        };
        let mut errors = Vec::new();
        // One submission a frame: with nested pictures split over several, Vulkan now and then drew one blank.
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.compose(&mut enc, layers, source, canvas, &mut errors);
        self.made.borrow_mut().clear();
        let flat = clear.then(|| self.flatten(&mut enc, canvas, None));
        enc.copy_texture_to_buffer(
            flat.as_ref().map_or(&t.texture, |f| f.texture()).as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &t.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.padded_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([enc.finish()]);

        let slice = t.buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU wait failed: {e}"))?;
        rx.recv()
            .map_err(|_| "GPU readback was dropped".to_string())?
            .map_err(|e| format!("GPU readback failed: {e}"))?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| format!("GPU readback failed: {e}"))?;
            for row in data.chunks_exact(t.padded_row as usize) {
                out.extend_from_slice(&row[..(w * 4) as usize]);
            }
        }
        t.buffer.unmap();
        Ok((out, errors))
    }

    /// Records the drawing of `layers` onto `canvas`.
    fn compose(
        &self,
        enc: &mut wgpu::CommandEncoder,
        layers: &[Layer],
        source: &mut dyn FrameSource,
        canvas: Canvas<'_>,
        errors: &mut Vec<String>,
    ) {
        let (w, h) = (canvas.w, canvas.h);
        let pipes = if canvas.transparent {
            &self.transparent
        } else {
            &self.opaque
        };
        let first = layers.iter().rposition(Layer::is_opaque_full).unwrap_or(0);
        let mut groups: Vec<Draw<'_>> = Vec::new();
        let mut clear = true;
        for layer in &layers[first..] {
            let x = &layer.xform;
            let (view, base) = match &layer.source {
                Source::Matte(c) if layer.shaders.is_empty() => (self.upload(1, 1, c), (w as f32, h as f32)),
                Source::Missing => (self.upload(1, 1, &OFFLINE), (w as f32, h as f32)),
                Source::Adjustment => {
                    let below = self.canvas_copy(enc, canvas, &groups, clear);
                    groups.clear();
                    clear = false;
                    let below = self.shaders(enc, below, (w, h), layer, errors);
                    match self.effects(enc, below, (w, h), layer, w, h) {
                        Ok(view) => (view, (w as f32, h as f32)),
                        Err(e) => {
                            errors.push(e);
                            continue;
                        }
                    }
                }
                Source::Matte(_)
                | Source::Media { .. }
                | Source::MediaBlend { .. }
                | Source::Text { .. }
                | Source::Pattern(_)
                | Source::Particles(_)
                | Source::Nested { .. }
                | Source::Matted { .. }
                | Source::Puppet { .. }
                | Source::Moments { .. } => {
                    let key = still(layer);
                    let known = {
                        let made = self.made.borrow();
                        let same = |m: &&Made| {
                            let grown = x.scale.max(1.0) / m.scale;
                            m.size == (w, h) && (0.9..1.1).contains(&grown) && m.layer == key
                        };
                        made.iter().find(same).map(|m| (m.view.clone(), m.base))
                    };
                    match known.map_or_else(
                        || {
                            let (input, size) = self.input(enc, layer, source, w, h)?;
                            let input = self.shaders(enc, input, size, layer, errors);
                            let view = self.effects(enc, input, size, layer, w, h)?;
                            Ok((view, fit(size.0, size.1, w, h)))
                        },
                        Ok,
                    ) {
                        Ok(v) => {
                            self.made.borrow_mut().push(Made {
                                layer: key,
                                scale: x.scale.max(1.0),
                                size: (w, h),
                                view: v.0.clone(),
                                base: v.1,
                            });
                            v
                        }
                        Err(e) => {
                            errors.push(e);
                            (self.upload(1, 1, &OFFLINE), (w as f32, h as f32))
                        }
                    }
                }
            };
            let (sin, cos) = x.rotation.to_radians().sin_cos();
            let gr = &layer.grade;
            // No wipe: edge mode, coverage (1·(1 + 1) − 0) / 1 clamps to 1 everywhere.
            let ((mode, axis), progress, soft) = layer.wipe.map_or(((0.0, [0.0; 3]), 1.0, 1.0), |wp| {
                (wp.params(w, h), wp.progress, crate::Wipe::SOFT)
            });
            // Per mask: place, kind, outline; the first without a kind ends the list.
            let first = layer.mask.map(|m| (MaskOp::Add, m));
            let masks = first.into_iter().chain(layer.more_masks.iter().copied());
            let mut shapes = Vec::with_capacity(8 + POLY);
            for (op, m) in masks.take(SHAPES) {
                let mut poly = [0.0f32; POLY];
                let (shape, n) = match m.shape {
                    yarumi_timeline::MaskShape::Rectangle => (1.0, 0),
                    yarumi_timeline::MaskShape::Ellipse => (2.0, 0),
                    yarumi_timeline::MaskShape::Freeform(o) => {
                        let outline = o.polygon();
                        for (dst, p) in poly.as_chunks_mut::<2>().0.iter_mut().zip(&outline) {
                            *dst = *p;
                        }
                        (3.0, outline.len())
                    }
                };
                shapes.extend([
                    m.x / 100.0,
                    m.y / 100.0,
                    m.width / 200.0,
                    m.height / 200.0,
                    shape,
                    m.feather / 100.0,
                    if m.invert { 1.0 } else { 0.0 } + 2.0 * op as u8 as f32,
                    n as f32,
                ]);
                shapes.extend(poly);
            }
            shapes.resize(SHAPES * (8 + POLY), 0.0);
            let head: [f32; 16] = [
                w as f32 / 2.0 + x.x * w as f32,
                h as f32 / 2.0 + x.y * h as f32,
                base.0 * x.scale,
                base.1 * x.scale,
                sin,
                cos,
                x.opacity,
                soft,
                gr.brightness,
                gr.contrast,
                gr.saturation,
                mode,
                axis[0],
                axis[1],
                axis[2],
                progress,
            ];
            // Rows of the corner pin, each filled up to a vec4; the first one's end says whether there is one.
            let mut pin: [f32; 12] = layer.pin.map_or([0.0; 12], |m| {
                [m[0], m[1], m[2], 1.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0]
            });
            let mut below = None;
            if crate::blend::needs_below(layer.blend) && !matches!(layer.source, Source::Adjustment) {
                pin[7] = layer.blend as u8 as f32;
                below = Some(self.canvas_copy(enc, canvas, &groups, clear));
                groups.clear();
                clear = false;
            }
            // How it lies in space, then the lights, their number beside the first.
            let mut lit = Vec::with_capacity(16 + 16 * MAX_LIGHTS);
            if let Some(l) = &layer.lit {
                for (v, n) in [(l.corner, l.lights.len()), (l.across, 0), (l.down, 0), (l.normal, 0)] {
                    lit.extend([v[0], v[1], v[2], n as f32]);
                }
                for l in l.lights.iter().take(MAX_LIGHTS) {
                    let (full, none) = l.cone;
                    lit.extend([l.at[0], l.at[1], l.at[2], l.kind as u8 as f32]);
                    lit.extend([l.to[0], l.to[1], l.to[2], l.reach]);
                    lit.extend([l.colour[0], l.colour[1], l.colour[2], 0.0]);
                    lit.extend([full, none, 0.0, 0.0]);
                }
            }
            lit.resize(16 + 16 * MAX_LIGHTS, 0.0);
            let bytes: Vec<u8> = head
                .iter()
                .chain(&pin)
                .chain(&lit)
                .chain(&shapes)
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("layer"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &bytes);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("layer"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(below.as_ref().unwrap_or(&self.fx.no_image)),
                    },
                ],
            });
            let pipelines = match layer.source {
                Source::Adjustment => &pipes.adjustment,
                _ => &pipes.modes[layer.blend as usize],
            };
            groups.push((pipelines, group));
        }

        self.draw(enc, canvas, &groups, clear);
    }
}

impl Fx {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("effects.wgsl"));
        let tex = |binding, dim| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: dim,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effect"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex(1, wgpu::TextureViewDimension::D2),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                tex(3, wgpu::TextureViewDimension::D3),
                tex(4, wgpu::TextureViewDimension::D2),
                tex(5, wgpu::TextureViewDimension::D2),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("effect"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let patterns = device.create_shader_module(wgpu::include_wgsl!("pattern.wgsl"));
        let pipeline = |shader, entry| compute_pipeline(device, &pipeline_layout, shader, entry);
        let blank = |dimension, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("unused"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        Self {
            colour: pipeline(&shader, "colour"),
            blur: pipeline(&shader, "blur"),
            sharpen: pipeline(&shader, "sharpen"),
            edge: pipeline(&shader, "edge"),
            flatten: pipeline(&shader, "flatten"),
            pattern: pipeline(&patterns, "pattern"),
            no_lut: blank(wgpu::TextureDimension::D3, wgpu::TextureFormat::Rgba32Float),
            no_image: blank(wgpu::TextureDimension::D2, FORMAT),
            layout,
            pipeline_layout,
        }
    }

    fn pipeline(&self, device: &wgpu::Device, shader: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
        compute_pipeline(device, &self.pipeline_layout, shader, entry)
    }
}

fn dot_pipeline(device: &wgpu::Device, add: bool) -> wgpu::RenderPipeline {
    use wgpu::BlendFactor as F;
    let shader = device.create_shader_module(wgpu::include_wgsl!("particles.wgsl"));
    let attributes =
        wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4];
    let part = |dst_factor| wgpu::BlendComponent {
        src_factor: F::One,
        dst_factor,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("particles"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 56,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: CLEAR_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: part(if add { F::One } else { F::OneMinusSrcAlpha }),
                    alpha: part(F::OneMinusSrcAlpha),
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// A finished layer picture, before it is placed.
struct Made {
    layer: Layer,
    scale: f32,
    size: (u32, u32),
    view: wgpu::TextureView,
    base: (f32, f32),
}

/// `layer` without what only places it.
fn still(layer: &Layer) -> Layer {
    Layer {
        xform: crate::Xform::IDENTITY,
        pin: None,
        depth: None,
        lit: None,
        wipe: None,
        mask: None,
        more_masks: Vec::new(),
        blend: Default::default(),
        ..layer.clone()
    }
}

fn moments_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("moments.wgsl"));
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("moments"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: CLEAR_FORMAT,
                blend: Some(wgpu::BlendState { color: add, alpha: add }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn puppet_pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("puppet.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("puppet"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: CLEAR_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn compute_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        module: shader,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

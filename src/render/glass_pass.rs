//! The performance panel's glass, drawn on the GPU: the window under and
//! around the card blurred into a small picture, then the card composed from
//! it — refraction at its rim, the design's wash, top light, inset light,
//! sheen and travelling rim.
//!
//! One draw per frame, seven passes, none of them reading the frame back to
//! the CPU: the card is a render target the batch's sprite pipeline samples,
//! so the read-back the CPU composition needed (`PendingTextureReadback`) is
//! gone from this path and the blur can be as wide as the design's.
//!
//! Everything here is presentation: the shaders are `glass_blur.wgsl` (the
//! window averaged down) and `glass_card.wgsl` (the card composed from it),
//! and the constants they work with live in them.

use super::batch::{BatchRenderer, BatchTexture};
use super::gpu;

const BLUR_SRC: &str = include_str!("glass_blur.wgsl");
const CARD_SRC: &str = include_str!("glass_card.wgsl");

/// Window pixels one blurred texel covers.
const DOWNSCALE: u32 = 4;
/// Box passes each way, as the CPU blur ran them: three pairs of horizontal
/// and vertical passes, eleven taps each.
const BOX_PASSES: usize = 3;
/// One uniform per pass: the down pass and each box pass reads its own, so
/// the passes of one frame never share the values another wrote.
const BLUR_PARAMS: usize = 1 + 2 * BOX_PASSES;
/// Floats in one pass's uniform: three `vec4`s of polled numbers and one
/// spare.
const PARAMS_FLOATS: usize = 16;

/// The shaders' sources, for the WebGL2 fallback to translate.
pub fn shader_sources() -> [String; 2] {
    [BLUR_SRC.to_owned(), CARD_SRC.to_owned()]
}

/// The blur's two small targets, alternating, and the bind groups that take
/// each as a source.
struct Blur {
    size: (u32, u32),
    // Kept with their views: a view does not own its texture.
    _textures: (wgpu::Texture, wgpu::Texture),
    a: wgpu::TextureView,
    b: wgpu::TextureView,
    /// `a` into `b`, one per box pair.
    across: [wgpu::BindGroup; BOX_PASSES],
    /// `b` into `a`, one per box pair.
    down: [wgpu::BindGroup; BOX_PASSES],
}

/// The window region as the pass can sample it: the window's own frame is a
/// render target only, so the region is copied onto this texture first, on
/// the GPU and without touching the CPU.
struct Mirror {
    size: (u32, u32),
    texture: wgpu::Texture,
    source: wgpu::BindGroup,
}

/// The card's own picture and the bind group that reads the blur.
struct CardTarget {
    size: (u32, u32),
    /// The picture's texture, kept with its view and for the readback test.
    #[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
    texture: wgpu::Texture,
    batch: BatchTexture,
    source: wgpu::BindGroup,
}

/// The panel's glass pass. One per overlay: every size it draws at is kept
/// until the card changes size again.
pub struct GlassPass {
    format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: [wgpu::Buffer; BLUR_PARAMS],
    card_params: wgpu::Buffer,
    down: wgpu::RenderPipeline,
    box_pass: wgpu::RenderPipeline,
    card: wgpu::RenderPipeline,
    mirror: Option<Mirror>,
    blur: Option<Blur>,
    target: Option<CardTarget>,
}

impl GlassPass {
    /// The pass, drawing into `format` targets.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let bgl = create_bgl(device);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Glass Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let card_params = create_params(device, "Glass Card Params");
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Glass"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let module = |label: &'static str, source: &'static str| {
            gpu::bounded_loop_module(
                device,
                wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                },
            )
        };
        let blur_shader = module("Glass Blur", BLUR_SRC);
        let card_shader = module("Glass Card", CARD_SRC);
        let pipeline = |label: &'static str,
                        module: &wgpu::ShaderModule,
                        entry: &'static str,
                        target: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            format,
            bgl,
            sampler,
            params: std::array::from_fn(|index| {
                create_params(
                    device,
                    if index == 0 {
                        "Glass Down Params"
                    } else {
                        "Glass Box Params"
                    },
                )
            }),
            card_params,
            down: pipeline("Glass Down", &blur_shader, "fs_down", SMALL_FORMAT),
            box_pass: pipeline("Glass Box", &blur_shader, "fs_box", SMALL_FORMAT),
            card: pipeline("Glass Card", &card_shader, "fs_card", format),
            mirror: None,
            blur: None,
            target: None,
        }
    }

    /// Blur the window under and around `card` and compose the card from it,
    /// returning its picture for the batch to draw. `card` is
    /// `[x, y, width, height]` in window pixels, `radius` its corner radius in
    /// window pixels, `scale` window pixels a design pixel covers, `time` the
    /// seconds the card has been shown, and `margin` how far past the card the
    /// window is read.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        batch: &BatchRenderer,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Texture,
        card: [u32; 4],
        radius: f32,
        scale: f32,
        time: f32,
        margin: u32,
    ) -> Option<&BatchTexture> {
        let [x, y, width, height] = card;
        if width == 0 || height == 0 {
            return None;
        }
        let window = (source.width(), source.height());
        let left = x.saturating_sub(margin);
        let top = y.saturating_sub(margin);
        let right = (x + width + margin).min(window.0);
        let bottom = (y + height + margin).min(window.1);
        if right <= left || bottom <= top {
            return None;
        }
        let region = (right - left, bottom - top);
        // The window's frame cannot be sampled, only rendered to: keep a
        // copy of the region the blur reads.
        if self.mirror.as_ref().map(|mirror| mirror.size) != Some(region) {
            let (texture, view) = create_mirror(device, region, source.format());
            let source = create_source_group(
                device,
                &self.bgl,
                &view,
                &self.sampler,
                &self.params[0],
                "Glass Source",
            );
            self.mirror = Some(Mirror {
                size: region,
                texture,
                source,
            });
        }
        {
            let mirror = self.mirror.as_ref()?;
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: source,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: left,
                        y: top,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &mirror.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: region.0,
                    height: region.1,
                    depth_or_array_layers: 1,
                },
            );
        }
        let small = ((region.0 / DOWNSCALE).max(1), (region.1 / DOWNSCALE).max(1));
        if self.blur.as_ref().map(|blur| blur.size) != Some(small) {
            let blur = create_blur(device, &self.bgl, &self.sampler, &self.params, small);
            self.blur = Some(blur);
            // The card reads the blur's first target: a new one needs a new
            // binding, and a new picture.
            self.target = None;
        }

        // The copied region, averaged down into the small picture.
        write_blur_params(
            queue,
            &self.params[0],
            [0.0, 0.0, region.0 as f32, region.1 as f32],
            [region.0 as f32, region.1 as f32],
        );
        {
            let blur = self.blur.as_ref()?;
            let mirror = self.mirror.as_ref()?;
            draw_into(encoder, &blur.a, "Glass Down", |pass| {
                pass.set_pipeline(&self.down);
                pass.set_bind_group(0, &mirror.source, &[]);
                pass.draw(0..3, 0..1);
            });
            // Three box passes each way, alternating between the two targets.
            for index in 0..BOX_PASSES {
                write_box_params(
                    queue,
                    &self.params[1 + index],
                    [small.0 as f32, small.1 as f32],
                    [1.0, 0.0],
                );
                draw_into(encoder, &blur.b, "Glass Box Across", |pass| {
                    pass.set_pipeline(&self.box_pass);
                    pass.set_bind_group(0, &blur.across[index], &[]);
                    pass.draw(0..3, 0..1);
                });
                write_box_params(
                    queue,
                    &self.params[1 + BOX_PASSES + index],
                    [small.0 as f32, small.1 as f32],
                    [0.0, 1.0],
                );
                draw_into(encoder, &blur.a, "Glass Box Down", |pass| {
                    pass.set_pipeline(&self.box_pass);
                    pass.set_bind_group(0, &blur.down[index], &[]);
                    pass.draw(0..3, 0..1);
                });
            }
        }

        // The card: a target the batch's sprites sample.
        if self.target.as_ref().map(|target| target.size) != Some((width, height)) {
            let blur = self.blur.as_ref()?;
            let (texture, batch_texture) =
                batch.create_render_target_texture_owned(device, width, height, self.format);
            let source = create_source_group(
                device,
                &self.bgl,
                &blur.a,
                &self.sampler,
                &self.card_params,
                "Glass Card Source",
            );
            self.target = Some(CardTarget {
                size: (width, height),
                texture,
                batch: batch_texture,
                source,
            });
        }
        let data: [f32; PARAMS_FLOATS] = [
            width as f32,
            height as f32,
            (x - left) as f32,
            (y - top) as f32,
            region.0 as f32,
            region.1 as f32,
            radius.clamp(0.0, width.min(height) as f32 / 2.0),
            scale,
            time,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ];
        queue.write_buffer(&self.card_params, 0, bytemuck::cast_slice(&data));
        let target = self.target.as_ref()?;
        draw_into(encoder, &target.batch.view, "Glass Card", |pass| {
            pass.set_pipeline(&self.card);
            pass.set_bind_group(0, &target.source, &[]);
            pass.draw(0..3, 0..1);
        });
        self.target.as_ref().map(|target| &target.batch)
    }

    /// The card's picture as last drawn, for the batch to sample.
    pub fn picture(&self) -> Option<&BatchTexture> {
        self.target.as_ref().map(|target| &target.batch)
    }

    /// The card's picture's texture, for a test to read back.
    #[cfg(any(test, feature = "test-support"))]
    pub fn picture_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|target| &target.texture)
    }
}

/// The small picture's format: linear light, so the box passes average what
/// the eye sees and the sRGB card target encodes the result.
const SMALL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn create_bgl(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Glass"),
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
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

fn create_params(device: &wgpu::Device, label: &'static str) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (PARAMS_FLOATS * std::mem::size_of::<f32>()) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_small(
    device: &wgpu::Device,
    size: (u32, u32),
    label: &'static str,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SMALL_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// The window region, copied onto a texture the blur can sample, in the
/// window's own format so its sRGB samples decode as the design expects.
fn create_mirror(
    device: &wgpu::Device,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some("Glass Mirror"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn create_blur(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    params: &[wgpu::Buffer; BLUR_PARAMS],
    size: (u32, u32),
) -> Blur {
    let (a_texture, a) = create_small(device, size, "Glass Blur A");
    let (b_texture, b) = create_small(device, size, "Glass Blur B");
    let across = std::array::from_fn(|index| {
        create_source_group(
            device,
            bgl,
            &a,
            sampler,
            &params[1 + index],
            "Glass Blur Across",
        )
    });
    let down = std::array::from_fn(|index| {
        create_source_group(
            device,
            bgl,
            &b,
            sampler,
            &params[1 + BOX_PASSES + index],
            "Glass Blur Down",
        )
    });
    Blur {
        size,
        _textures: (a_texture, b_texture),
        a,
        b,
        across,
        down,
    }
}

fn create_source_group(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    source: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    params: &wgpu::Buffer,
    label: &'static str,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params.as_entire_binding(),
            },
        ],
    })
}

fn write_blur_params(
    queue: &wgpu::Queue,
    buffer: &wgpu::Buffer,
    rect: [f32; 4],
    texture: [f32; 2],
) {
    let data: [f32; PARAMS_FLOATS] = [
        rect[0], rect[1], rect[2], rect[3], // the region read, in window pixels
        texture[0], texture[1], 0.0, 0.0, // that region's texture size
        0.0, 0.0, 0.0, 0.0, // no axis: the down pass
        0.0, 0.0, 0.0, 0.0,
    ];
    queue.write_buffer(buffer, 0, bytemuck::cast_slice(&data));
}

fn write_box_params(queue: &wgpu::Queue, buffer: &wgpu::Buffer, size: [f32; 2], dir: [f32; 2]) {
    let data: [f32; PARAMS_FLOATS] = [
        0.0, 0.0, 0.0, 0.0, size[0], size[1], 0.0, 0.0, dir[0], dir[1], 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0,
    ];
    queue.write_buffer(buffer, 0, bytemuck::cast_slice(&data));
}

fn draw_into(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    label: &'static str,
    draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    draw(&mut pass);
}

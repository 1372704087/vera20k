//! `show_water_depth.fx` water surface, ported to a full-screen pass.
//!
//! The ReShade effect reads engine-specific `WATER`, `WATERDEPTH` and
//! `TOPMASK` semantics that official ReShade does not expose. This port keeps
//! the same shading model — four scrolling wave-normal samples, sun specular,
//! sky reflection, diffuse and shallow/deep water tints — over VERA's own
//! inputs: the water-cell mask (R), its expected native depth (G), the scene
//! depth buffer and the composition colour.
//!
//! The mask's G channel rejects pixels where a unit, bridge or overlay has
//! already written a nearer depth. Outside the tactical viewport the pass
//! returns the source texel, so sidebar/bottom chrome stays native.

const SHADER_SRC: &str = include_str!("water_surface.wgsl");
const WAVE_PNG: &[u8] = include_bytes!("water_assets/normal.png");
const SKY_PNG: &[u8] = include_bytes!("water_assets/sky.png");

/// Uniform block, laid out to match `WaterParams` in the WGSL shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct WaterParams {
    pub viewport: [f32; 4],
    pub magnification: f32,
    /// Animation divisor: the shader advances by `time_ms / speed`.
    pub speed: f32,
    /// Shore-depth blur radius in frame pixels.
    pub sigma: f32,
    pub time_ms: f32,
    /// World row where the native Z buffer's `DEFAULT_Z` meets the view.
    pub view_top_row: f32,
    pub reflection: f32,
    pub diffuse: f32,
    pub specular: f32,
    pub max_land: f32,
    /// WGSL's uniform layout aligns `vec4<f32>` to 16 bytes; three implicit
    /// floats sit between `max_land` and `land_color` there.
    pub _pad: [f32; 3],
    pub land_color: [f32; 4],
    pub deep_color: [f32; 4],
    pub reflection_color: [f32; 4],
}

impl WaterParams {
    pub fn from_rules(
        rules: &crate::rules::post_process::WaterSurfaceRules,
        viewport: [f32; 4],
        time_ms: f32,
    ) -> Self {
        Self {
            viewport,
            magnification: rules.magnification,
            speed: rules.speed,
            sigma: rules.sigma,
            time_ms,
            view_top_row: 0.0,
            reflection: rules.reflection,
            diffuse: rules.diffuse,
            specular: rules.specular,
            max_land: rules.max_land,
            _pad: [0.0; 3],
            land_color: [
                rules.land_color[0],
                rules.land_color[1],
                rules.land_color[2],
                1.0,
            ],
            deep_color: [
                rules.deep_color[0],
                rules.deep_color[1],
                rules.deep_color[2],
                1.0,
            ],
            reflection_color: [
                rules.reflection_color[0],
                rules.reflection_color[1],
                rules.reflection_color[2],
                1.0,
            ],
        }
    }
}

pub struct WaterSurface {
    format: wgpu::TextureFormat,
    bind_group_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    params_buffer: wgpu::Buffer,
    wave_view: wgpu::TextureView,
    sky_view: wgpu::TextureView,
    wave_sampler: wgpu::Sampler,
    sky_sampler: wgpu::Sampler,
}

impl WaterSurface {
    /// Build the pass and decode the two ReShade-side assets. `None` when the
    /// embedded PNGs cannot be decoded (a build/asset error, never map data).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Option<Self> {
        let wave = texture_from_png(device, queue, WAVE_PNG, "Water wave normals")?;
        let sky = texture_from_png(device, queue, SKY_PNG, "Water sky")?;
        let wave_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Water wave sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sky_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Water sky sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Water surface source"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                texture_entry(4),
                texture_entry(5),
                sampler_entry(6),
                sampler_entry(7),
            ],
        });

        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Water surface params"),
            size: std::mem::size_of::<WaterParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Water surface"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SRC.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Water surface"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Water surface"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Some(Self {
            format,
            bind_group_layout,
            pipeline,
            params_buffer,
            wave_view: wave,
            sky_view: sky,
            wave_sampler,
            sky_sampler,
        })
    }

    /// Run the pass from `source` into `destination`. Both are frame-sized;
    /// the caller picks an intermediate when the source is the destination.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        mask: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        destination: &wgpu::TextureView,
        params: &WaterParams,
    ) {
        queue.write_buffer(&self.params_buffer, 0, bytemuck::bytes_of(params));
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Water surface source"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(mask),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.wave_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.sky_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.wave_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&self.sky_sampler),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Water surface"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: destination,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn texture_from_png(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bytes: &[u8],
    label: &str,
) -> Option<wgpu::TextureView> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return None;
    }
    // WebGPU texture uploads need a 256-byte row pitch. 512-wide rows already
    // fit; the 2000-wide sky sheet needs padding.
    let unpadded = width * 4;
    let padded = unpadded.div_ceil(256) * 256;
    let mut upload = vec![0u8; padded as usize * height as usize];
    for row in 0..height as usize {
        let source = &image.as_raw()[row * unpadded as usize..(row + 1) * unpadded as usize];
        upload[row * padded as usize..row * padded as usize + unpadded as usize]
            .copy_from_slice(source);
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &upload,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    Some(texture.create_view(&wgpu::TextureViewDescriptor::default()))
}

#[cfg(all(test, tests_render_s_z))]
mod tests {
    use super::{SHADER_SRC, WaterParams};

    #[test]
    fn water_shader_parses_and_validates() {
        assert_eq!(std::mem::size_of::<WaterParams>(), 112, "WGSL uniform size");
        let module = wgpu::naga::front::wgsl::parse_str(SHADER_SRC).expect("water shader parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("water shader validates");
    }
}

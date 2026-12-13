//! ReShade-style screen-space water over the composed frame and scene depth.
//!
//! A ReShade effect only receives the back buffer, a depth buffer and its own
//! assets. It does not receive engine `WATER`/`WATERDEPTH`/`TOPMASK` textures.
//! This pass follows the same contract: water is found from the frame's own
//! blue-grey cue, objects in front of it are rejected by the depth buffer,
//! and the surface is shaded with depth-aware refraction, a sky reflection
//! and a low sun sheen.
//!
//! Outside the tactical viewport the pass returns the source texel, so
//! sidebar/bottom chrome stays native.

use std::borrow::Cow;
use std::io::Cursor;
use std::path::{Component, Path};

use crate::rules::post_process::WaterSurfaceRules;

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
    /// Shore-colour sampling radius in frame pixels.
    pub sigma: f32,
    pub time_ms: f32,
    /// Sky-reflection strength.
    pub reflection: f32,
    /// Deep-water tint strength.
    pub diffuse: f32,
    /// Sun-sheen strength.
    pub specular: f32,
    pub max_land: f32,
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
            reflection: rules.reflection,
            diffuse: rules.diffuse,
            specular: rules.specular,
            max_land: rules.max_land,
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
    wave_sampler: wgpu::Sampler,
    sky_view: wgpu::TextureView,
    sky_sampler: wgpu::Sampler,
}

impl WaterSurface {
    /// Build the pass and decode the configured textures. Empty names use the
    /// embedded PNGs; a missing or unreadable file falls back to them. `None`
    /// only when even an embedded PNG cannot be decoded (a build/asset error,
    /// never map data).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        texture_dir: Option<&Path>,
        rules: &WaterSurfaceRules,
    ) -> Option<Self> {
        let wave_bytes = texture_bytes(texture_dir, &rules.normal_texture, WAVE_PNG, "wave normal");
        let sky_bytes = texture_bytes(texture_dir, &rules.sky_texture, SKY_PNG, "sky reflection");
        let wave =
            texture_from_image_bytes(device, queue, wave_bytes.as_ref(), "Water wave normals")
                .or_else(|| {
                    log::warn!("water wave normal texture is unusable; using the embedded texture");
                    texture_from_image_bytes(device, queue, WAVE_PNG, "Water wave normals")
                })?;
        let sky =
            texture_from_image_bytes(device, queue, sky_bytes.as_ref(), "Water sky reflection")
                .or_else(|| {
                    log::warn!("water sky texture is unusable; using the embedded texture");
                    texture_from_image_bytes(device, queue, SKY_PNG, "Water sky reflection")
                })?;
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                texture_entry(3),
                sampler_entry(4),
                texture_entry(5),
                sampler_entry(6),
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
            wave_sampler,
            sky_view: sky,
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
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.wave_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.wave_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.sky_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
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

fn texture_bytes(
    texture_dir: Option<&Path>,
    name: &str,
    embedded: &'static [u8],
    label: &str,
) -> Cow<'static, [u8]> {
    let name = name.trim();
    if name.is_empty() {
        return Cow::Borrowed(embedded);
    }
    let path = Path::new(name);
    if path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        log::warn!(
            "[PostProcess] water {label} texture {name} must be a relative path in the game folder"
        );
        return Cow::Borrowed(embedded);
    }
    let Some(directory) = texture_dir else {
        log::warn!("[PostProcess] water {label} texture {name} needs the game folder");
        return Cow::Borrowed(embedded);
    };
    let path = directory.join(path);
    match std::fs::read(&path) {
        Ok(bytes) => Cow::Owned(bytes),
        Err(error) => {
            log::warn!(
                "[PostProcess] cannot read water {label} texture {}: {error}; using the embedded texture",
                path.display()
            );
            Cow::Borrowed(embedded)
        }
    }
}

fn texture_from_image_bytes(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bytes: &[u8],
    label: &str,
) -> Option<wgpu::TextureView> {
    const MAX_TEXTURE_EDGE: u32 = 4096;
    let dimensions = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if dimensions.0 == 0
        || dimensions.1 == 0
        || dimensions.0 > MAX_TEXTURE_EDGE
        || dimensions.1 > MAX_TEXTURE_EDGE
    {
        log::warn!(
            "{label} is {}x{}, outside the supported 1..={MAX_TEXTURE_EDGE} edge",
            dimensions.0,
            dimensions.1
        );
        return None;
    }
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = (image.width(), image.height());
    // WebGPU texture uploads need a 256-byte row pitch. A 512-wide RGBA
    // normal map has 2048 bytes per row, which is already a multiple of 256.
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
    use super::{SHADER_SRC, SKY_PNG, WAVE_PNG, WaterParams, texture_bytes};

    #[test]
    fn an_authored_water_texture_overrides_the_embedded_one() {
        let directory =
            std::env::temp_dir().join(format!("vera-water-textures-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp water texture folder");
        let custom = directory.join("custom.png");
        std::fs::write(&custom, b"authored bytes").expect("write custom water texture");

        assert_eq!(
            texture_bytes(Some(&directory), "custom.png", WAVE_PNG, "wave normal").as_ref(),
            b"authored bytes"
        );
        assert_eq!(
            texture_bytes(Some(&directory), "missing.png", WAVE_PNG, "wave normal").as_ref(),
            WAVE_PNG,
            "a missing file keeps the embedded texture"
        );
        assert_eq!(
            texture_bytes(Some(&directory), "../escape.png", WAVE_PNG, "wave normal").as_ref(),
            WAVE_PNG,
            "a parent-directory path is refused"
        );
        assert_eq!(
            texture_bytes(None, "custom.png", WAVE_PNG, "wave normal").as_ref(),
            WAVE_PNG,
            "without a game folder the embedded texture is used"
        );

        std::fs::remove_dir_all(&directory).expect("remove temp water texture folder");
    }

    #[test]
    fn embedded_water_textures_decode() {
        let wave = image::load_from_memory(WAVE_PNG)
            .expect("wave normal texture decodes")
            .to_rgba8();
        assert_eq!(wave.dimensions(), (512, 512));
        let sky = image::load_from_memory(SKY_PNG)
            .expect("sky reflection texture decodes")
            .to_rgba8();
        assert_eq!(sky.dimensions(), (2000, 1333));
    }

    #[test]
    fn water_shader_parses_and_validates() {
        assert_eq!(std::mem::size_of::<WaterParams>(), 96, "WGSL uniform size");
        let module = wgpu::naga::front::wgsl::parse_str(SHADER_SRC).expect("water shader parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("water shader validates");
    }
}

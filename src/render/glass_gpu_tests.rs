//! The performance panel's glass (`GlassPass`), rendered on a real device and
//! read back: the card's corners cut, its ground lit, its rim brighter than
//! the ground it surrounds, and the battlefield under it showing through.

use super::batch::BatchRenderer;
use super::frame_readback::PendingTextureReadback;
use super::glass_pass::{self, GlassPass};
use super::gpu::block_on;
use std::time::Duration;

#[test]
fn the_glass_shaders_parse() {
    for source in glass_pass::shader_sources() {
        if let Err(error) = naga::front::wgsl::parse_str(&source) {
            panic!("{}", error.emit_to_string(&source));
        }
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const WINDOW: (u32, u32) = (96, 72);
const CARD: [u32; 4] = [0, 0, 48, 24];
const RADIUS: f32 = 6.0;
const MARGIN: u32 = 12;

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    batch: BatchRenderer,
}

impl Gpu {
    fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .expect("this test requires a wgpu adapter");
        let (device, queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let batch = BatchRenderer::new_with_device(&device, &queue, FORMAT);
        Self {
            device,
            queue,
            batch,
        }
    }

    /// A window of `colour` over all of its pixels, in sRGB.
    fn field(&self, colour: [u8; 3]) -> wgpu::Texture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: Some("Glass Test Field"),
            size: wgpu::Extent3d {
                width: WINDOW.0,
                height: WINDOW.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let pixels: Vec<[u8; 4]> = (0..WINDOW.0 * WINDOW.1)
            // The window's BGRA8 memory order for a `colour` pixel.
            .map(|_| [colour[2], colour[1], colour[0], 255])
            .collect();
        self.queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WINDOW.0 * 4),
                rows_per_image: Some(WINDOW.1),
            },
            wgpu::Extent3d {
                width: WINDOW.0,
                height: WINDOW.1,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    /// The card drawn over `field`, its pixels as the batch would sample them.
    fn card(&self, field: &wgpu::Texture, time: f32) -> Vec<[u8; 4]> {
        let mut pass = GlassPass::new(&self.device, FORMAT);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        pass.draw(
            &self.device,
            &self.queue,
            &self.batch,
            &mut encoder,
            field,
            CARD,
            RADIUS,
            1.0,
            time,
            MARGIN,
        )
        .expect("the glass draws a card this size");
        let texture = pass.picture_texture().expect("the card has a picture");
        let readback = PendingTextureReadback::encode(
            &self.device,
            &mut encoder,
            texture,
            FORMAT,
            CARD[2],
            CARD[3],
        )
        .unwrap();
        let submission = self.queue.submit([encoder.finish()]);
        let bytes = readback
            .finish(&self.device, submission, Duration::from_secs(20))
            .unwrap();
        // The readback is BGRA; the card's test reads RGBA.
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
            .collect()
    }
}

fn at(pixels: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
    pixels[(y * CARD[2] + x) as usize]
}

fn luma(pixel: [u8; 4]) -> f32 {
    0.2126 * pixel[0] as f32 + 0.7152 * pixel[1] as f32 + 0.0722 * pixel[2] as f32
}

#[test]
fn the_card_cuts_its_corners_and_lights_its_rim() {
    let gpu = Gpu::new();
    let field = gpu.field([0, 0, 0]);
    let pixels = gpu.card(&field, 1.5);
    // Outside the rounded corner: nothing to blend.
    for corner in [[0, 0], [CARD[2] - 1, 0], [0, CARD[3] - 1]] {
        assert!(
            at(&pixels, corner[0], corner[1])[3] < 8,
            "the corner {corner:?} is cut away"
        );
    }
    // The window's body is opaque and lit: an empty card is still a colour
    // field and not the native theme's near-black.
    let centre = at(&pixels, CARD[2] / 2, CARD[3] / 2);
    assert!(centre[3] > 240, "the card's body is solid");
    assert!(
        luma(centre) > 20.0,
        "the card's own light carries it where the battlefield is dark"
    );
    // Its rim is the brightest part of its edge, brighter than the ground
    // just inside it.
    let rim = luma(at(&pixels, CARD[2] / 2, 1));
    let inside = luma(at(&pixels, CARD[2] / 2, 8));
    assert!(
        rim > inside,
        "the rim {rim} outshines the ground under it {inside}"
    );
}

#[test]
fn the_card_shows_the_battlefield_it_is_glass_over() {
    let gpu = Gpu::new();
    let red = gpu.card(&gpu.field([180, 20, 20]), 1.5);
    let blue = gpu.card(&gpu.field([20, 20, 180]), 1.5);
    let mean = |pixels: &[[u8; 4]], channel: usize| {
        pixels
            .iter()
            .map(|pixel| pixel[channel] as f32)
            .sum::<f32>()
            / pixels.len() as f32
    };
    let red_red = mean(&red, 0);
    let blue_red = mean(&blue, 0);
    let means = |pixels: &[[u8; 4]]| {
        [
            mean(pixels, 0),
            mean(pixels, 1),
            mean(pixels, 2),
            mean(pixels, 3),
        ]
    };
    assert!(
        red_red > blue_red,
        "a red battlefield reddens the card: over red {red_red} (means {:?}, centre {:?}), \
         over blue {blue_red} (means {:?}, centre {:?})",
        means(&red),
        at(&red, CARD[2] / 2, CARD[3] / 2),
        means(&blue),
        at(&blue, CARD[2] / 2, CARD[3] / 2),
    );
    assert!(
        !red.is_empty() && !blue.is_empty() && red.len() == blue.len(),
        "both cards drew the same picture size"
    );
}

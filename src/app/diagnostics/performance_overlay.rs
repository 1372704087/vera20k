//! Final-window Performance Stats panel, hidden at every launch until
//! Ctrl+Alt+F or the Options page's Performance Stats box shows it.
//!
//! The panel is one compact card at the top left of the battlefield at the
//! match zoom, or of the window elsewhere, in one of two themes. The glass
//! theme draws the card as a picture of its own: the battlefield under it,
//! read back and blurred, under a blue-violet wash, a rounded rim with a
//! travelling light and a breathing top glow ([`glass`]). The native theme
//! draws the same card as plain rectangles and hairlines, at no cost beyond
//! its quads. Ctrl+Alt+F steps the panel through its compact row, its full
//! rows and hidden; Ctrl+Alt+P switches the theme.
//!
//! Its rows are in [`panel`]: rates and units, the engine areas that took the
//! most of the last second, the load on each core and the GPU's share of each
//! frame ([`crate::render::gpu_timer`], which times the GPU only while the
//! panel shows). The rows are localized text ([`crate::i18n`]), so they draw
//! with the process font, which draws GAME.FNT's style without GAME.FNT until
//! it loads ([`BitFont::without_fnt`]). While it shows, the match's message
//! list starts below it. The panel is independent of tactical cameras,
//! optional dev overlays, and shell/offscreen composition. It is a
//! [`vera20k_gui::Gui`] tree ([`view`]).

mod glass;
mod panel;
mod view;

use crate::util::time::{Duration, Instant};
use std::cell::RefCell;

use crate::render::batch::{BatchRenderer, BatchTexture, CameraUniform, InstanceBufferPool};
use crate::render::bit_font::BitFont;
use crate::render::frame_readback::{AsyncTextureReadback, PendingTextureReadback};
use crate::render::gpu::GpuContext;
use crate::render::hud_paint::Material;

use super::state::FrameTimer;
pub use panel::MatchSample;
use panel::{DOT, NATIVE, Palette, Part, PanelStats};
use view::PanelView;

/// The gap between the panel and the battlefield's or window's top and left
/// edges, and below it to the match's messages, in font pixels.
pub const EDGE: f32 = 2.0;
/// The card's inset from its text, in font pixels.
const PAD_X: f32 = 6.0;
const PAD_Y: f32 = 4.0;
/// The card's corner radius, in font pixels, for the full rows and for the
/// compact row alone.
const RADIUS: f32 = 10.0;
const RADIUS_COMPACT: f32 = 9.0;
/// The native card's colours: a near-black ground, a lighter rim and the
/// hairlines between its sections.
const NATIVE_RIM: [u8; 4] = [84, 90, 104, 255];
const NATIVE_GROUND: [u8; 4] = [16, 18, 24, 236];
const NATIVE_RULE: [u8; 4] = [58, 62, 72, 255];
/// The glass card's hairlines between sections, over its own picture.
const GLASS_RULE: [u8; 4] = [255, 255, 255, 30];
/// A core bar, in font pixels: its width, the gap to the next, its height and
/// its drop below the row's text top.
const BAR_WIDTH: f32 = 6.0;
const BAR_GAP: f32 = 2.0;
const BAR_HEIGHT: f32 = 12.0;
const BAR_DROP: f32 = 2.0;
/// How long a bar takes to settle on a new load, in seconds: the share of
/// the way it covers in that time.
const BAR_SETTLE: f32 = 0.12;
/// How long an overloaded bar takes to breathe once, in seconds.
const BREATH_PERIOD: f32 = 0.9;
const ELLIPSIS: &str = "...";
const POOL_KEY: &str = "window_fps";

/// What Ctrl+Alt+F steps through: the compact row, the full rows, hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    Hidden,
    Compact,
    Full,
}

impl PanelMode {
    /// The next step of the key.
    fn next(self) -> Self {
        match self {
            Self::Hidden => Self::Compact,
            Self::Compact => Self::Full,
            Self::Full => Self::Hidden,
        }
    }
}

/// The card's theme: the blurred glass ground or the plain rectangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTheme {
    Glass,
    Native,
}

impl PanelTheme {
    /// The other theme.
    fn other(self) -> Self {
        match self {
            Self::Glass => Self::Native,
            Self::Native => Self::Glass,
        }
    }
}

pub struct PerformanceOverlay {
    mode: PanelMode,
    theme: PanelTheme,
    /// The frame owner keeps the GPU timer running while it probes the first
    /// match frames of a GPU that draws from the system's memory
    /// (`presentation::render::FramePassLog`), panel or no panel.
    startup_probe: bool,
    /// Whether the panel also draws its Threads and Ticks rows.
    thread_rows: bool,
    /// One white texel, tinted into the native card and the core bars.
    white: BatchTexture,
    camera_buffer: wgpu::Buffer,
    camera_group: wgpu::BindGroup,
    /// Stepped through `&self` because the frame's last pass, the loading
    /// draws and the startup splash lend it beside the other renderer parts
    /// they read (`&PerformanceOverlay`). Main thread only.
    frame: RefCell<OverlayFrame>,
}

struct OverlayFrame {
    timer: FrameTimer,
    pool: InstanceBufferPool,
    view: PanelView,
    size: [u32; 2],
    /// The panel's depth attachment, made when it first shows (`draw`).
    depth: Option<wgpu::TextureView>,
    logged_first_frame: bool,
    simulation_rate: SimulationRate,
    stats: PanelStats,
    /// In a match, how far down the battlefield the panel reaches: see
    /// [`PerformanceOverlay::message_top`]. 0 elsewhere.
    message_top: i32,
    glass: GlassCard,
    /// The bars' loads as last drawn, eased toward the fresh ones.
    eased: Vec<Vec<f32>>,
    /// When the card was last drawn, for the easing's step.
    drawn_at: Option<Instant>,
}

/// The glass theme's ground: its picture, and the battlefield read back
/// under it.
#[derive(Default)]
struct GlassCard {
    texture: Option<GlassTexture>,
    /// The last battlefield under the card, BGRA, with its size.
    backdrop: Option<(Vec<u8>, (u32, u32))>,
    /// This frame's copy of the window under the card, encoded into the
    /// frame's own submission; its map starts once that submission lands.
    encoded: Option<PendingTextureReadback>,
    /// The copy of an earlier frame still mapping.
    pending: Option<AsyncTextureReadback>,
    /// The picture's pixels as last composed.
    pixels: Vec<u8>,
    /// When the card last appeared, which moves the rim's light and the top
    /// glow.
    shown_at: Option<Instant>,
}

struct GlassTexture {
    texture: wgpu::Texture,
    batch: BatchTexture,
    size: (u32, u32),
}

/// The Logic frames per second on the panel's Sim row, counted over
/// half-second windows of presented frames, so draws between two game frames
/// do not count.
#[derive(Default)]
struct SimulationRate {
    /// `None` outside a match, which hides the row.
    tps: Option<f32>,
    last_frame: Option<u32>,
    window_start_ms: u32,
    window_frames: u32,
}

impl SimulationRate {
    fn observe(&mut self, frame: u32, now_ms: u32, held: bool) {
        let mut tps = self.tps.unwrap_or(0.0);
        if self.last_frame != Some(frame) {
            match self.last_frame.map(|last| frame.wrapping_sub(last)) {
                Some(delta) if delta <= 300 => {
                    self.window_frames = self.window_frames.saturating_add(delta);
                }
                // A new match, or a jump no window could have held.
                _ => {
                    self.window_start_ms = now_ms;
                    self.window_frames = 0;
                    tps = 0.0;
                }
            }
            self.last_frame = Some(frame);
        }
        let elapsed = now_ms.wrapping_sub(self.window_start_ms);
        if held {
            self.window_start_ms = now_ms;
            self.window_frames = 0;
            tps = 0.0;
        } else if elapsed >= 500 {
            tps = self.window_frames as f32 * 1000.0 / elapsed as f32;
            self.window_start_ms = now_ms;
            self.window_frames = 0;
        }
        self.tps = Some(tps);
    }
}

/// Where the panel draws, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelPlacement {
    /// The left edge of the panel's card.
    pub left: f32,
    /// The top edge of the panel's card.
    pub top: f32,
    /// Window pixels per font pixel: the match zoom, as the game's messages.
    pub scale: f32,
    /// The widest the card may draw; a longer row loses its end.
    pub max_width: f32,
}

impl PanelPlacement {
    /// `EDGE` in from the top left of an area `width` wide at (`left`,
    /// `top`), at `scale` window pixels per font pixel.
    pub fn top_left(left: f32, top: f32, width: f32, scale: f32) -> Self {
        Self {
            left: left + EDGE * scale,
            top: top + EDGE * scale,
            scale,
            max_width: (width - 2.0 * (EDGE + 1.0) * scale).max(0.0),
        }
    }

    /// The battlefield's top rows, in frame pixels, that a match panel ending
    /// at window y `bottom` takes, with an `EDGE` gap below it. A frame pixel
    /// is one font pixel at the match zoom.
    fn battlefield_rows(self, bottom: f32) -> i32 {
        ((bottom - self.top) / self.scale + 2.0 * EDGE).ceil() as i32
    }
}

/// A match the panel reads its unit count, Most CPU areas and tick counts
/// from.
pub struct MatchPanel {
    pub placement: PanelPlacement,
    pub sample: Option<MatchSample>,
}

impl PerformanceOverlay {
    pub fn new(gpu: &GpuContext, batch: &BatchRenderer) -> Self {
        let (camera_buffer, camera_group) = batch.create_ui_camera(gpu.device());
        Self {
            mode: PanelMode::Hidden,
            theme: PanelTheme::Glass,
            startup_probe: false,
            thread_rows: false,
            white: batch.create_texture(gpu, &[255; 4], 1, 1),
            camera_buffer,
            camera_group,
            frame: RefCell::new(OverlayFrame {
                timer: FrameTimer::new(),
                pool: InstanceBufferPool::new(),
                view: PanelView::new(),
                size: [gpu.config().width, gpu.config().height],
                depth: None,
                logged_first_frame: false,
                simulation_rate: SimulationRate::default(),
                stats: PanelStats::default(),
                message_top: 0,
                glass: GlassCard::default(),
                eased: Vec::new(),
                drawn_at: None,
            }),
        }
    }

    /// Count a presented frame's Logic frames. `held` zeroes the rate.
    pub fn observe_simulation_frame(&self, binary_frame: u32, now_ms: u32, held: bool) {
        self.frame
            .borrow_mut()
            .simulation_rate
            .observe(binary_frame, now_ms, held);
    }

    /// Forget the rate: a match ended or a new one is loading.
    pub fn clear_simulation_rate(&self) {
        self.frame.borrow_mut().simulation_rate = SimulationRate::default();
    }

    /// One finished in-game render's phase spans, for the Most CPU row.
    pub fn record_render_phases(&self, phases: crate::app::diagnostics::state::RenderPhases) {
        if self.is_visible() {
            self.frame.borrow_mut().stats.record_render(phases);
        }
    }

    /// Keep the GPU timer running for the frame owner's startup probe.
    pub fn set_startup_probe(&mut self, on: bool) {
        self.startup_probe = on;
    }

    pub fn is_visible(&self) -> bool {
        self.mode != PanelMode::Hidden
    }

    pub fn mode(&self) -> PanelMode {
        self.mode
    }

    pub fn theme(&self) -> PanelTheme {
        self.theme
    }

    /// Whether the shown panel has new figures for the next draw.
    pub fn readings_due(&self, now: Instant) -> bool {
        self.is_visible() && self.frame.borrow_mut().stats.due(now)
    }

    /// The Options page's Performance Stats box: the full rows or nothing.
    pub fn set_visible(&mut self, visible: bool) {
        self.mode = if visible {
            PanelMode::Full
        } else {
            PanelMode::Hidden
        };
    }

    /// Ctrl+Alt+F: step from hidden to the compact row, from there to the
    /// full rows, and from there to hidden again.
    pub fn cycle(&mut self) -> PanelMode {
        self.mode = self.mode.next();
        self.mode
    }

    /// Ctrl+Alt+P: switch between the glass and the native theme.
    pub fn toggle_theme(&mut self) -> PanelTheme {
        self.theme = self.theme.other();
        self.theme
    }

    /// Ctrl+Alt+G: show or hide the panel's Threads and Ticks rows; returns
    /// whether they are now shown. They draw with the panel, and like it
    /// start hidden at every launch.
    pub fn toggle_thread_rows(&mut self) -> bool {
        self.thread_rows = !self.thread_rows;
        self.thread_rows
    }

    /// Where the match's message list starts, in frame pixels from the
    /// battlefield's top: below the shown panel, from its last drawn frame,
    /// and 0 while it is hidden.
    pub fn message_top(&self) -> i32 {
        if !self.is_visible() {
            return 0;
        }
        self.frame.borrow_mut().message_top
    }

    /// Whether [`encode_at`](Self::encode_at) at `now` will close the current
    /// sampling window and consume a [`MatchSample`]. Callers can skip
    /// collecting per-match counters and CPU time when this returns `false`.
    pub fn sample_due(&self, now: Instant) -> bool {
        self.is_visible() && self.frame.borrow().stats.due(now)
    }

    /// Call exactly once after all content has reached the acquired window
    /// surface, including synchronous loading repaints, before submission.
    /// `font` is the process font; `in_match` places the panel over a
    /// match's battlefield; `simulation_cpu` is the simulation thread's CPU
    /// time as its host last heard it (`SimHost::simulation_thread_cpu`),
    /// zero before the host exists. The dedicated camera avoids rewriting
    /// uniforms used by earlier passes.
    pub fn encode(
        &self,
        gpu: &GpuContext,
        batch: &BatchRenderer,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::Texture,
        font: &BitFont,
        in_match: Option<MatchPanel>,
        simulation_cpu: Duration,
    ) {
        self.encode_at(
            gpu,
            batch,
            encoder,
            destination,
            font,
            in_match,
            simulation_cpu,
            Instant::now(),
        );
    }

    /// Like [`encode`](Self::encode), using a caller-captured `now` paired with
    /// [`sample_due`](Self::sample_due) so window closure and sample collection
    /// share the exact same timestamp.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_at(
        &self,
        gpu: &GpuContext,
        batch: &BatchRenderer,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::Texture,
        font: &BitFont,
        in_match: Option<MatchPanel>,
        simulation_cpu: Duration,
        now: Instant,
    ) {
        let mut frame = self.frame.borrow_mut();
        // Keep measuring while hidden, so the first shown frame has a rate.
        frame.timer.sample(now);
        gpu.timer()
            .set_active(self.is_visible() || self.startup_probe || cfg!(feature = "perf"));
        if !self.is_visible() {
            frame.stats = PanelStats::default();
            frame.message_top = 0;
            frame.glass = GlassCard::default();
            frame.eased.clear();
            frame.drawn_at = None;
            return;
        }
        let size = [destination.width(), destination.height()];
        let over_battlefield = in_match.is_some();
        let (placement, sample) = match in_match {
            Some(panel) => (panel.placement, panel.sample),
            // Loading and menu screens: the window's own pixels, at the same
            // shell scale a match's battlefield uses, moved off the screen's
            // rounded corner and cutout.
            None => {
                #[cfg(target_os = "android")]
                let (dx, dy) = {
                    let insets = crate::util::display_insets::get();
                    (insets.left as f32, insets.top as f32)
                };
                #[cfg(not(target_os = "android"))]
                let (dx, dy) = (0.0, 0.0);
                let scale =
                    crate::ui::shell::geom::shell_scale_for_window(size[0] as i32, size[1] as i32)
                        .factor();
                (
                    PanelPlacement::top_left(dx, dy, size[0] as f32, scale),
                    None,
                )
            }
        };
        if frame.stats.due(now) {
            let frame_ms = frame.timer.frame_ms_mean();
            let tps = frame.simulation_rate.tps;
            let gpu_ms = gpu.timer().take_frame_ms();
            frame
                .stats
                .close_window(now, frame_ms, tps, sample, simulation_cpu, gpu_ms);
        }
        let palette = self.palette();
        let compact = self.mode == PanelMode::Compact;
        let frame = &mut *frame;
        let mut rows = panel::rows(&frame.stats.shown, self.thread_rows, &palette, compact);
        let seconds = frame
            .drawn_at
            .map_or(0.0, |before| now.duration_since(before).as_secs_f32());
        frame.drawn_at = Some(now);
        ease_bars(&mut rows, &mut frame.eased, seconds);
        let shown_at = *frame.glass.shown_at.get_or_insert(now);
        let time = now.duration_since(shown_at).as_secs_f32();
        let breath = 0.5 + 0.5 * (time * std::f32::consts::TAU / BREATH_PERIOD).sin();
        let style = CardStyle {
            theme: self.theme,
            radius: self.radius() * placement.scale,
            breath,
        };
        let card = layout_rows(font, &mut rows, placement, &mut frame.view, style);
        if style.theme == PanelTheme::Glass {
            frame.glass.paint(
                gpu,
                batch,
                encoder,
                destination,
                card,
                style.radius,
                placement.scale,
                time,
            );
            frame.view.ground([card[0] as f32, card[1] as f32], [
                card[2] as f32,
                card[3] as f32,
            ]);
        }
        frame.message_top = if over_battlefield {
            placement.battlefield_rows(card[1] as f32 + card[3] as f32)
        } else {
            0
        };
        frame.view.paint(font);
        if !frame.logged_first_frame {
            log::info!(
                "Performance panel: final window surface {}x{}, {} quads",
                size[0],
                size[1],
                frame.view.painted().instances().len()
            );
            frame.logged_first_frame = true;
        }
        self.draw(gpu, batch, encoder, destination, frame, font);
    }

    fn palette(&self) -> Palette {
        match self.theme {
            PanelTheme::Glass => panel::GLASS,
            PanelTheme::Native => NATIVE,
        }
    }

    /// The card's corner radius in font pixels: the compact row's card is
    /// shorter, so its corners are cut a little tighter.
    fn radius(&self) -> f32 {
        match self.mode {
            PanelMode::Compact => RADIUS_COMPACT,
            _ => RADIUS,
        }
    }

    /// Upload the painted panel and draw its runs in order over the window
    /// surface.
    fn draw(
        &self,
        gpu: &GpuContext,
        batch: &BatchRenderer,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::Texture,
        frame: &mut OverlayFrame,
        font: &BitFont,
    ) {
        let size = [destination.width(), destination.height()];
        if frame.size != size {
            frame.depth = None;
            frame.size = size;
        }
        // The passthrough pipeline carries a depth state, so its pass needs
        // the attachment; a panel nobody shows holds none.
        let depth = frame
            .depth
            .get_or_insert_with(|| gpu.create_depth_texture());
        let camera = CameraUniform {
            screen_size: [size[0] as f32, size[1] as f32],
            camera_pos: [0.0; 2],
            zoom: 1.0,
            world_origin_y: 0.0,
            world_height: 1.0,
            _pad: 0.0,
            native_z_origin_y: 0.0,
            native_z_pan: 0.0,
        };
        gpu.queue()
            .write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera));
        frame
            .pool
            .upload(gpu, POOL_KEY, frame.view.painted().instances());
        let view = destination.create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Window FPS"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // The passthrough pipeline compares Always and writes no depth, so
        // the runs paint in order: the glass ground, then the card and bars,
        // then the text.
        if let Some((buffer, _)) = frame.pool.get(POOL_KEY) {
            for (material, range) in frame.view.painted().runs() {
                let texture = match material {
                    Material::Solid => &self.white,
                    Material::Glyphs => font.atlas(),
                    // The glass theme's ground; the native theme has none.
                    Material::Pictures => match frame.glass.batch() {
                        Some(batch) => batch,
                        None => continue,
                    },
                    // The panel has no shell skin.
                    Material::Controls
                    | Material::Side
                    | Material::Column
                    | Material::Icons
                    | Material::PageArt
                    | Material::Popup
                    | Material::Sheet(_) => continue,
                };
                batch.draw_passthrough_range_bound(
                    &mut pass,
                    texture,
                    buffer,
                    &self.camera_group,
                    range.start,
                    range.len() as u32,
                );
            }
        }
    }
}

impl GlassCard {
    /// The picture's binding, once one has been made.
    fn batch(&self) -> Option<&BatchTexture> {
        self.texture.as_ref().map(|texture| &texture.batch)
    }

    /// Compose the card's picture for the window rectangle `card`
    /// (`[x, y, width, height]` in window pixels), cut to `radius` window
    /// pixels and drawn at `scale` design pixels per window pixel, and encode
    /// this frame's copy of the window under it into the frame's own
    /// submission, ahead of the panel's pass: the card then reads the
    /// battlefield as this frame drew it, never itself.
    fn paint(
        &mut self,
        gpu: &GpuContext,
        batch: &BatchRenderer,
        encoder: &mut wgpu::CommandEncoder,
        destination: &wgpu::Texture,
        card: [u32; 4],
        radius: f32,
        scale: f32,
        time: f32,
    ) {
        let [x, y, width, height] = card;
        if width == 0 || height == 0 {
            return;
        }
        // The copy encoded into the last frame's submission has been
        // submitted by now, so its map can start.
        if let Some(encoded) = self.encoded.take() {
            self.pending = Some(encoded.begin());
        }
        // A card that moved or changed size takes the next copy.
        if let Some(pending) = self.pending.as_mut()
            && let Some(result) = pending.try_finish()
        {
            self.pending = None;
            if let Ok(bytes) = result
                && bytes.len() == (width * height * 4) as usize
            {
                self.backdrop = Some((bytes, (width, height)));
            }
        }
        let backdrop = self
            .backdrop
            .as_ref()
            .filter(|(_, size)| *size == (width, height))
            .map(|(bytes, _)| bytes.as_slice());
        let radius = radius.clamp(0.0, width.min(height) as f32 / 2.0);
        glass::compose(
            &mut self.pixels,
            width as usize,
            height as usize,
            radius,
            scale,
            backdrop,
            time,
        );
        let size = (width, height);
        if self.texture.as_ref().map(|texture| texture.size) != Some(size) {
            let (texture, batch_texture) = batch.create_updatable_texture(
                gpu.device(),
                gpu.queue(),
                &self.pixels,
                width,
                height,
                wgpu::FilterMode::Nearest,
            );
            self.texture = Some(GlassTexture {
                texture,
                batch: batch_texture,
                size,
            });
        } else if let Some(texture) = self.texture.as_ref() {
            gpu.queue().write_texture(
                texture.texture.as_image_copy(),
                &self.pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        // One copy at a time: a map still in flight keeps its buffer.
        if self.pending.is_none()
            && x + width <= destination.width()
            && y + height <= destination.height()
        {
            // A surface format the readback does not take leaves the card
            // with its tinted ground alone.
            self.encoded = PendingTextureReadback::encode_bgra_rect(
                gpu.device(),
                encoder,
                destination,
                destination.format(),
                [x, y],
                [width, height],
            )
            .ok();
        }
    }
}

/// What a card is drawn as: which theme, the corner radius of the glass
/// picture in window pixels and how far an overloaded bar's breath has run.
#[derive(Clone, Copy)]
struct CardStyle {
    theme: PanelTheme,
    radius: f32,
    breath: f32,
}

/// Ease the bars of `rows` toward their fresh loads, `seconds` after the
/// last draw. A bar part whose count changed takes the fresh loads as they
/// are.
fn ease_bars(rows: &mut [Vec<Part>], eased: &mut Vec<Vec<f32>>, seconds: f32) {
    let step = 1.0 - (-seconds / BAR_SETTLE).exp();
    let mut part = 0;
    for row in rows.iter_mut() {
        for entry in row.iter_mut() {
            let Part::Bars(loads) = entry else {
                continue;
            };
            if part >= eased.len() {
                eased.push(Vec::new());
            }
            let shown = &mut eased[part];
            if shown.len() != loads.len() {
                *shown = loads.clone();
            } else {
                for (value, &target) in shown.iter_mut().zip(loads.iter()) {
                    *value += (target - *value) * step;
                }
            }
            loads.clear();
            loads.extend_from_slice(shown);
            part += 1;
        }
    }
    eased.truncate(part);
}

/// Lay `rows` out down from `placement.top` in reading order into `view`, on
/// one card left-aligned at `placement.left`, and return the card's whole
/// window rectangle `[x, y, width, height]`. A row too wide narrows as long
/// translations do in VERA's boxes, and [`fit_row`] shortens it only past the
/// tightest squeeze. The glass theme's card is its own picture, which the
/// caller draws over the layout; the native one is rectangles and hairlines.
fn layout_rows(
    font: &BitFont,
    rows: &mut [Vec<Part>],
    placement: PanelPlacement,
    view: &mut PanelView,
    style: CardStyle,
) -> [u32; 4] {
    let scale = placement.scale;
    let row_height = font.cell_height() + 2.0;
    let left = placement.left.round();
    let top = placement.top.round();
    let max_width = placement.max_width / scale;
    let text_max = (max_width - 2.0 * PAD_X).max(1.0);
    view.begin(scale);
    // Fit each row first: the card is only as wide as its widest row.
    let mut fitted = Vec::with_capacity(rows.len());
    for row in rows.iter_mut() {
        let fit = font
            .first_fit(|font| row_width(font, row) <= text_max)
            .unwrap_or_else(|tightest| tightest);
        let width = font.fitted(fit, |font| {
            fit_row(font, row, text_max);
            row_width(font, row)
        });
        fitted.push((fit, width));
    }
    let text_width = fitted.iter().map(|&(_, width)| width).fold(0.0, f32::max);
    let card_width = ((text_width + 2.0 * PAD_X) * scale)
        .min(placement.max_width)
        .max(1.0)
        .ceil();
    let card_height = ((rows.len() as f32 * row_height + 2.0 * PAD_Y) * scale).ceil();
    let palette = match style.theme {
        PanelTheme::Glass => panel::GLASS,
        PanelTheme::Native => NATIVE,
    };
    let rule = match style.theme {
        PanelTheme::Glass => GLASS_RULE,
        PanelTheme::Native => NATIVE_RULE,
    };
    if style.theme == PanelTheme::Native {
        // The rim and the ground inside it.
        view.solid_rgba([left, top], [card_width, card_height], NATIVE_RIM);
        view.solid_rgba(
            [left + scale, top + scale],
            [(card_width - 2.0 * scale).max(0.0), (card_height - 2.0 * scale).max(0.0)],
            NATIVE_GROUND,
        );
    }
    // Hairlines sit on the row boundaries, inset from the card's sides.
    for index in 1..rows.len() {
        let y = top + (PAD_Y + index as f32 * row_height) * scale;
        view.solid_rgba(
            [left + 3.0 * scale, y],
            [(card_width - 6.0 * scale).max(0.0), scale.max(1.0)],
            rule,
        );
    }
    for (index, row) in rows.iter().enumerate() {
        let (fit, _) = fitted[index];
        let text_top = top + (PAD_Y + index as f32 * row_height) * scale + scale;
        font.fitted(fit, |font| {
            let mut x = left + PAD_X * scale;
            for part in row.iter() {
                match part {
                    Part::Text(text, rgb) => {
                        let width = font.text_width(text) as f32 * scale;
                        let size = [width, font.cell_height() * scale];
                        view.text([x, text_top], size, text, *rgb, fit);
                        x += width;
                    }
                    Part::Bars(loads) => {
                        for (bar, &load) in loads.iter().enumerate() {
                            let bar_x = x + bar as f32 * (BAR_WIDTH + BAR_GAP) * scale;
                            let size = [BAR_WIDTH * scale, BAR_HEIGHT * scale];
                            view.solid([bar_x, text_top + BAR_DROP * scale], size, palette.track);
                            let filled = (BAR_HEIGHT * load.clamp(0.0, 100.0) / 100.0)
                                .round()
                                .max(1.0);
                            let color = panel::bar_color(&palette, load);
                            let bar_top = text_top + (BAR_DROP + BAR_HEIGHT - filled) * scale;
                            // An overloaded bar breathes in the glass theme.
                            let breathing = style.theme == PanelTheme::Glass
                                && load >= panel::BAR_BREATHING_LOAD;
                            let alpha = if breathing {
                                (255.0 * (0.55 + 0.45 * style.breath)).round() as u8
                            } else {
                                255
                            };
                            view.solid_rgba(
                                [bar_x, bar_top],
                                [size[0], filled * scale],
                                [color[0], color[1], color[2], alpha],
                            );
                        }
                        x += bars_width(loads.len()) * scale;
                    }
                    // The GPU's own bar, in the theme's GPU colour.
                    Part::Gpu(load) => {
                        let size = [BAR_WIDTH * scale, BAR_HEIGHT * scale];
                        view.solid([x, text_top + BAR_DROP * scale], size, palette.track);
                        let filled = (BAR_HEIGHT * load.clamp(0.0, 100.0) / 100.0)
                            .round()
                            .max(1.0);
                        let bar_top = text_top + (BAR_DROP + BAR_HEIGHT - filled) * scale;
                        view.solid([x, bar_top], [size[0], filled * scale], palette.gpu);
                        x += bars_width(1) * scale;
                    }
                }
            }
        });
    }
    [
        left.max(0.0) as u32,
        top.max(0.0) as u32,
        card_width as u32,
        card_height as u32,
    ]
}

/// A row's width in font pixels.
fn row_width(font: &BitFont, row: &[Part]) -> f32 {
    row.iter()
        .map(|part| match part {
            Part::Text(text, _) => font.text_width(text) as f32,
            Part::Bars(loads) => bars_width(loads.len()),
            Part::Gpu(_) => bars_width(1),
        })
        .sum()
}

/// `count` core bars side by side, in font pixels.
fn bars_width(count: usize) -> f32 {
    (count as f32 * (BAR_WIDTH + BAR_GAP) - BAR_GAP).max(0.0)
}

/// Cut the end of a row wider than `max_width` font pixels: whole parts drop
/// from its end, the least costly areas on the Most CPU row, then its last
/// text drops whole entries, and only then loses characters behind an
/// ellipsis.
fn fit_row(font: &BitFont, row: &mut Vec<Part>, max_width: f32) {
    while row.len() > 1 && row_width(font, row) > max_width {
        row.pop();
    }
    let width = row_width(font, row);
    if width <= max_width {
        return;
    }
    let Some(Part::Text(text, _)) = row.last_mut() else {
        return;
    };
    let others = width - font.text_width(text) as f32;
    while others + font.text_width(text) as f32 > max_width {
        let Some(entry) = text.rfind(DOT) else {
            break;
        };
        text.truncate(entry);
    }
    if others + font.text_width(text) as f32 <= max_width {
        return;
    }
    crate::render::text_audit::cut_off(text, max_width as u32);
    *text = font.truncate_with_ellipsis(text, (max_width - others).max(0.0) as u32, ELLIPSIS);
}

#[cfg(all(test, tests_app_leaf))]
mod tests {
    use super::*;
    use crate::render::batch::SpriteInstance;

    /// Lay out and paint as `encode` does: the card, and the solid quads.
    fn painted(
        font: &BitFont,
        rows: &mut [Vec<Part>],
        placement: PanelPlacement,
        style: CardStyle,
    ) -> ([u32; 4], Vec<SpriteInstance>) {
        let mut view = PanelView::new();
        let card = layout_rows(font, rows, placement, &mut view, style);
        let paint = view.paint(font);
        let solids = paint
            .runs()
            .iter()
            .find(|(material, _)| *material == Material::Solid)
            .map(|(_, range)| range.clone())
            .expect("the native card's quads");
        (card, paint.instances()[solids.start as usize..solids.end as usize].to_vec())
    }

    fn native() -> CardStyle {
        CardStyle {
            theme: PanelTheme::Native,
            radius: RADIUS,
            breath: 0.5,
        }
    }

    #[test]
    fn simulation_rate_counts_logic_frames_not_draws() {
        let mut rate = SimulationRate::default();
        rate.observe(10, 100, false);
        for now in 101..500 {
            rate.observe(10, now, false);
        }
        rate.observe(11, 600, false);
        assert_eq!(rate.tps, Some(2.0)); // One Logic frame / 500 ms.
        rate.observe(11, 601, true);
        assert_eq!(rate.tps, Some(0.0));
    }

    #[test]
    fn a_row_too_wide_for_the_battlefield_loses_the_end_of_its_last_text() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(u16::from(b'a'), 4), (u16::from(b'.'), 1)],
            3,
        );
        let mut row = vec![Part::Text("aaaaaaaa".to_owned(), NATIVE.value)];
        let fits = row_width(&font, &row) - 9.0;
        fit_row(&font, &mut row, fits);
        assert!(row_width(&font, &row) <= fits);
        let Part::Text(text, _) = &row[0] else {
            panic!("the row stays text");
        };
        assert!(text.ends_with(ELLIPSIS) && text.len() < "aaaaaaaa...".len());
    }

    #[test]
    fn a_row_too_wide_drops_whole_entries_before_cutting_a_word() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(u16::from(b'a'), 4), (0xB7, 2), (u16::from(b'.'), 1)],
            3,
        );
        let two = format!("aa{DOT}aaaa");
        let mut row = vec![Part::Text(format!("{two}{DOT}aaaaaa"), NATIVE.value)];
        fit_row(&font, &mut row, font.text_width(&two) as f32 + 1.0);
        assert_eq!(row[0], Part::Text(two, NATIVE.value));
    }

    #[test]
    fn a_row_too_wide_drops_whole_parts_before_it_cuts_the_last_one() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(u16::from(b'a'), 4), (0xB7, 2)],
            3,
        );
        let mut row = vec![
            Part::Text("aaaa".to_owned(), NATIVE.label),
            Part::Text(format!("aa{DOT}aa"), NATIVE.areas[0]),
            Part::Text(format!("aa{DOT}aa"), NATIVE.areas[1]),
        ];
        // Room for the label and one area: the second area goes whole.
        let fits = font.text_width("aaaa") as f32 + font.text_width(&format!("aa{DOT}aa")) as f32;
        fit_row(&font, &mut row, fits);
        assert_eq!(row.len(), 2);
        assert_eq!(row[1], Part::Text(format!("aa{DOT}aa"), NATIVE.areas[0]));
    }

    #[test]
    fn a_row_a_little_too_wide_narrows_instead_of_losing_its_end() {
        let font = crate::render::bit_font::tests::make_vector_test_font();
        let text = "Most CPU:  Objects 38%";
        let natural = font.text_width(text) as f32;
        let mut rows = vec![vec![Part::Text(text.to_owned(), NATIVE.value)]];
        // The card's padding comes out of the text's room, so give the card
        // back the padding and make only the text itself a little too wide.
        let max_width = natural * 0.9 + 2.0 * PAD_X;
        let placement = PanelPlacement {
            left: 0.0,
            top: 0.0,
            scale: 1.0,
            max_width,
        };
        let (card, _) = painted(&font, &mut rows, placement, native());
        assert_eq!(rows[0][0], Part::Text(text.to_owned(), NATIVE.value));
        assert!(
            card[2] as f32 <= max_width + 1.0,
            "{} <= {}",
            card[2],
            max_width + 1.0
        );
    }

    #[test]
    fn rows_hang_from_the_top_left_corner_above_the_messages() {
        let font = crate::render::bit_font::tests::make_test_font(&[(u16::from(b'a'), 4)], 3);
        let mut rows = vec![
            vec![Part::Text("aa".to_owned(), NATIVE.value)],
            vec![Part::Text("aaaa".to_owned(), NATIVE.value)],
        ];
        // A 400-pixel battlefield at (100, 50), zoomed 2x.
        let placement = PanelPlacement::top_left(100.0, 50.0, 400.0, 2.0);
        let (card, boxes) = painted(&font, &mut rows, placement, native());
        // EDGE font pixels in from the top and left, one card around both rows.
        let row_height = font.cell_height() + 2.0;
        let card_height = (2.0 * row_height + 2.0 * PAD_Y) * 2.0;
        let card_width = (font.text_width("aaaa") as f32 + 2.0 * PAD_X) * 2.0;
        assert_eq!(boxes[0].position, [104.0, 54.0]);
        assert_eq!(boxes[0].size, [card_width, card_height]);
        // The ground sits inside the rim on all four sides.
        assert_eq!(boxes[1].position, [106.0, 56.0]);
        assert_eq!(boxes[1].size, [card_width - 4.0, card_height - 4.0]);
        assert_eq!(
            card,
            [104, 54, card_width as u32, card_height as u32],
            "the card is whole window pixels"
        );
        // The message list starts an EDGE below the card.
        let bottom = card[1] as f32 + card[3] as f32;
        let message_top = 50.0 + placement.battlefield_rows(bottom) as f32 * 2.0;
        assert_eq!(message_top, bottom + EDGE * 2.0);
    }

    #[test]
    fn the_glass_card_is_one_picture_and_the_native_one_is_rectangles() {
        let font = crate::render::bit_font::tests::make_test_font(&[(u16::from(b'a'), 4)], 3);
        let mut rows = vec![vec![Part::Text("aaaa".to_owned(), panel::GLASS.value)]];
        let placement = PanelPlacement::top_left(0.0, 0.0, 400.0, 1.0);
        let mut view = PanelView::new();
        let card = layout_rows(
            &font,
            &mut rows,
            placement,
            &mut view,
            CardStyle {
                theme: PanelTheme::Glass,
                radius: RADIUS,
                breath: 0.5,
            },
        );
        // The glass ground is the picture the caller draws the card with; the
        // layout itself leaves the card's own quads to it.
        view.ground([card[0] as f32, card[1] as f32], [card[2] as f32, card[3] as f32]);
        let paint = view.paint(&font);
        let (material, range) = paint.runs()[0].clone();
        assert_eq!(material, Material::Pictures);
        let ground = &paint.instances()[range.start as usize..range.end as usize];
        assert_eq!(ground.len(), 1);
        assert_eq!(ground[0].size, [card[2] as f32, card[3] as f32]);
        assert_eq!(ground[0].uv_size, [1.0, 1.0]);
        // No native rim or ground under it.
        assert!(
            paint
                .runs()
                .iter()
                .all(|(material, _)| *material != Material::Solid),
            "the glass card has no rectangle of its own"
        );
    }

    #[test]
    fn bars_ease_toward_their_loads_and_take_a_new_count_as_it_is() {
        let mut rows = vec![vec![Part::Bars(vec![100.0, 0.0])]];
        let mut eased = Vec::new();
        // The first draw shows the fresh loads.
        ease_bars(&mut rows, &mut eased, 0.0);
        assert_eq!(rows[0][0], Part::Bars(vec![100.0, 0.0]));
        // A load that dropped moves part of the way down in a frame.
        rows[0][0] = Part::Bars(vec![0.0, 0.0]);
        ease_bars(&mut rows, &mut eased, 0.1);
        let Part::Bars(loads) = &rows[0][0] else {
            panic!("bars stay bars");
        };
        assert!(loads[0] < 100.0 && loads[0] > 0.0, "{loads:?}");
        // A bar count that changed starts over from the fresh loads.
        rows[0][0] = Part::Bars(vec![50.0, 50.0, 50.0]);
        ease_bars(&mut rows, &mut eased, 0.1);
        assert_eq!(rows[0][0], Part::Bars(vec![50.0, 50.0, 50.0]));
    }

    #[test]
    fn the_panel_steps_through_compact_full_and_hidden() {
        assert_eq!(PanelMode::Hidden.next(), PanelMode::Compact);
        assert_eq!(PanelMode::Compact.next(), PanelMode::Full);
        assert_eq!(PanelMode::Full.next(), PanelMode::Hidden);
        // The theme key swaps between the two themes and back.
        assert_eq!(PanelTheme::Glass.other(), PanelTheme::Native);
        assert_eq!(PanelTheme::Native.other(), PanelTheme::Glass);
    }

    #[test]
    fn a_card_is_as_tall_as_its_rows() {
        let font = crate::render::bit_font::tests::make_test_font(&[(u16::from(b'a'), 4)], 3);
        let placement = PanelPlacement::top_left(0.0, 0.0, 400.0, 1.0);
        let row = || vec![Part::Text("aaaa".to_owned(), NATIVE.value)];
        let (compact, _) = painted(&font, &mut [row()], placement, native());
        let (full, _) = painted(&font, &mut [row(), row()], placement, native());
        assert!(compact[3] < full[3], "{compact:?} shorter than {full:?}");
        assert_eq!(compact[2], full[2]);
    }
}

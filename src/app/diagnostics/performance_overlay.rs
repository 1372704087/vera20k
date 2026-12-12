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
use crate::render::text_engine::Fit;

use super::state::FrameTimer;
pub use panel::MatchSample;
use panel::{Palette, PanelStats, Part, Row};
use view::PanelView;

/// The gap between the panel and the battlefield's or window's top and left
/// edges, and below it to the match's messages, in font pixels.
pub const EDGE: f32 = 2.0;
/// The card's inset from its edges, in font pixels.
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 8.0;
/// The gap between two sections of the card, in font pixels.
const ROW_GAP: f32 = 6.0;
/// The gap between the label column and the content beside it.
const LABEL_GAP: f32 = 10.0;
/// The hot spots on the Most CPU section: three to a line.
const SPOT_COLUMNS: usize = 3;
/// The gap between two hot spot columns, and between a spot's name and its
/// reading.
const SPOT_GAP: f32 = 10.0;
const SPOT_PAIR_GAP: f32 = 6.0;
/// A track's thickness and its drop below the reading it belongs to.
const TRACK: f32 = 3.0;
const TRACK_DROP: f32 = 3.0;
/// The card's header sets its FPS figure this many times the rows' size, with
/// this gap before the unit beside it, before the readings after it and
/// between those readings.
const HERO: f32 = 2.0;
const HERO_GAP: f32 = 5.0;
const READING_GAP: f32 = 7.0;
/// The gap a gauge keeps between its track and its reading, and the shortest
/// track it draws.
const GAUGE_READING_GAP: f32 = 10.0;
const GAUGE_MIN: f32 = 40.0;
/// The card's corner radius, in font pixels, for the full rows and for the
/// compact row alone.
const RADIUS: f32 = 10.0;
const RADIUS_COMPACT: f32 = 9.0;
/// The native card's rim and ground: a near-black ground inside a lighter
/// rim.
const NATIVE_RIM: [u8; 4] = [84, 90, 104, 255];
const NATIVE_GROUND: [u8; 4] = [16, 18, 24, 236];
/// A core bar, in font pixels: its width and the gap to the next.
const BAR_WIDTH: f32 = 5.0;
const BAR_GAP: f32 = 3.0;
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
        let card = draw_card(font, &mut rows, placement, &mut frame.view, style);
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
            frame.view.ground(
                [card[0] as f32, card[1] as f32],
                [card[2] as f32, card[3] as f32],
            );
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
            PanelTheme::Native => panel::NATIVE,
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
fn ease_bars(rows: &mut [Row], eased: &mut Vec<Vec<f32>>, seconds: f32) {
    let step = 1.0 - (-seconds / BAR_SETTLE).exp();
    eased.resize(rows.len(), Vec::new());
    for (row, shown) in rows.iter_mut().zip(eased.iter_mut()) {
        let Row::Cores { loads, .. } = row else {
            shown.clear();
            continue;
        };
        if shown.len() != loads.len() {
            shown.clear();
            shown.extend_from_slice(loads);
            continue;
        }
        if step > 0.0 {
            for (value, &target) in shown.iter_mut().zip(loads.iter()) {
                *value += (target - *value) * step;
            }
        }
        loads.clear();
        loads.extend_from_slice(shown);
    }
}

/// Lay `rows` out into `view` as the card's sections: a header whose FPS
/// figure leads, then a label column beside a content column of hot spots
/// with tracks, a core strip, hairlines and one track across the card, and
/// return the card's whole window rectangle `[x, y, width, height]`. A card
/// too wide for `placement.max_width` squeezes its text as VERA's boxes do,
/// then drops the ends of what still does not fit. The glass theme's card is
/// its own picture, which the caller draws over the layout; the native one
/// is rectangles and hairlines.
fn draw_card(
    font: &BitFont,
    rows: &mut [Row],
    placement: PanelPlacement,
    view: &mut PanelView,
    style: CardStyle,
) -> [u32; 4] {
    let scale = placement.scale;
    let cell = font.cell_height();
    let left = placement.left.round();
    let top = placement.top.round();
    let font_max = (placement.max_width / scale).max(1.0);
    // A one-row card is the compact panel: it keeps the FPS figure at the
    // row's own size instead of setting it up as the card's lead.
    let hero = if rows.len() == 1 { 1.0 } else { HERO };
    view.begin(scale);
    // The label column takes the widest label, when a row has one.
    let labels = rows.iter().filter_map(Row::label);
    let label = labels
        .filter(|label| !label.is_empty())
        .map(|label| font.text_width(label) as f32)
        .fold(0.0, f32::max);
    let label_width = if label > 0.0 { label + LABEL_GAP } else { 0.0 };
    // Fit the card into the widest it may draw: squeeze the text, then drop
    // the ends of a card that still does not fit.
    let natural = |font: &BitFont| {
        let content = rows
            .iter()
            .map(|row| content_width(font, row, hero))
            .fold(0.0, f32::max);
        2.0 * PAD_X + label_width + content
    };
    let fit = font
        .first_fit(|font| natural(font) <= font_max)
        .unwrap_or_else(|tightest| tightest);
    let room = (font_max - 2.0 * PAD_X - label_width).max(1.0);
    let content = font.fitted(fit, |font| {
        for row in rows.iter_mut() {
            shorten(font, row, room, hero);
        }
        rows.iter()
            .map(|row| content_width(font, row, hero))
            .fold(0.0, f32::max)
    });
    let card_width = ((2.0 * PAD_X + label_width + content) * scale)
        .min(placement.max_width)
        .max(1.0)
        .ceil();
    // The label and content columns, in window pixels.
    let inner_left = left + PAD_X * scale;
    let content_left = inner_left + label_width * scale;
    let inner_right = left + card_width - PAD_X * scale;
    let content_room = (inner_right - content_left).max(1.0);
    let heights: Vec<f32> = rows.iter().map(|row| row_height(row, cell, hero)).collect();
    let gaps = ROW_GAP * (rows.len() as f32 - 1.0).max(0.0);
    let card_height = ((2.0 * PAD_Y + heights.iter().sum::<f32>() + gaps) * scale).ceil();
    let palette = match style.theme {
        PanelTheme::Glass => panel::GLASS,
        PanelTheme::Native => panel::NATIVE,
    };
    if style.theme == PanelTheme::Native {
        // The rim and the ground inside it.
        view.solid_rgba([left, top], [card_width, card_height], NATIVE_RIM);
        view.solid_rgba(
            [left + scale, top + scale],
            [
                (card_width - 2.0 * scale).max(0.0),
                (card_height - 2.0 * scale).max(0.0),
            ],
            NATIVE_GROUND,
        );
    }
    let mut y = top + PAD_Y * scale;
    for (index, (row, height)) in rows.iter().zip(&heights).enumerate() {
        // A hairline closes the section above this one, inset from the card's
        // sides.
        if index > 0 {
            let rule = y - (ROW_GAP / 2.0) * scale;
            view.solid_rgba(
                [inner_left, rule],
                [(card_width - 2.0 * PAD_X * scale).max(0.0), scale.max(1.0)],
                palette.rule,
            );
        }
        font.fitted(fit, |font| {
            draw_row(
                font,
                row,
                RowFrame {
                    scale,
                    cell,
                    hero,
                    left: inner_left,
                    content_left,
                    right: inner_right,
                    room: content_room,
                },
                y,
                *height * scale,
                &palette,
                style,
                view,
            )
        });
        y += (*height + ROW_GAP) * scale;
    }
    [
        left.max(0.0) as u32,
        top.max(0.0) as u32,
        card_width as u32,
        card_height as u32,
    ]
}

/// Where a row draws: the card's two columns in window pixels, its scale and
/// its lead line's size in font pixels.
#[derive(Clone, Copy)]
struct RowFrame {
    scale: f32,
    cell: f32,
    hero: f32,
    left: f32,
    content_left: f32,
    right: f32,
    room: f32,
}

/// The font pixels a row takes.
fn row_height(row: &Row, cell: f32, hero: f32) -> f32 {
    match row {
        Row::Rates { .. } => cell * hero,
        Row::Spots { spots, .. } => {
            let lines = spots.len().div_ceil(SPOT_COLUMNS) as f32;
            lines * (cell + TRACK_DROP + TRACK)
        }
        Row::Cores { .. } | Row::Line { .. } | Row::Gauge { .. } => cell,
    }
}

/// The font pixels a row's content column needs.
fn content_width(font: &BitFont, row: &Row, hero: f32) -> f32 {
    match row {
        Row::Rates {
            fps,
            unit,
            readings,
        } => {
            let lead = font.text_width(fps) as f32 * hero + HERO_GAP + font.text_width(unit) as f32;
            lead + readings_after(font, readings)
        }
        Row::Spots { spots, .. } => spots_width(font, spots),
        Row::Cores { loads, summary, .. } => {
            bars_width(loads.len()) + LABEL_GAP + font.text_width(summary) as f32
        }
        Row::Line { parts, .. } => parts_width(font, parts),
        Row::Gauge { reading, .. } => {
            font.text_width(reading) as f32 + GAUGE_READING_GAP + GAUGE_MIN
        }
    }
}

/// The font pixels the readings after the header's FPS figure take, with the
/// gap between them and it.
fn readings_after(font: &BitFont, readings: &[Part]) -> f32 {
    if readings.is_empty() {
        0.0
    } else {
        HERO_GAP + readings_width(font, readings)
    }
}

/// The readings side by side with their gaps.
fn readings_width(font: &BitFont, readings: &[Part]) -> f32 {
    if readings.is_empty() {
        return 0.0;
    }
    parts_width(font, readings) + (readings.len() - 1) as f32 * READING_GAP
}

fn parts_width(font: &BitFont, parts: &[Part]) -> f32 {
    parts.iter().map(|part| part_width(font, part)).sum()
}

fn part_width(font: &BitFont, part: &Part) -> f32 {
    match part {
        Part::Text(text, _) => font.text_width(text) as f32,
        Part::Bars(loads) => bars_width(loads.len()),
    }
}

/// One hot spot's cell in font pixels: room for its name, a gap and its
/// reading.
fn spot_cell(font: &BitFont, spots: &[panel::Spot]) -> f32 {
    spots
        .iter()
        .map(|spot| {
            font.text_width(&spot.name) as f32 + SPOT_PAIR_GAP + font.text_width(&spot.value) as f32
        })
        .fold(0.0, f32::max)
}

/// The hot spots' grid in font pixels.
fn spots_width(font: &BitFont, spots: &[panel::Spot]) -> f32 {
    let cell = spot_cell(font, spots);
    let columns = spots.len().min(SPOT_COLUMNS) as f32;
    columns * cell + (columns - 1.0).max(0.0) * SPOT_GAP
}

/// `count` core bars side by side, in font pixels.
fn bars_width(count: usize) -> f32 {
    (count as f32 * (BAR_WIDTH + BAR_GAP) - BAR_GAP).max(0.0)
}

/// Cut a row's content down to `room` font pixels: hot spots drop from the
/// end, whole readings drop from the end of a line, and only then does the
/// last text lose its end behind an ellipsis.
fn shorten(font: &BitFont, row: &mut Row, room: f32, hero: f32) {
    if content_width(font, row, hero) <= room {
        return;
    }
    match row {
        Row::Spots { spots, .. } => {
            while spots.len() > 1 && spots_width(font, spots) > room {
                spots.pop();
            }
        }
        Row::Line { parts, .. } => {
            while parts.len() > 1 && parts_width(font, parts) > room {
                parts.pop();
            }
            let before: f32 = parts
                .iter()
                .rev()
                .skip(1)
                .map(|part| part_width(font, part))
                .sum();
            if let Some(Part::Text(text, _)) = parts.last_mut() {
                cut(font, text, room - before);
            }
        }
        Row::Cores { loads, summary, .. } => {
            let others = bars_width(loads.len()) + LABEL_GAP;
            cut(font, summary, room - others);
        }
        Row::Rates {
            fps,
            unit,
            readings,
            ..
        } => {
            let lead = font.text_width(fps) as f32 * hero + HERO_GAP + font.text_width(unit) as f32;
            let room = room - lead - HERO_GAP;
            while readings.len() > 1 && readings_width(font, readings) > room {
                readings.pop();
            }
            let before = if readings.len() > 1 {
                readings_width(font, &readings[..readings.len() - 1]) + READING_GAP
            } else {
                0.0
            };
            if let Some(Part::Text(text, _)) = readings.last_mut() {
                cut(font, text, room - before);
            }
        }
        // A gauge's track takes whatever room its reading leaves.
        Row::Gauge { .. } => {}
    }
}

/// Cut `text` down to `room` font pixels behind an ellipsis.
fn cut(font: &BitFont, text: &mut String, room: f32) {
    if font.text_width(text) as f32 <= room {
        return;
    }
    crate::render::text_audit::cut_off(text, room as u32);
    *text = font.truncate_with_ellipsis(text, room.max(0.0) as u32, ELLIPSIS);
}

/// Draw one row's label and content at (`y`, `height`) in window pixels.
fn draw_row(
    font: &BitFont,
    row: &Row,
    frame: RowFrame,
    y: f32,
    height: f32,
    palette: &panel::Palette,
    style: CardStyle,
    view: &mut PanelView,
) {
    let RowFrame {
        scale,
        cell,
        hero,
        left,
        content_left,
        right,
        room,
    } = frame;
    // A label sits on the row's last line, level with the readings beside it.
    if let Some(label) = row.label().filter(|label| !label.is_empty()) {
        let baseline = y + height - cell * scale;
        view.text(
            [left, baseline],
            [font.text_width(label) as f32 * scale, cell * scale],
            label,
            palette.label,
            Fit::NONE,
            1.0,
        );
    }
    match row {
        Row::Rates {
            fps,
            unit,
            readings,
        } => {
            let hero_size = cell * hero * scale;
            let fps_width = font.text_width(fps) as f32 * hero * scale;
            // The lead figure, its unit level with its foot.
            view.text(
                [left, y],
                [fps_width, hero_size],
                fps,
                palette.header,
                Fit::NONE,
                hero,
            );
            view.text(
                [
                    left + fps_width + HERO_GAP * scale,
                    y + (hero - 1.0) * cell * scale,
                ],
                [font.text_width(unit) as f32 * scale, cell * scale],
                unit,
                palette.label,
                Fit::NONE,
                1.0,
            );
            // The rest of the header, right-aligned at the card's right edge.
            let widths: Vec<f32> = readings
                .iter()
                .map(|part| part_width(font, part) * scale)
                .collect();
            let gaps = readings.len().saturating_sub(1) as f32 * READING_GAP * scale;
            let total: f32 = widths.iter().sum::<f32>() + gaps;
            let mut x = (right - total).max(content_left);
            for (part, width) in readings.iter().zip(&widths) {
                draw_part(
                    font,
                    part,
                    [x, y + height - cell * scale],
                    [*width, cell * scale],
                    palette,
                    style,
                    scale,
                    view,
                );
                x += width + READING_GAP * scale;
            }
        }
        Row::Spots { spots, .. } => {
            let cell_width =
                (room - (SPOT_COLUMNS - 1) as f32 * SPOT_GAP * scale) / SPOT_COLUMNS as f32;
            for (index, spot) in spots.iter().enumerate() {
                let (line, column) = (index / SPOT_COLUMNS, index % SPOT_COLUMNS);
                let x = content_left + column as f32 * (cell_width + SPOT_GAP * scale);
                let line_height = (cell + TRACK_DROP + TRACK) * scale;
                let top = y + line as f32 * line_height;
                let value = font.text_width(&spot.value) as f32 * scale;
                let name_width = (cell_width - value - SPOT_PAIR_GAP * scale).max(0.0);
                view.text(
                    [x, top],
                    [name_width, cell * scale],
                    &spot.name,
                    palette.label,
                    Fit::NONE,
                    1.0,
                );
                view.text(
                    [x + cell_width - value, top],
                    [value, cell * scale],
                    &spot.value,
                    spot.color,
                    Fit::NONE,
                    1.0,
                );
                // Its track: the whole cell, filled to its share.
                let track_y = top + (cell + TRACK_DROP) * scale;
                let track = [x, track_y, cell_width, TRACK * scale];
                view.solid_rgba([track[0], track[1]], [track[2], track[3]], palette.track);
                let filled = (cell_width * spot.share).round().max(1.0);
                view.solid([track[0], track[1]], [filled, track[3]], spot.color);
            }
        }
        Row::Cores { loads, summary, .. } => {
            let bar_height = (cell - BAR_DROP * 2.0).max(4.0) * scale;
            let top = y + BAR_DROP * scale;
            for (bar, &load) in loads.iter().enumerate() {
                let x = content_left + bar as f32 * (BAR_WIDTH + BAR_GAP) * scale;
                let width = BAR_WIDTH * scale;
                view.solid_rgba([x, top], [width, bar_height], palette.track);
                let filled = (bar_height * load.clamp(0.0, 100.0) / 100.0)
                    .round()
                    .max(1.0);
                let color = panel::bar_color(palette, load);
                let bar_top = top + bar_height - filled;
                // An overloaded bar breathes in the glass theme.
                let breathing =
                    style.theme == PanelTheme::Glass && load >= panel::BAR_BREATHING_LOAD;
                let alpha = if breathing {
                    (255.0 * (0.55 + 0.45 * style.breath)).round() as u8
                } else {
                    255
                };
                view.solid_rgba(
                    [x, bar_top],
                    [width, filled],
                    [color[0], color[1], color[2], alpha],
                );
            }
            let summary_width = font.text_width(summary) as f32 * scale;
            view.text(
                [
                    (right - summary_width).max(content_left),
                    y + height - cell * scale,
                ],
                [summary_width, cell * scale],
                summary,
                palette.value,
                Fit::NONE,
                1.0,
            );
        }
        Row::Line { parts, .. } => {
            let mut x = content_left;
            for part in parts {
                let width = part_width(font, part) * scale;
                draw_part(
                    font,
                    part,
                    [x, y + height - cell * scale],
                    [width, cell * scale],
                    palette,
                    style,
                    scale,
                    view,
                );
                x += width;
            }
        }
        Row::Gauge {
            load,
            color,
            reading,
            ..
        } => {
            let reading_width = font.text_width(reading) as f32 * scale;
            let reading_left = (right - reading_width).max(content_left);
            let track_left = content_left;
            let track_width = (reading_left - GAUGE_READING_GAP * scale - track_left).max(1.0);
            let track_y = y + height / 2.0 - TRACK * scale / 2.0;
            view.solid_rgba(
                [track_left, track_y],
                [track_width, TRACK * scale],
                palette.track,
            );
            let filled = (track_width * load.clamp(0.0, 100.0) / 100.0)
                .round()
                .max(1.0);
            view.solid([track_left, track_y], [filled, TRACK * scale], *color);
            view.text(
                [reading_left, y + height - cell * scale],
                [reading_width, cell * scale],
                reading,
                palette.value,
                Fit::NONE,
                1.0,
            );
        }
    }
}

/// Draw one reading: its text, or its core bars.
fn draw_part(
    font: &BitFont,
    part: &Part,
    at: [f32; 2],
    size: [f32; 2],
    palette: &panel::Palette,
    style: CardStyle,
    scale: f32,
    view: &mut PanelView,
) {
    match part {
        Part::Text(text, color) => view.text(at, size, text, *color, Fit::NONE, 1.0),
        Part::Bars(loads) => {
            let cell = size[1] / scale;
            let bar_height = (cell - BAR_DROP * 2.0).max(4.0) * scale;
            for (bar, &load) in loads.iter().enumerate() {
                let x = at[0] + bar as f32 * (BAR_WIDTH + BAR_GAP) * scale;
                view.solid_rgba([x, at[1]], [BAR_WIDTH * scale, bar_height], palette.track);
                let filled = (bar_height * load.clamp(0.0, 100.0) / 100.0)
                    .round()
                    .max(1.0);
                let color = panel::bar_color(palette, load);
                let breathing =
                    style.theme == PanelTheme::Glass && load >= panel::BAR_BREATHING_LOAD;
                let alpha = if breathing {
                    (255.0 * (0.55 + 0.45 * style.breath)).round() as u8
                } else {
                    255
                };
                view.solid_rgba(
                    [x, at[1] + bar_height - filled],
                    [BAR_WIDTH * scale, filled],
                    [color[0], color[1], color[2], alpha],
                );
            }
        }
    }
}

#[cfg(all(test, tests_app_leaf))]
mod tests {
    use super::*;
    use crate::render::batch::SpriteInstance;

    use super::panel::DOT;

    /// Lay out and paint as `encode` does: the card, and the solid quads.
    fn painted(
        font: &BitFont,
        rows: &mut [Row],
        placement: PanelPlacement,
        style: CardStyle,
    ) -> ([u32; 4], Vec<SpriteInstance>) {
        let mut view = PanelView::new();
        let card = draw_card(font, rows, placement, &mut view, style);
        let paint = view.paint(font);
        let solids = paint
            .runs()
            .iter()
            .find(|(material, _)| *material == Material::Solid)
            .map(|(_, range)| range.clone())
            .expect("the native card's quads");
        (
            card,
            paint.instances()[solids.start as usize..solids.end as usize].to_vec(),
        )
    }

    /// A row of readings with no label of its own.
    fn line(parts: Vec<Part>) -> Row {
        Row::Line {
            label: String::new(),
            parts,
        }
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
        let mut row = line(vec![Part::Text("aaaaaaaa".to_owned(), panel::NATIVE.value)]);
        let fits = font.text_width("aaaaaaaa") as f32 - 9.0;
        shorten(&font, &mut row, fits, 1.0);
        let Row::Line { parts, .. } = &row else {
            panic!("the row stays a line");
        };
        let Part::Text(text, _) = &parts[0] else {
            panic!("the row stays text");
        };
        assert!(text.ends_with(ELLIPSIS) && text.len() < "aaaaaaaa...".len());
        assert!(font.text_width(text) as f32 <= fits);
    }

    #[test]
    fn a_row_too_wide_drops_whole_entries_before_cutting_a_word() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(u16::from(b'a'), 4), (0xB7, 2), (u16::from(b'.'), 1)],
            3,
        );
        // Room for the first entry, not for the second: the second goes whole
        // instead of both losing their ends.
        let mut row = line(vec![
            Part::Text("aaaa".to_owned(), panel::NATIVE.value),
            Part::Text(format!("aa{DOT}aa"), panel::NATIVE.label),
        ]);
        let fits = font.text_width("aaaa") as f32 + 1.0;
        shorten(&font, &mut row, fits, 1.0);
        let Row::Line { parts, .. } = &row else {
            panic!("the row stays a line");
        };
        assert_eq!(
            parts.as_slice(),
            [Part::Text("aaaa".to_owned(), panel::NATIVE.value)]
        );
    }

    #[test]
    fn the_hot_spot_grid_drops_its_last_spots_before_it_cuts_a_name() {
        let font = crate::render::bit_font::tests::make_test_font(
            &[(u16::from(b'a'), 4), (u16::from(b'.'), 1)],
            3,
        );
        let spot = |color| panel::Spot {
            name: "aaaa".to_owned(),
            value: "aaaa".to_owned(),
            color,
            share: 0.5,
        };
        let mut row = Row::Spots {
            label: "CPU".to_owned(),
            spots: (0..SPOT_COLUMNS)
                .map(|_| spot(panel::GLASS.areas[0]))
                .collect(),
        };
        let full = content_width(&font, &row, 1.0);
        shorten(&font, &mut row, full - 5.0, 1.0);
        let Row::Spots { spots, .. } = &row else {
            panic!("the row stays hot spots");
        };
        assert_eq!(spots.len(), SPOT_COLUMNS - 1);
        assert_eq!(spots[0].name, "aaaa", "the leaders keep their names whole");
    }

    #[test]
    fn a_row_a_little_too_wide_narrows_instead_of_losing_its_end() {
        let font = crate::render::bit_font::tests::make_vector_test_font();
        let text = "Most CPU:  Objects 38%";
        let natural = font.text_width(text) as f32;
        let mut rows = vec![line(vec![Part::Text(text.to_owned(), panel::NATIVE.value)])];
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
        let Row::Line { parts, .. } = &rows[0] else {
            panic!("the row stays a line");
        };
        assert_eq!(
            parts.as_slice(),
            [Part::Text(text.to_owned(), panel::NATIVE.value)]
        );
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
        let text = |width: usize| line(vec![Part::Text("a".repeat(width), panel::NATIVE.value)]);
        let mut rows = vec![text(2), text(4)];
        // A 400-pixel battlefield at (100, 50), zoomed 2x.
        let placement = PanelPlacement::top_left(100.0, 50.0, 400.0, 2.0);
        let (card, boxes) = painted(&font, &mut rows, placement, native());
        // EDGE font pixels in from the top and left, one card around both rows.
        let card_height = (2.0 * font.cell_height() + ROW_GAP + 2.0 * PAD_Y) * 2.0;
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
        let mut rows = vec![line(vec![Part::Text(
            "aaaa".to_owned(),
            panel::GLASS.value,
        )])];
        let placement = PanelPlacement::top_left(0.0, 0.0, 400.0, 1.0);
        let mut view = PanelView::new();
        let card = draw_card(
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
        view.ground(
            [card[0] as f32, card[1] as f32],
            [card[2] as f32, card[3] as f32],
        );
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
        let mut rows = vec![Row::Cores {
            label: String::new(),
            loads: vec![100.0, 0.0],
            summary: String::new(),
        }];
        let mut eased = Vec::new();
        // The first draw shows the fresh loads.
        ease_bars(&mut rows, &mut eased, 0.0);
        let Row::Cores { loads, .. } = &rows[0] else {
            panic!("the loads stay bars");
        };
        assert_eq!(loads, &[100.0, 0.0]);
        // A load that dropped moves part of the way down in a frame.
        let Row::Cores { loads, .. } = &mut rows[0] else {
            panic!("the loads stay bars");
        };
        *loads = vec![0.0, 0.0];
        ease_bars(&mut rows, &mut eased, 0.1);
        let Row::Cores { loads, .. } = &rows[0] else {
            panic!("the loads stay bars");
        };
        assert!(loads[0] < 100.0 && loads[0] > 0.0, "{loads:?}");
        // A bar count that changed starts over from the fresh loads.
        let Row::Cores { loads, .. } = &mut rows[0] else {
            panic!("the loads stay bars");
        };
        *loads = vec![50.0, 50.0, 50.0];
        ease_bars(&mut rows, &mut eased, 0.1);
        let Row::Cores { loads, .. } = &rows[0] else {
            panic!("the loads stay bars");
        };
        assert_eq!(loads, &[50.0, 50.0, 50.0]);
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
        let row = || line(vec![Part::Text("aaaa".to_owned(), panel::NATIVE.value)]);
        let (compact, _) = painted(&font, &mut [row()], placement, native());
        let (full, _) = painted(&font, &mut [row(), row()], placement, native());
        assert!(compact[3] < full[3], "{compact:?} shorter than {full:?}");
        assert_eq!(compact[2], full[2]);
    }
}

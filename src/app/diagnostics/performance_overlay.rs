//! Final-window Performance Stats panel, hidden at every launch until
//! Ctrl+Alt+F or the Options page's Performance Stats box shows it.
//!
//! The panel is one compact, translucent card at the top left of the
//! battlefield at the match zoom, or of the window elsewhere: a dark green
//! ground, a bright top rule, a tinted header row and thin rules between
//! sections. Its rows are in [`panel`]: rates and units, the engine areas
//! that took the most of the last second, the load on each core and the GPU's
//! share of each frame ([`crate::render::gpu_timer`], which times the GPU only
//! while the panel shows). The rows are localized text ([`crate::i18n`]), so
//! they draw with the process font, which draws GAME.FNT's style without
//! GAME.FNT until it loads ([`BitFont::without_fnt`]). While it shows, the
//! match's message list starts below it. The panel is independent of tactical
//! cameras, optional dev overlays, and shell/offscreen composition. It is a
//! [`vera20k_gui::Gui`] tree ([`view`]).

mod panel;
mod view;

use crate::util::time::{Duration, Instant};
use std::cell::RefCell;

use crate::render::batch::{BatchRenderer, BatchTexture, CameraUniform, InstanceBufferPool};
use crate::render::bit_font::BitFont;
use crate::render::gpu::GpuContext;
use crate::render::hud_paint::Material;

use super::state::FrameTimer;
pub use panel::MatchSample;
use panel::{DOT, GREEN, HOT, PanelStats, Part, TRACK, WARM};
use view::PanelView;

/// The gap between the panel and the battlefield's or window's top and left
/// edges, and below it to the match's messages, in font pixels.
pub const EDGE: f32 = 4.0;
/// The card's inset from its text and the tinted header band above the first
/// row, in font pixels.
const PAD_X: f32 = 6.0;
const PAD_Y: f32 = 4.0;
const HEADER_RULE: f32 = 2.0;
const SHADOW_OFFSET: f32 = 2.0;
/// The card's colours: a near-black green ground, a brighter rim, a lifted
/// header and the hairlines between sections.
const CARD_SHADOW: [u8; 4] = [0, 0, 0, 120];
const CARD_RIM: [u8; 4] = [48, 116, 54, 255];
const CARD_GROUND: [u8; 4] = [5, 14, 8, 238];
const CARD_HEADER: [u8; 4] = [13, 30, 15, 248];
const CARD_RULE: [u8; 4] = [34, 70, 36, 210];
const CARD_ACCENT: [u8; 4] = [62, 216, 48, 255];
/// A core bar, in font pixels: its width, the gap to the next, its height and
/// its drop below the row's text top.
const BAR_WIDTH: f32 = 6.0;
const BAR_GAP: f32 = 2.0;
const BAR_HEIGHT: f32 = 12.0;
const BAR_DROP: f32 = 2.0;
const ELLIPSIS: &str = "...";
const POOL_KEY: &str = "window_fps";

pub struct PerformanceOverlay {
    visible: bool,
    /// The frame owner keeps the GPU timer running while it probes the first
    /// match frames of a GPU that draws from the system's memory
    /// (`presentation::render::FramePassLog`), panel or no panel.
    startup_probe: bool,
    /// Whether the panel also draws its Threads and Ticks rows.
    thread_rows: bool,
    /// One white texel, tinted into the card and the core bars.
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
            visible: false,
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
        if self.visible {
            self.frame.borrow_mut().stats.record_render(phases);
        }
    }

    /// Keep the GPU timer running for the frame owner's startup probe.
    pub fn set_startup_probe(&mut self, on: bool) {
        self.startup_probe = on;
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether the shown panel has new figures for the next draw.
    pub fn readings_due(&self, now: Instant) -> bool {
        self.visible && self.frame.borrow_mut().stats.due(now)
    }

    /// The Options page's Performance Stats box.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Ctrl+Alt+F: show or hide the panel; returns whether it is now shown.
    pub fn toggle(&mut self) -> bool {
        self.visible = !self.visible;
        self.visible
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
        if !self.visible {
            return 0;
        }
        self.frame.borrow_mut().message_top
    }

    /// Whether [`encode_at`](Self::encode_at) at `now` will close the current
    /// sampling window and consume a [`MatchSample`]. Callers can skip
    /// collecting per-match counters and CPU time when this returns `false`.
    pub fn sample_due(&self, now: Instant) -> bool {
        self.visible && self.frame.borrow().stats.due(now)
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
            .set_active(self.visible || self.startup_probe || cfg!(feature = "perf"));
        if !self.visible {
            frame.stats = PanelStats::default();
            frame.message_top = 0;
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
        let frame = &mut *frame;
        let mut rows = panel::rows(&frame.stats.shown, self.thread_rows);
        let bottom = layout_rows(font, &mut rows, placement, &mut frame.view);
        frame.message_top = if over_battlefield {
            placement.battlefield_rows(bottom)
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
        // the runs paint in order: the card and bars under the text.
        if let Some((buffer, _)) = frame.pool.get(POOL_KEY) {
            for (material, range) in frame.view.painted().runs() {
                let texture = match material {
                    Material::Solid => &self.white,
                    Material::Glyphs => font.atlas(),
                    // The panel has no pictures, nor any shell skin.
                    Material::Pictures
                    | Material::Controls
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

/// Lay `rows` out down from `placement.top` in reading order into `view`, on
/// one translucent card with a lifted header and hairlines between sections,
/// left-aligned at `placement.left`, and return the card's bottom edge. A row
/// too wide narrows as long translations do in VERA's boxes, and [`fit_row`]
/// shortens it only past the tightest squeeze.
fn layout_rows(
    font: &BitFont,
    rows: &mut [Vec<Part>],
    placement: PanelPlacement,
    view: &mut PanelView,
) -> f32 {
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
        .max(1.0);
    let card_height = (rows.len() as f32 * row_height + 2.0 * PAD_Y) * scale;
    let bottom = top + card_height;
    let inner_width = (card_width - 2.0 * scale).max(0.0);
    let inner_height = (card_height - 2.0 * scale).max(0.0);
    // A short shadow, the rim and the glass ground.
    view.solid_rgba(
        [left + SHADOW_OFFSET * scale, top + SHADOW_OFFSET * scale],
        [card_width, card_height],
        CARD_SHADOW,
    );
    view.solid_rgba([left, top], [card_width, card_height], CARD_RIM);
    view.solid_rgba(
        [left + scale, top + scale],
        [inner_width, inner_height],
        CARD_GROUND,
    );
    // The first row sits on a lifted header band under the bright top rule.
    let header_bottom = top + (PAD_Y + row_height) * scale;
    view.solid_rgba(
        [left + scale, top + scale],
        [inner_width, (header_bottom - top - scale).max(0.0)],
        CARD_HEADER,
    );
    view.solid_rgba(
        [left + scale, top + scale],
        [inner_width, HEADER_RULE * scale],
        CARD_ACCENT,
    );
    // Hairlines sit on the row boundaries, inset from the card's sides.
    for index in 1..rows.len() {
        let y = top + (PAD_Y + index as f32 * row_height) * scale;
        view.solid_rgba(
            [left + 3.0 * scale, y],
            [(card_width - 6.0 * scale).max(0.0), scale.max(1.0)],
            CARD_RULE,
        );
    }
    view.solid_rgba(
        [left + 3.0 * scale, bottom - scale],
        [(card_width - 6.0 * scale).max(0.0), scale.max(1.0)],
        CARD_RULE,
    );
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
                            view.solid([bar_x, text_top + BAR_DROP * scale], size, TRACK);
                            let filled = (BAR_HEIGHT * load.clamp(0.0, 100.0) / 100.0)
                                .round()
                                .max(1.0);
                            let color = if load >= 90.0 {
                                HOT
                            } else if load >= 75.0 {
                                WARM
                            } else {
                                GREEN
                            };
                            view.solid(
                                [bar_x, text_top + (BAR_DROP + BAR_HEIGHT - filled) * scale],
                                [size[0], filled * scale],
                                color,
                            );
                        }
                        x += bars_width(loads.len()) * scale;
                    }
                }
            }
        });
    }
    bottom
}

/// A row's width in font pixels.
fn row_width(font: &BitFont, row: &[Part]) -> f32 {
    row.iter()
        .map(|part| match part {
            Part::Text(text, _) => font.text_width(text) as f32,
            Part::Bars(loads) => bars_width(loads.len()),
        })
        .sum()
}

/// `count` core bars side by side, in font pixels.
fn bars_width(count: usize) -> f32 {
    (count as f32 * (BAR_WIDTH + BAR_GAP) - BAR_GAP).max(0.0)
}

/// Cut the end of a row wider than `max_width` font pixels: its last text
/// drops whole entries from its end, the least costly areas on the Most CPU
/// row, and only then loses characters behind an ellipsis.
fn fit_row(font: &BitFont, row: &mut [Part], max_width: f32) {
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

    /// Lay out and paint as `encode` does: the bottom, and the solid quads.
    fn painted(
        font: &BitFont,
        rows: &mut [Vec<Part>],
        placement: PanelPlacement,
    ) -> (f32, Vec<SpriteInstance>) {
        let mut view = PanelView::new();
        let bottom = layout_rows(font, rows, placement, &mut view);
        let paint = view.paint(font);
        let (material, solids) = paint.runs()[0].clone();
        assert_eq!(material, Material::Solid);
        let solids = solids.start as usize..solids.end as usize;
        (bottom, paint.instances()[solids].to_vec())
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
        let mut row = vec![
            Part::Text("aa".to_owned(), GREEN),
            Part::Bars(vec![50.0]),
            Part::Text("aaaaaaaa".to_owned(), WARM),
        ];
        let fits = row_width(&font, &row) - 9.0;
        fit_row(&font, &mut row, fits);
        assert!(row_width(&font, &row) <= fits);
        let Part::Text(text, _) = &row[2] else {
            panic!("the last part stays text");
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
        let mut row = vec![Part::Text(format!("{two}{DOT}aaaaaa"), GREEN)];
        fit_row(&font, &mut row, font.text_width(&two) as f32 + 1.0);
        assert_eq!(row[0], Part::Text(two, GREEN));
    }

    #[test]
    fn a_row_a_little_too_wide_narrows_instead_of_losing_its_end() {
        let font = crate::render::bit_font::tests::make_vector_test_font();
        let text = "Most CPU:  Objects 38%";
        let natural = font.text_width(text) as f32;
        let mut rows = vec![vec![Part::Text(text.to_owned(), GREEN)]];
        // The card's padding comes out of the text's room, so give the card
        // back the padding and make only the text itself a little too wide.
        let max_width = natural * 0.9 + 2.0 * PAD_X;
        let placement = PanelPlacement {
            left: 0.0,
            top: 0.0,
            scale: 1.0,
            max_width,
        };
        let (_, boxes) = painted(&font, &mut rows, placement);
        assert_eq!(rows[0][0], Part::Text(text.to_owned(), GREEN));
        // The lifted shadow reaches two pixels past the card.
        assert!(
            boxes[0].size[0] <= max_width + 2.0,
            "{} <= {}",
            boxes[0].size[0],
            max_width + 2.0
        );
    }

    #[test]
    fn rows_hang_from_the_top_left_corner_above_the_messages() {
        let font = crate::render::bit_font::tests::make_test_font(&[(u16::from(b'a'), 4)], 3);
        let mut rows = vec![
            vec![Part::Text("aa".to_owned(), GREEN)],
            vec![Part::Text("aaaa".to_owned(), GREEN)],
        ];
        // A 400-pixel battlefield at (100, 50), zoomed 2x.
        let placement = PanelPlacement::top_left(100.0, 50.0, 400.0, 2.0);
        let (bottom, boxes) = painted(&font, &mut rows, placement);
        // EDGE font pixels in from the top and left, one card around both rows.
        let row_height = font.cell_height() + 2.0;
        let card_height = (2.0 * row_height + 2.0 * PAD_Y) * 2.0;
        let card_width = (font.text_width("aaaa") as f32 + 2.0 * PAD_X) * 2.0;
        assert_eq!(boxes[0].position, [112.0, 62.0]);
        assert_eq!(boxes[0].size, [card_width, card_height]);
        assert_eq!(boxes[1].position, [108.0, 58.0]);
        assert_eq!(boxes[1].size, [card_width, card_height]);
        // The ground sits inside the rim on all four sides.
        assert_eq!(boxes[2].position, [110.0, 60.0]);
        assert_eq!(boxes[2].size, [card_width - 4.0, card_height - 4.0]);
        assert_eq!(bottom, 58.0 + card_height);
        // The message list starts an EDGE below the card.
        let message_top = 50.0 + placement.battlefield_rows(bottom) as f32 * 2.0;
        assert_eq!(message_top, bottom + EDGE * 2.0);
    }
}

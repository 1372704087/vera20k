//! The performance panel's figures and the rows they read as. The figures
//! close once a second, so the rows hold still long enough to read;
//! `PerformanceOverlay` lays the rows out and draws them.

use crate::app::diagnostics::core_load::{self, CoreLoadSampler};
use crate::app::diagnostics::state::{RenderPhases, RenderTimingMeter};
use crate::app::diagnostics::thread_load::{ThreadLoadSampler, ThreadLoads};
use crate::app::match_runtime::frame_pacer::LoopCounts;
use crate::i18n::{tr, tr_fill};
use crate::sim::frame_profile::PHASE_COUNT;
use crate::util::time::{Duration, Instant};

/// The colours a theme draws its rows in: the panel's header, labels, values,
/// the hot spots on the Most CPU row, the three loads a core bar takes, the
/// empty part of a track or bar (and how solid it is), the GPU's track and
/// the hairlines between the card's sections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Palette {
    pub(super) header: [u8; 3],
    pub(super) label: [u8; 3],
    pub(super) value: [u8; 3],
    /// The costliest areas first, one colour each, cycling.
    pub(super) areas: [[u8; 3]; 6],
    pub(super) bar_low: [u8; 3],
    pub(super) bar_mid: [u8; 3],
    pub(super) bar_high: [u8; 3],
    pub(super) track: [u8; 4],
    pub(super) gpu: [u8; 3],
    pub(super) rule: [u8; 4],
}

/// The glass theme: the light text, the six hot spots and the faint
/// translucent tracks of the panel's coloured card.
pub(super) const GLASS: Palette = Palette {
    header: [244, 247, 255],
    label: [206, 220, 255],
    value: [244, 247, 255],
    areas: [
        [106, 168, 255],
        [183, 155, 255],
        [79, 227, 210],
        [255, 209, 102],
        [255, 154, 98],
        [255, 122, 184],
    ],
    bar_low: [79, 195, 255],
    bar_mid: [183, 155, 255],
    bar_high: [255, 107, 95],
    track: [176, 196, 255, 56],
    gpu: [63, 214, 198],
    rule: [255, 255, 255, 40],
};

/// The native theme: the plain grey card, where only an overloaded core
/// stands out.
pub(super) const NATIVE: Palette = Palette {
    header: [240, 242, 246],
    label: [158, 166, 178],
    value: [214, 219, 228],
    areas: [
        [240, 242, 246],
        [214, 219, 228],
        [190, 196, 208],
        [170, 177, 190],
        [158, 166, 178],
        [146, 154, 168],
    ],
    bar_low: [190, 196, 208],
    bar_mid: [255, 209, 102],
    bar_high: [255, 107, 95],
    track: [58, 62, 72, 255],
    gpu: [190, 196, 208],
    rule: [58, 62, 72, 255],
};

/// A core bar turns violet from this load and red from the overload one, in
/// both themes.
pub(super) const BAR_MID_LOAD: f32 = 45.0;
pub(super) const BAR_HIGH_LOAD: f32 = 60.0;
/// A core at or above this load breathes in the glass theme.
pub(super) const BAR_BREATHING_LOAD: f32 = 90.0;

const WINDOW: Duration = Duration::from_secs(1);
/// The gap between a row's entries.
pub(super) const DOT: &str = "  ·  ";
/// Areas under this share of the window stay off the Most CPU row.
const MIN_AREA_PERCENT: f32 = 1.0;
/// Room for the object pass's parts beside the costliest drawing.
const MOST_AREAS: usize = 8;

/// The labels of the simulation's frame-profile phases, by
/// `frame_profile::phase` slot.
const SIM_AREAS: [&str; PHASE_COUNT] = [
    "VERA:CpuCommandsIn",
    "VERA:CpuCommands",
    "VERA:CpuTriggers",
    "VERA:CpuShroud",
    "VERA:CpuLighting",
    "VERA:CpuOreGrowth",
    "VERA:CpuBombs",
    "VERA:CpuSuperweapons",
    "VERA:CpuRadiation",
    "VERA:CpuTeamAI",
    "VERA:CpuUnitAI",
    "VERA:CpuPathfinding",
    "VERA:CpuTargeting",
    "VERA:CpuMovement",
    "VERA:CpuFiring",
    "VERA:CpuBuildings",
    "VERA:CpuBullets",
    "VERA:CpuEffects",
    "VERA:CpuWakes",
    "VERA:CpuVision",
    "VERA:CpuCombat",
    "VERA:CpuIonBlasts",
    "VERA:CpuCrates",
    "VERA:CpuProduction",
    "VERA:CpuLateAI",
    "VERA:CpuOverlays",
    "VERA:CpuDebugChecks",
    "VERA:CpuAnims",
    "VERA:CpuScore",
    "VERA:CpuStateHash",
];

/// The labels of the render's phases, in `RenderPhases::spans` order.
const RENDER_AREAS: [&str; RenderPhases::COUNT] = [
    "VERA:CpuDrawSnapshot",
    "VERA:CpuDrawTerrain",
    "VERA:CpuDrawObjects",
    "VERA:CpuDrawWorld",
    "VERA:CpuDrawDebug",
    "VERA:CpuDrawShroud",
    "VERA:CpuDrawUI",
    "VERA:CpuDrawSidebar",
    "VERA:CpuGpuUpload",
    "VERA:CpuDrawLights",
    "VERA:CpuDrawEffects",
    "VERA:CpuDrawCalls",
    "VERA:CpuDriverHandoff",
    "VERA:CpuDrawOther",
];

/// A running match's figures, read when a window closes.
#[derive(Clone, Copy)]
pub struct MatchSample {
    pub units: usize,
    /// `FrameProfile::totals_ns`: frames and nanoseconds per phase.
    pub profile: (u64, [u128; PHASE_COUNT]),
    /// The frame pacer's running counts.
    pub loop_counts: LoopCounts,
}

/// A match's rates over the last window, per second: the simulation frames
/// ticked on the main thread and on the simulation thread, and the event
/// loop's turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LoopRates {
    pub(super) main_ticks: f32,
    pub(super) simulation_ticks: f32,
    pub(super) turns: f32,
}

/// The last closed window's figures.
#[derive(Default)]
pub(super) struct Shown {
    pub(super) frame_ms: f32,
    pub(super) tps: Option<f32>,
    pub(super) units: Option<usize>,
    /// The costliest areas first: their labels and percent of the window's
    /// wall time.
    pub(super) areas: Vec<(&'static str, f32)>,
    pub(super) core_loads: Option<Vec<f32>>,
    /// The cores the process may use and the system's
    /// (`core_load::allowed_cores`).
    pub(super) allowed_cores: Option<(u32, u32)>,
    pub(super) threads: Option<ThreadLoads>,
    pub(super) loop_rates: Option<LoopRates>,
    /// The GPU's mean time on each of VERA's frames, in milliseconds.
    pub(super) gpu_ms: Option<f32>,
}

/// The open window. Reset while the panel is hidden, so showing it measures
/// afresh instead of averaging over the hidden time.
#[derive(Default)]
pub(super) struct PanelStats {
    window_start: Option<Instant>,
    render: RenderTimingMeter,
    sim_baseline: Option<(u64, [u128; PHASE_COUNT])>,
    loop_baseline: Option<LoopCounts>,
    cores: CoreLoadSampler,
    threads: ThreadLoadSampler,
    pub(super) shown: Shown,
}

impl PanelStats {
    pub(super) fn record_render(&mut self, phases: RenderPhases) {
        self.render.record(phases);
    }

    /// Whether the window has run its second; the first draw after showing
    /// closes one at once, so the first row has figures straight away.
    pub(super) fn due(&self, now: Instant) -> bool {
        self.window_start
            .is_none_or(|start| now.duration_since(start) >= WINDOW)
    }

    /// `simulation_cpu` is the simulation thread's CPU time as its host last
    /// heard it (`SimHost::simulation_thread_cpu`).
    pub(super) fn close_window(
        &mut self,
        now: Instant,
        frame_ms: f32,
        tps: Option<f32>,
        sample: Option<MatchSample>,
        simulation_cpu: Duration,
        gpu_ms: Option<f32>,
    ) {
        let wall = self
            .window_start
            .replace(now)
            .map(|start| now.duration_since(start));
        let render = std::mem::take(&mut self.render).totals();
        let sim_spans = sample
            .zip(self.sim_baseline)
            .and_then(|(sample, before)| profile_delta(before, sample.profile));
        self.sim_baseline = sample.map(|sample| sample.profile);
        let loop_counts = sample
            .zip(self.loop_baseline)
            .and_then(|(sample, before)| sample.loop_counts.since(before));
        self.loop_baseline = sample.map(|sample| sample.loop_counts);
        self.shown = Shown {
            frame_ms,
            tps,
            units: sample.map(|sample| sample.units),
            areas: wall.map_or_else(Vec::new, |wall| most_cpu(wall, sim_spans.as_ref(), &render)),
            core_loads: self.cores.sample(),
            allowed_cores: core_load::allowed_cores(),
            threads: self.threads.sample(now, simulation_cpu),
            loop_rates: wall
                .zip(loop_counts)
                .and_then(|(wall, counts)| loop_rates(wall, counts)),
            gpu_ms,
        };
    }
}

/// Nanoseconds per phase between two profile readings, or `None` when the
/// profile started over in between (another match, or measurement restarted).
fn profile_delta(
    (before_frames, before): (u64, [u128; PHASE_COUNT]),
    (frames, now): (u64, [u128; PHASE_COUNT]),
) -> Option<[u128; PHASE_COUNT]> {
    if frames < before_frames {
        return None;
    }
    let mut spans = [0; PHASE_COUNT];
    for ((span, now), before) in spans.iter_mut().zip(now).zip(before) {
        *span = now.checked_sub(before)?;
    }
    Some(spans)
}

/// `counts` over `wall`, per second.
fn loop_rates(wall: Duration, counts: LoopCounts) -> Option<LoopRates> {
    let seconds = wall.as_secs_f64();
    let rate = |count: u64| (count as f64 / seconds) as f32;
    (seconds > 0.0).then(|| LoopRates {
        main_ticks: rate(counts.inline_frames),
        simulation_ticks: rate(counts.lent_frames),
        turns: rate(counts.turns),
    })
}

/// The simulation and render areas that took the most of `wall`.
fn most_cpu(
    wall: Duration,
    sim: Option<&[u128; PHASE_COUNT]>,
    render: &[Duration; RenderPhases::COUNT],
) -> Vec<(&'static str, f32)> {
    let wall_ns = wall.as_nanos().max(1) as f64;
    let sim = sim
        .into_iter()
        .flat_map(|spans| SIM_AREAS.into_iter().zip(spans.iter().copied()));
    let render = RENDER_AREAS
        .into_iter()
        .zip(render.iter().map(Duration::as_nanos));
    let mut areas: Vec<_> = sim
        .chain(render)
        .map(|(name, ns)| (name, (ns as f64 * 100.0 / wall_ns) as f32))
        .filter(|&(_, percent)| percent >= MIN_AREA_PERCENT)
        .collect();
    areas.sort_by(|a, b| b.1.total_cmp(&a.1));
    areas.truncate(MOST_AREAS);
    areas
}

/// One of the panel's rows, as the card's sections lay them out.
#[derive(Debug, PartialEq)]
pub(super) enum Row {
    /// The frame's rates: the FPS figure at the card's left, its unit beside
    /// it, and the frame's other readings at the card's right.
    Rates {
        fps: String,
        unit: String,
        readings: Vec<Reading>,
    },
    /// A label, and the hot spots that took the most of the last second:
    /// three to a line, each with its share's track under its reading.
    Spots { label: String, spots: Vec<Spot> },
    /// A label, one bar per core, and the loads' average at the card's right.
    Cores {
        label: String,
        loads: Vec<f32>,
        summary: String,
    },
    /// A label and its readings on one line.
    Line { label: String, parts: Vec<Reading> },
    /// A label, one track across the card and its reading at the right end.
    Gauge {
        label: String,
        load: f32,
        color: [u8; 3],
        reading: String,
    },
}

impl Row {
    /// The label the row draws in the card's label column, when it has one.
    pub(super) fn label(&self) -> Option<&str> {
        match self {
            Row::Rates { .. } => None,
            Row::Spots { label, .. }
            | Row::Cores { label, .. }
            | Row::Line { label, .. }
            | Row::Gauge { label, .. } => Some(label),
        }
    }
}

/// A hot spot on the Most CPU section: the area, its share of the last
/// second, the colour it draws in and how full its track is.
#[derive(Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) name: String,
    pub(super) value: String,
    pub(super) color: [u8; 3],
    pub(super) share: f32,
}

/// One stretch of a row's readings: its text and the colour it draws in.
#[derive(Debug, PartialEq)]
pub(super) struct Reading {
    pub(super) text: String,
    pub(super) color: [u8; 3],
}

/// The hot spots the Most CPU section shows: two lines of three.
pub(super) const SPOTS: usize = 6;

/// The panel's rows in the language in use ([`crate::i18n`]): the rates, the
/// hot spots, the cores, the GPU, and with `thread_rows` (the Thread Stats
/// key) the Threads and a match's Ticks. `compact` leaves the rates alone.
/// The rows are drawn in `palette`.
pub(super) fn rows(shown: &Shown, thread_rows: bool, palette: &Palette, compact: bool) -> Vec<Row> {
    let mut rows = vec![rates(shown, palette)];
    if compact {
        return rows;
    }
    if !shown.areas.is_empty() {
        let spots = shown
            .areas
            .iter()
            .take(SPOTS)
            .enumerate()
            .map(|(rank, &(key, percent))| Spot {
                name: tr(key).to_owned(),
                value: format!("{percent:.0}%"),
                color: palette.areas[rank % palette.areas.len()],
                share: (percent / 100.0).clamp(0.0, 1.0),
            })
            .collect();
        rows.push(Row::Spots {
            label: tr("VERA:FpsPanelMostCpu").to_owned(),
            spots,
        });
    }
    if let Some(loads) = shown.core_loads.as_ref().filter(|loads| !loads.is_empty()) {
        let average = format!("{:.0}", loads.iter().sum::<f32>() / loads.len() as f32);
        let mut summary = tr_fill("VERA:FpsPanelAverage", &[("percent", &average)]);
        // Only when the system holds the game to fewer cores than it has.
        if let Some((allowed, total)) = shown
            .allowed_cores
            .filter(|(allowed, total)| allowed < total)
        {
            let note = tr_fill(
                "VERA:FpsPanelCoresAllowed",
                &[
                    ("allowed", &allowed.to_string()),
                    ("total", &total.to_string()),
                ],
            );
            summary.push_str(&format!("{DOT}{note}"));
        }
        rows.push(Row::Cores {
            label: tr("VERA:FpsPanelCores").to_owned(),
            loads: loads.clone(),
            summary,
        });
    }
    // Which of the game's threads the cores' load is: a share of one core
    // each, so the rest of the threads together can pass 100.
    if let Some(threads) = shown.threads.filter(|_| thread_rows) {
        let load = |key, percent: f32| tr_fill(key, &[("percent", &format!("{percent:.0}"))]);
        rows.push(Row::Line {
            label: tr("VERA:FpsPanelThreads").to_owned(),
            parts: vec![
                Reading {
                    text: load("VERA:FpsPanelMainThread", threads.main),
                    color: palette.value,
                },
                Reading {
                    text: format!(
                        "{DOT}{}",
                        load("VERA:FpsPanelSimThread", threads.simulation)
                    ),
                    color: palette.value,
                },
                Reading {
                    text: format!("{DOT}{}", load("VERA:FpsPanelOtherThreads", threads.others)),
                    color: palette.value,
                },
            ],
        });
    }
    // Where a match's ticks ran, and how often the event loop turned.
    if let Some(rates) = shown.loop_rates.filter(|_| thread_rows) {
        let count = |key, rate: f32| tr_fill(key, &[("count", &thousands(rate.round() as usize))]);
        rows.push(Row::Line {
            label: tr("VERA:FpsPanelTicks").to_owned(),
            parts: vec![
                Reading {
                    text: count("VERA:FpsPanelTicksMain", rates.main_ticks),
                    color: palette.value,
                },
                Reading {
                    text: format!(
                        "{DOT}{}",
                        count("VERA:FpsPanelTicksSim", rates.simulation_ticks)
                    ),
                    color: palette.value,
                },
                Reading {
                    text: format!("{DOT}{}", count("VERA:FpsPanelLoopTurns", rates.turns)),
                    color: palette.value,
                },
            ],
        });
    }
    // The GPU's busy share of the time between frames, on one track across
    // the card, then its time per frame at the track's right end.
    let frame_ms = Some(shown.frame_ms).filter(|ms| ms.is_finite() && *ms > 0.0);
    if let Some((gpu_ms, frame_ms)) = shown.gpu_ms.zip(frame_ms) {
        let load = (gpu_ms * 100.0 / frame_ms).min(100.0);
        let percent = tr_fill(
            "VERA:FpsPanelGpuLoad",
            &[("percent", &format!("{load:.0}"))],
        );
        let time = tr_fill("VERA:FpsPanelFrameTime", &[("ms", &milliseconds(gpu_ms))]);
        rows.push(Row::Gauge {
            label: tr("VERA:FpsPanelGpu").to_owned(),
            load,
            color: palette.gpu,
            reading: format!("{percent}{DOT}{time}"),
        });
    }
    rows
}

/// The card's header: the FPS figure and its unit, then the frame's other
/// readings, the ones the header has figures for.
fn rates(shown: &Shown, palette: &Palette) -> Row {
    let frame_ms = shown.frame_ms;
    let (fps, mut readings) = if frame_ms.is_finite() && frame_ms > 0.0 {
        (
            format!("{:.0}", 1000.0 / frame_ms),
            vec![Reading {
                text: tr_fill("VERA:FpsPanelFrameTime", &[("ms", &milliseconds(frame_ms))]),
                color: palette.value,
            }],
        )
    } else {
        ("--".to_owned(), Vec::new())
    };
    if let Some(tps) = shown.tps {
        readings.push(Reading {
            text: tr_fill("VERA:FpsPanelSim", &[("tps", &format!("{tps:.0}"))]),
            color: palette.value,
        });
    }
    if let Some(units) = shown.units {
        readings.push(Reading {
            text: tr_fill("VERA:FpsPanelUnits", &[("count", &thousands(units))]),
            color: palette.value,
        });
    }
    Row::Rates {
        fps,
        unit: tr("VERA:FpsPanelFpsUnit").to_owned(),
        readings,
    }
}

/// The colour a bar's load draws in: the theme's low colour under half, its
/// middle one up to the overload, and its hot one from there.
pub(super) fn bar_color(palette: &Palette, load: f32) -> [u8; 3] {
    if load >= BAR_HIGH_LOAD {
        palette.bar_high
    } else if load >= BAR_MID_LOAD {
        palette.bar_mid
    } else {
        palette.bar_low
    }
}

/// `ms` with one decimal under 10 and none from there.
fn milliseconds(ms: f32) -> String {
    if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

#[cfg(all(test, tests_app_leaf))]
mod tests {
    use super::*;

    fn text(reading: &Reading) -> &str {
        &reading.text
    }

    /// A row's readings as one string, for the rows that have them.
    fn readings(row: &Row) -> String {
        match row {
            Row::Rates {
                fps,
                unit,
                readings,
            } => format!(
                "{fps}{unit}|{}",
                readings.iter().map(text).collect::<Vec<_>>().join("|")
            ),
            Row::Line { parts, .. } => parts.iter().map(text).collect::<Vec<_>>().join(""),
            Row::Cores { summary, .. } => summary.clone(),
            Row::Gauge { reading, .. } => reading.clone(),
            Row::Spots { spots, .. } => spots
                .iter()
                .map(|spot| format!("{} {}", spot.name, spot.value))
                .collect::<Vec<_>>()
                .join("|"),
        }
    }

    #[test]
    fn panel_rows_read_rates_costliest_areas_and_cores() {
        let shown = Shown {
            frame_ms: 1000.0 / 60.0,
            tps: Some(30.0),
            units: Some(12_345),
            areas: vec![
                ("VERA:CpuMovement", 38.4),
                ("VERA:CpuDrawWorld", 27.0),
                ("VERA:CpuVision", 11.0),
            ],
            core_loads: Some(vec![90.0, 10.0]),
            ..Shown::default()
        };
        let rows = rows(&shown, false, &GLASS, false);
        // The header leads with the rate, then the rest of the frame.
        assert_eq!(
            rows[0],
            Row::Rates {
                fps: "60".to_owned(),
                unit: "FPS".to_owned(),
                readings: vec![
                    Reading {
                        text: "17 ms".to_owned(),
                        color: GLASS.value
                    },
                    Reading {
                        text: "Sim 30 TPS".to_owned(),
                        color: GLASS.value
                    },
                    Reading {
                        text: "Units 12,345".to_owned(),
                        color: GLASS.value
                    },
                ],
            }
        );
        // One hot spot per area, in the hot spots' colours, its track as
        // full as its share.
        assert_eq!(
            rows[1],
            Row::Spots {
                label: "CPU".to_owned(),
                spots: vec![
                    Spot {
                        name: "Movement".to_owned(),
                        value: "38%".to_owned(),
                        color: GLASS.areas[0],
                        share: 0.384,
                    },
                    Spot {
                        name: "Draw world".to_owned(),
                        value: "27%".to_owned(),
                        color: GLASS.areas[1],
                        share: 0.27,
                    },
                    Spot {
                        name: "Vision".to_owned(),
                        value: "11%".to_owned(),
                        color: GLASS.areas[2],
                        share: 0.11,
                    },
                ],
            }
        );
        assert_eq!(
            rows[2],
            Row::Cores {
                label: "Cores".to_owned(),
                loads: vec![90.0, 10.0],
                summary: "avg 50%".to_owned(),
            }
        );
        assert_eq!(rows.len(), 3);
        // The compact panel shows the header alone.
        let compact = super::rows(&shown, false, &GLASS, true);
        assert_eq!(compact.len(), 1);
        assert_eq!(compact[0], rows[0]);
        // Shell screens: no match figures, no measured areas or cores yet.
        let shell = super::rows(
            &Shown {
                frame_ms: 4.0,
                ..Shown::default()
            },
            false,
            &GLASS,
            false,
        );
        assert_eq!(readings(&shell[0]), "250FPS|4.0 ms");
    }

    #[test]
    fn the_gpu_row_is_one_track_across_the_card() {
        let gpu = |gpu_ms, frame_ms| {
            rows(
                &Shown {
                    frame_ms,
                    gpu_ms: Some(gpu_ms),
                    ..Shown::default()
                },
                false,
                &GLASS,
                false,
            )
            .pop()
            .expect("a first row")
        };
        assert_eq!(
            gpu(5.0, 20.0),
            Row::Gauge {
                label: "GPU".to_owned(),
                load: 25.0,
                color: GLASS.gpu,
                reading: "25%  ·  5.0 ms".to_owned(),
            }
        );
        // A GPU-bound frame fills the track, and no frame rate yet means no
        // GPU row.
        let Row::Gauge { load, .. } = gpu(30.0, 20.0) else {
            panic!("the GPU row is a gauge");
        };
        assert_eq!(load, 100.0);
        assert!(!matches!(gpu(5.0, f32::NAN), Row::Gauge { .. }));
    }

    /// Every row's text with the thread rows on.
    fn rows_of(shown: Shown) -> Vec<String> {
        rows(&shown, true, &GLASS, false)
            .iter()
            .map(|row| {
                let label = row
                    .label()
                    .map(|label| format!("{label}:  "))
                    .unwrap_or_default();
                format!("{label}{}", readings(row))
            })
            .collect()
    }

    #[test]
    fn every_panel_label_has_english_text() {
        let rows = rows_of(Shown {
            frame_ms: f32::NAN,
            tps: Some(30.0),
            areas: SIM_AREAS
                .iter()
                .chain(&RENDER_AREAS)
                .map(|&key| (key, 1.0))
                .collect(),
            core_loads: Some(vec![40.0]),
            allowed_cores: Some((1, 2)),
            threads: Some(ThreadLoads {
                main: 1.0,
                simulation: 1.0,
                others: 1.0,
            }),
            loop_rates: Some(LoopRates {
                main_ticks: 1.0,
                simulation_ticks: 1.0,
                turns: 1.0,
            }),
            ..Shown::default()
        });
        assert_eq!(rows[0], "--FPS|Sim 30 TPS");
        assert_eq!(
            rows[1],
            "CPU:  Commands in 1%|Commands 1%|Triggers 1%|Shroud 1%|Lighting 1%|Ore growth 1%"
        );
        assert_eq!(rows[2], "Cores:  avg 40%  ·  1 of 2 allowed");
        assert_eq!(rows.len(), 5);
        for text in &rows {
            assert!(!text.contains("MISSING:"), "{text}");
        }
    }

    /// The rows that say which thread a full core is: each thread's share
    /// of one core, where a match's ticks ran, and the cores the system
    /// allows when it holds some back. The thread rows show only while
    /// their own key has them on.
    #[test]
    fn thread_and_tick_rows_say_which_thread_does_the_work() {
        let counts = |inline_frames, lent_frames, turns| LoopCounts {
            inline_frames,
            lent_frames,
            turns,
        };
        // 1.5 seconds: 21 ticks here, none lent, 1,860 loop turns.
        let rates = counts(121, 40, 2_860)
            .since(counts(100, 40, 1_000))
            .and_then(|counts| loop_rates(Duration::from_millis(1_500), counts));
        let shown = Shown {
            frame_ms: 50.0,
            core_loads: Some(vec![100.0, 10.0]),
            allowed_cores: Some((1, 8)),
            threads: Some(ThreadLoads {
                main: 96.6,
                simulation: 0.0,
                others: 112.0,
            }),
            loop_rates: rates,
            ..Shown::default()
        };
        assert_eq!(super::rows(&shown, false, &GLASS, false).len(), 2);
        let rows = rows_of(shown);
        assert_eq!(rows[1], "Cores:  avg 55%  ·  1 of 8 allowed");
        assert_eq!(
            rows[2],
            "Threads:  Main 97%  ·  Simulation 0%  ·  Others 112%"
        );
        assert_eq!(
            rows[3],
            "Ticks:  14 on main  ·  0 on simulation  ·  1,240 loop turns"
        );
        // Every core allowed: nothing to say. A pacer that started over: no row.
        let rows = rows_of(Shown {
            frame_ms: 50.0,
            core_loads: Some(vec![100.0, 10.0]),
            allowed_cores: Some((8, 8)),
            loop_rates: counts(0, 0, 0)
                .since(counts(100, 40, 1_000))
                .and_then(|counts| loop_rates(Duration::from_secs(1), counts)),
            ..Shown::default()
        });
        assert_eq!(rows, ["20FPS|50 ms", "Cores:  avg 55%"]);
    }

    #[test]
    fn world_drawing_parts_show_under_their_own_labels() {
        let mut meter = RenderTimingMeter::default();
        meter.record(RenderPhases {
            snapshot: Duration::from_millis(50),
            terrain: Duration::from_millis(100),
            objects: Duration::from_millis(300),
            world: Duration::from_millis(200),
            other: Duration::from_millis(20),
            ..RenderPhases::default()
        });
        let areas = most_cpu(Duration::from_secs(1), None, &meter.totals());
        assert_eq!(
            areas,
            [
                ("VERA:CpuDrawObjects", 30.0),
                ("VERA:CpuDrawWorld", 20.0),
                ("VERA:CpuDrawTerrain", 10.0),
                ("VERA:CpuDrawSnapshot", 5.0),
                ("VERA:CpuDrawOther", 2.0)
            ]
        );
        let shown = Shown {
            frame_ms: 20.0,
            areas,
            ..Shown::default()
        };
        let Row::Spots { spots, .. } = &rows(&shown, false, &GLASS, false)[1] else {
            panic!("the hot spots are their own section");
        };
        let labels: Vec<_> = spots
            .iter()
            .map(|spot| format!("{} {}", spot.name, spot.value))
            .collect();
        assert_eq!(
            labels,
            [
                "Draw objects 30%",
                "Draw world 20%",
                "Draw terrain 10%",
                "Frame snapshot 5%",
                "Draw other 2%"
            ]
        );
    }

    #[test]
    fn most_cpu_ranks_sim_and_render_areas_and_skips_a_restarted_profile() {
        let mut sim = [0u128; PHASE_COUNT];
        sim[crate::sim::frame_profile::phase::MOVEMENT] = 300_000_000;
        sim[crate::sim::frame_profile::phase::VISION] = 5_000_000;
        let mut render = [Duration::ZERO; RenderPhases::COUNT];
        render[3] = Duration::from_millis(200);
        render[12] = Duration::from_millis(400);
        render[13] = Duration::from_millis(5);
        assert_eq!(
            most_cpu(Duration::from_secs(1), Some(&sim), &render),
            [
                ("VERA:CpuDriverHandoff", 40.0),
                ("VERA:CpuMovement", 30.0),
                ("VERA:CpuDrawWorld", 20.0)
            ]
        );
        let later = sim.map(|ns| ns + 1);
        assert_eq!(profile_delta((10, sim), (5, later)), None);
        assert_eq!(profile_delta((10, later), (12, sim)), None);
        assert_eq!(
            profile_delta((10, sim), (12, later)),
            Some([1; PHASE_COUNT])
        );
    }
}

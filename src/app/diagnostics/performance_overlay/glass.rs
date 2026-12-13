//! The glass ground the performance panel's rows sit on: the battlefield
//! under the card, blurred, tinted, lit and framed.
//!
//! The whole card is one RGBA picture the size of the card, drawn as a single
//! quad under the rows, so its rounded corners, rim and light are plain pixel
//! work here and nothing new reaches the GPU pipelines. Presentation only.
//!
//! The blur comes from [`crate::render::cpu_blur`]: the battlefield read back
//! around the card is averaged down to a small picture, blurred there, and
//! scaled back up bilinearly, which costs a few thousand texels whatever the
//! window is. The read-back reaches [`MARGIN`] design pixels past the card on
//! every side, so its edges refract the battlefield beside them instead of
//! smearing their own rim inward. The picture follows the design's CSS: its
//! backdrop filter, its 158 degree wash, its radial top light, its inset
//! light and its 152 degree rim.

use crate::render::cpu_blur;

/// How far below the window's own size the battlefield is averaged before it
/// is blurred. Four window pixels per texel, three box passes of radius six:
/// a soft Gaussian-like blur of about 26 window pixels, close to the design's
/// `blur(30px)`.
const DOWNSCALE: usize = 4;
const BLUR_PASSES: usize = 3;
const BLUR_RADIUS: usize = 6;
/// How far past the card the battlefield is read, in design pixels: the
/// blur's reach, so what shows at the card's edge comes from outside it.
const MARGIN: f32 = 60.0;
/// The rim's width, in design pixels.
const RIM: f32 = 1.5;
/// The tint the ground is drawn in where no battlefield has been read back.
const UNREAD: [u8; 3] = [20, 24, 52];
/// The design's backdrop filter on the battlefield under the card:
/// `saturate(220%) brightness(1.08)`.
const SATURATE: f32 = 2.2;
const BRIGHTEN: f32 = 1.08;
/// The top light: its colour, its share at the middle of the card's top edge,
/// how far down the card it reaches, how much of its radius it fades over and
/// how much of it the animation keeps.
const GLOW_COLOR: [u8; 3] = [124, 164, 255];
const GLOW: f32 = 0.30;
const GLOW_REACH: f32 = 0.48;
const GLOW_FADE: f32 = 0.72;
const GLOW_PERIOD: f32 = 6.0;
const GLOW_FLOOR: f32 = 0.62;
/// The inset light along the card's top edge, weaker down its sides: its
/// colour, its share at the edge and how far in it reaches, in design pixels.
const INSET_COLOR: [u8; 3] = [130, 160, 255];
const INSET: f32 = 0.16;
const INSET_REACH: f32 = 16.0;
/// How fast the rim's bright spot travels around the card, in turns a second,
/// and how wide it is, in turns.
const SPOT_SPEED: f32 = 0.11;
const SPOT_WIDTH: f32 = 0.07;
/// The share the travelling spot adds to the rim's alpha.
const SPOT_GAIN: f32 = 0.5;

/// The card's ground: a blue-to-violet wash at 158 degrees, in sRGB bytes and
/// alpha in 255ths, by share of the way down the gradient.
const GROUND: [(f32, [u8; 4]); 3] = [
    (0.0, [98, 134, 255, 97]),
    (0.44, [26, 30, 72, 77]),
    (1.0, [164, 116, 255, 77]),
];
/// The rim: cyan through blue and violet to pink at 152 degrees.
const RIM_COLORS: [(f32, [u8; 4]); 4] = [
    (0.0, [150, 226, 255, 224]),
    (0.30, [124, 146, 255, 97]),
    (0.58, [190, 132, 255, 87]),
    (1.0, [255, 172, 222, 148]),
];

/// One blob of the card's own colour field: soft light the glass carries where
/// the battlefield behind it has little to refract. Its colour, its strength
/// at the middle, its middle in shares of the card, its reach in shares of the
/// card's width, how far it wanders and how long a wander takes.
struct Aurora {
    color: [u8; 3],
    share: f32,
    at: [f32; 2],
    reach: f32,
    drift: [f32; 2],
    period: f32,
}

/// A dark battlefield — the sky, the shroud — leaves the card a plain slab.
/// These blobs stand in for the wallpaper the design's glass had behind it,
/// and fade out as the battlefield under the card gains light of its own.
const AURORA: [Aurora; 3] = [
    Aurora {
        color: [96, 132, 255],
        share: 0.50,
        at: [0.20, 0.28],
        reach: 0.62,
        drift: [0.05, 0.03],
        period: 11.0,
    },
    Aurora {
        color: [158, 104, 255],
        share: 0.44,
        at: [0.74, 0.66],
        reach: 0.66,
        drift: [-0.06, 0.02],
        period: 13.0,
    },
    Aurora {
        color: [72, 198, 210],
        share: 0.26,
        at: [0.88, 0.16],
        reach: 0.44,
        drift: [0.03, -0.04],
        period: 9.0,
    },
];
/// A soft sheen the light slides across the card on, as it does across glass:
/// its colour, its strength, where its middle crosses the card in shares of
/// the card's width and how wide it is.
const SHEEN_COLOR: [u8; 3] = [232, 242, 255];
const SHEEN: f32 = 0.17;
const SHEEN_AT: f32 = 0.30;
const SHEEN_WIDTH: f32 = 0.15;
/// The battlefield's mean brightness under the card, in 255ths, at or above
/// which the blobs are off: its own colours already fill the glass. Below
/// [`AURORA_DARK`] they are at full strength.
const AURORA_LIT: f32 = 120.0;
const AURORA_DARK: f32 = 20.0;

/// The battlefield read back around the card: the window's BGRA pixels, the
/// region's size and where the card's top-left corner sits in it.
pub(super) struct Backdrop<'a> {
    pub(super) pixels: &'a [u8],
    pub(super) size: (usize, usize),
    pub(super) at: (isize, isize),
}

/// How far past the card the battlefield is read for its blur, in window
/// pixels.
pub(super) fn margin(scale: f32) -> u32 {
    (MARGIN * scale).round().max(0.0) as u32
}

/// Paint the card into `out` (RGBA, `width` by `height`, straight alpha):
/// `radius` its corner radius and `scale` its design pixels per window pixel,
/// `backdrop` the BGRA battlefield around it, when one has been read back,
/// and `time` the seconds the panel has been shown, which moves the rim's
/// bright spot and breathes the top light.
pub(super) fn compose(
    out: &mut Vec<u8>,
    width: usize,
    height: usize,
    radius: f32,
    scale: f32,
    backdrop: Option<&Backdrop>,
    time: f32,
) {
    out.clear();
    if width == 0 || height == 0 {
        return;
    }
    out.resize(width * height * 4, 0);
    let small = backdrop.map(|backdrop| {
        let (small_width, small_height) =
            (small_side(backdrop.size.0), small_side(backdrop.size.1));
        let pixels = cpu_blur::blurred(
            backdrop.pixels,
            backdrop.size,
            (small_width, small_height),
            BLUR_PASSES,
            BLUR_RADIUS,
        )
        // The read-back battlefield is BGRA; the card is RGBA.
        .into_iter()
        .map(|[blue, green, red]| filtered([red, green, blue]))
        .collect::<Vec<_>>();
        (
            pixels,
            small_width,
            small_height,
            backdrop.at,
            backdrop.size,
        )
    });
    let (half_width, half_height) = (width as f32 / 2.0, height as f32 / 2.0);
    let radius = radius.clamp(0.0, half_width.min(half_height));
    let lit = small
        .as_ref()
        .map(|(pixels, _, _, _, _)| mean_luma(pixels))
        .unwrap_or(0.0);
    let aurora = ((AURORA_LIT - lit) / (AURORA_LIT - AURORA_DARK)).clamp(0.0, 1.0);
    let blobs = AURORA.map(|blob| {
        let wander = (time * std::f32::consts::TAU / blob.period).sin();
        (
            [
                blob.at[0] + blob.drift[0] * wander,
                blob.at[1] + blob.drift[1] * wander,
            ],
            blob,
        )
    });
    let ground_axis = axis(158.0, half_width, half_height);
    let rim_axis = axis(152.0, half_width, half_height);
    let rim_width = (RIM * scale).max(1.0);
    let glow_box = (GLOW_REACH * height as f32).max(1.0);
    let glow = GLOW
        * (GLOW_FLOOR
            + (1.0 - GLOW_FLOOR)
                * (0.5 + 0.5 * (time * std::f32::consts::TAU / GLOW_PERIOD).sin()));
    let inset_reach = (INSET_REACH * scale).max(1.0);
    let spot = (time * SPOT_SPEED).fract();
    for y in 0..height {
        for x in 0..width {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // The rounded rectangle's signed distance, as `scaled_copy.wgsl`
            // frames its own copies.
            let qx = (px - half_width).abs() - (half_width - radius);
            let qy = (py - half_height).abs() - (half_height - radius);
            let outside = qx.max(qy).max(0.0).hypot(qx.min(qy).max(0.0));
            let distance = outside + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - distance).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let inner = (0.5 - (distance + rim_width)).clamp(0.0, 1.0);
            let rim_share = ((cover - inner) / cover).clamp(0.0, 1.0);

            let base = match &small {
                Some((pixels, small_width, small_height, at, size)) => upscaled(
                    pixels,
                    *small_width,
                    *small_height,
                    (px + at.0 as f32) / size.0 as f32,
                    (py + at.1 as f32) / size.1 as f32,
                ),
                None => UNREAD,
            };
            let ground = gradient(&GROUND, share(ground_axis, px, py, half_width, half_height));
            let mut color = mix(
                base,
                [ground[0], ground[1], ground[2]],
                f32::from(ground[3]),
            );
            // The card's own light, where the battlefield has none to lend it:
            // soft blobs at their middles, gone by their reach.
            if aurora > 0.0 {
                let (across, down) = (px / width as f32, py / height as f32);
                for (at, blob) in &blobs {
                    let from =
                        ((across - at[0]).powi(2) + (down - at[1]).powi(2)).sqrt() / blob.reach;
                    let fall = (1.0 - from).max(0.0);
                    let share = blob.share * fall * fall * aurora;
                    if share > 0.0 {
                        color = mix(color, blob.color, share * 255.0);
                    }
                }
            }
            // The top light: a radial wash over the card's upper part, at its
            // full width and fading to nothing by its radius.
            if py < glow_box {
                let across = (px - half_width) / (1.2 * width as f32);
                let down = py / glow_box;
                let from_centre = (across * across + down * down).sqrt();
                let share = glow * (1.0 - from_centre / GLOW_FADE).max(0.0);
                if share > 0.0 {
                    color = mix(color, GLOW_COLOR, share * 255.0);
                }
            }
            // The inset light: strongest along the top edge, half as strong
            // down the two sides.
            let top = (1.0 - py / inset_reach).max(0.0);
            let side = (1.0 - px.min(width as f32 - px) / inset_reach).max(0.0) * 0.5;
            let inset = INSET * top.max(side).powi(2);
            if inset > 0.0 {
                color = mix(color, INSET_COLOR, inset * 255.0);
            }
            // The sheen: a wide, soft band the light crosses the card on.
            let band = (px / width as f32) * 0.82 + (py / height as f32) * 0.30;
            let from_band = (band - SHEEN_AT) / SHEEN_WIDTH;
            let sheen = SHEEN * (-(from_band * from_band)).exp();
            if sheen > 0.01 {
                color = mix(color, SHEEN_COLOR, sheen * 255.0);
            }
            if rim_share > 0.0 {
                let mut rim = gradient(
                    &RIM_COLORS,
                    share(rim_axis, px, py, half_width, half_height),
                );
                // The spot is where the rim's own angle from the card's centre
                // is nearest the travelling one's.
                let turn = (py - half_height).atan2(px - half_width) / std::f32::consts::TAU;
                // The signed share of a turn from the spot to this pixel.
                let away = (turn - spot + 0.5).rem_euclid(1.0) - 0.5;
                let near = (-(away * away) / (2.0 * SPOT_WIDTH * SPOT_WIDTH)).exp();
                let rim_alpha = (f32::from(rim[3]) + 255.0 * SPOT_GAIN * near).min(255.0);
                rim[3] = rim_alpha as u8;
                color = mix(color, [rim[0], rim[1], rim[2]], rim_alpha * rim_share);
            }
            let at = (y * width + x) * 4;
            out[at..at + 3].copy_from_slice(&color);
            out[at + 3] = (cover * 255.0).round() as u8;
        }
    }
}

/// The side of the blurred picture for a card side, at least one texel.
fn small_side(side: usize) -> usize {
    (side / DOWNSCALE).max(1)
}

/// The design's backdrop filter on one battlefield texel: its saturation and
/// its brightness.
fn filtered([red, green, blue]: [u32; 3]) -> [u32; 3] {
    let luma = 0.2126 * red as f32 + 0.7152 * green as f32 + 0.0722 * blue as f32;
    [red, green, blue].map(|channel| {
        let saturated = luma + (channel as f32 - luma) * SATURATE;
        (saturated * BRIGHTEN).clamp(0.0, 255.0).round() as u32
    })
}

/// How bright the blurred battlefield under the card is on average, in 255ths.
fn mean_luma(pixels: &[[u32; 3]]) -> f32 {
    if pixels.is_empty() {
        return 0.0;
    }
    let total: f32 = pixels
        .iter()
        .map(|[red, green, blue]| {
            0.2126 * *red as f32 + 0.7152 * *green as f32 + 0.0722 * *blue as f32
        })
        .sum();
    total / pixels.len() as f32
}

/// A CSS gradient's direction as the unit vector along its line, and the
/// half length of the card along it: the gradient runs from `-half` to `half`
/// through the card's centre.
fn axis(degrees: f32, half_width: f32, half_height: f32) -> ([f32; 2], f32) {
    let radians = degrees.to_radians();
    // CSS angles turn clockwise from "up" on a screen whose y grows downwards.
    let direction = [radians.sin(), -radians.cos()];
    let half = (half_width * direction[0]).abs() + (half_height * direction[1]).abs();
    (direction, half.max(1.0))
}

/// How far `(x, y)` is along a gradient's line through the card's centre,
/// from 0 at its start to 1 at its end.
fn share(
    ([dx, dy], half): ([f32; 2], f32),
    x: f32,
    y: f32,
    half_width: f32,
    half_height: f32,
) -> f32 {
    (((x - half_width) * dx + (y - half_height) * dy) / (2.0 * half) + 0.5).clamp(0.0, 1.0)
}

/// The gradient's colour and alpha (in 255ths) at `share` of its length.
fn gradient(stops: &[(f32, [u8; 4])], share: f32) -> [u8; 4] {
    let Some(&(last, end)) = stops.last() else {
        return [0; 4];
    };
    if share >= last {
        return end;
    }
    let mut from = (0.0, stops[0].1);
    for &(at, color) in stops {
        if share < at {
            let span = (at - from.0).max(f32::EPSILON);
            let t = ((share - from.0) / span).clamp(0.0, 1.0);
            return [
                lerp(from.1[0], color[0], t),
                lerp(from.1[1], color[1], t),
                lerp(from.1[2], color[2], t),
                lerp(from.1[3], color[3], t),
            ];
        }
        from = (at, color);
    }
    end
}

fn lerp(from: u8, to: u8, t: f32) -> u8 {
    (f32::from(from) + (f32::from(to) - f32::from(from)) * t).round() as u8
}

/// `color` under a `alpha` (in 255ths) wash of `wash`.
fn mix(color: [u8; 3], wash: [u8; 3], alpha: f32) -> [u8; 3] {
    let t = (alpha / 255.0).clamp(0.0, 1.0);
    [
        lerp(color[0], wash[0], t),
        lerp(color[1], wash[1], t),
        lerp(color[2], wash[2], t),
    ]
}

/// The blurred picture at a card position given in shares of the card, scaled
/// up bilinearly.
fn upscaled(
    pixels: &[[u32; 3]],
    width: usize,
    height: usize,
    share_x: f32,
    share_y: f32,
) -> [u8; 3] {
    let sample = |x: isize, y: isize| {
        let x = x.clamp(0, width as isize - 1) as usize;
        let y = y.clamp(0, height as isize - 1) as usize;
        pixels[y * width + x]
    };
    let fx = (share_x * width as f32 - 0.5).clamp(0.0, width as f32 - 1.0);
    let fy = (share_y * height as f32 - 0.5).clamp(0.0, height as f32 - 1.0);
    let (x0, y0) = (fx.floor() as isize, fy.floor() as isize);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let mut color = [0.0; 3];
    for (channel, value) in color.iter_mut().enumerate() {
        let top =
            sample(x0, y0)[channel] as f32 * (1.0 - tx) + sample(x0 + 1, y0)[channel] as f32 * tx;
        let bottom = sample(x0, y0 + 1)[channel] as f32 * (1.0 - ty)
            + sample(x0 + 1, y0 + 1)[channel] as f32 * ty;
        *value = top * (1.0 - ty) + bottom * ty;
    }
    color.map(|value| value.round() as u8)
}

#[cfg(all(test, tests_app_leaf))]
mod tests {
    use super::*;

    fn card(width: usize, height: usize, radius: f32, backdrop: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let backdrop = backdrop.map(|pixels| Backdrop {
            pixels,
            size: (width, height),
            at: (0, 0),
        });
        compose(&mut out, width, height, radius, 1.0, backdrop.as_ref(), 0.0);
        out
    }

    #[test]
    fn the_card_is_transparent_past_its_rounded_corners_and_opaque_inside() {
        let out = card(40, 24, 10.0, None);
        assert_eq!(out.len(), 40 * 24 * 4);
        let alpha = |x: usize, y: usize| out[(y * 40 + x) * 4 + 3];
        // The corner pixel lies outside a radius of ten.
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(39, 23), 0);
        // The middle of every edge and the centre are covered.
        assert_eq!(alpha(20, 0), 255);
        assert_eq!(alpha(0, 12), 255);
        assert_eq!(alpha(20, 12), 255);
        // A card without a radius is a plain rectangle.
        let square = card(8, 8, 0.0, None);
        assert_eq!(square[3], 255);
    }

    #[test]
    fn the_wash_starts_blue_at_the_top_left_and_ends_violet_at_the_bottom_right() {
        let out = card(64, 32, 4.0, None);
        let pixel = |x: usize, y: usize| {
            let at = (y * 64 + x) * 4;
            [out[at], out[at + 1], out[at + 2]]
        };
        let (start, middle, end) = (pixel(4, 3), pixel(32, 16), pixel(59, 28));
        // The gradient's first stop is its brightest blue and its middle stop
        // its darkest, so the corner it starts at outshines the centre. The
        // card's own colour field lifts both, so the gap is the wash's alone.
        assert!(start[2] > middle[2] + 8, "{start:?} vs {middle:?}");
        // Its last stop is violet, which the corner it ends at takes.
        assert!(end[0] > middle[0] + 8, "{end:?} vs {middle:?}");
    }

    #[test]
    fn the_cards_own_light_shows_over_a_dark_field_and_gives_way_to_a_bright_one() {
        let middle = |backdrop: Option<&[u8]>| {
            let out = card(32, 16, 4.0, backdrop);
            let at = (8 * 32 + 16) * 4;
            let red = f32::from(out[at]);
            let blue = f32::from(out[at + 2]);
            red / blue
        };
        // The sky and the shroud give the card almost nothing, so its own
        // violet-blue light carries it: red stays well under blue.
        let dark = vec![0, 0, 0, 255].repeat(32 * 16);
        // A lit battlefield already has colour of its own, so the blobs stand
        // down and the card keeps the field's near-neutral tone.
        let lit = vec![255, 255, 255, 255].repeat(32 * 16);
        let (own, field) = (middle(Some(&dark)), middle(Some(&lit)));
        assert!(own + 0.2 < field, "own light {own} vs lit field {field}");
    }

    #[test]
    fn an_unread_ground_is_the_tint_alone_and_a_read_one_shows_through_it() {
        let unread = card(32, 16, 4.0, None);
        let at = (8 * 32 + 16) * 4;
        // The blue-violet wash over the unread ground, with the top light.
        assert!(unread[at] < unread[at + 2], "bluer than red");
        assert_eq!(unread[at + 3], 255);

        // A pure red battlefield shows through the wash as a red-leaning card.
        let red = vec![0, 0, 255, 255].repeat(32 * 16);
        let read = card(32, 16, 4.0, Some(&red));
        assert!(read[at] > unread[at] + 40, "the battlefield lifts the red");
        assert!(read[at] > read[at + 2], "and outweighs the wash's blue");
        // The blur keeps it even: a card one texel wide still reads the same.
        assert_eq!(read[at + 3], 255);
    }

    #[test]
    fn the_rim_is_lighter_than_the_ground_beside_it() {
        let out = card(40, 24, 6.0, None);
        let pixel = |x: usize, y: usize| {
            let at = (y * 40 + x) * 4;
            [out[at], out[at + 1], out[at + 2]]
        };
        let rim = pixel(20, 0);
        let inside = pixel(20, 3);
        let brightness =
            |color: [u8; 3]| u32::from(color[0]) + u32::from(color[1]) + u32::from(color[2]);
        assert!(
            brightness(rim) > brightness(inside) + 60,
            "{rim:?} vs {inside:?}"
        );
    }

    #[test]
    fn the_rim_spot_travels_with_time() {
        let edge = |time: f32, x: usize, y: usize| {
            let mut out = Vec::new();
            compose(&mut out, 40, 24, 6.0, 1.0, None, time);
            let at = (y * 40 + x) * 4;
            u32::from(out[at]) + u32::from(out[at + 1]) + u32::from(out[at + 2])
        };
        // The spot starts on the card's right edge and half a turn later is
        // on the left one, so each edge is brightest while the spot is on it.
        let later = 0.5 / SPOT_SPEED;
        let (right, left) = ((39, 12), (0, 12));
        assert!(
            edge(0.0, right.0, right.1) > edge(later, right.0, right.1) + 30,
            "the spot leaves the right edge"
        );
        assert!(
            edge(later, left.0, left.1) > edge(0.0, left.0, left.1) + 30,
            "and reaches the left one"
        );
    }
}

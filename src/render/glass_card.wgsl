// The performance panel's glass: the card itself. It refracts the battlefield
// beside its rim, then lays the design's wash, top light, inset light, sheen
// and travelling rim over it.
//
// Everything below is in linear light, which is what sampling an sRGB texture
// returns; the sRGB target encodes the result on write.

struct CardParams {
    // The card's size in window pixels, and its offset in the region.
    card: vec4<f32>,
    // The region's size in window pixels, the corner radius and the scale:
    // window pixels a design pixel covers.
    region: vec4<f32>,
    // Seconds the card has been shown.
    timing: vec4<f32>,
};

@group(0) @binding(0) var blur_tex: texture_2d<f32>;
@group(0) @binding(1) var blur_sampler: sampler;
@group(0) @binding(2) var<uniform> card: CardParams;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    // A triangle past the target's corners: (-1, 1), (3, 1), (-1, -3).
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: VsOut;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

// The rim's width, in design pixels.
const RIM: f32 = 1.5;
// How far past the rim the edge lens bends the battlefield, in design pixels.
const REFRACT: f32 = 9.0;
// How far the top light reaches down the card, as a share of its height, and
// how much of the card's width it fades over.
const GLOW_REACH: f32 = 0.48;
const GLOW_FADE: f32 = 0.72;
// The inset light's reach, in design pixels.
const INSET_REACH: f32 = 16.0;
// The travelling rim light: turns a second, its width in turns.
const SPOT_SPEED: f32 = 0.11;
const SPOT_WIDTH: f32 = 0.07;
// The sheen: where its middle crosses the card and how wide it is, in shares.
const SHEEN_AT: f32 = 0.30;
const SHEEN_WIDTH: f32 = 0.15;
// The battlefield's mean linear brightness at which the card's own colour
// field stands down, and below which it is at full strength.
const AURORA_LIT: f32 = 0.117;
const AURORA_DARK: f32 = 0.0116;

// A CSS gradient's direction as the unit vector along its line.
fn axis(degrees: f32) -> vec2<f32> {
    let radians = degrees * 3.14159265 / 180.0;
    return vec2<f32>(sin(radians), -cos(radians));
}

// How far `p` is along a gradient's line through the card's centre, 0 at its
// start and 1 at its end.
fn share(direction: vec2<f32>, p: vec2<f32>, half: vec2<f32>) -> f32 {
    let extent = abs(half.x * direction.x) + abs(half.y * direction.y);
    let along = (p.x - half.x) * direction.x + (p.y - half.y) * direction.y;
    return clamp(along / (2.0 * max(extent, 1.0)) + 0.5, 0.0, 1.0);
}

// The 158 degree blue-to-violet wash, in linear light with its alpha.
fn ground_wash(t: f32) -> vec4<f32> {
    let first = vec4<f32>(0.1221, 0.2384, 1.0000, 0.2902);
    let middle = vec4<f32>(0.0103, 0.0130, 0.0648, 0.2353);
    let last = vec4<f32>(0.3712, 0.1746, 1.0000, 0.2353);
    if (t < 0.44) {
        return mix(first, middle, t / 0.44);
    }
    return mix(middle, last, clamp((t - 0.44) / 0.56, 0.0, 1.0));
}

// The 152 degree cyan-to-pink rim, in linear light with its alpha.
fn rim_colour(t: f32) -> vec4<f32> {
    let a = vec4<f32>(0.3050, 0.7605, 1.0000, 0.8784);
    let b = vec4<f32>(0.2016, 0.2874, 1.0000, 0.3804);
    let c = vec4<f32>(0.5149, 0.2307, 1.0000, 0.3412);
    let d = vec4<f32>(1.0000, 0.4125, 0.7305, 0.5804);
    if (t < 0.30) {
        return mix(a, b, t / 0.30);
    }
    if (t < 0.58) {
        return mix(b, c, (t - 0.30) / 0.28);
    }
    return mix(c, d, clamp((t - 0.58) / 0.42, 0.0, 1.0));
}

// `washed` toward `blob_colour` by `k`, fading from the blob's middle to its
// reach.
fn blob(
    washed: vec3<f32>,
    blob_colour: vec3<f32>,
    offset_from: vec2<f32>,
    reach: f32,
    k: f32,
) -> vec3<f32> {
    let fall = max(1.0 - length(offset_from) / reach, 0.0);
    return mix(washed, blob_colour, min(k * fall * fall, 1.0));
}

// The frost's grain: a scatter too fine to resolve into a pattern, which keeps
// the wide wash from banding on an eight-bit target.
fn grain(seed: vec2<f32>) -> f32 {
    return fract(sin(dot(seed, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

@fragment
fn fs_card(in: VsOut) -> @location(0) vec4<f32> {
    let size = card.card.xy;
    let offset = card.card.zw;
    let region = card.region.xy;
    let radius_in = card.region.z;
    let scale = card.region.w;
    let time = card.timing.x;

    let p = in.uv * size;
    let half = size * 0.5;
    // The rounded rectangle's signed distance.
    let q = abs(p - half) - (half - vec2<f32>(radius_in, radius_in));
    let outside = length(max(q, vec2<f32>(0.0, 0.0)));
    let distance = outside + min(max(q.x, q.y), 0.0) - radius_in;
    let cover = clamp(0.5 - distance, 0.0, 1.0);
    if (cover <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let rim_width = max(RIM * scale, 1.0);
    let inner = clamp(0.5 - (distance + rim_width), 0.0, 1.0);
    let rim_share = clamp((cover - inner) / cover, 0.0, 1.0);

    // The edge lens: the last stretch inside the rim samples the battlefield
    // beside it, so the glass bends what lies outside the card rather than
    // stretching its own edge.
    let outward = sign(p - half);
    let reach = max(radius_in * 0.6, 1.0);
    let lens = clamp(1.0 - max(-distance, 0.0) / reach, 0.0, 1.0);
    let push = outward * lens * lens * REFRACT * scale * 0.35;
    let sample_uv = (offset + p + push) / region;

    // The window's own colour field, where the battlefield under it is dark.
    var luma = 0.0;
    let box_uv = offset / region;
    for (var j = 0; j < 4; j = j + 1) {
        for (var i = 0; i < 4; i = i + 1) {
            let spot = box_uv
                + (vec2<f32>(f32(i), f32(j)) + vec2<f32>(0.5, 0.5)) * 0.25 * (size / region);
            luma = luma + dot(
                textureSampleLevel(blur_tex, blur_sampler, spot, 0.0).rgb,
                vec3<f32>(0.2126, 0.7152, 0.0722),
            );
        }
    }
    let aurora = clamp((AURORA_LIT - luma / 16.0) / (AURORA_LIT - AURORA_DARK), 0.0, 1.0);

    var colour = textureSampleLevel(blur_tex, blur_sampler, sample_uv, 0.0).rgb;
    // The design's backdrop filter: saturate(220%) brightness(1.08).
    let grey = vec3<f32>(dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722)));
    colour = clamp(grey + (colour - grey) * 2.2, vec3<f32>(0.0), vec3<f32>(1.0));
    colour = colour * 1.08;

    let wash = ground_wash(share(axis(158.0), p, half));
    colour = mix(colour, wash.rgb, wash.a);

    // The card's own light: three soft blobs that wander, at their middles and
    // gone by their reach.
    if (aurora > 0.0) {
        let uv = p / size;
        let wander_a = sin(time * 6.2831853 / 11.0);
        let wander_b = sin(time * 6.2831853 / 13.0);
        let wander_c = sin(time * 6.2831853 / 9.0);
        colour = blob(
            colour,
            vec3<f32>(0.1170, 0.2307, 1.0000),
            uv - (vec2<f32>(0.20, 0.28) + vec2<f32>(0.05, 0.03) * wander_a),
            0.62,
            0.36 * aurora,
        );
        colour = blob(
            colour,
            vec3<f32>(0.3419, 0.1384, 1.0000),
            uv - (vec2<f32>(0.74, 0.66) + vec2<f32>(-0.06, 0.02) * wander_b),
            0.66,
            0.32 * aurora,
        );
        colour = blob(
            colour,
            vec3<f32>(0.0648, 0.5647, 0.6445),
            uv - (vec2<f32>(0.88, 0.16) + vec2<f32>(0.03, -0.04) * wander_c),
            0.44,
            0.18 * aurora,
        );
    }

    // The top light: a radial wash over the card's upper part, breathing.
    let glow_box = max(GLOW_REACH * size.y, 1.0);
    if (p.y < glow_box) {
        let glow = 0.30 * (0.62 + 0.38 * sin(time * 6.2831853 / 6.0));
        let across = (p.x - half.x) / (1.2 * size.x);
        let down = p.y / glow_box;
        let from_centre = length(vec2<f32>(across, down));
        let reach_glow = max(1.0 - from_centre / GLOW_FADE, 0.0);
        colour = mix(colour, vec3<f32>(0.2016, 0.3712, 1.0000), glow * reach_glow);
    }

    // The inset light: strongest along the top edge, half as strong down the
    // two sides.
    let inset_reach = max(INSET_REACH * scale, 1.0);
    let top = max(1.0 - p.y / inset_reach, 0.0);
    let side = max(1.0 - min(p.x, size.x - p.x) / inset_reach, 0.0) * 0.5;
    let edge = max(top, side);
    colour = mix(colour, vec3<f32>(0.2232, 0.3515, 1.0000), 0.16 * edge * edge);

    // The sheen: a wide, soft band the light crosses the card on.
    let band = (p.x / size.x) * 0.82 + (p.y / size.y) * 0.30;
    let from_band = (band - SHEEN_AT) / SHEEN_WIDTH;
    colour = mix(colour, vec3<f32>(0.8070, 0.8879, 1.0000), 0.17 * exp(-(from_band * from_band)));

    // The glass's thickness: the rim casts a hairline of its own shadow inward,
    // which is what separates the bright edge from the field behind it.
    let thickness = max(3.0 * scale, 1.0);
    let depth = max(-distance, 0.0);
    let eave = clamp(1.0 - (depth - rim_width) / thickness, 0.0, 1.0);
    colour = colour * (1.0 - 0.14 * eave * eave);

    colour = colour + (grain(offset + p) - 0.5) * 0.010;

    if (rim_share > 0.0) {
        let turn = atan2(p.y - half.y, p.x - half.x) / 6.2831853;
        let spot = fract(time * SPOT_SPEED);
        let away = fract(turn - spot + 0.5) - 0.5;
        let near = exp(-(away * away) / (2.0 * SPOT_WIDTH * SPOT_WIDTH));
        let ring = rim_colour(share(axis(152.0), p, half));
        let alpha = min(ring.a + 0.5 * near, 1.0);
        colour = mix(colour, ring.rgb, alpha * rim_share);
    }

    return vec4<f32>(colour, cover);
}

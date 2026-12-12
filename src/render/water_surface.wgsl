// Screen-space water in the ReShade style.
//
// This follows the water ReShade effect in `G:\20k\水面ReShade`: the surface
// is shaded from the authored `4141-normal` wave normal map and the `sky.png`
// reflection, never from a procedural pattern. ReShade effects only receive
// the composed colour and a depth buffer, so water is found from the frame's
// own blue-grey cue and objects in front of it are rejected by depth.
// No terrain texture is displaced and no engine WATER/TOPMASK texture is bound.

struct WaterParams {
    viewport: vec4f,
    magnification: f32,
    speed: f32,
    sigma: f32,
    time_ms: f32,
    reflection: f32,
    diffuse: f32,
    specular: f32,
    max_land: f32,
    land_color: vec4f,
    deep_color: vec4f,
    reflection_color: vec4f,
};

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: WaterParams;
@group(0) @binding(2) var t_depth: texture_depth_2d;
@group(0) @binding(3) var t_wave: texture_2d<f32>;
@group(0) @binding(4) var s_wave: sampler;
@group(0) @binding(5) var t_sky: texture_2d<f32>;
@group(0) @binding(6) var s_sky: sampler;

const DEPTH_OBJECT_MARGIN: f32 = 0.004;
const WAVE_SIZE: vec2f = vec2f(512.0, 256.0);
const SUNLIGHT: vec3f = vec3f(0.0, 0.0, -1.7320508);
const GAME_LOOK: vec3f = vec3f(1.0, 1.0, 0.5773503);

// Water in this game is the blue-grey open sea, never a saturated UI blue.
// This is the same kind of colour cue a depth-only ReShade water effect uses;
// the neighbourhood average below rejects small blue units and details.
fn water_score(color: vec3f) -> f32 {
    let high = max(max(color.r, color.g), color.b);
    let low = min(min(color.r, color.g), color.b);
    let blue_bias = color.b - max(color.r, color.g);
    let chroma = high - low;
    // The target is an sRGB surface, so textureLoad returns linear values.
    // The game's open sea is only a few hundredths above neutral in linear
    // space; the gates are correspondingly small.
    let midtone = smoothstep(0.010, 0.040, high) * (1.0 - smoothstep(0.55, 0.90, high));
    return smoothstep(-0.004, 0.012, blue_bias)
        * smoothstep(0.002, 0.020, chroma)
        * midtone;
}

// Five taps in each axis, spaced by four pixels: enough to suppress a blue
// unit or a small blue detail without softening the shoreline into the land.
fn water_coverage(center: vec2i) -> f32 {
    let lo = vec2i(params.viewport.xy);
    let hi = vec2i(params.viewport.xy + params.viewport.zw) - vec2i(1);
    let step = max(i32(params.sigma / 4.0), 1);
    var total = 0.0;
    var score = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let coordinate = clamp(center + vec2i(x, y) * step, lo, hi);
            score += water_score(textureLoad(t_source, coordinate, 0).rgb);
            total += 1.0;
        }
    }
    // A dry centre must stay dry even when the blur reaches water.
    let center_score = water_score(textureLoad(t_source, clamp(center, lo, hi), 0).rgb);
    return smoothstep(0.16, 0.48, score / total) * smoothstep(0.0, 0.12, center_score);
}

// A unit, bridge or overlay writes a nearer depth than the open water around
// it. The maximum of the neighbourhood is the water plane; a centre much
// nearer than that is an object. This replaces an engine mask with the same
// test every ReShade depth effect performs.
fn is_covered(center: vec2i, center_depth: f32) -> bool {
    let lo = vec2i(params.viewport.xy);
    let hi = vec2i(params.viewport.xy + params.viewport.zw) - vec2i(1);
    var max_depth = center_depth;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            max_depth = max(
                max_depth,
                textureLoad(t_depth, clamp(center + vec2i(x, y) * 4, lo, hi), 0),
            );
        }
    }
    return center_depth < max_depth - DEPTH_OBJECT_MARGIN;
}

fn unpack_normal(color: vec3f) -> vec3f {
    return vec3f(color.x * 2.0 - 1.0, color.y * 2.0 - 1.0, color.z);
}

// Four scrolling samples of `4141-normal` (converted to PNG for the embedded
// PNG decoder), matching the authored water effect's wave_sample: each layer
// has its own zoom and drift, so the surface has a moving normal instead of
// one tiled direction.
fn wave_normal(pixel: vec2f) -> vec3f {
    let scale = max(params.magnification, 0.01);
    let base = pixel / WAVE_SIZE / scale;
    let advance = params.time_ms / max(params.speed, 1.0);

    let drift = vec2f(1.0, 0.5773503) * advance;
    let drift2 = drift * vec2f(0.85, -0.44) * 1.63;
    let drift3 = drift * vec2f(-0.72, -0.43) * 0.55;
    let drift4 = drift * vec2f(-0.37, 0.99) * 2.61;

    let n1 = textureSampleLevel(t_wave, s_wave, base + drift, 0.0).rgb;
    let n2 = textureSampleLevel(t_wave, s_wave, base + drift2, 0.0).rgb;
    let n3 = textureSampleLevel(t_wave, s_wave, base + drift3, 0.0).rgb;
    let n4 = textureSampleLevel(t_wave, s_wave, base + drift4, 0.0).rgb;

    let sum = unpack_normal(n1) + unpack_normal(n2) + unpack_normal(n3) + unpack_normal(n4);
    let rotated = vec2f(sum.y - sum.x, sum.x + sum.y) / 1.4142136;
    return normalize(vec3f(rotated, max(sum.z, 0.05)));
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    let source = textureLoad(t_source, pixel, 0);
    let viewport = params.viewport;
    if (
        position.x < viewport.x
        || position.y < viewport.y
        || position.x >= viewport.x + viewport.z
        || position.y >= viewport.y + viewport.w
    ) {
        return source;
    }

    // Shroud is a flat overlay without a depth write and resolves near black.
    // Leave it alone; dark navy water has a blue bias well above this peak.
    let source_peak = max(max(source.r, source.g), source.b);
    if (source_peak < 0.02) {
        return source;
    }

    let scene_depth = textureLoad(t_depth, pixel, 0);
    if (is_covered(pixel, scene_depth)) {
        return source;
    }

    let coverage = water_coverage(pixel);
    if (coverage <= 0.0) {
        return source;
    }

    let lo = vec2i(viewport.xy) + vec2i(1);
    let hi = vec2i(viewport.xy + viewport.zw) - vec2i(2);
    // The retail water tile carries a fine stipple. Averaging a few taps keeps
    // the water body clean while the depth and colour guards keep the
    // shoreline itself untouched.
    let base = (
        source.rgb * 4.0
        + textureLoad(t_source, clamp(pixel + vec2i(4, 0), lo, hi), 0).rgb
        + textureLoad(t_source, clamp(pixel - vec2i(4, 0), lo, hi), 0).rgb
        + textureLoad(t_source, clamp(pixel + vec2i(0, 4), lo, hi), 0).rgb
        + textureLoad(t_source, clamp(pixel - vec2i(0, 4), lo, hi), 0).rgb
    ) / 8.0;

    let normal = wave_normal(vec2f(pixel));
    let reflected_light = reflect(SUNLIGHT, normal);
    let exponent = clamp(params.reflection, 1.0, 16.0);
    let specular = pow(
        max(dot(normalize(reflected_light), normalize(GAME_LOOK)), 0.0),
        exponent,
    );
    let fresnel = pow(1.0 - clamp(normal.z, 0.0, 1.0), 2.0);

    // The authored effect blends the land colour into the shallow edge,
    // multiplies the deep-ocean colour and adds the sky reflection on the
    // wave normal. Keep the same order; only the water mask comes from the
    // composed frame instead of an engine WATER texture.
    let shore = clamp((0.48 - coverage) / 0.35, 0.0, 1.0);
    var color = base;
    color = mix(color, params.land_color.rgb, shore * params.max_land * 0.12);
    color = color * mix(vec3f(1.0), params.deep_color.rgb, params.diffuse * 0.70 * coverage);
    color = color * mix(1.0, max(dot(normal, vec3f(0.0, 0.0, 1.0)), 0.0), 0.20);

    // The sky texture supplies the authored reflection. The Fresnel term
    // makes it grow at grazing wave slopes; the broad specular term adds the
    // cloud reflection that the authored effect takes from the same texture.
    let sky_uv = position.xy / vec2f(textureDimensions(t_source)) * vec2f(0.5, 1.0);
    let sky = textureSampleLevel(t_sky, s_sky, sky_uv, 0.0).rgb;
    let sky_reflection = sky * params.reflection_color.rgb * (0.10 + 0.35 * fresnel);
    color = mix(color, sky_reflection, coverage * 0.50);
    color = color + sky * params.reflection_color.rgb
        * params.specular * specular * coverage * 0.35;

    // Keep the shoreline native: the last few pixels of coverage fade the
    // whole pass back to the source frame, so the land's own green/teal edge
    // is not repainted by the reflection or the land tint.
    let body = smoothstep(0.18, 0.42, coverage);
    return vec4f(clamp(mix(source.rgb, color, body), vec3f(0.0), vec3f(1.0)), source.a);
}

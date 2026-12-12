// Screen-space water in the ReShade style.
//
// ReShade effects receive only the composed colour and the depth buffer; they
// cannot ask a game for WATER/WATERDEPTH/TOPMASK textures. This pass follows
// that contract: it finds open water from the frame itself, uses the depth
// buffer to keep objects in front of the water untouched, and shades the
// surface with depth-aware refraction, a sky reflection and a restrained
// sun sheen. No engine water semantic is bound here.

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
@group(0) @binding(4) var s_source: sampler;
@group(0) @binding(5) var s_wave: sampler;

const WAVE_DIMENSION: vec2f = vec2f(1024.0, 1024.0);
const WAVE_DIR_A: vec2f = vec2f(0.86, 0.51);
const WAVE_DIR_B: vec2f = vec2f(-0.46, 0.89);
const WAVE_DIR_C: vec2f = vec2f(0.23, -0.97);
const WAVE_FREQ_A: f32 = 6.2831853 / 180.0;
const WAVE_FREQ_B: f32 = 6.2831853 / 92.0;
const WAVE_FREQ_C: f32 = 6.2831853 / 47.0;
const DEPTH_OBJECT_MARGIN: f32 = 0.004;

fn unpack_normal(color: vec3f) -> vec3f {
    return vec3f(color.x * 2.0 - 1.0, color.y * 2.0 - 1.0, color.z);
}

// Two scrolling samples add fine detail; the broad sine waves carry the ripple
// a player can actually see. ReShade effects have no engine wave field, so the
// visible swell is procedural and the texture only breaks up its crests.
fn wave_normal(pixel: vec2f) -> vec3f {
    let magnification = max(params.magnification, 0.01);
    let p = pixel / magnification;
    let phase = params.time_ms / max(params.speed, 1.0) * 6.2831853;
    let a1 = cos(dot(p, WAVE_DIR_A) * WAVE_FREQ_A + phase * 1.20) * 0.12;
    let a2 = cos(dot(p, WAVE_DIR_B) * WAVE_FREQ_B - phase * 0.85) * 0.07;
    let a3 = cos(dot(p, WAVE_DIR_C) * WAVE_FREQ_C + phase * 1.55) * 0.035;
    var slope = WAVE_DIR_A * a1 + WAVE_DIR_B * a2 + WAVE_DIR_C * a3;

    let base = pixel / WAVE_DIMENSION;
    let advance = params.time_ms / max(params.speed, 1.0);
    let a = textureSampleLevel(
        t_wave,
        s_wave,
        base + vec2f(1.0, 0.5773503) * advance / magnification,
        0.0,
    ).rgb;
    let b = textureSampleLevel(
        t_wave,
        s_wave,
        base + vec2f(-0.72, -0.43) * advance * 0.55 / (magnification * 1.43),
        0.0,
    ).rgb;
    let sum = unpack_normal(a) + unpack_normal(b);
    slope += vec2f(sum.y - sum.x, sum.x + sum.y) * 0.05;
    return normalize(vec3f(-slope, 1.0));
}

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
    let midtone = smoothstep(0.010, 0.040, high) * (1.0 - smoothstep(0.32, 0.60, high));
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
// nearer than that is an object. This replaces the old engine mask's native Z
// comparison with the same test every ReShade depth effect performs.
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

    let normal = wave_normal(vec2f(pixel));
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

    // Refraction samples the composed frame, not a terrain texture. A sample
    // that crosses onto a nearer object or off the water is rejected, so
    // sprites and shorelines keep their exact silhouette. The offset is several
    // pixels so the swell is visible rather than a sub-pixel noise shift.
    let frame_size = vec2f(textureDimensions(t_source));
    let uv = (position.xy + normal.xy * 28.0) / frame_size;
    let uv_lo = (viewport.xy + vec2f(1.0)) / frame_size;
    let uv_hi = (viewport.xy + viewport.zw - vec2f(2.0)) / frame_size;
    let refracted_uv = clamp(uv, uv_lo, uv_hi);
    let refracted_pixel = vec2i(refracted_uv * frame_size);
    let tap = vec2f(3.0) / frame_size;
    let refracted = (
        textureSampleLevel(t_source, s_source, refracted_uv, 0.0).rgb * 2.0
        + textureSampleLevel(t_source, s_source, clamp(refracted_uv + vec2f(tap.x, 0.0), uv_lo, uv_hi), 0.0).rgb
        + textureSampleLevel(t_source, s_source, clamp(refracted_uv - vec2f(tap.x, 0.0), uv_lo, uv_hi), 0.0).rgb
        + textureSampleLevel(t_source, s_source, clamp(refracted_uv + vec2f(0.0, tap.y), uv_lo, uv_hi), 0.0).rgb
        + textureSampleLevel(t_source, s_source, clamp(refracted_uv - vec2f(0.0, tap.y), uv_lo, uv_hi), 0.0).rgb
    ) / 6.0;
    let refracted_depth = textureLoad(t_depth, refracted_pixel, 0);
    let refraction = 0.20
        * coverage
        * select(1.0, 0.0, refracted_depth >= scene_depth - DEPTH_OBJECT_MARGIN)
        * select(1.0, 0.0, water_score(refracted) > 0.04);
    var color = mix(base, refracted, refraction);

    // ReShade water effects reflect an environment colour rather than adding
    // a white specular streak. A restrained gradient keeps the ocean readable
    // and does not repaint every wave crest.
    let sky_horizon = vec3f(0.10, 0.16, 0.24);
    let sky_zenith = vec3f(0.02, 0.03, 0.06);
    let sky = mix(sky_horizon, sky_zenith, clamp(0.5 + normal.y * 0.5, 0.0, 1.0));
    let fresnel = pow(1.0 - clamp(normal.z, 0.0, 1.0), 2.0);
    let reflection_mix = clamp(
        params.reflection * (0.18 + 0.35 * fresnel),
        0.0,
        0.50,
    );
    color = mix(
        color,
        sky * params.reflection_color.rgb,
        reflection_mix * coverage,
    );

    // Deep water absorbs towards the configured colour; the shore keeps the
    // land tint at a small fraction, exactly where the colour cue fades.
    let deep = smoothstep(0.30, 0.90, coverage);
    color = mix(color, color * params.deep_color.rgb, deep * params.diffuse * 0.18);
    // Only a narrow band touching the land gets the land tint. Inside open
    // water the coverage must not leak a few percent of `LandColor`, or the
    // sea reads as brown speckle.
    let shore = clamp((0.45 - coverage) / 0.35, 0.0, 1.0);
    color = mix(
        color,
        params.land_color.rgb,
        shore * params.max_land * 0.12,
    );

    // The glint is tinted sea-blue and follows the moving normal; it is far
    // softer than the old white crest lines the user rejected.
    let light = normalize(vec3f(-0.35, 0.55, 0.76));
    let sheen = pow(max(dot(normal, light), 0.0), 24.0);
    color += vec3f(0.45, 0.62, 0.78) * params.reflection_color.rgb
        * params.specular * sheen * 0.020 * coverage;

    // Broad moving bands: a visible swell with no per-pixel noise.
    let wave_p = position.xy / max(params.magnification, 0.01);
    let wave_phase = params.time_ms / max(params.speed, 1.0) * 6.2831853;
    let ripple = sin(dot(wave_p, WAVE_DIR_A) * WAVE_FREQ_A + wave_phase * 1.20) * 0.5
        + sin(dot(wave_p, WAVE_DIR_B) * WAVE_FREQ_B - wave_phase * 0.85) * 0.3;
    color *= 1.0 + ripple * 0.12 * coverage;

    // Foam only at the water/land edge, modulated by the same slow clock.
    let foam_phase = (position.x + position.y * 1.7) / 26.0
        + params.time_ms / max(params.speed, 1.0) * 6.2831853;
    let foam = smoothstep(0.30, 0.85, shore) * (0.5 + 0.5 * sin(foam_phase)) * 0.04;
    color = mix(color, vec3f(0.25, 0.32, 0.36), foam * coverage);

    // Keep the shoreline native: the last few pixels of coverage fade the
    // whole pass back to the source frame, so the land's own green/teal edge
    // is not repainted by reflection or foam.
    let body = smoothstep(0.50, 0.85, coverage);
    return vec4f(clamp(mix(source.rgb, color, body), vec3f(0.0), vec3f(1.0)), source.a);
}

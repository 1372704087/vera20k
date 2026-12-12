// Water surface, ported from show_water_depth.fx.
//
// The ReShade source reads engine-specific WATER/WATERDEPTH/TOPMASK textures.
// This port replaces those with VERA's water-cell mask (R coverage, G expected
// native Z), the scene depth buffer and the composed frame. The shading model
// stays the ReShade one: four scrolling wave-normal samples, sun specular,
// sky reflection, diffuse and shallow/deep water tints.

struct WaterParams {
    viewport: vec4f,
    magnification: f32,
    speed: f32,
    sigma: f32,
    time_ms: f32,
    view_top_row: f32,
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
@group(0) @binding(2) var t_mask: texture_2d<f32>;
@group(0) @binding(3) var t_depth: texture_depth_2d;
@group(0) @binding(4) var t_wave: texture_2d<f32>;
@group(0) @binding(5) var t_sky: texture_2d<f32>;
@group(0) @binding(6) var s_wave: sampler;
@group(0) @binding(7) var s_sky: sampler;

const WAVE_DIMENSION: vec2f = vec2f(512.0, 256.0);
const SUNLIGHT: vec3f = vec3f(0.0, 0.0, -1.7320508);
const GAME_LOOK: vec3f = vec3f(0.7071068, 0.7071068, 0.8164966);

fn unpack_normal(color: vec3f) -> vec3f {
    return vec3f(color.x * 2.0 - 1.0, color.y * 2.0 - 1.0, color.z);
}

fn wave_offset(scale: f32, direction: vec2f) -> vec2f {
    return vec2f(1.0, 0.5773503) * direction * (params.time_ms / params.speed) * scale;
}

fn wave_normal(pixel: vec2f) -> vec3f {
    let magnification = max(params.magnification, 0.01);
    let base = pixel / WAVE_DIMENSION;
    let a = textureSample(
        t_wave,
        s_wave,
        base + wave_offset(1.0, vec2f(1.0, 1.0)) / magnification,
    ).rgb;
    let b = textureSample(
        t_wave,
        s_wave,
        base + wave_offset(1.63, vec2f(0.85, -0.44)) / (magnification * 0.74),
    ).rgb;
    let c = textureSample(
        t_wave,
        s_wave,
        base + wave_offset(0.55, vec2f(-0.72, -0.43)) / (magnification * 1.43),
    ).rgb;
    let d = textureSample(
        t_wave,
        s_wave,
        base + wave_offset(2.61, vec2f(-0.37, 0.99)) / (magnification * 2.35),
    ).rgb;
    let sum = unpack_normal(a) + unpack_normal(b) + unpack_normal(c) + unpack_normal(d);
    return normalize(vec3f(sum.y - sum.x, sum.x + sum.y, sum.z) / 1.4142135);
}

fn water_coverage(center: vec2i) -> vec2f {
    let dimensions = vec2i(textureDimensions(t_mask));
    let step = max(i32(params.sigma) / 2, 1);
    var total_weight = 0.0;
    var coverage = 0.0;
    var expected_depth = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let coordinate = clamp(
                center + vec2i(x, y) * step,
                vec2i(0),
                dimensions - vec2i(1),
            );
            let sample = textureLoad(t_mask, coordinate, 0);
            let weight = f32((2 - abs(x)) * (2 - abs(y)));
            total_weight += weight;
            coverage += sample.r * weight;
            expected_depth += sample.g * weight;
        }
    }
    return vec2f(coverage / total_weight, expected_depth / total_weight);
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

    let center = textureLoad(t_mask, pixel, 0);
    if (center.r <= 0.0) {
        return source;
    }
    // Shroud is a flat overlay without a depth write, so the depth test cannot
    // see it. Concealed cells resolve to near-black in the composed frame;
    // leave those texels alone instead of adding a lit surface under the fog.
    let source_luma = dot(source.rgb, vec3f(0.2126, 0.7152, 0.0722));
    if (source_luma < 0.06) {
        return source;
    }
    // A nearer depth means a unit, bridge or overlay covers this water texel.
    // Mask G is the water tile's world ground row; the native Z row axis is
    // `32768 + view_top_row - ground_row`, stored as word/65535. A 0.4% margin
    // keeps the flat water surface while rejecting drawn objects (and absorbs
    // the TMP depth byte water tiles carry).
    let expected_depth = clamp(
        (32768.0 + params.view_top_row - center.g) / 65535.0,
        0.0,
        1.0,
    );
    let scene_depth = textureLoad(t_depth, pixel, 0);
    if (scene_depth < expected_depth - 0.004) {
        return source;
    }

    let coverage = water_coverage(pixel);
    let alpha = smoothstep(0.0, 1.0, coverage.x);
    if (alpha <= 0.0) {
        return source;
    }
    let shore = 1.0 - alpha;

    let normal = wave_normal(vec2f(pixel) + vec2f(0.0, 0.0));
    let diffuse_to_sun = max(dot(normal, normalize(-SUNLIGHT)), 0.0);
    let reflected = reflect(SUNLIGHT, normal);
    let specular = pow(max(dot(normalize(reflected), normalize(GAME_LOOK)), 0.0), max(params.reflection, 0.0));
    let sky_uv = position.xy / vec2f(textureDimensions(t_source)) * vec2f(0.5, 1.0);
    let sky = textureSample(t_sky, s_sky, sky_uv).rgb;

    var color = source.rgb;
    color = mix(color, params.land_color.rgb, shore * params.max_land);
    color *= mix(vec3f(1.0), params.deep_color.rgb, alpha);
    color *= params.diffuse * diffuse_to_sun;
    color += params.specular * params.reflection_color.rgb * sky * specular * alpha;
    return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), source.a);
}

// The performance panel's glass: the blur half. Three entry points share one
// full-screen triangle:
//
// - `fs_down` averages the window under the card plus a margin around it down
//   to a quarter of its size.
// - `fs_box` runs one box pass along `dir` over that small picture; the host
//   alternates horizontal and vertical passes, three pairs, as the CPU blur
//   did, so the result is the same ~26 window pixels of the design's
//   `blur(30px)`.
//
// Everything here is in linear light, which is what sampling an sRGB texture
// returns.

struct BlurParams {
    // The window region read, in window pixels: min.xy, size.zw.
    src_rect: vec4<f32>,
    // The source texture's size, in texels.
    tex_size: vec4<f32>,
    // The box pass's direction, one texel along an axis.
    dir: vec4<f32>,
    // The downscale: window pixels a small texel covers.
    misc: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> blur: BlurParams;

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

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let centre = blur.src_rect.xy + in.uv * blur.src_rect.zw;
    var sum = vec3<f32>(0.0);
    for (var j = 0; j < 3; j = j + 1) {
        for (var i = 0; i < 3; i = i + 1) {
            let offset = (vec2<f32>(f32(i), f32(j)) - vec2<f32>(1.0, 1.0)) * 2.0;
            sum = sum + textureSampleLevel(
                src_tex,
                src_sampler,
                (centre + offset) / blur.tex_size.xy,
                0.0,
            ).rgb;
        }
    }
    return vec4<f32>(sum / 9.0, 1.0);
}

// One box pass of eleven taps, a texel apart, along `dir`.
@fragment
fn fs_box(in: VsOut) -> @location(0) vec4<f32> {
    let step = blur.dir.xy / blur.tex_size.xy;
    var sum = vec3<f32>(0.0);
    for (var i = -5; i <= 5; i = i + 1) {
        sum = sum + textureSampleLevel(src_tex, src_sampler, in.uv + step * f32(i), 0.0).rgb;
    }
    return vec4<f32>(sum / 11.0, 1.0);
}

// The water-surface mask: one iso diamond per visible water cell.
//
// R stores 1.0 for the cell; G stores the cell's world ground row, the row the
// TMP tile blitter derives its native Z from. The water pass combines it with
// the view's Z origin, so pixels where a unit, bridge or other sprite drew in
// front of the water surface are rejected. The vertex buffer is rebuilt every
// frame in frame pixels; no colour or depth heuristic guesses water.

struct MaskParams {
    size: vec2f,
    zoom: f32,
    _pad: f32,
};

struct VsOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) ground_row: f32,
};

@group(0) @binding(0) var<uniform> params: MaskParams;

@vertex
fn vs_main(@location(0) position: vec3f) -> VsOut {
    let clip = vec2f(
        position.x * params.zoom / params.size.x * 2.0 - 1.0,
        1.0 - position.y * params.zoom / params.size.y * 2.0,
    );
    return VsOut(vec4f(clip, 0.0, 1.0), position.z);
}

@fragment
fn fs_main(@location(0) @interpolate(flat) ground_row: f32) -> @location(0) vec4f {
    return vec4f(1.0, ground_row, 0.0, 1.0);
}

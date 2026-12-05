// Original lightweight CRT presentation effect. Same DisplayAbiV1 layout as display.wgsl.
struct DisplayParams {
    source_rect: vec4<f32>,
    viewport_origin: vec2<f32>,
    output_size: vec2<f32>,
    rotation: u32,
    flip_horizontal: u32,
    smooth_sampling: u32,
    opacity: f32,
};

@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var nearest_sampler: sampler;
@group(0) @binding(3) var<uniform> params: DisplayParams;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var out: VsOut;
    if (idx == 0u) {
        out.position = vec4<f32>(-1.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
    } else if (idx == 1u) {
        out.position = vec4<f32>(3.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(2.0, 0.0);
    } else {
        out.position = vec4<f32>(-1.0, -3.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 2.0);
    }
    return out;
}

#include "pixel-sampling.wgsl"

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var p = in.uv;
    if (params.rotation == 1u) {
        p = vec2<f32>(p.y, 1.0 - p.x);
    } else if (params.rotation == 2u) {
        p = vec2<f32>(1.0 - p.x, 1.0 - p.y);
    } else if (params.rotation == 3u) {
        p = vec2<f32>(1.0 - p.y, p.x);
    }
    if (params.flip_horizontal != 0u) {
        p.x = 1.0 - p.x;
    }
    let rgb = sample_pixels(p).rgb;
    // Scanlines follow native NES rows, including crop and rotation. Integrate
    // over each output pixel to suppress moire when the skin viewport is small.
    let row = (params.source_rect.y + p.y * params.source_rect.w) * 240.0;
    let phase_width = 3.14159265 * fwidth(row);
    let attenuation = sin(phase_width) / max(phase_width, 0.00001);
    let scan = 0.88 + 0.12 * attenuation * cos(row * 6.2831853);
    let local_x = max(i32(floor(in.position.x - params.viewport_origin.x)), 0);
    let stripe = local_x % 3;
    var mask = vec3<f32>(0.91);
    if (stripe == 0) {
        mask.x = 1.0;
    } else if (stripe == 1) {
        mask.y = 1.0;
    } else {
        mask.z = 1.0;
    }
    let centered = p - vec2<f32>(0.5);
    let vignette = 1.0 - 0.12 * dot(centered, centered);
    return vec4<f32>(rgb * scan * mask * vignette, params.opacity);
}

// Viewport-layer presentation: the ONLY place `viewportOpacity` is applied.
// The game + letterbox/pillarbox bars + OSD were already composited into this layer, so the
// multiply happens exactly once and the display shader always receives `opacity = 1.0`.

struct PresentParams {
    opacity: f32,
    premultiplied: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var source_layer: texture_2d<f32>;
@group(0) @binding(1) var layer_sampler: sampler;
@group(0) @binding(2) var<uniform> params: PresentParams;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    if index == 0u {
        out.pos = vec4<f32>(-1.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 0.0);
    } else if index == 1u {
        out.pos = vec4<f32>(3.0, 1.0, 0.0, 1.0);
        out.uv = vec2<f32>(2.0, 0.0);
    } else {
        out.pos = vec4<f32>(-1.0, -3.0, 0.0, 1.0);
        out.uv = vec2<f32>(0.0, 2.0);
    }
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(source_layer, layer_sampler, in.uv);
    let a = c.a * params.opacity;
    if params.premultiplied != 0u {
        return vec4<f32>(c.rgb * a, a);
    }
    return vec4<f32>(c.rgb, a);
}

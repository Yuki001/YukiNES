// Composite the native OSD over the finished game viewport, before presentation.
@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var overlay_layer: texture_2d<f32>;
@group(0) @binding(2) var osd_sampler: sampler;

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
    let src = textureSample(source_frame, osd_sampler, in.uv);
    let over = textureSample(overlay_layer, osd_sampler, in.uv);
    // `over` is premultiplied: source-over in a single blend, no double opacity.
    return vec4<f32>(src.rgb * (1.0 - over.a) + over.rgb, 1.0);
}

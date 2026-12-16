// Viewport-layer presentation: the ONLY place `viewportOpacity` is applied.
// The game + letterbox/pillarbox bars + OSD were already composited into this layer, so the
// multiply happens exactly once and the display shader always receives `opacity = 1.0`.

struct PresentParams {
    opacity: f32,
    premultiplied: u32,
    sight: u32,
    aim_xy: u32,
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
    var c = textureSample(source_layer, layer_sampler, in.uv);
    if params.sight != 0u {
        let size = vec2<f32>(textureDimensions(source_layer));
        let aim = vec2<f32>(f32(params.aim_xy & 65535u), f32(params.aim_xy >> 16u));
        let p = abs(floor(in.uv * size) - aim);
        let scale = clamp(round(min(size.x, size.y) / 480.0), 1.0, 5.0);
        let near = min(p.x, p.y);
        let far = max(p.x, p.y);
        var distance = length(p) - 2.0 * scale;
        if params.sight == 1u {
            // Separate arms leave the target visible around the center point.
            let arm = max(max(near - (scale - 1.0), 4.0 * scale - far), far - 10.0 * scale);
            distance = min(arm, length(p) - (scale - 1.0));
        }
        if distance <= scale {
            c = select(vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(1.0, 0.95, 0.2, 1.0), distance <= 0.0);
        }
    }
    let a = c.a * params.opacity;
    if params.premultiplied != 0u {
        return vec4<f32>(c.rgb * a, a);
    }
    return vec4<f32>(c.rgb, a);
}

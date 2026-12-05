// NSF player screen renderer: procedural background gradient, procedural graph trough, live GPU
// spectrum analyzer bars, and the externally rasterized chrome (text, grid lines, track bar and
// transport buttons) composited on top with source-over.

struct NsfParams {
    mode: u32,
    bar_count: u32,
    bar_x0: f32,
    bar_y_base: f32,
    bar_pitch: f32,
    bar_width: f32,
    bar_max_height: f32,
    _pad0: f32,
    size: vec2<f32>,
    _pad1: vec2<f32>,
    spectrum: array<vec4<f32>, 56>,
}

@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var overlay_layer: texture_2d<f32>;
@group(0) @binding(2) var nsf_sampler: sampler;
@group(0) @binding(3) var<uniform> params: NsfParams;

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

fn spectrum_level(index: i32) -> f32 {
    if index < 0 || index >= i32(params.bar_count) {
        return 0.0;
    }
    return clamp(params.spectrum[index / 4][index % 4], 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let px = in.uv.x * params.size.x;
    let py = in.uv.y * params.size.y;

    // (a) Vertical gradient background (2,5,2) -> (5,13,6).
    let t = clamp(in.uv.y, 0.0, 1.0);
    var rgb = mix(vec3<f32>(2.0, 5.0, 2.0), vec3<f32>(5.0, 13.0, 6.0), t) / 255.0;

    // (b) Spectrum graph trough (x 15..241, y 119..165) matching the reference layout.
    let in_graph = px >= 15.0 && px < 241.0 && py >= 119.0 && py < 165.0;
    if in_graph {
        rgb = vec3<f32>(3.0, 10.0, 4.0) / 255.0;

        // (c) Live spectrum bars, fed by the single per-frame audio analysis.
        let rel = px - params.bar_x0;
        let span = params.bar_pitch * f32(params.bar_count);
        if rel >= 0.0 && rel < span {
            let column = i32(floor(rel / params.bar_pitch));
            let inside = (rel - f32(column) * params.bar_pitch) < params.bar_width;
            if inside {
                let level = spectrum_level(column);
                let height = round(level * params.bar_max_height);
                if height > 0.0 {
                    let top = params.bar_y_base - height;
                    if py >= top && py < params.bar_y_base {
                        rgb = vec3<f32>(
                            (16.0 + height) / 255.0,
                            min(255.0, 72.0 + height * 5.0) / 255.0,
                            (20.0 + height) / 255.0,
                        );
                    }
                }
            }
        }
    }

    // (d) Chrome (text, grid lines, buttons, track bar) composited source-over.
    let over = textureSample(overlay_layer, nsf_sampler, in.uv);
    return vec4<f32>(rgb * (1.0 - over.a) + over.rgb, 1.0);
}

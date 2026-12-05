// OSD compositor: blends the rasterized OSD layer (FPS + controller input) over the 256x240 game
// frame on the GPU. Runs BEFORE the presentation pass, so letterbox bars and the single
// `viewportOpacity` multiply behave identically for game pixels and OSD pixels.

struct OsdParams {
    mode: u32,            // 0 = OSD overlay, 1 = NSF player screen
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
@group(0) @binding(2) var osd_sampler: sampler;
@group(0) @binding(3) var<uniform> params: OsdParams;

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
    if index < 0 {
        return 0.0;
    }
    if index >= i32(params.bar_count) {
        return 0.0;
    }
    return clamp(params.spectrum[index / 4][index % 4], 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let src = textureSample(source_frame, osd_sampler, in.uv);
    var rgb = src.rgb;
    let px = in.uv.x * params.size.x;
    let py = in.uv.y * params.size.y;

    if params.mode == 1u {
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
                        // Green phosphor palette for the NSF player screen.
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

    let over = textureSample(overlay_layer, osd_sampler, in.uv);
    // `over` is premultiplied: source-over in a single blend, no double opacity.
    return vec4<f32>(rgb * (1.0 - over.a) + over.rgb, 1.0);
}

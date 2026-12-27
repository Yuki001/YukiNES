// NSF player screen renderer: procedural background gradient, procedural graph trough, live GPU
// spectrum analyzer bars, and the externally rasterized chrome (text, grid lines, track bar and
// transport buttons) composited on top with source-over.

struct NsfParams {
    bar_count: u32,
    bar_x0: f32,
    bar_y_base: f32,
    bar_pitch: f32,
    bar_width: f32,
    bar_max_height: f32,
    size: vec2<f32>,
    spectrum: array<vec4<f32>, 56>,
    // Fraction (negative for unknown duration), top, height, padding.
    progress: vec4<f32>,
    // Right edge, top, row height, rows per column.
    meter_grid: vec4<f32>,
    // Column pitch, width, segment pitch, channel count.
    meter_size: vec4<f32>,
    channels: array<vec4<f32>, 11>,
}

@group(0) @binding(0) var overlay_layer: texture_2d<f32>;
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

// Loud columns warm from green through yellow to red. A small vertical
// gradient separates adjacent peaks without changing the measured heights.
fn meter_color(level: f32, elevation: f32) -> vec3<f32> {
    let strength = 0.75 * level + 0.25 * elevation;
    let green = vec3<f32>(46.0, 224.0, 134.0);
    let yellow = vec3<f32>(250.0, 226.0, 66.0);
    let red = vec3<f32>(255.0, 79.0, 66.0);
    let low = mix(green, yellow, smoothstep(0.12, 0.52, strength));
    return mix(low, red, smoothstep(0.52, 0.87, strength)) / 255.0;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.uv * params.size;
    let rel = p.x - params.bar_x0;
    let above_base = params.bar_y_base - p.y;
    let span = params.bar_pitch * f32(params.bar_count);
    let pixel = params.size.x / f32(textureDimensions(overlay_layer, 0).x);
    var rgb = mix(vec3<f32>(2.0, 5.0, 2.0), vec3<f32>(5.0, 13.0, 6.0), in.uv.y) / 255.0;

    if rel >= 0.0 && rel < span && above_base >= 0.0 && above_base < params.bar_max_height {
        let elevation = above_base / params.bar_max_height;
        rgb = vec3<f32>(3.0, 10.0, 4.0) / 255.0;
        let grid = fract(vec2<f32>(rel / span * 8.0, elevation * 4.0));
        if grid.x < 8.0 * pixel / span || grid.y < 4.0 * pixel / params.bar_max_height {
            rgb = vec3<f32>(25.0, 59.0, 30.0) / 255.0;
        }
        let column = i32(floor(rel / params.bar_pitch));
        let level = spectrum_level(column);
        let height = round(level * params.bar_max_height / pixel) * pixel;
        if above_base < height && rel - f32(column) * params.bar_pitch < params.bar_width {
            rgb = meter_color(level, elevation);
        }
    }

    let time = params.progress;
    if time.x >= 0.0 && rel >= 0.0 && rel < span && p.y >= time.y && p.y < time.y + time.z {
        rgb = select(vec3<f32>(29.0, 70.0, 34.0), vec3<f32>(85.0, 255.0, 112.0),
                     rel < span * time.x) / 255.0;
    }

    var over = textureSample(overlay_layer, nsf_sampler, in.uv);
    // Keep the five base voices on the right and grow left by whole columns.
    let grid = params.meter_grid;
    let size = params.meter_size;
    let col = floor((grid.x - p.x) / size.x);
    let row = floor((p.y - grid.y) / grid.z);
    let slot = col * grid.w + row;
    let x = p.x - (grid.x - col * size.x - size.y);
    if row >= 0.0 && row < grid.w && col >= 0.0 && slot < size.w && x >= 0.0 {
        let channel = params.channels[i32(slot)];
        let level = channel.w;
        let y = p.y - grid.y - row * grid.z;
        let segment = (x - size.y) / size.z + 15.0;
        if segment >= 0.0 && segment < 15.0 && y >= 2.0 && y < grid.z - 2.0 {
            if fract(segment) < 1.0 - 1.0 / size.z {
                rgb = select(vec3<f32>(32.0, 62.0, 37.0), channel.rgb, segment < level) / 255.0;
            }
        }
        if level == 0.0 {
            over = vec4<f32>(vec3<f32>(0.36, 0.56, 0.39) * over.a, over.a);
        }
    }
    return vec4<f32>(rgb * (1.0 - over.a) + over.rgb, 1.0);
}

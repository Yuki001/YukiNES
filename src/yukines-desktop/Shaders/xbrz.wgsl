// xBRZ 2x, adapted from the vendored xBrzNet CPU implementation (GPL-3.0).
// Copyright (c) 2025 Ho Tzin Mein. See xbrz-LICENSE.md.
// CPU computes exact IEEE-754 f64 decisions into R16Uint; GPU executes exact rot=0..3 integer blends.
@group(0) @binding(0) var source_frame: texture_2d<f32>;
@group(0) @binding(1) var blend_cmds: texture_2d<u32>;

struct VsOut {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var out: VsOut;
    if (idx == 0u) {
        out.position = vec4<f32>(-1.0, 1.0, 0.0, 1.0);
    } else if (idx == 1u) {
        out.position = vec4<f32>(3.0, 1.0, 0.0, 1.0);
    } else {
        out.position = vec4<f32>(-1.0, -3.0, 0.0, 1.0);
    }
    return out;
}

fn rotate_offset(p_in: vec2<i32>, rot: u32) -> vec2<i32> {
    var p = p_in;
    for (var n = 0u; n < rot; n++) {
        p = vec2<i32>(p.y, -p.x);
    }
    return p;
}

fn read_rgb(p: vec2<i32>, max_coord: vec2<i32>) -> vec3<i32> {
    let clamped = clamp(p, vec2<i32>(0, 0), max_coord);
    return vec3<i32>(round(textureLoad(source_frame, clamped, 0).rgb * 255.0));
}

fn blend_int(back: vec3<i32>, front: vec3<i32>, m: i32, denom: i32) -> vec3<i32> {
    return (front * m + back * (denom - m)) / denom;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let output_pixel = vec2<i32>(floor(in.position.xy));
    let center = output_pixel / 2;
    let q = output_pixel & vec2<i32>(1, 1);
    let max_coord = vec2<i32>(textureDimensions(source_frame, 0)) - vec2<i32>(1, 1);
    let c_center = clamp(center, vec2<i32>(0, 0), max_coord);

    var result = read_rgb(c_center, max_coord);
    let cmd = textureLoad(blend_cmds, c_center, 0).r;

    for (var rot = 0u; rot < 4u; rot++) {
        let nibble = (cmd >> (rot * 4u)) & 15u;
        let shape = nibble & 7u;
        if (shape == 0u) {
            continue;
        }
        let use_h = (nibble & 8u) != 0u;

        var local = q;
        for (var n = 0u; n < rot; n++) {
            local = vec2<i32>(1 - local.y, local.x);
        }

        var m = 0;
        var denom = 1;
        if (shape == 1u) {
            if (local.x == 1 && local.y == 1) {
                m = 21;
                denom = 100;
            }
        } else if (shape == 2u) {
            if (local.x == 1 && local.y == 1) {
                m = 5;
                denom = 6;
            } else if ((local.x == 0 && local.y == 1) || (local.x == 1 && local.y == 0)) {
                m = 1;
                denom = 4;
            }
        } else if (shape == 3u) {
            if (local.y == 1) {
                m = select(3, 1, local.x == 0);
                denom = 4;
            }
        } else if (shape == 4u) {
            if (local.x == 1) {
                m = select(3, 1, local.y == 0);
                denom = 4;
            }
        } else if (shape == 5u) {
            if (local.x == 1 && local.y == 1) {
                m = 1;
                denom = 2;
            }
        }

        if (m != 0) {
            let base_off = select(vec2<i32>(1, 0), vec2<i32>(0, 1), use_h);
            let px = read_rgb(center + rotate_offset(base_off, rot), max_coord);
            result = blend_int(result, px, m, denom);
        }
    }

    return vec4<f32>(vec3<f32>(result) / 255.0, 1.0);
}

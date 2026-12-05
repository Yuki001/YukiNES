@group(0) @binding(0) var source_frame: texture_2d<f32>;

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

fn clamp_pixel(p: vec2<i32>) -> vec2<i32> {
    let dims = vec2<i32>(textureDimensions(source_frame, 0));
    return clamp(p, vec2<i32>(0, 0), dims - vec2<i32>(1, 1));
}

fn sample_pixel(p: vec2<i32>) -> vec4<f32> {
    return textureLoad(source_frame, clamp_pixel(p), 0);
}

fn same(a: vec4<f32>, b: vec4<f32>) -> bool {
    return all(a == b);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let output_pixel = vec2<i32>(floor(in.position.xy));
    let center = output_pixel / 2;
    let a = sample_pixel(center);
    let b = sample_pixel(center + vec2<i32>(0, -1));
    let d = sample_pixel(center + vec2<i32>(-1, 0));
    let f = sample_pixel(center + vec2<i32>(1, 0));
    let h = sample_pixel(center + vec2<i32>(0, 1));
    let edge = !same(b, h) && !same(d, f);
    if (!edge) {
        return a;
    }
    let quadrant = output_pixel & vec2<i32>(1, 1);
    if (quadrant.x == 0 && quadrant.y == 0) {
        return select(a, d, same(d, b));
    } else if (quadrant.x == 1 && quadrant.y == 0) {
        return select(a, f, same(b, f));
    } else if (quadrant.x == 0 && quadrant.y == 1) {
        return select(a, d, same(d, h));
    } else {
        return select(a, f, same(h, f));
    }
}

@group(0) @binding(0) var slang_output: texture_2d<f32>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4<f32>(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y, 0.0, 1.0), uv);
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(slang_output));
    let pixel = clamp(vec2<i32>(vertex.uv * vec2<f32>(size)), vec2<i32>(0), size - 1);
    return vec4<f32>(textureLoad(slang_output, pixel, 0).rgb, 1.0);
}

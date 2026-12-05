// Integrate the coverage of neighbouring texels when magnifying pixel art.
// At integer scale this is exactly nearest-neighbour; fractional boundaries
// blend only the screen pixels that cover two source pixels, avoiding shimmer.
fn sample_pixels(p: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(source_frame, 0));
    var position = (params.source_rect.xy + p * params.source_rect.zw) * size;
    let raw_footprint = max(fwidth(position), vec2<f32>(0.00001));
    if (params.smooth_sampling == 0u) {
        let footprint = min(raw_footprint, vec2<f32>(1.0));
        let offset = fract(position) - vec2<f32>(0.5);
        position = floor(position) + vec2<f32>(0.5) + sign(offset)
            * max(abs(offset) - (vec2<f32>(0.5) - 0.5 * footprint), vec2<f32>(0.0)) / footprint;
    }
    // Do not bleed from outside the cropped viewport into its boundary pixels.
    let low = params.source_rect.xy * size + vec2<f32>(0.5);
    let high = (params.source_rect.xy + params.source_rect.zw) * size - vec2<f32>(0.5);
    return textureSample(source_frame, linear_sampler, clamp(position, low, high) / size);
}

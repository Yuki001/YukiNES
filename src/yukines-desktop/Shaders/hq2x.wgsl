// GPU adaptation of Ivan Neeson's Boost-licensed hq2x-csharp / Maxim Stepin rules.
// Integer YUV projection and channel division preserve reference rounding exactly.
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

const RULES: array<i32, 256> = array<i32, 256>(
    14,  1,  3,  5, 12,  1,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    14,  1,  3,  5, 12, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    12,  1,  3,  5, 12, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    13, 16,  3,  5, 12, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    14,  1,  3,  5, 13, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    14, 16,  3,  5, 13, 17,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    12, 16,  3,  5, 12, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    13, 17,  3,  5, 12, 15,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    14,  1, 19,  5, 12, 16,  3,  5, 18,  6,  4,  4,  2,  6,  4,  4,
    14,  1, 19,  5, 12,  1, 19,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    12, 16,  3,  5, 12, 16,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    12, 16, 19,  5, 12, 12, 19,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    14,  1,  3,  5, 12, 16,  3,  5, 18,  6,  4,  4, 18,  6,  4,  4,
    14, 16,  3,  5, 13, 17,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4,
    12,  1,  3,  5, 12, 12,  3,  5, 18,  6,  4,  4, 18,  6,  4,  4,
    13, 17,  3,  5, 12, 15,  3,  5,  2,  6,  4,  4,  2,  6,  4,  4
);

const ROT_COLOR: array<i32, 36> = array<i32, 36>(
    0, 1, 2, 3, 4, 5, 6, 7, 8,
    2, 5, 8, 1, 4, 7, 0, 3, 6,
    8, 7, 6, 5, 4, 3, 2, 1, 0,
    6, 3, 0, 7, 4, 1, 8, 5, 2
);

const ROT_BIT: array<i32, 32> = array<i32, 32>(
    0, 1, 2, 3, 4, 5, 6, 7,
    2, 4, 7, 1, 6, 0, 3, 5,
    7, 6, 5, 4, 3, 2, 1, 0,
    5, 3, 0, 6, 4, 1, 7, 2
);

fn proj(c: vec3<i32>) -> vec3<i32> {
    return vec3<i32>(
         19595 * c.r + 38470 * c.g +  7471 * c.b,
         -9642 * c.r - 18931 * c.g + 28574 * c.b,
         40304 * c.r - 33750 * c.g -  6554 * c.b
    );
}

fn similar(a: vec3<i32>, b: vec3<i32>) -> bool {
    let d = abs(proj(a) - proj(b));
    return d.x <= 48 * 65536 && d.y <= 7 * 65536 && d.z <= 6 * 65536;
}

fn lerp2(a: vec3<i32>, f: i32, b: vec3<i32>) -> vec3<i32> {
    return (a * f + b * (4 - f)) / 4;
}

fn lerp3(a: vec3<i32>, fa: i32, b: vec3<i32>, fb: i32, c: vec3<i32>) -> vec3<i32> {
    return (a * fa + b * fb + c) / (fa + fb + 1);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let q = vec2<i32>(floor(in.position.xy));
    let center = q / 2;
    let max_coord = vec2<i32>(textureDimensions(source_frame, 0)) - vec2<i32>(1, 1);

    var c: array<vec3<i32>, 9>;
    for (var i = 0; i < 9; i++) {
        let p = clamp(center + vec2<i32>(i % 3 - 1, i / 3 - 1), vec2<i32>(0, 0), max_coord);
        c[i] = vec3<i32>(round(textureLoad(source_frame, p, 0).rgb * 255.0));
    }

    var shape: i32 = 0;
    for (var i = 0; i < 8; i++) {
        let idx = select(i + 1, i, i < 4);
        if (similar(c[4], c[idx])) {
            shape |= (1 << u32(i));
        }
    }

    var rot = 0;
    if ((q.y & 1) == 0) {
        rot = select(1, 0, (q.x & 1) == 0);
    } else {
        rot = select(2, 3, (q.x & 1) == 0);
    }

    var rs: i32 = 0;
    for (var i = 0; i < 8; i++) {
        if ((shape & (1 << u32(ROT_BIT[rot * 8 + i]))) != 0) {
            rs |= (1 << u32(i));
        }
    }

    let a = c[4];
    let b = c[ROT_COLOR[rot * 9]];
    let d = c[ROT_COLOR[rot * 9 + 3]];
    let t = c[ROT_COLOR[rot * 9 + 1]];
    let s1 = (rs & 2) != 0;
    let s3 = (rs & 8) != 0;
    let s5 = (rs & 32) != 0;
    let s6 = (rs & 64) != 0;
    var result = a;

    switch (RULES[rs]) {
        case 1: { result = lerp2(a, 3, b); }
        case 2: { result = lerp2(a, 3, d); }
        case 3: { result = lerp2(a, 3, t); }
        case 4: { result = lerp3(a, 2, d, 1, t); }
        case 5: { result = lerp3(a, 2, b, 1, t); }
        case 6: { result = lerp3(a, 2, b, 1, d); }
        case 7: { result = lerp3(a, 5, t, 2, d); }
        case 8: { result = lerp3(a, 5, d, 2, t); }
        case 9: { result = lerp3(a, 6, d, 1, t); }
        case 10: { result = lerp3(a, 2, d, 3, t); }
        case 11: { result = lerp3(a, 14, d, 1, t); }
        case 12: { if (s1 && s3) { result = lerp3(a, 2, d, 1, t); } else { result = a; } }
        case 13: { if (s1 && s3) { result = lerp3(a, 2, d, 3, t); } else { result = a; } }
        case 14: { if (s1 && s3) { result = lerp3(a, 14, d, 1, t); } else { result = a; } }
        case 15: { if (s1 && s3) { result = lerp3(a, 2, d, 1, t); } else { result = lerp2(a, 3, b); } }
        case 16: { if (s1 && s3) { result = lerp3(a, 6, d, 1, t); } else { result = lerp2(a, 3, b); } }
        case 17: { if (s1 && s3) { result = lerp3(a, 2, d, 3, t); } else { result = lerp2(a, 3, b); } }
        case 18: { if (s1 && s5) { result = lerp3(a, 5, t, 2, d); } else { result = lerp2(a, 3, d); } }
        case 19: { if (s3 && s6) { result = lerp3(a, 5, d, 2, t); } else { result = lerp2(a, 3, t); } }
        default: {}
    }

    return vec4<f32>(vec3<f32>(result) / 255.0, 1.0);
}

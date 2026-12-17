#version 450

// hq2x pixel-art scaler based on Maxim Stepin's 256-rule lookup table.
// Integer YUV projection and channel division preserve exact reference rounding.
#pragma name Hq2x

layout(std140, set = 0, binding = 0) uniform UBO
{
    mat4 MVP;
    vec4 OutputSize;
    vec4 SourceSize;
    vec4 OriginalSize;
} global;

#pragma stage vertex
layout(location = 0) in vec4 Position;
layout(location = 1) in vec2 TexCoord;
layout(location = 0) out vec2 vTexCoord;

void main()
{
    gl_Position = global.MVP * Position;
    vTexCoord = TexCoord;
}

#pragma stage fragment
layout(location = 0) in vec2 vTexCoord;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 2) uniform sampler2D Source;

const int RULES[256] = int[256](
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

const int ROT_COLOR[36] = int[36](
    0, 1, 2, 3, 4, 5, 6, 7, 8,
    2, 5, 8, 1, 4, 7, 0, 3, 6,
    8, 7, 6, 5, 4, 3, 2, 1, 0,
    6, 3, 0, 7, 4, 1, 8, 5, 2
);

const int ROT_BIT[32] = int[32](
    0, 1, 2, 3, 4, 5, 6, 7,
    2, 4, 7, 1, 6, 0, 3, 5,
    7, 6, 5, 4, 3, 2, 1, 0,
    5, 3, 0, 6, 4, 1, 7, 2
);

ivec3 sample_rgb(ivec2 p, ivec2 max_coord)
{
    ivec2 clamped = clamp(p, ivec2(0), max_coord);
    vec2 uv = (vec2(clamped) + vec2(0.5)) * global.SourceSize.zw;
    return ivec3(round(textureLod(Source, uv, 0.0).rgb * 255.0));
}

ivec3 proj(ivec3 c)
{
    return ivec3(
         19595 * c.r + 38470 * c.g +  7471 * c.b,
         -9642 * c.r - 18931 * c.g + 28574 * c.b,
         40304 * c.r - 33750 * c.g -  6554 * c.b
    );
}

bool similar(ivec3 a, ivec3 b)
{
    ivec3 d = abs(proj(a) - proj(b));
    return d.x <= 48 * 65536 && d.y <= 7 * 65536 && d.z <= 6 * 65536;
}

ivec3 lerp2(ivec3 a, int f, ivec3 b)
{
    return (a * f + b * (4 - f)) / 4;
}

ivec3 lerp3(ivec3 a, int fa, ivec3 b, int fb, ivec3 c)
{
    return (a * fa + b * fb + c) / (fa + fb + 1);
}

ivec3 interp9(ivec3 a, ivec3 d, ivec3 t)
{
    return (a * 2 + d * 3 + t * 3) / 8;
}

void main()
{
    ivec2 dims = max(ivec2(round(global.SourceSize.xy)), ivec2(1));
    ivec2 max_coord = dims - ivec2(1);
    vec2 pos = clamp(vTexCoord * global.SourceSize.xy, vec2(0.0), vec2(max_coord) + vec2(0.999999));
    ivec2 center = ivec2(floor(pos));
    ivec2 q = clamp(ivec2(floor(fract(pos) * 2.0)), ivec2(0), ivec2(1));

    ivec3 c[9];
    for (int i = 0; i < 9; i++)
    {
        c[i] = sample_rgb(center + ivec2(i % 3 - 1, i / 3 - 1), max_coord);
    }

    int shape = 0;
    for (int i = 0; i < 8; i++)
    {
        int idx = (i < 4) ? i : (i + 1);
        if (similar(c[4], c[idx]))
        {
            shape |= (1 << i);
        }
    }

    int rot = (q.y == 0) ? ((q.x == 0) ? 0 : 1) : ((q.x == 0) ? 3 : 2);

    int rs = 0;
    for (int i = 0; i < 8; i++)
    {
        if ((shape & (1 << ROT_BIT[rot * 8 + i])) != 0)
        {
            rs |= (1 << i);
        }
    }

    ivec3 a = c[4];
    ivec3 b = c[ROT_COLOR[rot * 9]];
    ivec3 t = c[ROT_COLOR[rot * 9 + 1]];
    ivec3 d = c[ROT_COLOR[rot * 9 + 3]];
    ivec3 r = c[ROT_COLOR[rot * 9 + 5]];
    ivec3 u = c[ROT_COLOR[rot * 9 + 7]];
    ivec3 result = a;

    switch (RULES[rs])
    {
        case 1:  result = lerp2(a, 3, b); break;
        case 2:  result = lerp2(a, 3, d); break;
        case 3:  result = lerp2(a, 3, t); break;
        case 4:  result = lerp3(a, 2, d, 1, t); break;
        case 5:  result = lerp3(a, 2, b, 1, t); break;
        case 6:  result = lerp3(a, 2, b, 1, d); break;
        case 12: result = similar(d, t) ? lerp3(a, 2, d, 1, t) : a; break;
        case 13: result = similar(d, t) ? interp9(a, d, t) : a; break;
        case 14: result = similar(d, t) ? lerp3(a, 14, d, 1, t) : a; break;
        case 15: result = similar(d, t) ? lerp3(a, 2, d, 1, t) : lerp2(a, 3, b); break;
        case 16: result = similar(d, t) ? lerp3(a, 6, d, 1, t) : lerp2(a, 3, b); break;
        case 17: result = similar(d, t) ? interp9(a, d, t) : lerp2(a, 3, b); break;
        case 18: result = similar(t, r) ? lerp3(a, 5, t, 2, d) : lerp2(a, 3, d); break;
        case 19: result = similar(d, u) ? lerp3(a, 5, d, 2, t) : lerp2(a, 3, t); break;
        default: break;
    }

    FragColor = vec4(vec3(result) / 255.0, 1.0);
}

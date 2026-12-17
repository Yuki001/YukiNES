#version 450

// Pure-GPU xBRZ 2x pixel-art scaler based on Zenju's xBRZ algorithm (GPL-3.0).
// See Shaders/xbrz-LICENSE.md for full attribution.
#pragma name Xbrz2x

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

const float EQUAL_TOLERANCE = 30.0;
const float STEEP_THRESHOLD = 2.2;
const float DOMINANT_THRESHOLD = 3.6;
const float CENTER_BIAS = 4.0;

ivec3 sample_rgb(ivec2 p, ivec2 max_coord)
{
    ivec2 clamped = clamp(p, ivec2(0), max_coord);
    vec2 uv = (vec2(clamped) + vec2(0.5)) * global.SourceSize.zw;
    return ivec3(round(textureLod(Source, uv, 0.0).rgb * 255.0));
}

float color_dist(ivec3 a, ivec3 b)
{
    vec3 diff = vec3(a - b);
    float yy = 0.2627 * diff.r + (1.0 - 0.0593 - 0.2627) * diff.g + 0.0593 * diff.b;
    float cb = (0.5 / (1.0 - 0.0593)) * (diff.b - yy);
    float cr = (0.5 / (1.0 - 0.2627)) * (diff.r - yy);
    return sqrt(yy * yy + cb * cb + cr * cr);
}

bool color_eq(ivec3 a, ivec3 b)
{
    return color_dist(a, b) < EQUAL_TOLERANCE;
}

ivec2 rotate_offset(ivec2 p_in, uint rot)
{
    ivec2 p = p_in;
    for (uint n = 0u; n < rot; n++)
    {
        p = ivec2(p.y, -p.x);
    }
    return p;
}

ivec3 blend_int(ivec3 back, ivec3 front, int m, int denom)
{
    return (front * m + back * (denom - m)) / denom;
}

ivec4 preprocess_cell(ivec2 p, ivec2 max_coord)
{
    ivec3 b = sample_rgb(p + ivec2(0, -1), max_coord);
    ivec3 c = sample_rgb(p + ivec2(1, -1), max_coord);
    ivec3 e = sample_rgb(p + ivec2(-1, 0), max_coord);
    ivec3 f = sample_rgb(p + ivec2(0, 0), max_coord);
    ivec3 g = sample_rgb(p + ivec2(1, 0), max_coord);
    ivec3 h = sample_rgb(p + ivec2(2, 0), max_coord);
    ivec3 i = sample_rgb(p + ivec2(-1, 1), max_coord);
    ivec3 j = sample_rgb(p + ivec2(0, 1), max_coord);
    ivec3 k = sample_rgb(p + ivec2(1, 1), max_coord);
    ivec3 l = sample_rgb(p + ivec2(2, 1), max_coord);
    ivec3 n = sample_rgb(p + ivec2(0, 2), max_coord);
    ivec3 o = sample_rgb(p + ivec2(1, 2), max_coord);

    ivec4 res = ivec4(0);
    if (!((f == g && j == k) || (f == j && g == k)))
    {
        float jg = color_dist(i, f)
            + color_dist(f, c)
            + color_dist(n, k)
            + color_dist(k, h)
            + CENTER_BIAS * color_dist(j, g);
        float fk = color_dist(e, j)
            + color_dist(j, o)
            + color_dist(b, g)
            + color_dist(g, l)
            + CENTER_BIAS * color_dist(f, k);

        if (jg < fk)
        {
            int ty = (DOMINANT_THRESHOLD * jg < fk) ? 2 : 1;
            if (f != g && f != j) res.x = ty;
            if (k != j && k != g) res.w = ty;
        }
        else if (fk < jg)
        {
            int ty = (DOMINANT_THRESHOLD * fk < jg) ? 2 : 1;
            if (j != f && j != k) res.z = ty;
            if (g != f && g != k) res.y = ty;
        }
    }
    return res;
}

void main()
{
    ivec2 dims = max(ivec2(round(global.SourceSize.xy)), ivec2(1));
    ivec2 max_coord = dims - ivec2(1);
    vec2 pos = clamp(vTexCoord * global.SourceSize.xy, vec2(0.0), vec2(max_coord) + vec2(0.999999));
    ivec2 center = ivec2(floor(pos));
    ivec2 q = clamp(ivec2(floor(fract(pos) * 2.0)), ivec2(0), ivec2(1));

    int p_nw = preprocess_cell(center + ivec2(-1, -1), max_coord).w;
    int p_n  = preprocess_cell(center + ivec2(0, -1), max_coord).z;
    int p_c  = preprocess_cell(center, max_coord).x;
    int p_w  = preprocess_cell(center + ivec2(-1, 0), max_coord).y;
    uint info = uint(p_nw | (p_n << 2) | (p_c << 4) | (p_w << 6));

    ivec3 e = sample_rgb(center, max_coord);
    ivec3 result = e;

    for (uint rot = 0u; rot < 4u; rot++)
    {
        uint shift = rot * 2u;
        uint b = (shift == 0u)
            ? info
            : (((info << shift) | (info >> (8u - shift))) & 0xFFu);
        uint bc = (b >> 4u) & 3u;
        if (bc == 0u)
        {
            continue;
        }

        ivec3 f = sample_rgb(center + rotate_offset(ivec2(1, 0), rot), max_coord);
        ivec3 h = sample_rgb(center + rotate_offset(ivec2(0, 1), rot), max_coord);
        ivec3 g = sample_rgb(center + rotate_offset(ivec2(-1, 1), rot), max_coord);
        ivec3 c = sample_rgb(center + rotate_offset(ivec2(1, -1), rot), max_coord);
        ivec3 i = sample_rgb(center + rotate_offset(ivec2(1, 1), rot), max_coord);

        bool line = true;
        if (bc < 2u)
        {
            if ((((b >> 2u) & 3u) != 0u && !color_eq(e, g))
                || (((b >> 6u) & 3u) != 0u && !color_eq(e, c))
                || (!color_eq(e, i)
                    && color_eq(g, h)
                    && color_eq(h, i)
                    && color_eq(i, f)
                    && color_eq(f, c)))
            {
                line = false;
            }
        }

        bool use_h = color_dist(e, f) > color_dist(e, h);

        int shape = 1;
        if (line)
        {
            float fg = color_dist(f, g);
            float hc = color_dist(h, c);
            ivec3 w_px = sample_rgb(center + rotate_offset(ivec2(-1, 0), rot), max_coord);
            ivec3 n_px = sample_rgb(center + rotate_offset(ivec2(0, -1), rot), max_coord);
            bool shallow = (STEEP_THRESHOLD * fg <= hc) && (e != g) && (w_px != g);
            bool steep = (STEEP_THRESHOLD * hc <= fg) && (e != c) && (n_px != c);
            if (shallow && steep) shape = 2;
            else if (shallow)     shape = 3;
            else if (steep)       shape = 4;
            else                  shape = 5;
        }

        ivec2 local = q;
        for (uint n = 0u; n < rot; n++)
        {
            local = ivec2(1 - local.y, local.x);
        }

        int m = 0;
        int denom = 1;
        if (shape == 1)
        {
            if (local.x == 1 && local.y == 1) { m = 21; denom = 100; }
        }
        else if (shape == 2)
        {
            if (local.x == 1 && local.y == 1) { m = 5; denom = 6; }
            else if ((local.x == 0 && local.y == 1) || (local.x == 1 && local.y == 0)) { m = 1; denom = 4; }
        }
        else if (shape == 3)
        {
            if (local.y == 1) { m = (local.x == 0) ? 1 : 3; denom = 4; }
        }
        else if (shape == 4)
        {
            if (local.x == 1) { m = (local.y == 0) ? 1 : 3; denom = 4; }
        }
        else if (shape == 5)
        {
            if (local.x == 1 && local.y == 1) { m = 1; denom = 2; }
        }

        if (m != 0)
        {
            ivec3 px = use_h ? h : f;
            result = blend_int(result, px, m, denom);
        }
    }

    FragColor = vec4(vec3(result) / 255.0, 1.0);
}

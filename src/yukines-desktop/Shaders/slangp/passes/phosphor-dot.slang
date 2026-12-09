#version 450

/* Phosphor Dot shader v3.2 by Roc-Y (Copyright (C) 2022-2023 Roc-Y - rocky02009@163.com) */
#pragma name HtDot

layout(push_constant) uniform Push
{
    float DOT_GAMMA;
    float LINEAR_X;
    float LINEAR_Y;
    float MT_SAMPLE;
    float PIC_SCALE_X;
    float PIC_SCALE_Y;
    float DOT_PITCH_X;
    float DOT_PITCH_Y;
    float DOT_SCALE_X;
    float DOT_SCALE_Y;
    float CURVE_X;
    float CURVE_Y;
    float DOT_OPACITY;
    float DOT_BLOOM;
} params;

#pragma parameter DOT_GAMMA "Gamma Emulated" 2.4 1.0 4.0 0.1
#pragma parameter LINEAR_X "Linear Filter(X) [-0.10=CRT-Mode]" 0.0 -0.1 1.0 0.1
#pragma parameter LINEAR_Y "Linear Filter(Y)" 0.0 0.0 1.0 0.1
#pragma parameter MT_SAMPLE "Dot Sampler Mode[0=Center 1=Multiple]" 1.0 0.0 1.0 1.0
#pragma parameter PIC_SCALE_X "Picture Scale(X)" 1.0 -10.0 10.0 0.01
#pragma parameter PIC_SCALE_Y "Picture Scale(Y)" 1.0 -10.0 10.0 0.01
#pragma parameter DOT_PITCH_X "Dot Pitch(X)" 1.0 0.0 10.0 0.1
#pragma parameter DOT_PITCH_Y "Dot Pitch(Y)" 1.0 0.1 10.0 0.1
#pragma parameter DOT_SCALE_X "Dot Scale(X)" 1.0 0.1 2.0 0.05
#pragma parameter DOT_SCALE_Y "Dot Scale(Y)" 1.0 0.1 2.0 0.05
#pragma parameter DOT_OPACITY "Dot Opacity" 1.0 0.0 1.0 0.05
#pragma parameter DOT_BLOOM "Dot Bloom" 0.0 0.0 2.0 0.05
#pragma parameter CURVE_X "CRT Curvature(X)" 0.0 0.0 1.0 0.01
#pragma parameter CURVE_Y "CRT Curvature(Y)" 0.0 0.0 1.0 0.01

#define SCREEN_GAMMA 2.2
#define HALFTONE_STRENGTH 0.7

layout(std140, binding = 0) uniform UBO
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
layout(binding = 1) uniform sampler2D Source;

float luma(vec3 col)
{
    return col.r * 0.3 + col.g * 0.6 + col.b * 0.1;
}

vec3 texture_blur(sampler2D src, vec2 uv, vec4 src_size, vec2 blur)
{
    vec2 pix_co = uv * src_size.xy;
    pix_co = clamp(fract(pix_co + blur * 0.5) / (blur + 0.000001), 0.0, 1.0) + floor(pix_co + blur * 0.5) - 0.5;
    return texture(src, pix_co * src_size.zw).rgb;
}

vec2 curve_x(vec2 uv)
{
    if (params.CURVE_X < 0.005 && params.CURVE_Y < 0.005)
        return uv;
    vec2 r = 1.0 / clamp(vec2(params.CURVE_X * 2.0, params.CURVE_Y), 0.01, 1.0);
    vec2 uv2 = (uv - 0.50001) * 2.0;
    uv2 /= sin(uv2 / r) / sin(1.0 / r) / uv2;
    vec2 depth = r - cos(uv2 / r) * r;
    uv2 /= (1.0 - depth.yx * 0.3);
    uv2 = uv2 * 0.5 + 0.50001;
    return vec2(uv2.x, uv.y);
}

void main()
{
    vec2 scale0 = global.OutputSize.xy * global.OriginalSize.zw * vec2(params.PIC_SCALE_X, params.PIC_SCALE_Y);
    if (params.DOT_PITCH_X > 0.999) scale0.x = floor(scale0.x + 0.05);
    if (params.DOT_PITCH_Y > 0.999) scale0.y = floor(scale0.y + 0.05);
    vec2 scale = scale0 * global.OriginalSize.xy * global.SourceSize.zw;

    vec2 pix_co = floor(vTexCoord * global.OutputSize.xy) + 0.5;
    pix_co += floor((global.SourceSize.xy * scale - global.OutputSize.xy) * 0.5 + 0.5);
    vec2 uv = curve_x(pix_co / global.SourceSize.xy / scale);

    float uv_offset_x = 0.0;
    vec2 Linear = vec2(params.LINEAR_X, params.LINEAR_Y);
    if (params.LINEAR_X < -0.05)
    {
        vec3 col_l = texture_blur(Source, uv - vec2(global.OriginalSize.z * 0.45, 0.0), global.SourceSize, vec2(0.0));
        vec3 col_r = texture_blur(Source, uv + vec2(global.OriginalSize.z * 0.45, 0.0), global.SourceSize, vec2(0.0));
        uv_offset_x = (luma(col_l) - luma(col_r)) * global.OriginalSize.w * 0.15;
        Linear.x = (luma(col_l) + luma(col_r)) / 4.0 + 0.5;
    }

    vec3 texColor = texture_blur(Source, uv - vec2(uv_offset_x, 0.0), global.SourceSize, Linear);

    vec2 dot_size = floor(scale0 * vec2(params.DOT_PITCH_X, params.DOT_PITCH_Y) + 0.5);
    if (dot_size.x < 1.5) dot_size.x = params.DOT_PITCH_X > 0.001 ? 2.0 : 1.0;
    if (dot_size.y < 0.5) dot_size.y = 1.0;

    vec3 col1;
    if (params.MT_SAMPLE == 1.0)
    {
        col1 = texColor;
    }
    else
    {
        vec2 sample_co = floor(pix_co / dot_size) * dot_size + dot_size * 0.5;
        col1 = texture_blur(Source, curve_x(sample_co / global.SourceSize.xy / scale) - vec2(uv_offset_x, 0.0), global.SourceSize, Linear);
    }
    col1 = sqrt(col1);

    vec3 dot_radius_x = (col1 * HALFTONE_STRENGTH + (1.0 - HALFTONE_STRENGTH)) * dot_size.x * 0.5 * params.DOT_SCALE_X;
    float dot_ratio = (dot_size.x * params.DOT_SCALE_X) / (dot_size.y * params.DOT_SCALE_Y);

    vec2 center_offset = vec2(0.0);
    if (dot_size.x > 2.5)
    {
        center_offset.x = dot_size.x * 0.5;
    }
    else
    {
        dot_radius_x *= 2.0;
        dot_ratio *= 2.0;
    }
    if (dot_size.y > 2.5) center_offset.y = dot_size.y * 0.5;
    else dot_ratio *= 0.5;

    vec2 pix_co_sub = mod(pix_co, dot_size) - center_offset;
    pix_co_sub.y *= dot_ratio;
    float dist = length(pix_co_sub);

    vec3 col2;
    if (dist > 0.1)
    {
        vec2 s_pcs = pix_co_sub * pix_co_sub;
        float s_dr = dot_ratio * dot_ratio;
        float coef = sqrt((s_pcs.x * s_dr * s_dr + s_pcs.y * s_dr) / (s_pcs.x * s_dr * s_dr + s_pcs.y));
        col2 = clamp((dot_radius_x - dist + 0.5 * coef) / coef, 0.0, 1.0);
    }
    else
    {
        col2 = clamp((dot_radius_x * 2.0 - clamp(dot_radius_x * 2.0 - dot_ratio, 0.0, 1.0)) * 2.0 * dot_radius_x / dot_ratio, 0.0, 1.0);
    }

    col2 *= pow(col1 / (col1 * HALFTONE_STRENGTH + 1.0 - HALFTONE_STRENGTH), vec3(2.0));
    FragColor = vec4(pow(mix(texColor, col2, params.DOT_OPACITY) + texColor * params.DOT_BLOOM, vec3(1.0 / SCREEN_GAMMA)), 1.0);
}

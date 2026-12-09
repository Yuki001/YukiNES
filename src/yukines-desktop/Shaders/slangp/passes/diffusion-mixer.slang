#version 450

// Phosphor Dot v3.2 by Roc-Y - Diffusion Mixer Pass
layout(push_constant) uniform Push
{
    float PIC_SCALE_X;
    float PIC_SCALE_Y;
    float DOT_PITCH_X;
    float DOT_PITCH_Y;
    float CURVE_X;
    float CURVE_Y;
    float DOT_GAMMA;
    float DIFFUSION;
} params;

#pragma parameter DOT_GAMMA "Gamma Emulated" 2.4 1.0 4.0 0.1
#pragma parameter PIC_SCALE_X "Picture Scale(X)" 1.0 -10.0 10.0 0.01
#pragma parameter PIC_SCALE_Y "Picture Scale(Y)" 1.0 -10.0 10.0 0.01
#pragma parameter DOT_PITCH_X "Dot Pitch(X)" 1.0 0.0 10.0 0.1
#pragma parameter DOT_PITCH_Y "Dot Pitch(Y)" 1.0 0.1 10.0 0.1
#pragma parameter CURVE_X "CRT Curvature(X)" 0.0 0.0 1.0 0.01
#pragma parameter CURVE_Y "CRT Curvature(Y)" 0.0 0.0 1.0 0.01
#pragma parameter DIFFUSION "CRT Diffusion" 0.5 0.0 2.0 0.05

#define SCREEN_GAMMA 2.2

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
layout(binding = 2) uniform sampler2D HtDot;

vec2 curve_x(vec2 uv)
{
    if (params.CURVE_X < 0.005 && params.CURVE_Y < 0.005)
        return uv;
    vec2 r = 1.0 / clamp(vec2(params.CURVE_X * 2.0, params.CURVE_Y), 0.01, 1.0);
    vec2 uv2 = (uv - 0.50001) * 2.0;
    uv2 /= sin(uv2 / r) / sin(1.0 / r) / uv2;
    vec2 depth = r - cos(uv2 / r) * r;
    uv2 /= (1.0 - depth.yx * 0.3);
    uv2 = uv2 / 2.0 + 0.50001;
    return vec2(uv2.x, uv.y);
}

void main()
{
    if (params.DIFFUSION <= 0.01)
    {
        FragColor = vec4(texture(HtDot, vTexCoord).rgb, 1.0);
        return;
    }

    vec2 scale0 = global.OutputSize.xy * global.OriginalSize.zw * vec2(params.PIC_SCALE_X, params.PIC_SCALE_Y);
    if (params.DOT_PITCH_X > 0.999) scale0.x = floor(scale0.x + 0.05);
    if (params.DOT_PITCH_Y > 0.999) scale0.y = floor(scale0.y + 0.05);
    vec2 scale = scale0 * global.OriginalSize.xy * global.SourceSize.zw;

    vec2 pix_co = floor(vTexCoord * global.OutputSize.xy) + 0.5;
    pix_co += floor((global.SourceSize.xy * scale - global.OutputSize.xy) / 2.0 + 0.5);
    vec2 uv = pix_co / (global.SourceSize.xy * scale);
    vec3 texColor = texture(Source, curve_x((uv - 0.5) / 1.0526 + 0.5)).rgb;

    vec2 dot_size = floor(scale0 * vec2(params.DOT_PITCH_X, params.DOT_PITCH_Y) + 0.5);
    if (dot_size.x < 1.5) dot_size.x = params.DOT_PITCH_X > 0.001 ? 2.0 : 1.0;
    if (dot_size.y < 0.5) dot_size.y = 1.0;

    float dot_radius_x = dot_size.x * 0.207;
    float dot_ratio = dot_size.x / dot_size.y;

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

    vec2 pix_co_sub = mod(pix_co + dot_size * 0.5, dot_size) - center_offset;
    pix_co_sub.y *= dot_ratio;
    float dist = length(pix_co_sub);

    vec3 col2;
    if (dist - 0.5 > dot_size.x * 0.212)
    {
        col2 = vec3(0.0);
    }
    else
    {
        vec2 s_pcs = pix_co_sub * pix_co_sub;
        float s_dr = dot_ratio * dot_ratio;
        float coef = sqrt((s_pcs.x * s_dr * s_dr + s_pcs.y * s_dr) / (s_pcs.x * s_dr * s_dr + s_pcs.y));
        col2 = clamp((dot_radius_x - dist + 0.5 * coef) / coef, 0.0, 1.0) * texColor;
    }

    vec3 Diffusion = texture(Source, curve_x(uv * 0.96 + 0.02)).rgb;
    float diff = params.DIFFUSION * params.DIFFUSION;
    vec3 mixed = pow(texture(HtDot, vTexCoord).rgb, vec3(SCREEN_GAMMA)) + (col2 + Diffusion) * diff;
    FragColor = vec4(pow(mixed, vec3(1.0 / SCREEN_GAMMA)), 1.0);
}

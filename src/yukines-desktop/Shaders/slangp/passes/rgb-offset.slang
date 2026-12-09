#version 450

// Phosphor Dot v3.2 by Roc-Y - RGB Offset, Curvature Y & Stretch Pass
layout(push_constant) uniform Push
{
    vec4 SourceSize;
    vec4 OriginalSize;
    vec4 OutputSize;
    uint FrameCount;
    float PIC_SCALE_X;
    float PIC_SCALE_Y;
    float DOT_PITCH_X;
    float DOT_PITCH_Y;
    float CURVE_X;
    float CURVE_Y;
    float unalign;
    float STRETCH_X;
    float STRETCH_Y;
} params;

#pragma parameter PIC_SCALE_X "Picture Scale(X)" 1.0 -10.0 10.0 0.01
#pragma parameter PIC_SCALE_Y "Picture Scale(Y)" 1.0 -10.0 10.0 0.01
#pragma parameter DOT_PITCH_X "Dot Pitch(X)" 1.0 0.0 10.0 0.1
#pragma parameter DOT_PITCH_Y "Dot Pitch(Y)" 1.0 0.1 10.0 0.1
#pragma parameter CURVE_X "CRT Curvature(X)" 0.0 0.0 1.0 0.01
#pragma parameter CURVE_Y "CRT Curvature(Y)" 0.0 0.0 1.0 0.01
#pragma parameter unalign "RGB Offset" 0.0 -1.0 1.0 0.1
#pragma parameter STRETCH_X "Stretch to Fullscreen(X)" 1.0 0.0 2.0 0.1
#pragma parameter STRETCH_Y "Stretch to Fullscreen(Y)" 1.0 0.0 2.0 0.1

layout(std140, set = 0, binding = 0) uniform UBO
{
    mat4 MVP;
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

vec4 cubic(float x)
{
    float x2 = x * x;
    float x3 = x2 * x;
    return vec4(
        3.0 * x2 - x3 - 3.0 * x + 1.0,
        3.0 * x3 - 6.0 * x2 + 4.0,
        3.0 * x2 - 3.0 * x3 + 3.0 * x + 1.0,
        x3) / 6.0;
}

vec3 texture_bicubic(sampler2D src, vec2 texcoord, vec2 texscale, float offset_pixco)
{
    texcoord -= 0.5;
    float fx = fract(texcoord.x);
    float fy = fract(texcoord.y);
    texcoord -= vec2(fx, fy);

    vec4 xcubic = cubic(fx);
    vec4 ycubic = cubic(fy);
    vec4 c = vec4(texcoord.x - 0.5, texcoord.x + 1.5, texcoord.y - 0.5, texcoord.y + 1.5);
    vec4 s = vec4(xcubic.x + xcubic.y, xcubic.z + xcubic.w, ycubic.x + ycubic.y, ycubic.z + ycubic.w);
    vec4 offset = c + vec4(xcubic.y, xcubic.w, ycubic.y, ycubic.w) / s;

    vec3 sample0 = vec3(
        texture(src, vec2(offset.x + offset_pixco, offset.z) * texscale).r,
        texture(src, vec2(offset.x,                offset.z) * texscale).g,
        texture(src, vec2(offset.x - offset_pixco, offset.z) * texscale).b);
    vec3 sample1 = vec3(
        texture(src, vec2(offset.y + offset_pixco, offset.z) * texscale).r,
        texture(src, vec2(offset.y,                offset.z) * texscale).g,
        texture(src, vec2(offset.y - offset_pixco, offset.z) * texscale).b);
    vec3 sample2 = vec3(
        texture(src, vec2(offset.x + offset_pixco, offset.w) * texscale).r,
        texture(src, vec2(offset.x,                offset.w) * texscale).g,
        texture(src, vec2(offset.x - offset_pixco, offset.w) * texscale).b);
    vec3 sample3 = vec3(
        texture(src, vec2(offset.y + offset_pixco, offset.w) * texscale).r,
        texture(src, vec2(offset.y,                offset.w) * texscale).g,
        texture(src, vec2(offset.y - offset_pixco, offset.w) * texscale).b);

    float sx = s.x / (s.x + s.y);
    float sy = s.z / (s.z + s.w);
    return mix(mix(sample3, sample2, sx), mix(sample1, sample0, sx), sy);
}

vec3 texture_cubic_y(sampler2D src, vec2 texcoord, vec2 texscale, float offset_pixco)
{
    texcoord.y -= 0.5;
    float fy = fract(texcoord.y);
    texcoord.y -= fy;

    vec4 ycubic = cubic(fy);
    vec2 c = vec2(texcoord.y - 0.5, texcoord.y + 1.5);
    vec2 s = vec2(ycubic.x + ycubic.y, ycubic.z + ycubic.w);
    vec2 offset = c + vec2(ycubic.y, ycubic.w) / s;

    vec3 sample0 = vec3(
        texture(src, vec2(texcoord.x + offset_pixco, offset.x) * texscale).r,
        texture(src, vec2(texcoord.x,                offset.x) * texscale).g,
        texture(src, vec2(texcoord.x - offset_pixco, offset.x) * texscale).b);
    vec3 sample1 = vec3(
        texture(src, vec2(texcoord.x + offset_pixco, offset.y) * texscale).r,
        texture(src, vec2(texcoord.x,                offset.y) * texscale).g,
        texture(src, vec2(texcoord.x - offset_pixco, offset.y) * texscale).b);

    return mix(sample1, sample0, s.x / (s.x + s.y));
}

vec2 curve_y(vec2 uv)
{
    if (params.CURVE_X < 0.005 && params.CURVE_Y < 0.005)
        return uv;
    vec2 r = 1.0 / clamp(vec2(params.CURVE_X * 2.0, params.CURVE_Y), 0.01, 1.0);
    vec2 uv2 = (uv - 0.50001) * 2.0;
    uv2 /= sin(uv2 / r) / sin(1.0 / r) / uv2;
    vec2 depth = r - cos(uv2 / r) * r;
    uv2 /= (1.0 - depth.yx * 0.3);
    uv2 = uv2 / 2.0 + 0.50001;
    return vec2(uv.x, uv2.y);
}

void main()
{
    vec2 scale0 = params.SourceSize.xy * params.OriginalSize.zw * vec2(params.PIC_SCALE_X, params.PIC_SCALE_Y);
    if (params.DOT_PITCH_X > 0.999) scale0.x = floor(scale0.x + 0.05);
    if (params.DOT_PITCH_Y > 0.999) scale0.y = floor(scale0.y + 0.05);

    float offset_coef = params.OriginalSize.x < 480.0 ? 1.0 : 2.0;
    float offset_pixco = floor(scale0.x * 0.333 * clamp(params.unalign * offset_coef, -1.0, 1.0) + 0.5);
    vec2 stretch_ratio = clamp(scale0 / (params.SourceSize.xy * params.OriginalSize.zw), 0.0, 1.0);

    const float TH = 0.95;
    if ((stretch_ratio.x > TH || params.STRETCH_X < 0.001)
        && (stretch_ratio.y > TH || params.STRETCH_Y < 0.001)
        && params.CURVE_Y < 0.01 && params.CURVE_X < 0.01)
    {
        FragColor = vec4(
            texture(Source, vTexCoord + vec2(params.SourceSize.z * offset_pixco, 0.0)).r,
            texture(Source, vTexCoord).g,
            texture(Source, vTexCoord - vec2(params.SourceSize.z * offset_pixco, 0.0)).b,
            1.0);
    }
    else
    {
        stretch_ratio = (stretch_ratio - 1.0) * vec2(params.STRETCH_X, params.STRETCH_Y) + 1.0;
        vec2 texcoord = curve_y(vTexCoord) * params.SourceSize.xy * stretch_ratio;
        texcoord += floor(params.SourceSize.xy * (1.0 - stretch_ratio) / 2.0 + 0.5);

        vec3 color = (stretch_ratio.x > TH || params.STRETCH_X < 0.001)
            ? texture_cubic_y(Source, texcoord, params.SourceSize.zw, offset_pixco)
            : texture_bicubic(Source, texcoord, params.SourceSize.zw, offset_pixco);
        FragColor = vec4(color, 1.0);
    }
}

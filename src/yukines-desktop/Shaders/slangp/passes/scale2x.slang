#version 450

// Scale2x (AdvMAME2x) edge-preserving 2x pixel-art scaler.
#pragma name Scale2x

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

ivec3 sample_rgb(ivec2 p, ivec2 max_coord)
{
    ivec2 clamped = clamp(p, ivec2(0), max_coord);
    vec2 uv = (vec2(clamped) + vec2(0.5)) * global.SourceSize.zw;
    return ivec3(round(textureLod(Source, uv, 0.0).rgb * 255.0));
}

void main()
{
    ivec2 dims = max(ivec2(round(global.SourceSize.xy)), ivec2(1));
    ivec2 max_coord = dims - ivec2(1);
    vec2 pos = clamp(vTexCoord * global.SourceSize.xy, vec2(0.0), vec2(max_coord) + vec2(0.999999));
    ivec2 center = ivec2(floor(pos));
    ivec2 q = clamp(ivec2(floor(fract(pos) * 2.0)), ivec2(0), ivec2(1));

    ivec3 a = sample_rgb(center, max_coord);
    ivec3 b = sample_rgb(center + ivec2(0, -1), max_coord);
    ivec3 d = sample_rgb(center + ivec2(-1, 0), max_coord);
    ivec3 f = sample_rgb(center + ivec2(1, 0), max_coord);
    ivec3 h = sample_rgb(center + ivec2(0, 1), max_coord);

    ivec3 result = a;
    if (b != h && d != f)
    {
        if (q.x == 0 && q.y == 0)
            result = (d == b) ? d : a;
        else if (q.x == 1 && q.y == 0)
            result = (b == f) ? f : a;
        else if (q.x == 0 && q.y == 1)
            result = (d == h) ? d : a;
        else
            result = (h == f) ? f : a;
    }

    FragColor = vec4(vec3(result) / 255.0, 1.0);
}

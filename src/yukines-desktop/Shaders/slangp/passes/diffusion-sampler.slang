#version 450

// Phosphor Dot v3.2 - Radial Gaussian Diffusion Sampler Pass
layout(push_constant) uniform Push
{
    float DOT_GAMMA;
    float DIFFUSION;
} params;

#pragma parameter DOT_GAMMA "Gamma Emulated" 2.4 1.0 4.0 0.1
#pragma parameter DIFFUSION "CRT Diffusion" 0.5 0.0 2.0 0.05

layout(std140, set = 0, binding = 0) uniform UBO
{
    mat4 MVP;
    vec4 OutputSize;
    vec4 SourceSize;
    vec4 OriginalSize;
    vec4 FinalViewportSize;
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
layout(set = 0, binding = 1) uniform sampler2D ColorAdj;

void main()
{
    if (params.DIFFUSION <= 0.01)
    {
        FragColor = vec4(0.0);
        return;
    }

    const float Pi = 6.28318530718;
    const float Directions = 16.0;
    const float Quality = 5.0;
    float Size = 8.0 * (1.0 + pow(length(vTexCoord - vec2(0.5)) / 5.0, 2.0) * 10.0);
    vec2 Radius = Size / vec2(global.FinalViewportSize.x / global.FinalViewportSize.y * 240.0, 240.0);

    vec2 uv = (vTexCoord - 0.5) / 0.95 + 0.5;
    vec3 Color = texture(ColorAdj, uv).rgb;

    for (float d = -Pi / Directions / 2.0; d < Pi - Pi / Directions / 2.0; d += Pi / Directions)
    {
        for (float i = 1.0 / Quality; i < 0.999; i += 1.0 / Quality)
        {
            Color += texture(ColorAdj, uv + vec2(cos(d), sin(d)) * Radius * i).rgb * pow(1.0 - i, 2.0);
        }
    }
    Color /= (Quality - 1.0) * Directions + 1.0;

    FragColor = vec4(Color * vec3(0.56, 0.71, 1.0), 1.0);
}

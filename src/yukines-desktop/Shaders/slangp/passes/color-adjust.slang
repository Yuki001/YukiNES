#version 450

// Phosphor Dot v3.2 by Roc-Y - Color Adjustment Pass
#pragma name ColorAdj

layout(push_constant) uniform Push
{
    float NTSCintensity;
    float CT;
    float BRT;
    float DOT_GAMMA;
} params;

#pragma parameter NTSCintensity "NTSC Color intensity" 0.0 0.0 1.0 0.1
#pragma parameter CT "Color Temperature Adjust (K)" 0.0 -2800.0 2800.0 100.0
#pragma parameter BRT "Brightness" 1.0 0.1 2.0 0.05
#pragma parameter DOT_GAMMA "Gamma Emulated" 2.4 1.0 4.0 0.1

#define DisplayCT 6500.0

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

vec3 NTSCtoSRGB(vec3 c)
{
    const mat3x3 NTSCtoXYZ = mat3x3(
        0.6068909, 0.1735011, 0.2003480,
        0.2989164, 0.5865990, 0.1144845,
        0.0000000, 0.0660957, 1.1162243);
    const mat3x3 XYZtoSRGB = mat3x3(
         3.2404542, -1.5371385, -0.4985314,
        -0.9692660,  1.8760108,  0.0415560,
         0.0556434, -0.2040259,  1.0572252);
    return pow(clamp(clamp(pow(c, vec3(2.2)) * NTSCtoXYZ, 0.0, 1.0) * XYZtoSRGB, 0.0, 1.0), vec3(1.0 / 2.2));
}

vec3 colorTemperatureToRGB(float temperature)
{
    mat3x3 m = (temperature > DisplayCT) ?
        mat3x3(
            1745.0425298314172, 1216.6168361476490, -8257.7997278925690,
            -2666.3474220535695, -2173.1012343082230, 2575.2827530017594,
            0.55995389139931482, 0.70381203140554553, 1.8993753891711275) :
        mat3x3(
            0.0, -2902.1955373783176, -8257.7997278925690,
            0.0, 1669.5803561666639, 2575.2827530017594,
            1.0, 1.3302673723350029, 1.8993753891711275);
    return mix(clamp(vec3(m[0] / (vec3(temperature) + m[1]) + m[2]), vec3(0.0), vec3(1.0)), vec3(1.0), smoothstep(1000.0, 0.0, temperature));
}

void main()
{
    vec3 col0 = texture(Source, vTexCoord).rgb;
    if (params.NTSCintensity > 0.01)
        col0 = mix(col0, NTSCtoSRGB(col0), params.NTSCintensity);

    vec3 col1 = col0;
    if (params.CT != 0.0)
    {
        col1 = col0 * colorTemperatureToRGB(DisplayCT + params.CT);
        col1 *= dot(col0, vec3(0.2126, 0.7152, 0.0722)) / max(dot(col1, vec3(0.2126, 0.7152, 0.0722)), 1e-5);
    }

    FragColor = vec4(pow(col1 * params.BRT, vec3(params.DOT_GAMMA)), 1.0);
}

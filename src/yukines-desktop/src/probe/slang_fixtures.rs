use std::fs;
use std::path::Path;
use yukines_desktop::video_frame::save_rgba_png;

pub const PARAMETER: &str = "parameter.slangp";
pub const REFERENCE: &str = "搬运 目录/nested.slangp";
pub const TEMPORAL: &str = "temporal.slangp";
pub const VIEWPORT: &str = "viewport.slangp";
pub const BAD_SHADER: &str = "bad-shader.slangp";
pub const MISSING_LUT: &str = "missing-lut.slangp";
pub const BAD_TARGET: &str = "incompatible-target.slangp";
pub const RESIZE_SCISSOR: &str = "resize-scissor.slangp";
pub const SOURCE_SIZE: &str = "source-size.slangp";
pub const CASE_SENSITIVE: &str = "case-sensitive.slangp";
pub const PARAMETER_REFERENCE: &str = "parameter-reference.slangp";
pub const LUT_RGBA: [u8; 4] = [24, 88, 152, 255];
pub const PRESETS: &[&str] = &[
    PARAMETER, REFERENCE, TEMPORAL, VIEWPORT, BAD_SHADER, MISSING_LUT, BAD_TARGET,
];

pub fn write(root: &Path) -> Result<(), String> {
    let write = |path: &str, content: &str| {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{parent:?}: {error}"))?;
        }
        fs::write(&target, content).map_err(|error| format!("{target:?}: {error}"))
    };
    let write_shader = |path, parameters, uniforms, fragment| {
        write(path, &shader(parameters, uniforms, fragment))
    };
    write(PARAMETER, "shaders = 1\nshader0 = parameter.slang\nPOC_GAIN = 0.5\n")?;
    write_shader("parameter.slang",
        "#pragma parameter POC_GAIN \"PoC gain\" 0.25 0.0 1.0 0.25",
        "float POC_GAIN;",
        r#"
layout(set = 0, binding = 1) uniform sampler2D Source;
void main() {
    FragColor = vec4(texture(Source, vTexCoord).rgb * global.POC_GAIN, 0.125);
}
"#,
    )?;

    write(REFERENCE, "#reference \"内层 预设.slangp\"\n")?;
    write("搬运 目录/内层 预设.slangp", "#reference \"着色器/base preset.slangp\"\n")?;
    write("搬运 目录/着色器/base preset.slangp", r#"
shaders = 2
shader0 = "load LUT.slang"
shader1 = "pass copy.slang"
scale_type0 = source
scale0 = 1.0
textures = PoCLut
PoCLut = "table 色.png"
PoCLut_linear = true
PoCLut_mipmap = true
PoCLut_wrap_mode = repeat
"#)?;
    let lut_path = root.join("搬运 目录/着色器/table 色.png");
    let mut lut_pixels = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            let color = if x < 2 && y < 2 { LUT_RGBA } else { [212, 164, 68, 255] };
            lut_pixels.extend_from_slice(&color);
        }
    }
    save_rgba_png(&lut_path, 4, 4, &lut_pixels)?;
    write_shader("搬运 目录/着色器/load LUT.slang", "", "", r#"
layout(set = 0, binding = 1) uniform sampler2D PoCLut;
void main() { FragColor = textureLod(PoCLut, vec2(1.25, 0.25), 1.0); }
"#)?;
    write_shader("搬运 目录/着色器/pass copy.slang", "", "", r#"
layout(set = 0, binding = 1) uniform sampler2D Source;
void main() { FragColor = texture(Source, vTexCoord); }
"#)?;

    write(TEMPORAL, "shaders = 1\nshader0 = temporal.slang\nscale_type0 = viewport\nscale0 = 1.0\n")?;
    write_shader("temporal.slang",
        "#pragma parameter POC_FEEDBACK_GAIN \"PoC feedback gain\" 0.5 0.0 1.0 0.25",
        "float POC_FEEDBACK_GAIN;",
        r#"
layout(set = 0, binding = 1) uniform sampler2D Source;
layout(set = 0, binding = 2) uniform sampler2D OriginalHistory1;
layout(set = 0, binding = 3) uniform sampler2D PassFeedback0;
void main() {
    float source = texture(Source, vTexCoord).r;
    float history = texture(OriginalHistory1, vTexCoord).r;
    float feedback = texture(PassFeedback0, vTexCoord).g;
    FragColor = vec4(history, feedback + source * global.POC_FEEDBACK_GAIN, source, 0.125);
}
"#)?;

    write(VIEWPORT, r#"
shaders = 2
shader0 = viewport-first.slang
shader1 = viewport-final.slang
scale_type0 = viewport
scale0 = 1.0
scale_type1 = viewport
scale1 = 1.0
"#)?;
    write_shader("viewport-first.slang", "", "vec4 OutputSize;", r#"
void main() {
    FragColor = vec4(global.OutputSize.xy / 255.0, 0.0, 0.125);
}
"#)?;
    write_shader("viewport-final.slang", "",
        "vec4 OutputSize; vec4 FinalViewportSize; vec4 PassFeedbackSize1;",
        r#"
layout(set = 0, binding = 1) uniform sampler2D Source;
layout(set = 0, binding = 2) uniform sampler2D PassFeedback1;
void main() {
    vec2 size = global.FinalViewportSize.xy;
    vec2 intermediate = texture(Source, vTexCoord).rg * 255.0;
    float previous = texture(PassFeedback1, vTexCoord).b;
    bool correct = all(lessThan(abs(intermediate - size), vec2(0.5))) &&
                   all(equal(global.OutputSize.xy, size)) &&
                   all(equal(global.PassFeedbackSize1.xy, size));
    FragColor = correct ? vec4(size / 255.0, previous + 0.125, 0.125)
                        : vec4(1.0, 0.0, 1.0, 0.125);
}
"#)?;

    write(BAD_SHADER, "shaders = 1\nshader0 = broken.slang\n")?;
    write_shader("broken.slang", "", "", "void main() { FragColor = ; }")?;
    write(BAD_TARGET, "shaders = 1\nshader0 = incompatible-target.slang\n")?;
    write_shader(
        "incompatible-target.slang",
        "#pragma format R8G8B8A8_UINT",
        "",
        "void main() { FragColor = vec4(1.0); }",
    )?;
    write(MISSING_LUT, r#"
shaders = 1
shader0 = "搬运 目录/着色器/load LUT.slang"
textures = PoCLut
PoCLut = "missing table.png"
"#)
}

fn shader(parameters: &str, uniforms: &str, fragment: &str) -> String {
    format!(r#"#version 450
{parameters}
layout(std140, set = 0, binding = 0) uniform UBO {{
    mat4 MVP;
    {uniforms}
}} global;

#pragma stage vertex
layout(location = 0) in vec4 Position;
layout(location = 1) in vec2 TexCoord;
layout(location = 0) out vec2 vTexCoord;
void main() {{
    gl_Position = global.MVP * Position;
    vTexCoord = TexCoord;
}}

#pragma stage fragment
layout(location = 0) in vec2 vTexCoord;
layout(location = 0) out vec4 FragColor;
{fragment}
"#)
}

pub fn write_desktop_cases(root: &Path) -> Result<(), String> {
    write(root)?;
    let save = |name: &str, contents: &str| {
        fs::write(root.join(name), contents).map_err(|error| format!("{name}: {error}"))
    };
    save(RESIZE_SCISSOR, "shaders = 1\nshader0 = temporal.slang\nscale_type0 = absolute\nscale0 = 320\n")?;
    save(SOURCE_SIZE, "shaders = 1\nshader0 = source-size.slang\n")?;
    save("source-size.slang", &shader(
        "", "vec4 OriginalSize;", r#"
layout(set = 0, binding = 1) uniform sampler2D Source;
void main() {
    FragColor = vec4(global.OriginalSize.xy / 1024.0, texture(Source, vTexCoord).r, 0.125);
}
"#,
    ))?;
    save(CASE_SENSITIVE, "shaders = 1\nshader0 = case-sensitive.slang\nBLOOM = 0.25\nbloom = 0.75\n")?;
    save(PARAMETER_REFERENCE, "#reference \"case-sensitive.slangp\"\nBLOOM = 0.5\nbloom = 0.25\n")?;
    save("case-lower.inc", "#pragma parameter bloom \"Lowercase\" 0.0 0.0 1.0 0.25\n")?;
    save("case-sensitive.slang", &shader(
        "#include \"case-lower.inc\"\n#pragma parameter BLOOM \"Uppercase\" 0.0 0.0 1.0 0.25",
        "float BLOOM; float bloom;", r#"
void main() {
    FragColor = vec4(global.BLOOM, global.bloom, 0.0, 0.125);
}
"#,
    ))
}

pub fn vt_rom() -> Vec<u8> {
    let mut rom = vec![0; 16 + 65_536];
    // NES 2.0, mapper 425, extended console type VT369, 64 KiB PRG.
    rom[..16].copy_from_slice(b"NES\x1a\x04\x00\x90\xab\x01\x00\x00\x00\x00\x0a\x00\x00");
    let mut code = Vec::new();
    for (address, value) in [
        (0x201eu16, 1), (0x5002, 0), (0x5003, 0x7c), (0x5004, 0xe0), (0x5005, 3),
        (0x5006, 0x1f), (0x5007, 0), (0x5008, 0xff), (0x5009, 0x7f), (0x2001, 0x0a),
        (0x0fff, 0),
    ] {
        let [lo, hi] = address.to_le_bytes();
        code.extend([0xa9, value, 0x8d, lo, hi]);
    }
    let [lo, hi] = (0xe000 + code.len() as u16).to_le_bytes();
    code.extend([0xad, 0xff, 0x0f, 0x29, 4, 0x09, 0x0a, 0x8d, 0x1c, 0x20, 0x4c, lo, hi]);
    rom[16 + 0xe000..16 + 0xe000 + code.len()].copy_from_slice(&code);
    rom[16 + 0xfffa..].copy_from_slice(&[0, 0xe0, 0, 0xe0, 0, 0xe0]);
    for (i, byte) in rom[16..272].iter_mut().enumerate() {
        *byte = (i % 2 + 2 * (i / 16 % 2) + 1) as u8;
    }
    rom
}

pub fn nsf_file() -> Vec<u8> {
    let mut nsf = vec![0; 0x80];
    // With three tracks Previous and Next have distinct destinations.
    nsf[..14].copy_from_slice(b"NESM\x1a\x01\x03\x01\x00\x80\x00\x80\x15\x80");
    nsf[14..23].copy_from_slice(b"Slang NSF");
    // INIT enables a steady pulse. PLAY and INIT both return with RTS.
    nsf.extend([
        0xa9, 1, 0x8d, 0x15, 0x40, 0xa9, 0xbf, 0x8d, 0x00, 0x40,
        0xa9, 0x7f, 0x8d, 0x02, 0x40, 0xa9, 0xf8, 0x8d, 0x03, 0x40, 0x60, 0x60,
    ]);
    nsf
}

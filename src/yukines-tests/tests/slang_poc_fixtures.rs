#[path = "../../yukines-desktop/src/probe/slang_fixtures.rs"]
mod fixtures;

use librashader::presets::{ShaderFeatures, ShaderPreset, ShaderPresetPack};
use librashader::reflect::{
    naga::{Naga, NagaLoweringOptions},
    semantics::{Semantic, TextureSemantics},
    targets::WGSL,
    CompilePresetTarget, CompileShader, ReflectShader, SpirvCompilation,
};
use librashader::runtime::{wgpu::error::FilterChainError, RuntimeParameters};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct FixtureDir(PathBuf);

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pack(root: &Path, fixture: &str) -> Result<ShaderPresetPack, String> {
    let preset = ShaderPreset::try_parse(
        root.join(fixture),
        ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS,
    )
    .map_err(|error| error.to_string())?;
    ShaderPresetPack::load_from_preset::<FilterChainError>(preset)
        .map_err(|error| error.to_string())
}

#[test]
fn slang_poc_fixtures_parse_reflect_and_lower_without_a_device() {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let temp = FixtureDir(std::env::temp_dir().join(format!(
        "yukines-slang-{}-{nanos}",
        std::process::id()
    )));
    let initial = temp.0.join("initial");
    let relocated = temp.0.join("relocated 预设");
    fixtures::write_desktop_cases(&initial).unwrap();
    assert!(pack(&initial, fixtures::REFERENCE).is_ok());
    std::fs::rename(&initial, &relocated).unwrap();
    let desktop = [fixtures::RESIZE_SCISSOR, fixtures::SOURCE_SIZE, fixtures::CASE_SENSITIVE];
    for &fixture in fixtures::PRESETS.iter().chain(&desktop) {
        let packed = pack(&relocated, fixture);
        if fixture == fixtures::MISSING_LUT {
            assert!(packed.err().unwrap().contains("missing table.png"));
            continue;
        }
        let pack = packed.unwrap();
        if fixture == fixtures::PARAMETER {
            assert_eq!(RuntimeParameters::new(&pack).parameter_value("POC_GAIN"), Some(0.5));
        }
        if fixture == fixtures::CASE_SENSITIVE {
            let params = RuntimeParameters::new(&pack);
            assert_eq!(params.parameter_value("BLOOM"), Some(0.25));
            assert_eq!(params.parameter_value("bloom"), Some(0.75));
        }
        if fixture == fixtures::REFERENCE {
            assert_eq!((pack.passes.len(), pack.textures.len()), (2, 1));
            assert!(pack.textures[0].meta.mipmap);
            assert_eq!(pack.textures[0].meta.wrap_mode, librashader::WrapMode::Repeat);
            assert_eq!(&pack.textures[0].data.as_ref()[..4], &fixtures::LUT_RGBA);
        }
        let compiled = WGSL::compile_preset_passes::<SpirvCompilation, Naga, FilterChainError>(
            pack.passes,
            pack.textures.iter().map(|texture| &texture.meta),
        );
        if fixture == fixtures::BAD_SHADER {
            assert!(matches!(compiled, Err(FilterChainError::ShaderCompileError(_))));
            continue;
        }
        let (passes, semantics) = compiled.unwrap();
        for (index, (source, mut pass)) in passes.into_iter().enumerate() {
            let reflection = pass.reflect(index, &semantics).unwrap();
            let uses = |semantics, index| {
                reflection.meta.texture_meta.contains_key(&Semantic { semantics, index })
            };
            if fixture == fixtures::TEMPORAL {
                assert!(uses(TextureSemantics::OriginalHistory, 1));
                assert!(uses(TextureSemantics::PassFeedback, 0));
            }
            if fixture == fixtures::VIEWPORT && index == 1 {
                assert!(uses(TextureSemantics::PassFeedback, 1));
            }
            if fixture == fixtures::BAD_TARGET {
                assert_eq!(source.data.format, librashader::ImageFormat::R8G8B8A8Uint);
            }
            pass.compile(NagaLoweringOptions {
                write_pcb_as_ubo: true,
                sampler_bind_group: 1,
                suppress_derivative_uniformity: true,
            }).unwrap();
        }
    }
}

#[test]
fn slang_desktop_media_fixtures_publish_native_frames_and_nsf_audio() {
    let mut host = yukines_bridge::HostSession::new();
    host.load_bytes(&fixtures::vt_rom(), "hires.nes").unwrap();
    host.step_frame().unwrap();
    host.soft_reset().unwrap();
    host.step_frame().unwrap();
    assert_eq!(host.framebuffer_size(), (256, 240));
    for (flag, expected) in [(4, (512, 480)), (0, (256, 240))] {
        host.system_ram_slice_mut()[0xFFF] = flag;
        host.step_frame().unwrap();
        host.step_frame().unwrap();
        assert_eq!(host.framebuffer_size(), expected);
    }

    host.load_bytes(&fixtures::nsf_file(), "transport.nsf").unwrap();
    assert_eq!(host.nsf_info().unwrap().total_songs, 2);
    let mut samples = [0; 8192];
    let mut heard = false;
    for _ in 0..4 {
        host.step_frame().unwrap();
        let count = host.read_audio_i16(&mut samples).unwrap();
        heard |= samples[..count].iter().any(|sample| sample.unsigned_abs() > 64);
    }
    assert!(heard, "NSF fixture should drive the desktop spectrum analyzer");
}

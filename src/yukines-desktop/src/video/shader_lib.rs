use crate::video::wgpu_renderer::block_on;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub fn locate_shaders_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(install) = yukines_desktop::installation::Installation::current() {
        candidates.push(install.resources.join("Shaders"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Shaders"));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("Shaders"));
        candidates.push(cwd.join("yukines-desktop/Shaders"));
        candidates.push(cwd.join("rust/yukines-desktop/Shaders"));
    }
    candidates
        .into_iter()
        .find(|p| p.join("display.wgsl").is_file())
        .ok_or_else(|| "Could not locate external Shaders/ directory".to_string())
}

pub fn read_shader(shaders_dir: &Path, name: &str) -> Result<String, String> {
    read_shader_depth(shaders_dir, name, 0)
}

fn read_shader_depth(shaders_dir: &Path, name: &str, depth: usize) -> Result<String, String> {
    if depth > 8 {
        return Err("Shader include nesting exceeds 8 levels.".to_string());
    }
    let rel = Path::new(name);
    let mut comps = rel.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(format!(
                "Shader names must be local filenames without directories: {name}"
            ));
        }
    }
    let full = shaders_dir.join(rel);
    let src = fs::read_to_string(&full)
        .map_err(|e| format!("Failed reading shader asset {}: {e}", full.display()))?;

    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("#include \"") {
            if let Some(inc_name) = rest.strip_suffix('"') {
                let inc_body = read_shader_depth(shaders_dir, inc_name, depth + 1)?;
                out.push_str(&inc_body);
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

fn extra_shaders(dir: &Path) -> Option<PathBuf> {
    let install = yukines_desktop::installation::Installation::current().ok()?;
    let extra = install.extra("Shaders")?;
    (install.resources.join("Shaders") == dir).then_some(extra)
}

pub fn preset_dir(dir: &Path, name: &str) -> PathBuf {
    extra_shaders(dir)
        .filter(|extra| {
            name.ends_with(".display.wgsl")
                && Path::new(name).file_name() == Some(name.as_ref())
                && extra.join(name).is_file()
        })
        .unwrap_or_else(|| dir.to_owned())
}

pub fn resolve_builtin_slangp(dir: &Path, name: &str) -> Option<PathBuf> {
    use yukines_desktop::config::resolve_builtin_slangp as resolve;
    extra_shaders(dir)
        .and_then(|base| resolve(&base, name))
        .filter(|path| path.is_file())
        .or_else(|| resolve(dir, name))
}

pub fn discover_display_presets(shaders_dir: &Path) -> Vec<String> {
    let mut presets = yukines_desktop::config::discover_shader_presets_in(shaders_dir);
    if let Some(extra) = extra_shaders(shaders_dir) {
        for name in yukines_desktop::config::discover_shader_presets_in(&extra) {
            if !presets.contains(&name) {
                presets.push(name);
            }
        }
    }
    presets
}

pub fn compile_wgsl_validated(
    device: &wgpu::Device,
    label: &str,
    source: &str,
) -> Result<wgpu::ShaderModule, String> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    if let Some(err) = block_on(scope.pop()) {
        return Err(format!("WGSL validation failed for {label}: {err}"));
    }
    Ok(module)
}

/// Loads and validates a presentation shader, falling back cleanly to `display.wgsl` without
/// modifying persisted user configuration when compilation fails.
pub fn load_display_shader_with_fallback(
    shaders_dir: &Path,
    device: &wgpu::Device,
    requested_name: &str,
) -> Result<(wgpu::ShaderModule, bool, Option<String>), String> {
    match read_shader(shaders_dir, requested_name)
        .and_then(|src| compile_wgsl_validated(device, requested_name, &src))
    {
        Ok(module) => Ok((module, false, None)),
        Err(err) if requested_name != "display.wgsl" => {
            let fallback_src = read_shader(shaders_dir, "display.wgsl")?;
            let fallback = compile_wgsl_validated(device, "display.wgsl", &fallback_src)?;
            Ok((fallback, true, Some(err)))
        }
        Err(err) => Err(err),
    }
}

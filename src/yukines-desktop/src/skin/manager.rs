//! Skin discovery, override precedence and GPU canvas-limit protection.
//!
//! Precedence (§5.4): fixed skin constraint (`aspectRatio`), then per-skin override, then
//! per-game override, then the global default. Every lookup starts from a clone of the global
//! config, so switching skins, disabling a skin or changing ROMs always restores the baseline and
//! never pollutes global preferences.

use std::path::{Component, Path, PathBuf};
use yukines_desktop::config::{
    Config, ShaderSource, CRT_DIFFUSION_SHADER, CRT_SHADER, HQ2X_SHADER, SCALE2X_SHADER,
    SCANLINE_DIFFUSION_SHADER, SCANLINE_SHADER, XBRZ_SHADER,
};
use yukines_desktop::ui::menus::SkinEntry;

pub fn skins_dir() -> PathBuf {
    crate::installation::Installation::current()
        .map_or_else(|_| PathBuf::from("."), |install| install.resources)
        .join("Skins")
}

pub fn available_skins() -> Vec<SkinEntry> {
    let mut skins = discover(&skins_dir());
    if let Some(extra) = crate::installation::Installation::current().ok().and_then(|i| i.extra("Skins")) {
        for entry in discover(&extra) {
            if let Some(current) = skins.iter_mut().find(|s| s.id == entry.id) {
                *current = entry;
            } else {
                skins.push(entry);
            }
        }
    }
    skins
}

pub fn default_shader(name: Option<&str>) -> ShaderSource {
    match name {
        Some("crt") => ShaderSource::built_in(CRT_SHADER),
        Some("crt-diffusion") => ShaderSource::built_in(CRT_DIFFUSION_SHADER),
        Some("scanline") => ShaderSource::built_in(SCANLINE_SHADER),
        Some("scanline-diffusion") => ShaderSource::built_in(SCANLINE_DIFFUSION_SHADER),
        Some("scale2x") => ShaderSource::built_in(SCALE2X_SHADER),
        Some("hq2x") => ShaderSource::built_in(HQ2X_SHADER),
        Some("xbrz") => ShaderSource::built_in(XBRZ_SHADER),
        Some("none") => ShaderSource::None,
        _ => ShaderSource::Inherit,
    }
}

/// Resolves saved skin paths against the executable directory.
pub fn resolve_path(dir: &Path, saved: &Path) -> PathBuf {
    let path = dir.join(saved);
    if path.is_file() {
        return path;
    }

    let skins = dir.join("Skins");
    if saved.is_relative() {
        let bundled = skins.join(saved);
        if bundled.is_dir() {
            return bundled.join("skin.json");
        }
        if bundled.is_file() {
            return bundled;
        }
    } else if let Some(root) = saved.parent().and_then(Path::parent).filter(|root| {
        root.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Skins"))
    }) {
        // Recover an old bundled skin selection after moving the application.
        let relocated = skins.join(saved.strip_prefix(root).unwrap_or(saved));
        if relocated.is_file() {
            return relocated;
        }
    }
    path
}

/// Keeps skin files in the executable directory tree portable.
pub fn config_path(dir: &Path, path: &Path) -> PathBuf {
    if let Ok(relative) = path.strip_prefix(dir) {
        if !relative
            .components()
            .any(|part| part == Component::ParentDir)
        {
            return relative.to_owned();
        }
    }
    if let (Ok(dir), Ok(canonical_path)) = (dir.canonicalize(), path.canonicalize()) {
        if let Ok(relative) = canonical_path.strip_prefix(dir) {
            return relative.to_owned();
        }
    }
    path.to_owned()
}

/// Lists `Skins/<name>/skin.json` folders, ordered case-insensitively by folder name.
pub fn discover(dir: &Path) -> Vec<SkinEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<SkinEntry> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let path = entry.path().join("skin.json");
            if !path.is_file() {
                return None;
            }
            let folder = entry.file_name().to_string_lossy().into_owned();
            let (id, name) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .map(|json| {
                    (
                        json["id"].as_str().unwrap_or(&folder).to_string(),
                        json["name"].as_str().unwrap_or(&folder).to_string(),
                    )
                })
                .unwrap_or_else(|| (folder.clone(), folder.clone()));
            Some(SkinEntry {
                id,
                name,
                path: path.to_string_lossy().into_owned(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

/// Result of the canvas-size guard: either the physical sizes to use, or a clear error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasPlan {
    pub artwork_w: i32,
    pub artwork_h: i32,
    pub viewport_w: i32,
    pub viewport_h: i32,
}

/// Enforces §4.2: the scaled skin canvas and the viewport swapchain must both fit inside the
/// adapter limit (injected in tests). Never expands a giant bitmap beyond the limit on the CPU.
#[allow(clippy::too_many_arguments)]
pub fn canvas_plan(
    design_w: u32,
    design_h: u32,
    viewport_w: u32,
    viewport_h: u32,
    skin_scale: f64,
    dpi: u32,
    limit: u32,
) -> Result<CanvasPlan, String> {
    if design_w == 0 || design_h == 0 || design_w > 4096 || design_h > 4096 {
        return Err(format!(
            "skin design size {design_w}x{design_h} is outside the 4096x4096 maximum"
        ));
    }
    let limit = if limit == 0 { u32::MAX } else { limit };
    let layout_scale = skin_scale.max(0.05) * (f64::from(dpi.max(96)) / 96.0);
    let scaled = |value: u32| (f64::from(value) * layout_scale).round().max(1.0);
    let plan = CanvasPlan {
        artwork_w: scaled(design_w) as i32,
        artwork_h: scaled(design_h) as i32,
        viewport_w: scaled(viewport_w) as i32,
        viewport_h: scaled(viewport_h) as i32,
    };
    for (label, w, h) in [
        ("skin canvas", plan.artwork_w, plan.artwork_h),
        ("skin viewport", plan.viewport_w, plan.viewport_h),
    ] {
        if w as u32 > limit || h as u32 > limit {
            return Err(format!(
                "{label} {w}x{h} at {:.0}% scale exceeds the GPU texture limit of {limit}px; \
                 falling back to the normal window",
                skin_scale * 100.0
            ));
        }
    }
    Ok(plan)
}

/// Global defaults overlaid with per-game settings, then per-skin overrides, then the skin's
/// fixed aspect ratio. A skin without a scale override uses the scale in its definition.
/// Never mutates the stored configuration.
pub fn resolve(cfg: &Config, rom: Option<&Path>, skin: Option<(&str, Option<i32>)>) -> Config {
    cfg.effective(rom, skin)
}

/// Reads one per-skin override value if present.
pub fn skin_override(cfg: &Config, id: &str, field: &str) -> Option<serde_json::Value> {
    let value = &cfg.value("SkinOverrides")[id][field];
    (!value.is_null()).then(|| value.clone())
}

/// Writes one per-skin override without touching global preferences.
pub fn set_skin_override(cfg: &mut Config, id: &str, field: &str, value: impl serde::Serialize) {
    let mut map = cfg.value("SkinOverrides").clone();
    if !map.is_object() {
        map = serde_json::json!({});
    }
    let Some(object) = map.as_object_mut() else {
        return;
    };
    let entry = object
        .entry(id.to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !entry.is_object() {
        *entry = serde_json::json!({});
    }
    if let Some(fields) = entry.as_object_mut() {
        fields.insert(field.to_string(), serde_json::json!(value));
    }
    cfg.set("SkinOverrides", map);
}

/// Drops every override for one skin ("Use skin defaults").
pub fn clear_skin_overrides(cfg: &mut Config, id: &str) {
    let mut map = cfg.value("SkinOverrides").clone();
    if let Some(object) = map.as_object_mut() {
        object.remove(id);
    }
    cfg.set("SkinOverrides", map);
}

/// Effective pixel aspect ratio, honouring the skin's fixed PAR above everything else.
pub fn effective_aspect(cfg: &Config, fixed: Option<i32>) -> i32 {
    fixed.unwrap_or_else(|| cfg.int("AspectRatio", 0).clamp(0, 3))
}

/// Aspect ratio can only be edited when the active skin does not lock it.
pub fn aspect_editable(fixed: Option<i32>) -> bool {
    fixed.is_none()
}

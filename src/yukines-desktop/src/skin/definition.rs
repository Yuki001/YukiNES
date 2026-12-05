use serde::Deserialize;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Component, Path};
use std::sync::Arc;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinSize {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinViewport {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default = "default_one")]
    pub opacity: f64,
    #[serde(default = "default_fit")]
    pub fit: String,
}

impl SkinViewport {
    pub fn as_rect(&self) -> SkinRect {
        SkinRect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinScale {
    #[serde(default = "default_one")]
    pub default: f64,
    #[serde(default = "default_min")]
    pub min: f64,
    #[serde(default = "default_max")]
    pub max: f64,
}

fn default_one() -> f64 {
    1.0
}
fn default_min() -> f64 {
    0.5
}
fn default_max() -> f64 {
    2.0
}
fn default_fit() -> String {
    "aspect".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinDefinition {
    pub schema_version: i32,
    pub id: String,
    pub name: String,
    pub image: String,
    pub design_size: SkinSize,
    pub viewport: SkinViewport,
    pub menu_button: SkinRect,
    pub scale: SkinScale,
    pub default_shader: Option<String>,
    pub aspect_ratio: Option<i32>,
    #[serde(default)]
    pub drag_regions: Vec<SkinRect>,
}

#[derive(Debug, Clone)]
pub struct LoadedSkin {
    pub definition: SkinDefinition,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl LoadedSkin {
    pub fn load(path: &Path) -> Result<Self, String> {
        let json_text =
            fs::read_to_string(path).map_err(|e| format!("read skin json {path:?}: {e}"))?;
        let def: SkinDefinition =
            serde_json::from_str(&json_text).map_err(|e| format!("parse skin json: {e}"))?;

        if def.schema_version != 1
            || def.id.trim().is_empty()
            || def.name.trim().is_empty()
            || def.design_size.width <= 0
            || def.design_size.width > 4096
            || def.design_size.height <= 0
            || def.design_size.height > 4096
            || !def.viewport.opacity.is_finite()
            || !(0.0..=1.0).contains(&def.viewport.opacity)
            || !def.scale.min.is_finite()
            || !def.scale.max.is_finite()
            || !def.scale.default.is_finite()
            || def.scale.min < 0.1
            || def.scale.max > 4.0
            || def.scale.min > def.scale.max
            || def.scale.default < def.scale.min
            || def.scale.default > def.scale.max
            || !matches!(def.viewport.fit.as_str(), "aspect" | "stretch")
            || matches!(def.aspect_ratio, Some(ar) if !(0..=3).contains(&ar))
        {
            return Err("Invalid skin metadata fields or bounds".to_string());
        }

        for r in def
            .drag_regions
            .iter()
            .chain(std::iter::once(&def.viewport.as_rect()))
            .chain(std::iter::once(&def.menu_button))
        {
            if r.x < 0
                || r.y < 0
                || r.width <= 0
                || r.height <= 0
                || (r.x as i64 + r.width as i64) > def.design_size.width as i64
                || (r.y as i64 + r.height as i64) > def.design_size.height as i64
            {
                return Err("Skin region exceeds designSize".to_string());
            }
        }

        let img_rel = Path::new(&def.image);
        if img_rel.is_absolute()
            || img_rel
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            return Err("Skin image must be relative inside skin directory".to_string());
        }
        let is_png = img_rel
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            .unwrap_or(false);
        if !is_png {
            return Err("Skin image must be a .png file".to_string());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "Skin path has no parent directory".to_string())?;
        let image_path = parent.join(img_rel);
        let file = File::open(&image_path)
            .map_err(|e| format!("open skin image {image_path:?}: {e}"))?;
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("decode png header: {e}"))?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("decode png frame: {e}"))?;
        buf.truncate(info.buffer_size());

        if info.width as i32 != def.design_size.width || info.height as i32 != def.design_size.height
        {
            return Err(format!(
                "PNG size {}x{} does not match designSize {}x{}",
                info.width, info.height, def.design_size.width, def.design_size.height
            ));
        }

        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for chunk in buf.chunks_exact(3) {
                    out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for chunk in buf.chunks_exact(2) {
                    out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for &g in &buf {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            other => {
                return Err(format!("Unsupported skin PNG color type: {other:?}"));
            }
        };

        Ok(LoadedSkin {
            definition: def,
            width: info.width,
            height: info.height,
            rgba: Arc::new(rgba),
        })
    }
}

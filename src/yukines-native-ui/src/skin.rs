//! One skin request for all hosts. The backend owns the choice of windows,
//! layers and hit testing, and returns the measured viewport in physical pixels.
pub use crate::backend::skin_host::SkinHostWindow as SkinWindow;
use crate::SkinGeometrySpec;

pub struct SkinSpec {
    pub geometry: SkinGeometrySpec,
    pub skin_scale: f64,
    pub max_scale: f64,
    pub viewport_opacity: f64,
    pub skin_opacity: f64,
    pub pos_x: i32,
    pub pos_y: i32,
    /// Adapter `max_texture_dimension_2d` (or an injected test limit). The scaled skin canvas and
    /// its viewport must both fit, otherwise the caller falls back to the normal window.
    pub max_texture_dim: u32,
}

/// Apply the viewport opacity exactly once. Opaque swapchains use the host
/// compositor. Premultiplied surfaces apply it in the final GPU pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportBlend {
    pub window_alpha: u8,
    pub shader_opacity: f32,
}

impl ViewportBlend {
    pub fn new(opacity: f32, premultiplied: bool) -> Self {
        let opacity = opacity.clamp(0.0, 1.0);
        if premultiplied {
            Self {
                window_alpha: 255,
                shader_opacity: opacity,
            }
        } else {
            // The host hides a fully transparent viewport separately.
            Self {
                window_alpha: (opacity.max(0.01) * 255.0).round() as u8,
                shader_opacity: 1.0,
            }
        }
    }
}

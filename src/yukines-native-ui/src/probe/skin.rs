use super::Pixels;
use crate::{
    backend,
    skin::{SkinSpec, SkinWindow},
    UiEvent,
};
use std::{path::Path, sync::mpsc::Sender};

pub fn create_hidden(spec: SkinSpec, tx: Sender<UiEvent>) -> Result<SkinWindow, String> {
    #[cfg(target_os = "macos")]
    return SkinWindow::create_hidden(spec, tx);
    #[cfg(windows)]
    {
        let _ = (spec, tx);
        Err("Hidden skin windows are unavailable".into())
    }
}

/// Capture only the artwork layer, without the game covering the aperture.
pub fn observe_artwork(art: &mut SkinWindow) -> Result<(), String> {
    #[cfg(windows)]
    return art.observe_artwork();
    #[cfg(target_os = "macos")]
    {
        let _ = art; // The view's backing layer is always readable.
        Ok(())
    }
}

pub fn artwork_rgba(art: &SkinWindow) -> Result<Pixels, String> {
    #[cfg(target_os = "macos")]
    return backend::probe::artwork_rgba(art);
    #[cfg(windows)]
    art.artwork_rgba()
}

/// Optional snapshot of the final composition, distinct from the artwork upload.
pub fn skin_composite(art: &SkinWindow) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    return backend::probe::window_png(art.artwork_hwnd());
    #[cfg(windows)]
    {
        let _ = art;
        None
    }
}

pub fn drag_skin(
    art: &SkinWindow,
    grab: (i32, i32),
    delta: (i32, i32),
    should_move: bool,
    on_motion: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::drag_skin(
        art.render_surface_hwnd(),
        grab,
        delta,
        should_move,
        on_motion,
    );
    #[cfg(windows)]
    backend::probe::skin::drag_skin(art, grab, delta, should_move, on_motion)
}

pub fn right_click_skin(art: &SkinWindow, at: (i32, i32)) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::right_click_skin(art.render_surface_hwnd(), at);
    #[cfg(windows)]
    backend::probe::skin::right_click_skin(art, at)
}

pub fn skin_click(art: &SkinWindow, button: u8, menu: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return backend::probe::click(art.render_surface_hwnd(), art.window_id(), button, menu);
    #[cfg(windows)]
    backend::probe::skin::skin_click(art, button, menu)
}

/// Alternate presentations to compare when the compositor supports both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Combined,
    Separate,
}

pub trait ClickTarget {
    fn clicks(&self) -> Result<usize, String>;
}

/// Additional checks for a skin composed of independently positioned windows.
pub trait LayeredInspector {
    fn create(
        &self,
        mode: Presentation,
        spec: SkinSpec,
        tx: Sender<UiEvent>,
    ) -> Result<SkinWindow, String>;
    fn target(&self, art: &SkinWindow, out: &Path) -> Result<Box<dyn ClickTarget>, String>;
    fn click(&self, art: &SkinWindow, at: (i32, i32), right: bool);
    fn capture(&self, art: &SkinWindow, geom: &crate::SkinGeometrySpec) -> Result<Pixels, String>;
    fn popup(
        &self,
        art: &SkinWindow,
        at: (i32, i32),
        menu: &crate::MenuSpec,
        pause: &crate::PauseWakeHandle,
    ) -> Result<Pixels, String>;
    fn stack(&self, art: &SkinWindow, topmost: bool) -> bool;
    fn commit_position(&self, art: &SkinWindow, x: i32, y: i32) -> bool;
    fn bounds_match(&self, art: &SkinWindow, x: i32, y: i32) -> bool;
    fn click_through(
        &self,
        art: &SkinWindow,
        hole: (i32, i32),
        out: &Path,
    ) -> Result<String, String>;
}

pub fn layered_inspector() -> Option<&'static dyn LayeredInspector> {
    #[cfg(windows)]
    return Some(&backend::probe::Inspector);
    #[cfg(target_os = "macos")]
    None
}

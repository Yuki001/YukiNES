//! Native observations for the shared window and recording scenarios.
use super::Image;
use crate::{
    backend,
    host::{Dialog, GameWindow, MenuBar, WindowEvents, WindowId},
    sdl_host::SdlWindow,
    RectI32,
};

pub fn environment() -> Result<String, String> {
    #[cfg(windows)]
    return backend::probe::window::environment();
    #[cfg(target_os = "macos")]
    Ok("AppKit + SDL".into())
}

pub fn window_bounds(window: &SdlWindow) -> Result<RectI32, String> {
    #[cfg(windows)]
    {
        let (x, y, w, h) =
            backend::window_rect_screen(window.window()?.raw()).ok_or("Missing native frame")?;
        Ok(RectI32::new(x, y, w, h))
    }
    #[cfg(target_os = "macos")]
    {
        let (x, y) = window.position();
        let (w, h) = window.size();
        Ok(RectI32::new(x, y, w, h))
    }
}

pub fn tiling(normal: &mut GameWindow, window: &SdlWindow) -> Result<(RectI32, RectI32), String> {
    #[cfg(windows)]
    let (game, status) = normal.verify_tiling()?;
    #[cfg(target_os = "macos")]
    let (game, status) = {
        let (game, status) = normal.sync_layout();
        (game, status.ok_or("Missing status bar")?)
    };
    if game.bottom() != status.y
        || game.x != 0
        || game.y != 0
        || status.x != 0
        || status.w != game.w
        || window.size_in_pixels() != (game.w as u32, status.bottom() as u32)
    {
        return Err(format!(
            "Non-tiling game/status: {game:?}, {status:?}, {:?}",
            window.size_in_pixels()
        ));
    }
    Ok((game, status))
}

pub fn click_game(game: &GameWindow, window: &SdlWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = window;
        backend::probe::window::click_game(game)
    }
    #[cfg(target_os = "macos")]
    backend::probe::click(game.game_hwnd(), window.window_id(), 1, false)
}

pub fn cancel_dialog(dialog: &Dialog) -> Result<(), String> {
    #[cfg(windows)]
    {
        backend::post_vk_to_window(dialog.hwnd(), 0x1b);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    backend::probe::press_key(dialog.hwnd(), 53, "\u{1b}", false, false)
}

pub fn capture_window(owner: WindowId) -> Result<Option<Image>, String> {
    #[cfg(windows)]
    return backend::capture_window_rgba(owner.raw()).map(|p| Some(Image::Rgba(p)));
    #[cfg(target_os = "macos")]
    Ok(backend::probe::window_png(owner.raw()).map(Image::Png))
}

/// Windows also supports headless tests of a detached menu. Its identity
/// must survive a locale switch while the accessible menu handle stays live.
#[cfg(windows)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct MenuIdentity(isize);

#[cfg(windows)]
pub fn menu_identity(bar: &MenuBar) -> MenuIdentity {
    MenuIdentity(bar.raw_hmenu())
}

#[cfg(windows)]
pub fn rebuild_detached(bar: &mut MenuBar, spec: &crate::MenuSpec) -> Result<(), String> {
    bar.rebuild_all(0, spec, false)
}

pub fn menu_text(bar: &MenuBar, submenu: u16, index: i32) -> Option<String> {
    bar.item_text(submenu, index)
}

/// These events require a frame that participates in the native sizing
/// loop, an attached menu bar and independently focusable child windows.
pub trait WindowInspector {
    fn drag(&self, events: &WindowEvents, proposal: RectI32) -> RectI32;
    fn open_first_menu(
        &self,
        owner: WindowId,
        bar: &MenuBar,
        pump: &mut dyn FnMut(),
    ) -> Result<(), String>;
    fn check_focus(&self, owner: WindowId, game: &GameWindow) -> Result<(), String>;
}

/// Send an Enter edge to the active host. Set change_alt only when the
/// modifier itself also changes, so a chord can span two different windows.
pub fn post_alt_enter(owner: WindowId, down: bool, change_alt: bool) -> Result<(), String> {
    #[cfg(windows)]
    return backend::probe::window::post_alt_enter(owner, down, change_alt);
    #[cfg(target_os = "macos")]
    backend::probe::post_alt_enter(owner, down, change_alt)
}

pub fn window_inspector() -> Option<&'static dyn WindowInspector> {
    #[cfg(windows)]
    return Some(&backend::probe::Inspector);
    #[cfg(target_os = "macos")]
    None
}

/// Only a single-window compositor can return a live GPU + chrome snapshot.
/// A print of a native frame with a separate swapchain isn't GPU readback.
pub fn window_composite(owner: WindowId) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    return backend::probe::window_png(owner.raw());
    #[cfg(windows)]
    {
        let _ = owner;
        None
    }
}

//! Typed UI-thread interface. Backend identifiers never cross this boundary as integers.
use crate::{
    backend,
    sdl_host::{SdlApp, SdlWindow},
    DialogSpec, MenuSpec, PauseWakeHandle, UiEvent,
};
use std::{
    marker::PhantomData,
    num::NonZeroIsize,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::Sender,
};

pub use crate::dialog_layout::DialogOptions;
pub use backend::{
    dialog::PseudoModalDialog as Dialog,
    menu::{MenuBarHost as MenuBar, MenuHandle},
    platform::mouse_buttons,
    pump::{set_keyboard_passthrough, RawMouse},
    status_bar::NormalHost as GameWindow,
};

/// A non-owning reference to a top-level window or dialog on the calling UI thread.
/// The owner (SDL window, dialog or skin) must outlive the operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowId(NonZeroIsize, PhantomData<Rc<()>>);

impl WindowId {
    pub(crate) fn new(value: isize) -> Option<Self> {
        NonZeroIsize::new(value).map(|id| Self(id, PhantomData))
    }

    pub(crate) fn raw(self) -> isize {
        self.0.get()
    }

    pub fn has_foreground(self) -> bool {
        backend::platform::has_foreground(self.raw())
    }
    pub fn activate(self) {
        backend::bring_to_front(self.raw(), false);
    }
    pub fn set_owner(self, owner: Self) {
        backend::set_popup_owner(self.raw(), owner.raw());
    }
    pub fn set_topmost(self, enabled: bool) -> Result<(), String> {
        backend::set_topmost(self.raw(), enabled)
    }

    /// Coordinates are relative to the owner. Only the backend uses screen coordinates.
    pub fn popup(
        self,
        x: i32,
        y: i32,
        spec: &MenuSpec,
        pause: Option<&PauseWakeHandle>,
    ) -> Result<Option<u16>, String> {
        let (x, y) = backend::platform::client_to_screen(self.raw(), x, y);
        backend::menu::show_popup_menu(self.raw(), x, y, spec, pause)
    }
}

impl SdlWindow {
    pub fn window(&self) -> Result<WindowId, String> {
        self.native_handle()
            .and_then(WindowId::new)
            .ok_or_else(|| "SDL did not expose a native window".into())
    }
}

impl backend::skin_host::SkinHostWindow {
    pub fn window(&self) -> WindowId {
        WindowId::new(self.artwork_hwnd()).expect("live skin window")
    }
}

/// Identity of the submenu being opened. A popup is valid until its menu is rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Popup(isize, PhantomData<Rc<()>>);

impl Popup {
    pub(crate) fn new(value: isize) -> Self {
        Self(value, PhantomData)
    }

    pub(crate) fn raw(self) -> isize {
        self.0
    }

    pub fn is_root(self) -> bool {
        self.0 == 0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MenuCommands {
    pub open: u16,
    pub preferences: u16,
    pub fullscreen: u16,
}

impl MenuBar {
    pub fn application(spec: &MenuSpec, commands: MenuCommands) -> Result<Self, String> {
        let bar = Self::build(spec)?;
        // The system menu supplies additional shortcuts on top of the SDL bindings.
        #[cfg(target_os = "macos")]
        bar.set_shortcuts(commands.open, commands.preferences, commands.fullscreen);
        #[cfg(windows)]
        let _ = commands;
        Ok(bar)
    }

    pub fn replace(
        &mut self,
        owner: WindowId,
        spec: &MenuSpec,
        attached: bool,
    ) -> Result<(), String> {
        self.rebuild_all(owner.raw(), spec, attached)
    }
}

/// Keeps the native event hooks installed while the SDL window is alive.
pub struct WindowEvents(pub(crate) backend::subclass::ParentSubclassGuard);

impl WindowEvents {
    pub fn install(
        owner: WindowId,
        pause: PauseWakeHandle,
        tx: Sender<UiEvent>,
        menu: &MenuBar,
        opening: Option<Box<dyn FnMut(Popup)>>,
    ) -> Result<Self, String> {
        backend::subclass::ParentSubclassGuard::install(
            owner.raw(),
            pause,
            tx,
            menu.registered_ids(),
            opening,
        )
        .map(Self)
    }

    pub fn set_game_aspect(&self, ratio: Option<f64>, game: &GameWindow) {
        self.0.set_game_aspect(ratio, game.status_hwnd());
    }
}

impl GameWindow {
    pub fn attach(owner: WindowId, menu: &MenuBar, tx: Sender<UiEvent>) -> Result<Self, String> {
        Self::create(owner.raw(), menu, tx)
    }
}

impl Dialog {
    pub fn window(&self) -> WindowId {
        WindowId::new(self.hwnd()).expect("live dialog")
    }

    pub fn modal(
        id: u32,
        owner: WindowId,
        extra: &[WindowId],
        spec: &DialogSpec,
        pause: Option<PauseWakeHandle>,
        clear_modal_on_drop: bool,
        tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        Self::show(
            id,
            owner,
            extra,
            spec,
            pause,
            DialogOptions {
                clear_modal_on_drop,
                ..Default::default()
            },
            tx,
        )
    }

    pub fn modeless(
        id: u32,
        owner: WindowId,
        spec: &DialogSpec,
        tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        Self::show(
            id,
            owner,
            &[],
            spec,
            None,
            DialogOptions {
                modeless: true,
                ..Default::default()
            },
            tx,
        )
    }

    pub fn show(
        id: u32,
        owner: WindowId,
        extra: &[WindowId],
        spec: &DialogSpec,
        pause: Option<PauseWakeHandle>,
        options: DialogOptions,
        tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        let extra: Vec<_> = extra.iter().copied().map(WindowId::raw).collect();
        Self::open_with_options(id, owner.raw(), &extra, spec, pause, options, tx)
    }
}

pub fn pump_once(sdl: &SdlApp, dialog: Option<WindowId>, events: &mut Vec<UiEvent>) {
    backend::pump::pump_once(sdl, dialog.map(WindowId::raw), events);
}

pub fn choose_folder(
    owner: WindowId,
    title: &str,
    initial: &Path,
) -> Result<Option<PathBuf>, String> {
    backend::platform::choose_folder(owner.raw(), title, initial)
}

pub fn choose_file_with_all_label(
    owner: WindowId,
    title: &str,
    label: &str,
    patterns: &str,
    all: &str,
    save: bool,
) -> Result<Option<PathBuf>, String> {
    choose_file_in(owner, title, label, patterns, all, save, None)
}

pub fn choose_file_in(
    owner: WindowId,
    title: &str,
    label: &str,
    patterns: &str,
    all: &str,
    save: bool,
    dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    backend::platform::choose_file_in(owner.raw(), title, label, patterns, all, save, dir)
}

pub fn confirm(owner: WindowId, title: &str, text: &str) -> bool {
    backend::platform::confirm(owner.raw(), title, text)
}

pub fn show_notice(owner: WindowId, title: &str, text: &str) {
    backend::platform::show_notice(owner.raw(), title, text);
}

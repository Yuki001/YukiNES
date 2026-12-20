//! The same SDL window and native menu on every desktop.
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, Sender},
};
use yukines_desktop::{i18n, ui::menus};
use yukines_native_ui::{
    host::{pump_once, GameWindow, MenuBar, WindowId},
    probe,
    sdl_host::{SdlApp, SdlWindow, SdlWindowOptions},
    UiEvent,
};

pub(super) fn require(ok: bool, detail: impl Into<String>) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(detail.into())
    }
}

pub(super) struct Host {
    pub normal: GameWindow,
    pub menu: MenuBar,
    pub window: SdlWindow,
    pub sdl: SdlApp,
    pub tx: Sender<UiEvent>,
    pub rx: Receiver<UiEvent>,
}

impl Host {
    pub fn new(out: &Path, hidden: bool) -> Result<Self, String> {
        std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
        let sdl = probe::initialize(hidden)?;
        i18n::set_language("en")?;
        let window = SdlWindow::create(
            &sdl,
            SdlWindowOptions {
                title: "YukiNES",
                width: 640,
                height: 480,
                resizable: true,
                hidden,
                borderless: false,
                transparent: false,
            },
        )?;
        let spec = menus::build_menu(&menus::MenuSnapshot::default(), false);
        let menu = MenuBar::application(&spec, menus::SYSTEM_COMMANDS)?;
        let (tx, rx) = mpsc::channel();
        let normal = GameWindow::attach(window.window()?, &menu, tx.clone())?;
        Ok(Self {
            normal,
            menu,
            window,
            sdl,
            tx,
            rx,
        })
    }
    pub fn pump(&self, dialog: Option<WindowId>) {
        let mut events = Vec::new();
        for _ in 0..3 {
            pump_once(&self.sdl, dialog, &mut events);
            self.sdl.delay_precise(4_000_000);
        }
    }

    pub fn mouse(
        &self,
        click: impl FnOnce() -> Result<(), String>,
    ) -> Result<Vec<UiEvent>, String> {
        let _ = self.rx.try_iter().count();
        click()?;
        let mut events = Vec::new();
        pump_once(&self.sdl, None, &mut events);
        events.extend(self.rx.try_iter());
        Ok(events)
    }
    pub fn fullscreen(&mut self, enabled: bool) -> Result<(), String> {
        self.normal
            .set_window_fullscreen(&self.window, enabled, &self.menu)?;
        self.pump(None);
        let (game, status) = self.normal.sync_layout();
        require(
            status.is_none() == enabled && game.w > 0 && game.h > 0,
            "Invalid fullscreen layout",
        )
    }
}

pub(super) fn frame() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(256 * 240 * 4);
    for y in 0..240 {
        for x in 0..256 {
            pixels.extend_from_slice(&[x as u8, y as u8, ((x / 16 + y / 16) % 2 * 192) as u8, 255]);
        }
    }
    pixels
}

pub(super) fn decode_png(bytes: &[u8]) -> Result<(png::OutputInfo, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    Ok((info, pixels))
}

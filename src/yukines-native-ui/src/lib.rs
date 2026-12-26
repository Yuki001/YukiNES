pub mod installation;
pub mod system;
pub mod h264;
pub mod vfw;
pub mod host;
pub mod graphics;
pub mod probe;
pub mod skin;
pub mod layout;
pub mod dialog_layout;
#[cfg(any(windows, target_os = "macos"))]
pub mod text_layer;

#[cfg(windows)]
use win32 as backend;
#[cfg(target_os = "macos")]
use macos as backend;
pub mod model;
pub mod sdl_host;

#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod linux;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::Thread;

pub use layout::{PlacedControl, RectI32, ScrollRegion, SizeI32};
pub use model::{DialogModel, DialogValue};

/// Stable dialog control ids shared by every business window.
pub mod dialog_ids {
    pub const OK: u16 = 1;
    pub const CANCEL: u16 = 2;
    pub const APPLY: u16 = 3;
}

/// Pause reasons shared by native UI callbacks and the emulation thread.
pub mod pause_bits {
    pub const USER: u32 = 1 << 0;
    pub const BACKGROUND: u32 = 1 << 1;
    pub const MODAL: u32 = 1 << 2;
    pub const MENU: u32 = 1 << 3;
    pub const SIZEMOVE: u32 = 1 << 4;
    /// Set whenever a blocking wait on the full 8+1 recording queue must wake immediately without losing frames.
    pub const CANCEL_RECORD_WAIT: u32 = 1 << 16;

    pub const ANY_PAUSE: u32 = USER | BACKGROUND | MODAL | MENU | SIZEMOVE;
}

/// Wake both parked and deadline-paced emulation from the UI or command queue.
#[derive(Clone, Default)]
pub struct PauseWakeHandle {
    state: Arc<AtomicU32>,
    #[cfg(windows)]
    deadline_event: Arc<backend::frame_deadline::WakeEvent>,
    emu_thread: Arc<std::sync::Mutex<Option<Thread>>>,
}

impl PauseWakeHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind_emulator_thread(&self, thread: Thread) {
        if let Ok(mut guard) = self.emu_thread.lock() {
            *guard = Some(thread);
        }
        // Wake immediately in case flags were set before binding.
        if let Ok(guard) = self.emu_thread.lock() {
            if let Some(t) = guard.as_ref() {
                t.unpark();
            }
        }
    }

    pub fn set_bits(&self, bits: u32) {
        self.state.fetch_or(bits, Ordering::SeqCst);
        self.unpark_emulator();
    }

    pub fn clear_bits(&self, bits: u32) {
        self.state.fetch_and(!bits, Ordering::SeqCst);
        self.unpark_emulator();
    }

    pub fn load(&self) -> u32 {
        self.state.load(Ordering::SeqCst)
    }

    pub fn is_paused(&self) -> bool {
        (self.load() & pause_bits::ANY_PAUSE) != 0
    }

    pub fn is_record_wait_canceled(&self) -> bool {
        (self.load() & pause_bits::CANCEL_RECORD_WAIT) != 0
    }

    pub fn unpark_emulator(&self) {
        #[cfg(windows)]
        self.deadline_event.signal();
        if let Ok(guard) = self.emu_thread.lock() {
            if let Some(t) = guard.as_ref() {
                t.unpark();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseBtn {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEvent {
    QuitRequested,
    OpenFile(std::path::PathBuf),
    CloseRequested,
    MenuCommand(u16),
    MenuOpened,
    MenuClosed,
    SizeMoveEntered,
    SizeMoveExited,
    WindowExposed,
    SkinScaleChanged,
    WindowResized { width: u32, height: u32 },
    DpiChanged { dpi: u32 },
    FocusGained,
    FocusLost,
    KeyDown { scancode: u32, repeat: bool },
    KeyUp { scancode: u32 },
    LogicalKey { keycode: u32, modifiers: u16, down: bool, repeat: bool },
    AudioDeviceChanged,
    GameMouseMove { x: i32, y: i32 },
    GameMouseDelta { dx: i32, dy: i32 },
    GameMouseDown { button: MouseBtn, x: i32, y: i32 },
    GameMouseUp { button: MouseBtn, x: i32, y: i32 },
    SkinMenuRequested { client_x: i32, client_y: i32 },
    SkinMoved { x: i32, y: i32 },
    DialogButtonClicked { dialog_id: u32, control_id: u16 },
    DialogValueChanged {
        dialog_id: u32,
        control_id: u16,
        value: DialogValue,
    },
    DialogClosed { dialog_id: u32, accepted: bool },
}

#[derive(Debug, Clone)]
pub enum MenuItemSpec {
    Action {
        id: u16,
        text: String,
        enabled: bool,
    },
    Check {
        id: u16,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Radio {
        id: u16,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Separator,
    Submenu {
        id: u16,
        text: String,
        enabled: bool,
        items: Vec<MenuItemSpec>,
    },
}

#[derive(Debug, Clone)]
pub struct MenuSpec {
    pub items: Vec<MenuItemSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum DialogControlKind {
    FramePreview,
    Label,
    Hint,
    CheckBox {
        checked: bool,
    },
    Button {
        is_default: bool,
    },
    Edit {
        text: String,
    },
    ComboBox {
        items: Vec<String>,
        selected: usize,
    },
    Spin {
        value: i64,
        min: i64,
        max: i64,
    },
    FloatSpin {
        text: String,
    },
    TrackBar {
        value: i64,
        min: i64,
        max: i64,
        show_readout: bool,
    },
    ListView {
        items: Vec<String>,
        selected: usize,
        min_height_dip: Option<i32>,
    },
    Table {
        columns: Vec<(String, i32)>,
        items: Vec<String>,
        selected: usize,
        min_height_dip: Option<i32>,
    },
    MultiLineEdit {
        text: String,
        readonly: bool,
    },
    ColorGrid64 {
        selected: usize,
        colors: Box<[u32; 64]>,
    },
    KeyCapture {
        value: DialogValue,
        /// Shortcuts support modifier chords. Controller buttons take one key.
        shortcut: bool,
    },
}

#[derive(Debug, Clone)]
pub struct DialogControlSpec {
    pub id: u16,
    pub text: String,
    pub kind: DialogControlKind,
    pub pref_w_dip: i32,
    pub pref_h_dip: i32,
    pub expand_x: bool,
}

/// Standard row heights (DIP) so every dialog looks consistent at any DPI.
pub const ROW_H_DIP: i32 = 22;
pub const LABEL_H_DIP: i32 = 18;
pub const MULTILINE_H_DIP: i32 = 160;
pub const GRID_H_DIP: i32 = 120;

impl DialogControlSpec {
    fn base(id: u16, text: impl Into<String>, kind: DialogControlKind) -> Self {
        Self {
            id,
            text: text.into(),
            kind,
            pref_w_dip: 160,
            pref_h_dip: ROW_H_DIP,
            expand_x: false,
        }
    }

    pub fn label(id: u16, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut spec = Self::base(id, text.clone(), DialogControlKind::Label);
        spec.pref_w_dip = layout::estimate_text_width_dip(&text);
        spec.pref_h_dip = LABEL_H_DIP;
        spec.expand_x = true;
        spec
    }

    pub fn hint(id: u16, text: impl Into<String>) -> Self {
        let mut spec = Self::label(id, text);
        spec.kind = DialogControlKind::Hint;
        spec
    }

    pub fn check(id: u16, text: impl Into<String>, checked: bool) -> Self {
        let text = text.into();
        let mut spec = Self::base(id, text.clone(), DialogControlKind::CheckBox { checked });
        spec.pref_w_dip = layout::estimate_text_width_dip(&text) + 28;
        spec.expand_x = true;
        spec
    }

    pub fn button(id: u16, text: impl Into<String>, is_default: bool) -> Self {
        let text = text.into();
        let mut spec = Self::base(id, text.clone(), DialogControlKind::Button { is_default });
        spec.pref_w_dip = (layout::estimate_text_width_dip(&text) + 24).max(72);
        spec
    }

    pub fn edit(id: u16, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut spec = Self::base(
            id,
            text.clone(),
            DialogControlKind::Edit { text },
        );
        spec.expand_x = true;
        spec
    }

    pub fn combo(id: u16, items: Vec<String>, selected: usize, pref_w_dip: i32) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::ComboBox {
                items,
                selected,
            },
            pref_w_dip,
            pref_h_dip: ROW_H_DIP,
            expand_x: false,
        }
    }

    pub fn spin(id: u16, value: i64, min: i64, max: i64) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::Spin { value, min, max },
            pref_w_dip: 84,
            pref_h_dip: ROW_H_DIP,
            expand_x: false,
        }
    }

    pub fn float_spin(id: u16, text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            id,
            text: text.clone(),
            kind: DialogControlKind::FloatSpin { text },
            pref_w_dip: 108,
            pref_h_dip: ROW_H_DIP,
            expand_x: false,
        }
    }

    pub fn trackbar(id: u16, value: i64, min: i64, max: i64) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::TrackBar { value, min, max, show_readout: true },
            pref_w_dip: 170,
            pref_h_dip: 28,
            expand_x: false,
        }
    }

    /// Trackbar with a caller-supplied readout, such as a fractional value.
    pub fn trackbar_without_readout(id: u16, value: i64, min: i64, max: i64) -> Self {
        let mut spec = Self::trackbar(id, value, min, max);
        spec.kind = DialogControlKind::TrackBar { value, min, max, show_readout: false };
        spec
    }

    /// Trackbar whose live readout carries a unit suffix (e.g. `120%`).
    pub fn trackbar_suffixed(
        id: u16,
        value: i64,
        min: i64,
        max: i64,
        suffix: &str,
    ) -> Self {
        let mut spec = Self::trackbar(id, value, min, max);
        spec.text = suffix.to_string();
        spec
    }

    pub fn listview(id: u16, items: Vec<String>, selected: usize) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::ListView { items, selected, min_height_dip: None },
            pref_w_dip: 340,
            pref_h_dip: ROW_H_DIP * 4,
            expand_x: true,
        }
    }

    pub fn table(
        id: u16,
        columns: Vec<(String, i32)>,
        items: Vec<String>,
        selected: usize,
    ) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::Table {
                columns,
                items,
                selected,
                min_height_dip: None,
            },
            pref_w_dip: 480,
            pref_h_dip: ROW_H_DIP * 10,
            expand_x: true,
        }
    }

    pub fn multiline(id: u16, text: impl Into<String>, readonly: bool) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::MultiLineEdit {
                text: text.into(),
                readonly,
            },
            pref_w_dip: 480,
            pref_h_dip: MULTILINE_H_DIP,
            expand_x: true,
        }
    }

    pub fn color_grid(id: u16, selected: usize, colors: [u32; 64]) -> Self {
        Self {
            id,
            text: String::new(),
            kind: DialogControlKind::ColorGrid64 {
                selected,
                colors: Box::new(colors),
            },
            pref_w_dip: 288,
            pref_h_dip: GRID_H_DIP,
            expand_x: true,
        }
    }

    pub fn key_capture(id: u16, text: impl Into<String>) -> Self {
        Self::keyboard_capture(id, text.into(), false)
    }

    pub fn shortcut_capture(id: u16, text: impl Into<String>) -> Self {
        Self::keyboard_capture(id, text.into(), true)
    }

    fn keyboard_capture(id: u16, text: String, shortcut: bool) -> Self {
        let mut spec = Self::base(
            id,
            text.clone(),
            DialogControlKind::KeyCapture { value: DialogValue::Text(text), shortcut },
        );
        spec.pref_w_dip = 120;
        spec
    }

    pub fn gamepad_capture(id: u16, button: i64) -> Self {
        Self::base(
            id,
            String::new(),
            DialogControlKind::KeyCapture { value: DialogValue::Int(button), shortcut: false },
        )
        .with_width(120)
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum DialogLayoutSpec {
    VStack {
        spacing_dip: i32,
        children: Vec<DialogLayoutSpec>,
    },
    HStack {
        spacing_dip: i32,
        children: Vec<DialogLayoutSpec>,
    },
    TwoColumn {
        left_percent: u8,
        col_spacing_dip: i32,
        row_spacing_dip: i32,
        left: Vec<DialogLayoutSpec>,
        right: Vec<DialogLayoutSpec>,
    },
    Spacer,
    GroupBox {
        id: u16,
        title: String,
        padding_dip: i32,
        child: Box<DialogLayoutSpec>,
    },
    Scrollable {
        id: u16,
        viewport_h_dip: i32,
        child: Box<DialogLayoutSpec>,
    },
    Control(DialogControlSpec),
}

impl DialogLayoutSpec {
    /// Pins a control-style item to a fixed DIP width inside an `HStack`.
    pub fn fixed_width(self, width_dip: i32) -> Self {
        match self {
            DialogLayoutSpec::Control(mut control) => {
                control.pref_w_dip = width_dip;
                control.expand_x = false;
                DialogLayoutSpec::Control(control)
            }
            other => other,
        }
    }

    pub fn vstack(spacing_dip: i32, children: Vec<DialogLayoutSpec>) -> Self {
        Self::VStack {
            spacing_dip,
            children,
        }
    }

    pub fn hstack(spacing_dip: i32, children: Vec<DialogLayoutSpec>) -> Self {
        Self::HStack {
            spacing_dip,
            children,
        }
    }

    /// Label + control row: the label keeps its measured width, the control
    /// expands across the remaining column width.
    pub fn row(mut label: DialogControlSpec, mut control: DialogControlSpec) -> Self {
        label.expand_x = false;
        control.expand_x = true;
        Self::HStack {
            spacing_dip: 6,
            children: vec![Self::Control(label), Self::Control(control)],
        }
    }

    /// Label + control row with a fixed label column (WinForms `TableLayoutPanel`
    /// fixed column style) so every input starts at the same x.
    pub fn row_w(label_w_dip: i32, mut label: DialogControlSpec, mut control: DialogControlSpec) -> Self {
        label.expand_x = false;
        label.pref_w_dip = label_w_dip;
        control.expand_x = true;
        Self::HStack {
            spacing_dip: 6,
            children: vec![Self::Control(label), Self::Control(control)],
        }
    }

    pub fn two_column(
        col_spacing_dip: i32,
        row_spacing_dip: i32,
        left: Vec<DialogLayoutSpec>,
        right: Vec<DialogLayoutSpec>,
    ) -> Self {
        Self::TwoColumn {
            left_percent: 50,
            col_spacing_dip,
            row_spacing_dip,
            left,
            right,
        }
    }

    pub fn two_column_weighted(
        left_percent: u8,
        col_spacing_dip: i32,
        row_spacing_dip: i32,
        left: Vec<DialogLayoutSpec>,
        right: Vec<DialogLayoutSpec>,
    ) -> Self {
        Self::TwoColumn {
            left_percent,
            col_spacing_dip,
            row_spacing_dip,
            left,
            right,
        }
    }

    pub fn spacer() -> Self {
        Self::Spacer
    }

    pub fn group(id: u16, title: impl Into<String>, child: DialogLayoutSpec) -> Self {
        Self::GroupBox {
            id,
            title: title.into(),
            padding_dip: 8,
            child: Box::new(child),
        }
    }

    pub fn scrollable(id: u16, viewport_h_dip: i32, child: DialogLayoutSpec) -> Self {
        Self::Scrollable {
            id,
            viewport_h_dip,
            child: Box::new(child),
        }
    }

    pub fn control(spec: DialogControlSpec) -> Self {
        Self::Control(spec)
    }
}

impl DialogControlSpec {
    pub fn kind_is_trackbar(&self) -> bool {
        matches!(self.kind, DialogControlKind::TrackBar { .. })
    }

    /// Marks the control as fixed-width inside an `HStack` row.
    pub fn fixed(mut self) -> Self {
        self.expand_x = false;
        self
    }

    /// Marks the control as expanding to the available width.
    pub fn expanding(mut self) -> Self {
        self.expand_x = true;
        self
    }

    /// Overrides the preferred width (DIP) so sibling controls align into columns.
    pub fn with_width(mut self, pref_w_dip: i32) -> Self {
        self.pref_w_dip = pref_w_dip;
        self
    }

    /// Overrides the preferred height (DIP) for list/log bodies.
    pub fn with_height(mut self, pref_h_dip: i32) -> Self {
        self.pref_h_dip = pref_h_dip;
        self
    }

    /// Allow a scrolling list to shrink when the page is shorter than measured.
    pub fn with_min_list_height(mut self, minimum: i32) -> Self {
        match &mut self.kind {
            DialogControlKind::ListView { min_height_dip, .. }
            | DialogControlKind::Table { min_height_dip, .. } => *min_height_dip = Some(minimum.max(1)),
            _ => {}
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct DialogTabSpec {
    pub title: String,
    pub layout: DialogLayoutSpec,
}

#[derive(Debug, Clone)]
pub struct DialogSpec {
    pub title: String,
    pub width_dip: i32,
    pub height_dip: i32,
    pub tabs: Vec<DialogTabSpec>,
    pub footer_buttons: Vec<DialogControlSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinHitResult {
    Client,
    Drag,
    Transparent,
}

#[derive(Debug, Clone)]
pub struct SkinGeometrySpec {
    pub design_w: u32,
    pub design_h: u32,
    pub rgba: Arc<Vec<u8>>,
    pub viewport_design: RectI32,
    pub menu_button_design: RectI32,
    pub drag_regions_design: Vec<RectI32>,
}

impl SkinGeometrySpec {
    pub fn hit_test(
        &self,
        client_x: i32,
        client_y: i32,
        artwork_w: i32,
        artwork_h: i32,
        viewport_opacity: f64,
    ) -> SkinHitResult {
        if artwork_w <= 0 || artwork_h <= 0 || client_x < 0 || client_y < 0 || client_x >= artwork_w || client_y >= artwork_h {
            return SkinHitResult::Transparent;
        }
        let sx = artwork_w as f64 / self.design_w as f64;
        let sy = artwork_h as f64 / self.design_h as f64;
        let scale_rect = |r: RectI32| {
            let l = (r.x as f64 * sx).round() as i32;
            let t = (r.y as f64 * sy).round() as i32;
            let rr = ((r.x + r.w) as f64 * sx).round() as i32;
            let b = ((r.y + r.h) as f64 * sy).round() as i32;
            RectI32 {
                x: l,
                y: t,
                w: (rr - l).max(0),
                h: (b - t).max(0),
            }
        };

        // Priority 1: menuButton (highest priority) -> Client
        if scale_rect(self.menu_button_design).contains(client_x, client_y) {
            return SkinHitResult::Client;
        }

        // Priority 2: Visible viewport (including black no-ROM viewport) -> Client
        let vp_rect = scale_rect(self.viewport_design);
        if viewport_opacity > 0.0 && vp_rect.contains(client_x, client_y) {
            return SkinHitResult::Client;
        }

        // Sample source PNG alpha
        let ix = ((client_x as f64 / sx).floor() as i32).clamp(0, self.design_w as i32 - 1) as usize;
        let iy = ((client_y as f64 / sy).floor() as i32).clamp(0, self.design_h as i32 - 1) as usize;
        let alpha = self.rgba[(iy * self.design_w as usize + ix) * 4 + 3];

        // Priority 3: dragRegions with alpha > 0 -> Drag (HTCAPTION)
        if alpha > 0 && self.drag_regions_design.iter().any(|&r| scale_rect(r).contains(client_x, client_y)) {
            return SkinHitResult::Drag;
        }

        // Priority 4: any other opaque/translucent artwork pixel -> Client (do not pass through)
        if alpha > 0 {
            return SkinHitResult::Client;
        }

        // Priority 5: transparent hole -> cross-process click-through
        SkinHitResult::Transparent
    }
}

pub mod sdl_audio;
pub mod sdl_input;

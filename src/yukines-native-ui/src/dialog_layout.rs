//! Shared dialog measurement and layout for headless checks and native hosts.
use crate::layout::{compute_layout, scale_dip, LayoutNode, RectI32};
use crate::{DialogControlKind, DialogControlSpec, DialogLayoutSpec, DialogSpec};
use std::collections::HashMap;

/// Gutter reserved for the vertical scrollbar (DIP).
pub const SCROLLBAR_DIP: i32 = 18;

/// Resolves the physical client size of a dialog.
///
/// A `height_dip <= 0` requests automatic sizing:
/// the client height is derived from the measured (DPI-scaled) content height,
/// clamped to the work area (scrolling engages above that).
pub fn dialog_client_size(spec: &DialogSpec, dpi: u32) -> (i32, i32) {
    let dpi = dpi.max(72);
    let margin = scale_dip(10, dpi);
    let footer_h = scale_dip(34, dpi);
    let client_w = scale_dip(spec.width_dip, dpi).max(320);
    if spec.height_dip > 0 {
        return (client_w, scale_dip(spec.height_dip, dpi).max(240));
    }
    let show_tabs =
        spec.tabs.len() > 1 || spec.tabs.first().is_some_and(|tab| !tab.title.is_empty());
    // The tab control also leaves a gap above the footer (see open_with_options).
    let tab_extra = if show_tabs {
        scale_dip(32, dpi) + margin
    } else {
        0
    };
    let page_w = if show_tabs {
        (client_w - margin * 2 - 12).max(160)
    } else {
        (client_w - margin * 2).max(200)
    };
    let pad = scale_dip(8, dpi);
    let gutter = scale_dip(SCROLLBAR_DIP, dpi);
    let avail_w = (page_w - pad * 2 - gutter).max(120);
    let mut content_h = 0;
    for tab in &spec.tabs {
        let mut meta: HashMap<u16, DialogControlSpec> = HashMap::new();
        let node = convert_layout(&tab.layout, dpi, &mut meta);
        content_h =
            content_h.max(compute_layout(&node, pad, pad, avail_w).content_size.h + pad * 2);
    }
    let page_h = content_h.max(scale_dip(80, dpi));
    #[cfg(windows)]
    let screen_h = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        )
    }
    .max(600);
    // AppKit caps the measured size to the owner screen's visible frame when opening.
    #[cfg(not(windows))]
    let screen_h = i32::MAX;
    let max_h = (f64::from(screen_h) * 0.92) as i32;
    let client_h = (page_h + margin * 2 + footer_h + tab_extra)
        .min(max_h)
        .max(200);
    (client_w, client_h)
}

/// Options for opening a dialog.
#[derive(Debug, Clone, Copy, Default)]
pub struct DialogOptions {
    /// Simulated target DPI for `--probe-ui` layout verification (100%/150%/200%).
    pub forced_dpi: Option<u32>,
    /// Modeless windows (Log / NSF list style) never disable the owner.
    pub modeless: bool,
    /// When true, clears the modal pause bit on drop (top-most dialog only).
    pub clear_modal_on_drop: bool,
    /// Construct the native hierarchy without ordering a window on screen.
    pub hidden: bool,
}

/// Lists already scroll internally. In a short viewport, give up some visible
/// rows before making the whole page scroll. Only vertical stacks and group
/// frames pass a height reduction directly to their parent.
pub(crate) fn arrange_page(
    mut node: LayoutNode,
    controls: &HashMap<u16, DialogControlSpec>,
    dpi: u32,
    pad: i32,
    width: i32,
    height: i32,
) -> crate::layout::LayoutResult {
    fn shrink_lists(
        node: &mut LayoutNode,
        controls: &HashMap<u16, DialogControlSpec>,
        dpi: u32,
        excess: &mut i32,
    ) {
        match node {
            LayoutNode::Control { id, pref_h, .. } => {
                let Some(control) = controls.get(id) else {
                    return;
                };
                if let DialogControlKind::ListView {
                    min_height_dip: Some(min),
                    ..
                }
                | DialogControlKind::Table {
                    min_height_dip: Some(min),
                    ..
                } = control.kind
                {
                    let reduction = (*pref_h - scale_dip(min, dpi)).clamp(0, *excess);
                    *pref_h -= reduction;
                    *excess -= reduction;
                }
            }
            LayoutNode::VStack { children, .. } => {
                for child in children {
                    if *excess == 0 {
                        break;
                    }
                    shrink_lists(child, controls, dpi, excess);
                }
            }
            LayoutNode::GroupBox { child, .. } => shrink_lists(child, controls, dpi, excess),
            _ => {}
        }
    }

    let mut excess = node.measure(width).h + 2 * pad - height;
    if excess > 0 {
        shrink_lists(&mut node, controls, dpi, &mut excess);
    }
    compute_layout(&node, pad, pad, width)
}

pub(crate) fn convert_layout(
    spec: &DialogLayoutSpec,
    dpi: u32,
    meta_map: &mut HashMap<u16, DialogControlSpec>,
) -> LayoutNode {
    match spec {
        DialogLayoutSpec::Control(c) => {
            meta_map.insert(c.id, c.clone());
            LayoutNode::Control {
                id: c.id,
                pref_w: scale_dip(c.pref_w_dip, dpi),
                pref_h: scale_dip(c.pref_h_dip, dpi),
                expand_x: c.expand_x,
            }
        }
        DialogLayoutSpec::VStack {
            spacing_dip,
            children,
        } => LayoutNode::VStack {
            spacing: scale_dip(*spacing_dip, dpi),
            children: children
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::HStack {
            spacing_dip,
            children,
        } => LayoutNode::HStack {
            spacing: scale_dip(*spacing_dip, dpi),
            children: children
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::TwoColumn {
            left_percent,
            col_spacing_dip,
            row_spacing_dip,
            left,
            right,
        } => LayoutNode::TwoColumn {
            left_percent: *left_percent,
            col_spacing: scale_dip(*col_spacing_dip, dpi),
            row_spacing: scale_dip(*row_spacing_dip, dpi),
            left: left
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
            right: right
                .iter()
                .map(|c| convert_layout(c, dpi, meta_map))
                .collect(),
        },
        DialogLayoutSpec::Spacer => LayoutNode::Spacer,
        DialogLayoutSpec::GroupBox {
            id,
            title,
            padding_dip,
            child,
        } => {
            meta_map.insert(
                *id,
                DialogControlSpec {
                    id: *id,
                    text: title.clone(),
                    kind: DialogControlKind::Button { is_default: false },
                    pref_w_dip: 100,
                    pref_h_dip: 40,
                    expand_x: true,
                },
            );
            LayoutNode::GroupBox {
                id: *id,
                padding: scale_dip(*padding_dip, dpi),
                header_h: scale_dip(16, dpi),
                child: Box::new(convert_layout(child, dpi, meta_map)),
            }
        }
        DialogLayoutSpec::Scrollable {
            id,
            viewport_h_dip,
            child,
        } => LayoutNode::Scrollable {
            id: *id,
            viewport_h: scale_dip(*viewport_h_dip, dpi),
            spacing: scale_dip(4, dpi),
            scrollbar_w: scale_dip(SCROLLBAR_DIP, dpi),
            child: Box::new(convert_layout(child, dpi, meta_map)),
        },
    }
}

/// One laid-out control produced by the headless measurement pass.
#[derive(Debug, Clone)]
pub struct MeasuredControl {
    pub id: u16,
    pub rect: RectI32,
    /// Legal container for this control (the tab content rect, or the inner
    /// content rect of the scroll region that hosts it).
    pub container: RectI32,
    pub text: String,
    pub kind: &'static str,
    pub is_group: bool,
}

/// Per-tab layout measurement (no HWND required) used by `--probe-ui`.
#[derive(Debug, Clone)]
pub struct MeasuredTab {
    pub title: String,
    pub controls: Vec<MeasuredControl>,
    pub content_w: i32,
    pub content_h: i32,
    pub page_w: i32,
    pub page_h: i32,
}

fn control_kind_tag(kind: &DialogControlKind) -> &'static str {
    match kind {
        DialogControlKind::Label => "label",
        DialogControlKind::Hint => "hint",
        DialogControlKind::CheckBox { .. } => "check",
        DialogControlKind::Button { .. } => "button",
        DialogControlKind::Edit { .. } => "edit",
        DialogControlKind::ComboBox { .. } => "combo",
        DialogControlKind::Spin { .. } => "spin",
        DialogControlKind::FloatSpin { .. } => "floatspin",
        DialogControlKind::TrackBar { .. } => "trackbar",
        DialogControlKind::ListView { .. } | DialogControlKind::Table { .. } => "list",
        DialogControlKind::MultiLineEdit { .. } => "multiline",
        DialogControlKind::FramePreview => "preview",
        DialogControlKind::ColorGrid64 { .. } => "grid",
        DialogControlKind::KeyCapture { .. } => "keycapture",
    }
}

/// Headless `Measure -> Arrange` for a whole dialog spec at a simulated DPI.
pub fn measure_spec(spec: &DialogSpec, dpi: u32) -> Vec<MeasuredTab> {
    measure_spec_in_client(spec, dpi, dialog_client_size(spec, dpi))
}

/// Measures a spec with a supplied client size, independent of screen metrics.
pub fn measure_spec_in_client(spec: &DialogSpec, dpi: u32, client: (i32, i32)) -> Vec<MeasuredTab> {
    let dpi = dpi.max(72);
    let margin = scale_dip(10, dpi);
    let footer_h = scale_dip(34, dpi);
    let (client_w, client_h) = client;
    let show_tabs = spec.tabs.len() > 1 || spec.tabs.first().is_some_and(|t| !t.title.is_empty());
    let (page_w, page_h) = if show_tabs {
        let tab_w = (client_w - margin * 2).max(200);
        let tab_h = (client_h - margin * 3 - footer_h).max(120);
        ((tab_w - 12).max(160), (tab_h - 28).max(80))
    } else {
        (
            (client_w - margin * 2).max(200),
            (client_h - margin * 2 - footer_h).max(120),
        )
    };
    let pad = scale_dip(8, dpi);
    let gutter = scale_dip(SCROLLBAR_DIP, dpi);
    let full_w = (page_w - pad * 2).max(120);
    spec.tabs
        .iter()
        .map(|tab| {
            let mut meta: HashMap<u16, DialogControlSpec> = HashMap::new();
            let node = convert_layout(&tab.layout, dpi, &mut meta);
            let result = arrange_page(node, &meta, dpi, pad, (full_w - gutter).max(120), page_h);
            let content_w = (page_w - pad - gutter).max(120);
            let content_h = (result.content_size.h + pad * 2).max(page_h);
            let mut controls = Vec::new();
            for placed in &result.placed {
                let Some(ctrl) = meta.get(&placed.id) else {
                    continue;
                };
                let container = result
                    .scroll_regions
                    .iter()
                    .find(|region| {
                        placed.rect.x >= region.viewport.x
                            && placed.rect.y >= region.viewport.y
                            && placed.rect.right() <= region.viewport.right()
                            && placed.rect.bottom() <= region.viewport.y + region.content_h
                    })
                    .map(|region| RectI32 {
                        x: region.viewport.x,
                        y: region.viewport.y,
                        w: region.viewport.w,
                        h: region.content_h,
                    })
                    .unwrap_or(RectI32 {
                        x: 0,
                        y: 0,
                        w: content_w,
                        h: content_h,
                    });
                controls.push(MeasuredControl {
                    id: placed.id,
                    rect: placed.rect,
                    container,
                    text: ctrl.text.clone(),
                    kind: if placed.is_group {
                        "group"
                    } else {
                        control_kind_tag(&ctrl.kind)
                    },
                    is_group: placed.is_group,
                });
            }
            MeasuredTab {
                title: tab.title.clone(),
                controls,
                content_w,
                content_h,
                page_w,
                page_h,
            }
        })
        .collect()
}

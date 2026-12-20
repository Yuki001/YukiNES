//! Headless layout validation shared by `--probe-ui` and the M4 unit tests.
//!
//! Every dialog spec is measured at a given DPI and checked for:
//! * positive control extents,
//! * containment inside the scrollable content rect,
//! * no unintended sibling overlap,
//! * text that fits the measured control width using native font metrics.

use yukines_native_ui::dialog_layout::{measure_spec, MeasuredTab};
use yukines_native_ui::{DialogSpec, RectI32};

/// Result of validating one tab of one dialog at one DPI.
#[derive(Debug, Clone)]
pub struct TabCheck {
    pub dpi: u32,
    pub tab: String,
    pub controls: usize,
    pub content: (i32, i32),
    pub page: (i32, i32),
    pub problems: Vec<String>,
}

impl TabCheck {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

fn dpi_pad(kind: &str, dpi: u32) -> i32 {
    let dip = match kind {
        "check" => 22,
        "button" => 12,
        "group" => 12,
        "hint" => 4,
        "row" => 18,
        _ => 2,
    };
    ((dip as f64) * (dpi as f64 / 96.0)).round() as i32
}

/// Validates all tabs of `spec` at `dpi`.
pub fn validate_spec(spec: &DialogSpec, dpi: u32) -> Vec<TabCheck> {
    let measured: Vec<MeasuredTab> = measure_spec(spec, dpi);
    measured
        .into_iter()
        .map(|tab| {
            let mut problems = Vec::new();
            let page_container = RectI32 {
                x: 0,
                y: 0,
                w: tab.content_w,
                h: tab.content_h,
            };
            for control in &tab.controls {
                let container = control.container;
                if control.rect.w <= 0 || control.rect.h <= 0 {
                    problems.push(format!(
                        "control {} ({}) has a non-positive extent {:?}",
                        control.id, control.kind, control.rect
                    ));
                }
                if control.rect.x < container.x
                    || control.rect.y < container.y
                    || control.rect.right() > container.right()
                    || control.rect.bottom() > container.bottom()
                {
                    problems.push(format!(
                        "control {} ({}) escapes the content rect {:?} (container {:?})",
                        control.id, control.kind, control.rect, container
                    ));
                }
                let fits_text = matches!(
                    control.kind,
                    "check" | "button" | "group" | "hint"
                ) || (control.kind == "label"
                    && control.text.chars().count() <= 60
                    && !control.text.contains('\\')
                    && !control.text.contains("://"));
                if fits_text {
                    let needed =
                        yukines_native_ui::system::measure_text_width(&control.text, dpi)
                            + dpi_pad(control.kind, dpi);
                    if needed > control.rect.w {
                        problems.push(format!(
                            "text of control {} ({}) needs {needed}px but only {}px are available",
                            control.id, control.kind, control.rect.w
                        ));
                    }
                    let line_h = ((control.rect.h as f64) / 1.0) as i32;
                    if control.kind != "hint" && line_h < dpi_pad("row", dpi) {
                        problems.push(format!(
                            "control {} ({}) is shorter than one text line",
                            control.id, control.kind
                        ));
                    }
                }
            }
            let plain: Vec<_> = tab
                .controls
                .iter()
                .filter(|control| !control.is_group)
                .collect();
            for (index, first) in plain.iter().enumerate() {
                for second in plain.iter().skip(index + 1) {
                    if first.container != second.container
                        && first.container.intersect(second.container).is_none()
                    {
                        continue;
                    }
                    if let Some(hit) = first.rect.intersect(second.rect) {
                        if hit.w > 1 && hit.h > 1 {
                            problems.push(format!(
                                "controls {} ({}) and {} ({}) overlap by {}x{}px",
                                first.id, first.kind, second.id, second.kind, hit.w, hit.h
                            ));
                        }
                    }
                }
            }
            TabCheck {
                dpi,
                tab: tab.title,
                controls: tab.controls.len(),
                content: (page_container.w, page_container.h),
                page: (tab.page_w, tab.page_h),
                problems,
            }
        })
        .collect()
}

/// Validates the footer buttons stay inside the dialog client area.
pub fn validate_footer(spec: &DialogSpec, dpi: u32) -> Vec<String> {
    let scale = dpi as f64 / 96.0;
    let margin = (10.0 * scale).round() as i32;
    let (client_w, client_h) = yukines_native_ui::dialog_layout::dialog_client_size(spec, dpi);
    let mut problems = Vec::new();
    let button_h = ((26.0 + 8.0) * scale).round() as i32;
    let top = client_h - margin - (26.0 * scale).round() as i32;
    if top <= 0 || top + button_h > client_h {
        problems.push(format!(
            "footer band {top}..{} does not fit the {client_h}px client height",
            top + button_h
        ));
    }
    let total: i32 = spec
        .footer_buttons
        .iter()
        .map(|button| {
            let width = ((button.pref_w_dip as f64 * scale).round() as i32).max(68);
            width + (8.0 * scale).round() as i32
        })
        .sum();
    if total > client_w - margin * 2 {
        problems.push(format!(
            "footer buttons need {total}px but only {}px are available",
            client_w - margin * 2
        ));
    }
    problems
}

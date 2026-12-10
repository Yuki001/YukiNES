use super::dialogs::{footer, page_with_footer};
use crate::config::ParameterValues;
use crate::i18n::t;
use serde::Serialize;
use std::path::{Component, Path, PathBuf};
use yukines_native_ui::{DialogControlSpec as Control, DialogLayoutSpec as Layout};
use yukines_native_ui::{DialogModel, DialogSpec};

pub const RESET_ALL: u16 = 2010;
pub const SAVE_PRESET: u16 = 2017;
const TEMPORAL_HINT: u16 = 2011;
const TABLE_GROUP: u16 = 2012;
const TABLE_SCROLL: u16 = 2013;
const HEADER_NAME: u16 = 2014;
const HEADER_VALUE: u16 = 2015;
const HEADER_RESET: u16 = 2016;
const FIRST_ROW: u16 = 3000;
const ROW_IDS: u16 = 3;
const DIALOG_WIDTH_DIP: i32 = 720;
const NAME_COL_W: i32 = 460;
const VALUE_COL_W: i32 = 108;
const RESET_BTN_W: i32 = 32;
const RESET_HDR_W: i32 = 44;
pub const MAX_TRACK_STEPS: i64 = i16::MAX as i64;

#[derive(Clone, Debug, Serialize)]
pub struct ParameterSpec {
    #[serde(skip)]
    pub name: String,
    pub description: String,
    pub minimum: f32,
    pub maximum: f32,
    pub step: f32,
    pub preset_default: f32,
}

impl ParameterSpec {
    pub fn accepts(&self, value: f32) -> bool {
        value.is_finite() && self.minimum.is_finite() && self.maximum.is_finite()
            && (self.minimum..=self.maximum).contains(&value)
    }

    pub fn track(&self) -> Option<ParameterTrack> {
        ParameterTrack::new(self.minimum, self.maximum, self.step)
    }
}

/// Discards stale keys and invalid values independently of the other overrides.
pub fn valid_overrides<'a>(
    specs: impl IntoIterator<Item = &'a ParameterSpec>,
    values: &ParameterValues,
) -> ParameterValues {
    specs.into_iter().filter_map(|spec| {
        let &value = values.get(&spec.name)?;
        (spec.accepts(value) && value != spec.preset_default).then(|| (spec.name.clone(), value))
    }).collect()
}

#[derive(Clone, Copy, Debug)]
pub struct ParameterTrack {
    minimum: f64,
    maximum: f64,
    step: f64,
    steps: i64,
}

impl ParameterTrack {
    pub fn new(minimum: f32, maximum: f32, step: f32) -> Option<Self> {
        if !minimum.is_finite() || !maximum.is_finite() || minimum >= maximum {
            return None;
        }
        // Use the shortest round-tripping decimals for grid arithmetic.
        // Widening 0.1_f32 directly would put some ticks one ULP off.
        let decimal = |value: f32| format!("{value:?}").parse::<f64>().unwrap();
        let minimum = decimal(minimum);
        let maximum = decimal(maximum);
        let span = maximum - minimum;
        let mut step = if step.is_finite() && step > 0.0 { decimal(step) } else { span / 1000.0 };
        let count = span / step;
        let mut steps = count.ceil().min(MAX_TRACK_STEPS as f64) as i64;
        if count > MAX_TRACK_STEPS as f64 {
            step = span / MAX_TRACK_STEPS as f64;
        } else if steps > 1 && (minimum + (steps - 1) as f64 * step) as f32 >= maximum as f32 {
            // A decimal step represented as f32 can leave a sub-ULP remainder.
            steps -= 1;
        }
        Some(Self { minimum, maximum, step, steps })
    }

    pub fn steps(self) -> i64 {
        self.steps
    }

    pub fn index(self, value: f32) -> i64 {
        let value = f64::from(value);
        let nearest = ((value - self.minimum) / self.step).round() as i64;
        let nearest = nearest.clamp(0, self.steps);
        // The last interval can be shorter than a full step.
        if (self.maximum - value).abs() < (f64::from(self.value(nearest)) - value).abs() {
            self.steps
        } else {
            nearest
        }
    }

    pub fn value(self, index: i64) -> f32 {
        let index = index.clamp(0, self.steps);
        if index == self.steps {
            self.maximum as f32
        } else {
            let advance = index as f64 * self.step;
            let value = (self.minimum + advance).min(self.maximum);
            if value.abs() <= advance.abs() * f64::EPSILON { 0.0 } else { value as f32 }
        }
    }
}

struct Row {
    spec: ParameterSpec,
    track: ParameterTrack,
}

pub struct ShaderParameterState {
    pub model: DialogModel,
    pub path: PathBuf,
    generation: u64,
    temporal: bool,
    rows: Vec<Row>,
}

impl ShaderParameterState {
    pub fn new(
        path: PathBuf,
        generation: u64,
        temporal: bool,
        specs: impl IntoIterator<Item = ParameterSpec>,
        values: &ParameterValues,
    ) -> Self {
        let rows: Vec<_> = specs.into_iter()
            .filter_map(|spec| Some(Row { track: spec.track()?, spec }))
            .take(usize::from((u16::MAX - FIRST_ROW) / ROW_IDS))
            .collect();
        let mut model = DialogModel::new();
        for (i, row) in rows.iter().enumerate() {
            let id = Self::value_id(i);
            let value = values.get(&row.spec.name).copied().unwrap_or(row.spec.preset_default);
            model.define_text(id, format!("{value:?}"));
        }
        Self { model, path, generation, temporal, rows }
    }

    pub fn is_bound_to(&self, active: Option<u64>) -> bool {
        active == Some(self.generation)
    }

    pub fn value_id(index: usize) -> u16 {
        FIRST_ROW + index as u16 * ROW_IDS
    }

    pub fn reset_id(index: usize) -> u16 {
        Self::value_id(index) + 1
    }

    fn label_id(index: usize) -> u16 {
        Self::value_id(index) + 2
    }

    pub fn text_for(&self, control: u16) -> Option<&str> {
        self.row_index(control, 0).map(|_| self.model.text_at(control))
    }

    fn row_index(&self, id: u16, offset: u16) -> Option<usize> {
        let id = id.checked_sub(FIRST_ROW + offset)?;
        let index = usize::from(id / ROW_IDS);
        (id % ROW_IDS == 0 && index < self.rows.len()).then_some(index)
    }

    fn set(&mut self, index: usize, value: f32) {
        let id = Self::value_id(index);
        self.model.set_text(id, format!("{value:?}"));
    }

    pub fn step(&mut self, control: u16, delta: i64) -> bool {
        let Some(index) = self.row_index(control, 0) else { return false };
        if delta == 0 {
            return false;
        }
        let track = self.rows[index].track;
        let current = self.current(index);
        let next_pos = (track.index(current) + delta).clamp(0, track.steps());
        let next = track.value(next_pos);
        if next == current {
            return false;
        }
        self.set(index, next);
        true
    }

    pub fn set_text(&mut self, control: u16, text: &str) -> bool {
        let Some(index) = self.row_index(control, 0) else { return false };
        let Ok(value) = text.trim().parse::<f32>() else { return false };
        if !self.rows[index].spec.accepts(value) || value == self.current(index) {
            return false;
        }
        self.set(index, value);
        true
    }

    pub fn reset(&mut self, control: u16) -> bool {
        if control == RESET_ALL {
            for index in 0..self.rows.len() {
                self.set(index, self.rows[index].spec.preset_default);
            }
        } else if let Some(index) = self.row_index(control, 1) {
            self.set(index, self.rows[index].spec.preset_default);
        } else {
            return false;
        }
        true
    }

    fn current(&self, index: usize) -> f32 {
        self.model.text_at(Self::value_id(index)).parse()
            .expect("parameter values are formatted f32 values")
    }

    pub fn values(&self) -> ParameterValues {
        self.rows.iter().enumerate().map(|(i, row)| (row.spec.name.clone(), self.current(i))).collect()
    }

    pub fn overrides(&self) -> ParameterValues {
        self.rows.iter().enumerate().filter_map(|(i, row)| {
            let value = self.current(i);
            (value != row.spec.preset_default && row.spec.accepts(value))
                .then(|| (row.spec.name.clone(), value))
        }).collect()
    }

    pub fn apply(&mut self) {
        self.model.mark_applied();
    }

    pub fn cancel(&mut self) {
        self.model.rollback();
    }

    /// Saves the current parameter state as a new RetroArch `#reference` `.slangp` preset.
    pub fn save_as_preset(&self, target: &Path) -> Result<PathBuf, String> {
        let target = ensure_slangp_extension(target);
        let source_abs = normalize_path(&self.path)?;
        let target_abs = normalize_path(&target)?;
        if same_path(&source_abs, &target_abs) {
            return Err(t("shader_params.err_overwrite"));
        }
        let reference = relative_reference(&target_abs, &source_abs);
        let mut content = format!("#reference \"{reference}\"\n");
        for (name, value) in self.overrides() {
            content.push_str(&format!("{name} = \"{value:?}\"\n"));
        }
        if let Some(parent) = target_abs.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target_abs, content).map_err(|e| e.to_string())?;
        Ok(target_abs)
    }

    pub fn spec(&self) -> DialogSpec {
        let mut top = Vec::new();
        if self.temporal {
            top.push(Layout::Control(Control::hint(
                TEMPORAL_HINT,
                t("shader_params.temporal_hint"),
            )));
        }
        let header = Layout::hstack(8, vec![
            Layout::Control(Control::label(HEADER_NAME, t("shader_params.col_name")).fixed().with_width(NAME_COL_W)),
            Layout::Control(Control::label(HEADER_VALUE, t("shader_params.col_value")).fixed().with_width(VALUE_COL_W)),
            Layout::Control(Control::label(HEADER_RESET, t("shader_params.col_reset")).fixed().with_width(RESET_HDR_W)),
        ]);
        let mut table_rows = Vec::with_capacity(self.rows.len());
        for (index, row) in self.rows.iter().enumerate() {
            let value_id = Self::value_id(index);
            let description = row.spec.description.trim();
            let label = if description.is_empty() || description == row.spec.name {
                row.spec.name.clone()
            } else {
                format!("{description} ({})", row.spec.name)
            };
            let lines = (yukines_native_ui::layout::estimate_text_width_dip(&label) / NAME_COL_W) + 1;
            let row_h = (18 * lines).max(yukines_native_ui::ROW_H_DIP);
            table_rows.push(Layout::hstack(8, vec![
                Layout::Control(
                    Control::label(Self::label_id(index), label)
                        .fixed()
                        .with_width(NAME_COL_W)
                        .with_height(row_h),
                ),
                Layout::Control(
                    Control::float_spin(value_id, self.model.text_at(value_id))
                        .fixed()
                        .with_width(VALUE_COL_W),
                ),
                Layout::Control(
                    Control::button(Self::reset_id(index), "R", false)
                        .fixed()
                        .with_width(RESET_BTN_W),
                ),
            ]));
        }
        let viewport_h = if self.temporal { 306 } else { 330 };
        top.push(Layout::group(
            TABLE_GROUP,
            t("shader_params.group"),
            Layout::vstack(4, vec![
                header,
                Layout::scrollable(TABLE_SCROLL, viewport_h, Layout::vstack(4, table_rows)),
            ]),
        ));
        let mut buttons = vec![
            Control::button(SAVE_PRESET, t("shader_params.save_preset"), false),
            Control::button(RESET_ALL, t("shader_params.reset_all"), false),
        ];
        buttons.extend(footer());
        page_with_footer(
            &t("shader_params.title"),
            DIALOG_WIDTH_DIP,
            0,
            Layout::vstack(6, top),
            buttons,
        )
    }
}

fn ensure_slangp_extension(path: &Path) -> PathBuf {
    let has_ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("slangp"));
    if has_ext {
        path.to_path_buf()
    } else {
        let mut owned = path.as_os_str().to_os_string();
        owned.push(".slangp");
        PathBuf::from(owned)
    }
}

fn normalize_path(path: &Path) -> Result<PathBuf, String> {
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut normalized = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    Ok(normalized)
}

fn component_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    } else {
        a == b
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let ac: Vec<_> = a.components().collect();
    let bc: Vec<_> = b.components().collect();
    ac.len() == bc.len() && ac.iter().zip(&bc).all(|(x, y)| component_eq(x, y))
}

fn relative_reference(target_file: &Path, source_file: &Path) -> String {
    let Some(base_dir) = target_file.parent() else {
        return source_file.to_string_lossy().replace('\\', "/");
    };
    let base: Vec<_> = base_dir.components().collect();
    let source: Vec<_> = source_file.components().collect();
    let prefix_match = match (base.first(), source.first()) {
        (Some(a @ Component::Prefix(_)), Some(b @ Component::Prefix(_))) => component_eq(a, b),
        (Some(Component::RootDir), Some(Component::RootDir)) => true,
        _ => false,
    };
    if !prefix_match {
        return source_file.to_string_lossy().replace('\\', "/");
    }
    let common = base
        .iter()
        .zip(&source)
        .take_while(|(a, b)| component_eq(a, b))
        .count();
    let mut parts = Vec::new();
    for component in &base[common..] {
        if matches!(component, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for component in &source[common..] {
        if let Component::Normal(segment) = component {
            parts.push(segment.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

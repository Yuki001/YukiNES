use super::dialogs::{footer, page_with_footer};
use crate::config::ParameterValues;
use serde::Serialize;
use std::path::PathBuf;
use yukines_native_ui::{DialogControlSpec as Control, DialogLayoutSpec as Layout};
use yukines_native_ui::{DialogModel, DialogSpec};

pub const RESET_ALL: u16 = 2010;
const TEMPORAL_HINT: u16 = 2011;
const FIRST_ROW: u16 = 3000;
const ROW_IDS: u16 = 4;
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
            let id = Self::slider_id(i);
            let value = values.get(&row.spec.name).copied().unwrap_or(row.spec.preset_default);
            model.define_int(id, row.track.index(value));
            model.define_text(id + 1, format!("{value:?}"));
        }
        Self { model, path, generation, temporal, rows }
    }

    pub fn is_bound_to(&self, active: Option<u64>) -> bool {
        active == Some(self.generation)
    }

    pub fn slider_id(index: usize) -> u16 {
        FIRST_ROW + index as u16 * ROW_IDS
    }

    pub fn reset_id(index: usize) -> u16 {
        Self::slider_id(index) + 2
    }

    pub fn readout_id(slider: u16) -> u16 {
        slider + 1
    }

    pub fn readouts(&self) -> impl Iterator<Item = (u16, &str)> {
        (0..self.rows.len()).map(|index| {
            let id = Self::readout_id(Self::slider_id(index));
            (id, self.model.text_at(id))
        })
    }

    fn row_index(&self, id: u16, offset: u16) -> Option<usize> {
        let id = id.checked_sub(FIRST_ROW + offset)?;
        let index = usize::from(id / ROW_IDS);
        (id % ROW_IDS == 0 && index < self.rows.len()).then_some(index)
    }

    fn set(&mut self, index: usize, value: f32) {
        let id = Self::slider_id(index);
        self.model.set_int(id, self.rows[index].track.index(value));
        self.model.set_text(id + 1, format!("{value:?}"));
    }

    pub fn adjust(&mut self, slider: u16, position: i64) -> bool {
        let Some(index) = self.row_index(slider, 0) else { return false };
        let track = self.rows[index].track;
        let position = position.clamp(0, track.steps());
        if position == self.model.int_at(slider, 0) {
            return false;
        }
        self.set(index, track.value(position));
        true
    }

    pub fn reset(&mut self, control: u16) -> bool {
        if control == RESET_ALL {
            for index in 0..self.rows.len() {
                self.set(index, self.rows[index].spec.preset_default);
            }
        } else if let Some(index) = self.row_index(control, 2) {
            self.set(index, self.rows[index].spec.preset_default);
        } else {
            return false;
        }
        true
    }

    fn current(&self, index: usize) -> f32 {
        self.model.text_at(Self::slider_id(index) + 1).parse()
            .expect("parameter readouts are formatted f32 values")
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

    pub fn spec(&self) -> DialogSpec {
        let mut children = Vec::new();
        if self.temporal {
            children.push(Layout::Control(Control::hint(
                TEMPORAL_HINT, "When paused, changes appear on the next emulated frame.",
            )));
        }
        for (index, row) in self.rows.iter().enumerate() {
            let slider = Self::slider_id(index);
            let description = row.spec.description.trim();
            let label = if description.is_empty() || description == row.spec.name {
                row.spec.name.clone()
            } else {
                format!("{description} ({})", row.spec.name)
            };
            let lines = (yukines_native_ui::layout::estimate_text_width_dip(&label) / 340) + 1;
            children.push(Layout::vstack(2, vec![
                Layout::Control(Control::label(slider + 3, label).with_height(18 * lines)),
                Layout::hstack(8, vec![
                    Layout::Control(Control::label(slider + 1, self.model.text_at(slider + 1))
                        .fixed().with_width(108)),
                    Layout::Control(Control::button(Self::reset_id(index), "Reset", false)),
                    Layout::Control(Control::trackbar_without_readout(
                        slider, self.model.int_at(slider, 0), 0, row.track.steps(),
                    ).expanding()),
                ]),
            ]));
        }
        let mut buttons = vec![Control::button(RESET_ALL, "Reset to Defaults", false)];
        buttons.extend(footer());
        page_with_footer("Shader Parameters", 540, 0, Layout::vstack(8, children), buttons)
    }
}

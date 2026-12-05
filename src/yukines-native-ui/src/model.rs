//! Platform-independent dialog value model with built-in dirty tracking.
//!
//! Every business dialog (Settings / InputConfig / Cheats / PaletteEditor /
//! StereoSetup / HeaderEditor / Log / NsfTrackList) is described by a
//! [`DialogModel`]: control id -> [`DialogValue`]. The model keeps a baseline
//! snapshot so `OK` / `Cancel` / `Apply` semantics are identical everywhere:
//!
//! * `dirty_controls()` / `is_dirty()` drive the enabled state of `Apply`.
//! * `mark_applied()` moves the baseline forward (Apply).
//! * `rollback()` restores the last applied (or initial) values (Cancel).

use std::collections::BTreeMap;

/// One editable value bound to a dialog control id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogValue {
    Bool(bool),
    Int(i64),
    Text(String),
    Index(usize),
}

impl DialogValue {
    pub fn as_bool(&self) -> bool {
        matches!(self, DialogValue::Bool(true))
    }

    pub fn as_int(&self) -> i64 {
        match self {
            DialogValue::Int(value) => *value,
            DialogValue::Index(value) => *value as i64,
            DialogValue::Bool(value) => i64::from(*value),
            DialogValue::Text(_) => 0,
        }
    }

    pub fn as_index(&self) -> usize {
        match self {
            DialogValue::Index(value) => *value,
            DialogValue::Int(value) => (*value).max(0) as usize,
            _ => 0,
        }
    }

    pub fn as_text(&self) -> &str {
        match self {
            DialogValue::Text(value) => value,
            _ => "",
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            DialogValue::Bool(_) => "bool",
            DialogValue::Int(_) => "int",
            DialogValue::Text(_) => "text",
            DialogValue::Index(_) => "index",
        }
    }
}

/// Dialog value store + committed baseline snapshot.
#[derive(Clone, Debug, Default)]
pub struct DialogModel {
    values: BTreeMap<u16, DialogValue>,
    baseline: BTreeMap<u16, DialogValue>,
    order: Vec<u16>,
    capture: Option<u16>,
}

impl DialogModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares a control id with its initial (and currently committed) value.
    pub fn define(&mut self, id: u16, value: DialogValue) {
        if !self.values.contains_key(&id) {
            self.order.push(id);
        }
        self.values.insert(id, value.clone());
        self.baseline.insert(id, value);
    }

    pub fn define_bool(&mut self, id: u16, value: bool) {
        self.define(id, DialogValue::Bool(value));
    }

    pub fn define_int(&mut self, id: u16, value: i64) {
        self.define(id, DialogValue::Int(value));
    }

    pub fn define_text(&mut self, id: u16, value: impl Into<String>) {
        self.define(id, DialogValue::Text(value.into()));
    }

    pub fn define_index(&mut self, id: u16, value: usize) {
        self.define(id, DialogValue::Index(value));
    }

    pub fn ids(&self) -> &[u16] {
        &self.order
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, id: u16) -> Option<&DialogValue> {
        self.values.get(&id)
    }

    pub fn bool_at(&self, id: u16, default: bool) -> bool {
        self.values.get(&id).map_or(default, DialogValue::as_bool)
    }

    pub fn int_at(&self, id: u16, default: i64) -> i64 {
        self.values.get(&id).map_or(default, DialogValue::as_int)
    }

    pub fn text_at(&self, id: u16) -> &str {
        self.values.get(&id).map_or("", DialogValue::as_text)
    }

    pub fn index_at(&self, id: u16, default: usize) -> usize {
        self.values.get(&id).map_or(default, DialogValue::as_index)
    }

    /// Sets a value, returning `true` when it actually changed.
    pub fn set(&mut self, id: u16, value: DialogValue) -> bool {
        if self.values.get(&id) == Some(&value) {
            return false;
        }
        if !self.values.contains_key(&id) {
            self.order.push(id);
            self.baseline.insert(id, value.clone());
        }
        self.values.insert(id, value);
        true
    }

    pub fn set_bool(&mut self, id: u16, value: bool) -> bool {
        self.set(id, DialogValue::Bool(value))
    }

    pub fn set_int(&mut self, id: u16, value: i64) -> bool {
        self.set(id, DialogValue::Int(value))
    }

    pub fn set_text(&mut self, id: u16, value: impl Into<String>) -> bool {
        self.set(id, DialogValue::Text(value.into()))
    }

    pub fn set_index(&mut self, id: u16, value: usize) -> bool {
        self.set(id, DialogValue::Index(value))
    }

    /// Control ids whose current value differs from the committed baseline.
    pub fn dirty_controls(&self) -> Vec<u16> {
        let mut dirty: Vec<u16> = self
            .order
            .iter()
            .copied()
            .filter(|id| self.values.get(id) != self.baseline.get(id))
            .collect();
        dirty.sort_unstable();
        dirty
    }

    pub fn is_dirty(&self) -> bool {
        self.values != self.baseline
    }

    /// `Apply`: commits the currently edited values as the new baseline.
    pub fn mark_applied(&mut self) {
        self.baseline = self.values.clone();
    }

    /// `Cancel`: discards every value edited after the last `Apply`.
    pub fn rollback(&mut self) {
        self.values = self.baseline.clone();
        self.capture = None;
    }

    /// Replaces all values (used by live-preview restore paths) and drops the
    /// dirty state relative to the *given* snapshot.
    pub fn restore(&mut self, values: &BTreeMap<u16, DialogValue>) {
        for (id, value) in values {
            self.values.insert(*id, value.clone());
        }
        self.capture = None;
    }

    pub fn snapshot(&self) -> BTreeMap<u16, DialogValue> {
        self.values.clone()
    }

    /// The committed (last applied) snapshot.
    pub fn baseline(&self) -> &BTreeMap<u16, DialogValue> {
        &self.baseline
    }

    /// True when every value still equals the committed baseline.
    pub fn is_clean(&self) -> bool {
        !self.is_dirty()
    }

    /// Starts interactive key capture on a `KeyCaptureButton` control.
    pub fn begin_capture(&mut self, id: u16) {
        self.capture = Some(id);
    }

    pub fn capturing(&self) -> Option<u16> {
        self.capture
    }

    pub fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// Ends capture, storing the captured key text.
    pub fn finish_capture(&mut self, text: impl Into<String>) -> bool {
        let Some(id) = self.capture.take() else {
            return false;
        };
        self.set_text(id, text)
    }

    /// Cancels capture without changing the binding.
    pub fn cancel_capture(&mut self) {
        self.capture = None;
    }
}

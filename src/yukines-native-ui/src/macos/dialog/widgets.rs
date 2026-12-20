use super::{keys::Capture, mtm, ns, rect, scroll, table::Table, Action, Events};
use crate::{dialog_ids, DialogControlKind as Kind, DialogControlSpec, DialogValue as Value};
use objc2::{define_class, msg_send, rc::Retained, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSRect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) struct Swatches {
    events: Rc<Events>,
    id: u16,
    selected: Cell<usize>,
    colors: Cell<[u32; 64]>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESGrid"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Swatches]
    pub(super) struct Grid;
    impl Grid {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let size = self.bounds().size;
            let (w, h) = (size.width / 16., size.height / 4.);
            for (i, rgb) in self.ivars().colors.get().into_iter().enumerate() {
                let chan = |shift: u32| f64::from((rgb >> shift) & 255) / 255.;
                let (x, y) = ((i % 16) as f64 * w, (i / 16) as f64 * h);
                NSColor::colorWithSRGBRed_green_blue_alpha(chan(16), chan(8), chan(0), 1.)
                    .setFill();
                NSBezierPath::fillRect(rect(x, y, w, h));
                if i == self.ivars().selected.get() {
                    NSColor::blackColor().setStroke();
                    NSBezierPath::strokeRect(rect(x + 0.5, y + 0.5, w - 1., h - 1.));
                    NSColor::whiteColor().setStroke();
                    NSBezierPath::strokeRect(rect(x + 1.5, y + 1.5, w - 3., h - 3.));
                }
            }
        }
        #[unsafe(method(mouseDown:))]
        fn down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let size = self.bounds().size;
            let index = ((point.x * 16. / size.width) as usize).min(15)
                + 16 * ((point.y * 4. / size.height) as usize).min(3);
            self.select(index);
            self.ivars()
                .events
                .value(self.ivars().id, Value::Index(index));
        }
    }
);
impl Grid {
    fn select(&self, index: usize) {
        self.ivars().selected.set(index.min(63));
        self.setNeedsDisplay(true);
    }
    pub fn set_colors(&self, colors: [u32; 64]) {
        self.ivars().colors.set(colors);
        self.setNeedsDisplay(true);
    }
}

#[derive(Clone)]
pub(super) struct Readout {
    field: Retained<NSTextField>,
    suffix: String,
}
impl Readout {
    fn set(&self, value: i64) {
        self.field
            .setStringValue(&ns(&format!("{value}{}", self.suffix)));
    }
}

pub(super) enum Widget {
    Label(Retained<NSTextField>),
    Button(Retained<NSButton>),
    Check(Retained<NSButton>),
    Combo(Retained<NSPopUpButton>),
    Edit(Retained<NSTextField>, Option<Retained<NSStepper>>),
    Slider(Retained<NSSlider>, Option<Readout>),
    Grid(Retained<Grid>),
    Capture(Rc<Capture>),
    Table(Table),
    Multiline(Retained<NSTextView>),
    Preview(Retained<NSImageView>),
}

fn style(control: &NSControl) {
    control.setControlSize(NSControlSize::Small);
    control.setFont(Some(&NSFont::systemFontOfSize(12.)));
}

fn button(text: &str) -> Retained<NSButton> {
    let btn = NSButton::new(mtm());
    style(&btn);
    btn.setTitle(&ns(&text.replace("&&", "&")));
    btn.setBezelStyle(NSBezelStyle::Push);
    btn
}

fn label(text: &str) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&ns(text), mtm());
    style(&field);
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    field.setToolTip(Some(&ns(text)));
    field
}

impl Widget {
    pub fn build(
        parent: &NSView,
        mut bounds: NSRect,
        spec: &DialogControlSpec,
        events: &Rc<Events>,
        actions: &mut Vec<Retained<Action>>,
    ) -> Self {
        let id = spec.id;
        let target = events.clone();
        let widget = match &spec.kind {
            Kind::Label | Kind::Hint => {
                let field = label(&spec.text);
                if matches!(spec.kind, Kind::Hint) {
                    field.setTextColor(Some(&NSColor::secondaryLabelColor()));
                }
                let height = field.fittingSize().height.min(bounds.size.height);
                bounds.origin.y += ((bounds.size.height - height) / 2.).floor();
                bounds.size.height = height;
                Self::Label(field)
            }
            Kind::Button { is_default } => {
                let btn = button(&spec.text);
                if *is_default {
                    btn.setKeyEquivalent(&ns("\r"));
                }
                if id == dialog_ids::CANCEL {
                    btn.setKeyEquivalent(&ns("\u{1b}"));
                }
                let action = Action::new(move |_| target.clicked(id));
                action.bind(&btn);
                actions.push(action);
                Self::Button(btn)
            }
            Kind::CheckBox { checked } => {
                let btn = button(&spec.text);
                btn.setButtonType(NSButtonType::Switch);
                btn.setState((*checked).into());
                let action = Action::new(move |sender| {
                    if let Some(check) = sender.downcast_ref::<NSButton>() {
                        target.value(id, Value::Bool(check.state() != 0));
                    }
                });
                action.bind(&btn);
                actions.push(action);
                Self::Check(btn)
            }
            Kind::ComboBox { items, selected } => {
                let combo = NSPopUpButton::new(mtm());
                style(&combo);
                // NSPopUpButton deduplicates equal titles. Preserve indices for devices
                // with identical display names by adding individual menu items.
                let menu = NSMenu::new(mtm());
                menu.setAutoenablesItems(false);
                for title in items {
                    let item = NSMenuItem::new(mtm());
                    item.setTitle(&ns(title));
                    menu.addItem(&item);
                }
                combo.setMenu(Some(&menu));
                if *selected < items.len() {
                    combo.selectItemAtIndex(*selected as _);
                }
                let action = Action::new(move |sender| {
                    if let Some(combo) = sender.downcast_ref::<NSPopUpButton>() {
                        if let Ok(index) = usize::try_from(combo.indexOfSelectedItem()) {
                            target.value(id, Value::Index(index));
                        }
                    }
                });
                action.bind(&combo);
                actions.push(action);
                Self::Combo(combo)
            }
            Kind::Edit { .. } | Kind::Spin { .. } | Kind::FloatSpin { .. } => {
                let (initial, range) = match &spec.kind {
                    Kind::Spin { value, min, max } => (value.to_string(), Some((*min, *max))),
                    Kind::FloatSpin { text } | Kind::Edit { text } => (text.clone(), None),
                    _ => unreachable!(),
                };
                let field = NSTextField::textFieldWithString(&ns(&initial), mtm());
                style(&field);
                let float = matches!(&spec.kind, Kind::FloatSpin { .. });
                let stepper = if range.is_some() || float {
                    let step = NSStepper::new(mtm());
                    style(&step);
                    step.setValueWraps(false);
                    let (min, max) = range.unwrap_or((-10000, 10000));
                    step.setMinValue(min as _);
                    step.setMaxValue(max as _);
                    step.setIncrement(1.);
                    step.setIntegerValue(if float {
                        0
                    } else {
                        initial.parse().unwrap_or(0)
                    });
                    let w = step.fittingSize().width.ceil().max(14.);
                    bounds.size.width -= w + 2.;
                    step.setFrame(rect(
                        bounds.origin.x + bounds.size.width + 2.,
                        bounds.origin.y,
                        w,
                        bounds.size.height,
                    ));
                    parent.addSubview(&step);
                    let edit = field.clone();
                    let target = events.clone();
                    let action = Action::new(move |sender| {
                        if let Some(step) = sender.downcast_ref::<NSStepper>() {
                            let v = step.integerValue();
                            if float {
                                step.setIntegerValue(0);
                            } else {
                                edit.setIntegerValue(v);
                            }
                            target.value(id, Value::Int(v as i64));
                        }
                    });
                    action.bind(&step);
                    actions.push(action);
                    Some(step)
                } else {
                    None
                };
                let edit = field.clone();
                let aux = stepper.clone();
                let change = Action::new(move |_| {
                    let text = edit.stringValue().to_string();
                    if let Some((min, max)) = range {
                        if let Ok(v) = text.trim().parse::<i64>() {
                            let v = v.clamp(min, max);
                            if let Some(step) = &aux {
                                step.setIntegerValue(v as _);
                            }
                            target.value(id, Value::Int(v));
                        }
                    } else {
                        target.value(id, Value::Text(text));
                    }
                });
                change.observe(&field, unsafe { NSControlTextDidChangeNotification });
                actions.push(change);
                if let Some(step) = &stepper {
                    let target = events.clone();
                    let edit = field.clone();
                    let step = step.clone();
                    let end = Action::new(move |_| {
                        if float {
                            target.value(id, Value::Int(0));
                        } else {
                            edit.setIntegerValue(step.integerValue());
                        }
                    });
                    end.observe(&field, unsafe { NSControlTextDidEndEditingNotification });
                    actions.push(end);
                }
                Self::Edit(field, stepper)
            }
            Kind::TrackBar {
                value,
                min,
                max,
                show_readout,
            } => {
                let slider = NSSlider::new(mtm());
                style(&slider);
                slider.setMinValue(*min as f64);
                slider.setMaxValue(*max as f64);
                slider.setIntegerValue(*value as _);
                slider.setContinuous(true);
                let readout = show_readout.then(|| {
                    let field = label(&format!(
                        "{}{}",
                        if min.to_string().len() > max.to_string().len() {
                            min
                        } else {
                            max
                        },
                        spec.text
                    ));
                    let w = (field.fittingSize().width.ceil() + 4.).min(bounds.size.width * 0.45);
                    let h = field.fittingSize().height.min(bounds.size.height);
                    bounds.size.width -= w + 3.;
                    field.setFrame(rect(
                        bounds.origin.x + bounds.size.width + 3.,
                        bounds.origin.y + (bounds.size.height - h) / 2.,
                        w,
                        h,
                    ));
                    field.setAlignment(NSTextAlignment::Right);
                    parent.addSubview(&field);
                    let readout = Readout {
                        field,
                        suffix: spec.text.clone(),
                    };
                    readout.set(*value);
                    readout
                });
                let caption = readout.clone();
                let action = Action::new(move |sender| {
                    if let Some(slider) = sender.downcast_ref::<NSSlider>() {
                        let n = slider.doubleValue().round() as i64;
                        if let Some(readout) = &caption {
                            readout.set(n);
                        }
                        target.value(id, Value::Int(n));
                    }
                });
                action.bind(&slider);
                actions.push(action);
                Self::Slider(slider, readout)
            }
            Kind::ListView {
                items, selected, ..
            }
            | Kind::Table {
                items, selected, ..
            } => {
                let columns = if let Kind::Table { columns, .. } = &spec.kind {
                    columns.as_slice()
                } else {
                    &[]
                };
                let region = scroll(bounds, true);
                region.setHasHorizontalScroller(!columns.is_empty());
                let table = Table::new(
                    region.contentView().bounds(),
                    id,
                    events,
                    columns,
                    items,
                    *selected,
                );
                region.setDocumentView(Some(&table.view));
                parent.addSubview(&region);
                return Self::Table(table);
            }
            Kind::MultiLineEdit { text, readonly } => {
                let region = scroll(bounds, true);
                let view = NSTextView::initWithFrame(
                    NSTextView::alloc(mtm()),
                    region.contentView().bounds(),
                );
                view.setRichText(false);
                view.setEditable(!readonly);
                view.setSelectable(true);
                view.setVerticallyResizable(true);
                view.setHorizontallyResizable(false);
                view.setAutomaticDashSubstitutionEnabled(false);
                view.setAutomaticQuoteSubstitutionEnabled(false);
                view.setAutomaticTextReplacementEnabled(false);
                view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
                view.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(
                    12.,
                    unsafe { NSFontWeightRegular },
                )));
                view.setString(&ns(text));
                if !readonly {
                    let input = view.clone();
                    let change = Action::new(move |_| {
                        target.value(id, Value::Text(input.string().to_string()))
                    });
                    change.observe(&view, unsafe { NSTextDidChangeNotification });
                    actions.push(change);
                }
                region.setDocumentView(Some(&view));
                parent.addSubview(&region);
                return Self::Multiline(view);
            }
            Kind::ColorGrid64 { selected, colors } => {
                let this = Grid::alloc(mtm()).set_ivars(Swatches {
                    events: target,
                    id,
                    selected: Cell::new(*selected),
                    colors: Cell::new(**colors),
                });
                Self::Grid(unsafe { msg_send![super(this),initWithFrame:bounds] })
            }
            Kind::KeyCapture { value, shortcut } => {
                let capture = Rc::new(Capture {
                    id,
                    shortcut: *shortcut,
                    value: RefCell::new(value.clone()),
                    button: button(""),
                });
                capture.display(false);
                let c = capture.clone();
                let action = Action::new(move |_| {
                    target.stop_capture();
                    target.capture.replace(Some(c.clone()));
                    c.display(true);
                    if let Some(w) = c.button.window() {
                        w.makeFirstResponder(Some(&c.button));
                    }
                });
                action.bind(&capture.button);
                actions.push(action);
                Self::Capture(capture)
            }
            Kind::FramePreview => {
                let view = NSImageView::new(mtm());
                view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                Self::Preview(view)
            }
        };
        widget.view().setFrame(bounds);
        parent.addSubview(widget.view());
        widget
    }

    pub fn view(&self) -> &NSView {
        match self {
            Self::Check(v) | Self::Button(v) => v,
            Self::Label(v) | Self::Edit(v, _) => v,
            Self::Combo(v) => v,
            Self::Slider(v, _) => v,
            Self::Capture(v) => &v.button,
            Self::Multiline(v) => v,
            Self::Table(v) => &v.view,
            Self::Preview(v) => v,
            Self::Grid(v) => v,
        }
    }

    pub fn enable(&self, enabled: bool) {
        if let Some(control) = self.view().downcast_ref::<NSControl>() {
            control.setEnabled(enabled);
        }
        if let Self::Edit(_, Some(step)) = self {
            step.setEnabled(enabled);
        }
    }

    pub fn text(&self, text: &str) {
        match self {
            Self::Button(b) | Self::Check(b) => b.setTitle(&ns(&text.replace("&&", "&"))),
            Self::Edit(field, _) | Self::Label(field) => {
                if field.stringValue().to_string() != text {
                    field.setStringValue(&ns(text));
                }
            }
            Self::Multiline(view) => view.setString(&ns(text)),
            _ => {}
        }
    }

    pub fn write(&self, value: &Value) {
        match self {
            Self::Check(b) => b.setState(value.as_bool().into()),
            Self::Combo(c) => {
                if value.as_index() < c.numberOfItems() as usize {
                    c.selectItemAtIndex(value.as_index() as _);
                }
            }
            Self::Slider(s, readout) => {
                s.setIntegerValue(value.as_int() as _);
                if let Some(r) = readout {
                    r.set(value.as_int());
                }
            }
            Self::Grid(g) => g.select(value.as_index()),
            Self::Table(t) => t.select(value.as_index()),
            Self::Capture(c) => {
                c.value.replace(value.clone());
                c.display(false);
            }
            Self::Edit(_, step) => {
                if let Value::Text(text) = value {
                    self.text(text);
                } else {
                    self.text(&value.as_int().to_string());
                    if let Some(step) = step {
                        step.setIntegerValue(value.as_int() as _);
                    }
                }
            }
            Self::Multiline(_) => self.text(value.as_text()),
            _ => {}
        }
    }

    pub fn click(&self) -> bool {
        let Some(control) = self.view().downcast_ref::<NSButton>() else {
            return false;
        };
        if !control.isEnabled() {
            return false;
        }
        unsafe {
            control.performClick(None);
        }
        true
    }

    pub fn type_text(&self, text: &str) -> bool {
        let Self::Edit(field, _) = self else {
            return false;
        };
        field.setStringValue(&ns(text));
        unsafe {
            NSNotificationCenter::defaultCenter()
                .postNotificationName_object(NSControlTextDidChangeNotification, Some(field));
        }
        true
    }

    pub fn step(&self, delta: i32) -> bool {
        let Self::Edit(_, Some(step)) = self else {
            return false;
        };
        step.setIntegerValue(delta as isize);
        unsafe { step.sendAction_to(step.action(), step.target().as_deref()) }
    }
}

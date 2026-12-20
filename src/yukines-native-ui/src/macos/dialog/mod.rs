//! Nonblocking native dialogs in SDL's event loop. Controls send model events
//! to the desktop and never call back into an already borrowed Desktop.
mod keys;
mod table;
mod widgets;

use super::{app, controls::Action, detach, id, mtm, ns, rect, window};
pub use crate::dialog_layout::DialogOptions;
use crate::dialog_layout::{arrange_page, convert_layout, dialog_client_size, SCROLLBAR_DIP};
use crate::layout::scale_dip;
use crate::{
    dialog_ids, pause_bits, DialogControlSpec, DialogModel, DialogSpec, DialogValue,
    PauseWakeHandle, RectI32, UiEvent,
};
use keys::Capture;
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, sel, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::mpsc::Sender,
};
use widgets::Widget;

thread_local! {
    static MODALS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn modal_active() -> bool {
    MODALS.with_borrow(|stack| !stack.is_empty())
}

/// Ignore input directed at a disabled parent, without making the parent
/// click-through to other applications or altering SDL's skin alpha mask.
struct ModalBlocker {
    monitor: Retained<objc2::runtime::AnyObject>,
    owner: Retained<NSWindow>,
    dialog: isize,
}

impl ModalBlocker {
    fn new(dialog: isize, owner: &NSWindow, extra: &[isize]) -> Result<Self, String> {
        use std::ptr::{null_mut, NonNull};
        let disabled: Vec<_> = std::iter::once(id(owner))
            .chain(extra.iter().copied())
            .collect();
        let filter = block2::RcBlock::new(move |event: NonNull<NSEvent>| {
            // AppKit owns the event for the duration of the local callback.
            let e = unsafe { event.as_ref() };
            if e.window(mtm()).is_some_and(|w| disabled.contains(&id(&*w))) {
                if matches!(
                    e.r#type(),
                    NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::KeyDown
                ) {
                    if let Some(top) = MODALS
                        .with_borrow(|stack| stack.last().copied())
                        .and_then(window)
                        .filter(|w| w.isVisible())
                    {
                        top.makeKeyAndOrderFront(None);
                    }
                }
                null_mut()
            } else {
                event.as_ptr()
            }
        });
        let mask = NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::RightMouseDown
            | NSEventMask::RightMouseUp
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp
            | NSEventMask::ScrollWheel
            | NSEventMask::KeyDown;
        // The block returns the same event or nil. Only this application's
        // events are observed, only while this dialog is on the modal stack.
        let monitor =
            unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &filter) }
                .ok_or("Could not disable dialog owner")?;
        MODALS.with_borrow_mut(|stack| stack.push(dialog));
        Ok(Self {
            monitor,
            owner: objc2::Message::retain(owner),
            dialog,
        })
    }
}

impl Drop for ModalBlocker {
    fn drop(&mut self) {
        // This token came from addLocalMonitor above, and is removed once.
        unsafe {
            NSEvent::removeMonitor(&self.monitor);
        }
        MODALS.with_borrow_mut(|stack| stack.retain(|&handle| handle != self.dialog));
        if self.owner.isVisible() {
            self.owner.makeKeyAndOrderFront(None);
        }
    }
}

struct Events {
    dialog: u32,
    tx: Sender<UiEvent>,
    writing: Cell<bool>,
    capture: RefCell<Option<Rc<Capture>>>,
}

impl Events {
    fn value(&self, control_id: u16, value: DialogValue) {
        if !self.writing.get() {
            let _ = self.tx.send(UiEvent::DialogValueChanged {
                dialog_id: self.dialog,
                control_id,
                value,
            });
        }
    }
    fn clicked(&self, control_id: u16) {
        let dialog_id = self.dialog;
        let event = match control_id {
            dialog_ids::OK | dialog_ids::CANCEL => UiEvent::DialogClosed {
                dialog_id,
                accepted: control_id == dialog_ids::OK,
            },
            _ => UiEvent::DialogButtonClicked {
                dialog_id,
                control_id,
            },
        };
        let _ = self.tx.send(event);
    }
    fn stop_capture(&self) {
        if let Some(c) = self.capture.take() {
            c.display(false);
        }
    }
}

define_class!(
    #[unsafe(super = NSWindow)]
    #[name = "YukiNESDialogWindow"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<Events>]
    struct DialogWindow;
    unsafe impl NSObjectProtocol for DialogWindow {}
    unsafe impl NSWindowDelegate for DialogWindow {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _sender: &NSWindow) -> bool {
            self.ivars().clicked(dialog_ids::CANCEL);
            // Business logic decides when nested windows may be destroyed.
            false
        }
    }

    impl DialogWindow {
        #[unsafe(method(sendEvent:))]
        fn dispatch(&self, event: &NSEvent) {
            let events = self.ivars();
            if event.r#type() == NSEventType::LeftMouseDown {
                events.stop_capture();
            }
            if matches!(
                event.r#type(),
                NSEventType::KeyDown | NSEventType::FlagsChanged
            ) {
                let capture = events.capture.borrow().clone();
                if let Some(capture) = capture {
                    capture.key(event, events, self);
                    return;
                }
            }
            if event.r#type() == NSEventType::KeyDown {
                let cmd = event
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Command);
                if event.keyCode() == 53 || (cmd && event.keyCode() == 13) {
                    events.clicked(dialog_ids::CANCEL);
                    return;
                }
                // SDL creates the system application menu without an Edit menu.
                // Forward standard editing commands to the active field editor.
                if cmd {
                    let action = match event.keyCode() {
                        0 => Some(sel!(selectAll:)),
                        6 if event.modifierFlags().contains(NSEventModifierFlags::Shift) => {
                            Some(sel!(redo:))
                        }
                        6 => Some(sel!(undo:)),
                        7 => Some(sel!(cut:)),
                        8 => Some(sel!(copy:)),
                        9 => Some(sel!(paste:)),
                        _ => None,
                    };
                    if let Some(action) = action {
                        if unsafe { app().sendAction_to_from(action, None, None) } {
                            return;
                        }
                    }
                }
            }
            unsafe {
                let _: () = msg_send![super(self),sendEvent:event];
            }
            if event.r#type() == NSEventType::KeyDown && event.keyCode() == 48 {
                if let Some(view) = self
                    .firstResponder()
                    .and_then(|r| r.downcast::<NSView>().ok())
                {
                    reveal(&view);
                }
            }
        }
    }
);

// A flipped document gives scroll views the same top-left layout space as
// the shared measure/arrange pass, including nested scrolling panes.
define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESDocument"]
    #[thread_kind = MainThreadOnly]
    struct Document;
    impl Document {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }
    }
);

fn reveal(view: &NSView) {
    view.scrollRectToVisible(view.bounds());
    let mut current = view.enclosingScrollView();
    while let Some(scroll) = current {
        scroll.scrollRectToVisible(scroll.bounds());
        // The dialog retains the entire view hierarchy during focus traversal.
        current = unsafe { scroll.superview() }.and_then(|v| v.enclosingScrollView());
    }
}

fn frame(r: RectI32) -> NSRect {
    rect(r.x.into(), r.y.into(), r.w.into(), r.h.into())
}

fn scroll(frame: NSRect, border: bool) -> Retained<NSScrollView> {
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm()), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setDrawsBackground(border);
    if border {
        scroll.setBorderType(NSBorderType::BezelBorder);
    }
    scroll
}

fn document(scroll: &NSScrollView, width: f64, height: f64) -> Retained<Document> {
    let bounds = rect(0., 0., width, height);
    let view: Retained<Document> =
        unsafe { msg_send![Document::alloc(mtm()),initWithFrame:bounds] };
    scroll.setDocumentView(Some(&view));
    view
}

struct Entry {
    tab: usize,
    widget: Widget,
}

struct Builder {
    events: Rc<Events>,
    entries: HashMap<u16, Vec<Entry>>,
    actions: Vec<Retained<Action>>,
    dpi: u32,
}

impl Builder {
    fn add(&mut self, parent: &NSView, tab: usize, spec: &DialogControlSpec, r: NSRect) {
        let widget = Widget::build(parent, r, spec, &self.events, &mut self.actions);
        self.entries
            .entry(spec.id)
            .or_default()
            .push(Entry { tab, widget });
    }

    fn page(
        &mut self,
        tab: usize,
        layout: &crate::DialogLayoutSpec,
        size: NSSize,
    ) -> Retained<NSScrollView> {
        let page = scroll(NSRect::new(NSPoint::ZERO, size), false);
        page.setHasHorizontalScroller(true);
        // A full-tab scrolling list can use the entire available page. Nested
        // panes still need their own scroll view to keep headers stationary.
        let layout = match layout {
            crate::DialogLayoutSpec::Scrollable { child, .. } => child,
            other => other,
        };
        let mut meta = HashMap::new();
        let node = convert_layout(layout, self.dpi, &mut meta);
        let pad = scale_dip(8, self.dpi);
        let gutter = scale_dip(SCROLLBAR_DIP, self.dpi);
        let width = (size.width as i32 - pad * 2 - gutter).max(120);
        let layout = arrange_page(node, &meta, self.dpi, pad, width, size.height as _);
        let body = document(
            &page,
            (layout.content_size.w + pad * 2) as _,
            (layout.content_size.h + 2 * pad) as _,
        );
        let mut regions = Vec::new();
        for region in &layout.scroll_regions {
            let pane = scroll(frame(region.viewport), false);
            body.addSubview(&pane);
            let inner = document(
                &pane,
                (region.viewport.w - gutter).max(1) as _,
                region.content_h.max(region.viewport.h) as _,
            );
            regions.push((region, inner));
        }
        for placed in layout.placed {
            let Some(spec) = meta.get(&placed.id) else {
                continue;
            };
            let mut r = placed.rect;
            let parent: &NSView = if let Some((region, view)) =
                regions.iter().find(|(region, _)| {
                    let bounds = region.viewport;
                    r.x >= bounds.x
                        && r.right() <= bounds.right()
                        && r.y >= bounds.y
                        && r.bottom() <= bounds.y + region.content_h
                }) {
                r.x -= region.viewport.x;
                r.y -= region.viewport.y;
                view
            } else {
                &body
            };
            if placed.is_group {
                let group = NSBox::initWithFrame(NSBox::alloc(mtm()), frame(r));
                group.setTitle(&ns(&spec.text.replace("&&", "&")));
                group.setTitleFont(&NSFont::boldSystemFontOfSize(12.));
                parent.addSubview_positioned_relativeTo(&group, NSWindowOrderingMode::Below, None);
            } else {
                self.add(parent, tab, spec, frame(r));
            }
        }
        page
    }
}

pub struct PseudoModalDialog {
    pub dialog_id: u32,
    window: Retained<DialogWindow>,
    tabs: Retained<NSTabView>,
    pages: Vec<Retained<NSScrollView>>,
    controls: HashMap<u16, Vec<Entry>>,
    actions: Vec<Retained<Action>>,
    blocker: Option<ModalBlocker>,
    pause: Option<PauseWakeHandle>,
    options: DialogOptions,
}

impl PseudoModalDialog {
    pub(crate) fn open_with_options(
        dialog_id: u32,
        primary: isize,
        extra: &[isize],
        spec: &DialogSpec,
        pause: Option<PauseWakeHandle>,
        options: DialogOptions,
        tx: Sender<UiEvent>,
    ) -> Result<Self, String> {
        if spec.tabs.is_empty() {
            return Err("Dialog has no pages".into());
        }
        let owner = window(primary).ok_or("Dialog owner closed")?;
        let screen = owner
            .screen()
            .or_else(|| NSScreen::mainScreen(mtm()))
            .ok_or("No active display")?;
        let work = screen.visibleFrame();
        let dpi = options.forced_dpi.unwrap_or(96);
        let (w, h) = dialog_client_size(spec, dpi);
        let mut mask = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
        if options.modeless {
            mask |= NSWindowStyleMask::Miniaturizable;
        }
        let chrome = NSWindow::frameRectForContentRect_styleMask(NSRect::ZERO, mask, mtm()).size;
        let width = (w as f64).min(work.size.width - chrome.width);
        let height = (h as f64).min(work.size.height - chrome.height);
        let bounds = rect(
            work.origin.x + (work.size.width - width) / 2.,
            work.origin.y + (work.size.height - height - chrome.height) / 2.,
            width,
            height,
        );
        let events = Rc::new(Events {
            dialog: dialog_id,
            tx,
            writing: Cell::new(true),
            capture: RefCell::default(),
        });
        let this = DialogWindow::alloc(mtm()).set_ivars(events.clone());
        let win: Retained<DialogWindow> = unsafe {
            msg_send![
                super(this),
                initWithContentRect: bounds,
                styleMask: mask,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        unsafe {
            win.setReleasedWhenClosed(false);
        }
        win.setDelegate(Some(ProtocolObject::from_ref(&*win)));
        win.setTitle(&ns(&spec.title));
        win.setAutorecalculatesKeyViewLoop(true);
        win.setLevel(owner.level());
        let root = win.contentView().ok_or("Missing dialog content view")?;
        let mut builder = Builder {
            events: events.clone(),
            entries: HashMap::new(),
            actions: Vec::new(),
            dpi,
        };
        let margin = scale_dip(10, dpi) as f64;
        let footer = scale_dip(34, dpi) as f64;
        let tabs = NSTabView::initWithFrame(
            NSTabView::alloc(mtm()),
            rect(
                margin,
                margin + footer,
                width - 2. * margin,
                height - 2. * margin - footer,
            ),
        );
        if spec.tabs.len() == 1 && spec.tabs[0].title.is_empty() {
            tabs.setTabViewType(NSTabViewType::NoTabsNoBorder);
        }
        tabs.setFont(&NSFont::systemFontOfSize(12.));
        root.addSubview(&tabs);
        let mut pages = Vec::new();
        for (index, tab) in spec.tabs.iter().enumerate() {
            let item = NSTabViewItem::new();
            item.setLabel(&ns(&tab.title));
            let page = builder.page(index, &tab.layout, tabs.contentRect().size);
            item.setView(Some(&page));
            tabs.addTabViewItem(&item);
            pages.push(page);
        }
        let mut x = width - margin;
        let total: f64 = spec
            .footer_buttons
            .iter()
            .map(|b| scale_dip(b.pref_w_dip, dpi).max(68) as f64 + 8.)
            .sum();
        let fraction = ((width - 2. * margin) / total.max(1.)).min(1.);
        for button in spec.footer_buttons.iter().rev() {
            let bw = scale_dip(button.pref_w_dip, dpi).max(68) as f64 * fraction;
            x -= bw;
            builder.add(
                &root,
                usize::MAX,
                button,
                rect(
                    x,
                    margin,
                    bw,
                    scale_dip(button.pref_h_dip, dpi).max(24) as _,
                ),
            );
            x -= 8. * fraction;
        }
        events.writing.set(false);
        let blocker = if options.modeless {
            None
        } else {
            let blocker = ModalBlocker::new(id(&*win), &owner, extra)?;
            if let Some(p) = &pause {
                p.set_bits(pause_bits::MODAL);
            }
            Some(blocker)
        };
        win.recalculateKeyViewLoop();
        if !options.hidden {
            unsafe {
                owner.addChildWindow_ordered(&win, NSWindowOrderingMode::Above);
            }
            win.makeKeyAndOrderFront(None);
        }
        Ok(Self {
            dialog_id,
            window: win,
            tabs,
            pages,
            controls: builder.entries,
            actions: builder.actions,
            blocker,
            pause,
            options,
        })
    }

    pub(crate) fn hwnd(&self) -> isize {
        id(&*self.window)
    }
    pub fn is_modeless(&self) -> bool {
        self.options.modeless
    }
    pub fn tab_count(&self) -> usize {
        self.pages.len()
    }
    pub fn current_tab(&self) -> usize {
        self.tabs
            .selectedTabViewItem()
            .map_or(0, |tab| self.tabs.indexOfTabViewItem(&tab) as usize)
    }
    pub fn select_tab(&self, index: usize) {
        if index < self.pages.len() {
            self.tabs.selectTabViewItemAtIndex(index as isize);
        }
    }
    pub fn page_has_scrollbar(&self, index: usize) -> bool {
        self.pages.get(index).is_some_and(|page| {
            page.documentView()
                .is_some_and(|doc| doc.frame().size.height > page.contentSize().height)
        })
    }
    fn entry(&self, id: u16) -> Option<&Entry> {
        let entries = self.controls.get(&id)?;
        if entries.len() > 1 {
            let active = self.current_tab();
            if let Some(entry) = entries.iter().find(|e| e.tab == active) {
                return Some(entry);
            }
        }
        entries.first()
    }
    fn get(&self, id: u16) -> Option<&Widget> {
        self.entry(id).map(|e| &e.widget)
    }
    pub fn focus_control(&self, id: u16) -> bool {
        let Some(entry) = self.entry(id) else {
            return false;
        };
        self.select_tab(entry.tab);
        let view = entry.widget.view();
        reveal(view);
        self.window.makeFirstResponder(Some(view))
    }
    pub fn control_visible(&self, id: u16) -> bool {
        self.get(id).is_some_and(|w| {
            let view = w.view();
            let visible = view.visibleRect().size;
            visible.width > 0. && visible.height >= view.bounds().size.height - 1.
        })
    }
    pub fn set_control_enabled(&self, id: u16, enabled: bool) {
        if let Some(w) = self.get(id) {
            w.enable(enabled);
        }
    }
    pub fn set_apply_enabled(&self, enabled: bool) {
        self.set_control_enabled(dialog_ids::APPLY, enabled);
    }
    pub fn active_gamepad_capture(&self) -> Option<u16> {
        self.window
            .ivars()
            .capture
            .borrow()
            .as_ref()
            .filter(|c| c.gamepad())
            .map(|c| c.id)
    }
    pub fn write_values(&self, model: &DialogModel) {
        let events = self.window.ivars();
        events.writing.set(true);
        for &id in model.ids() {
            if let (Some(entries), Some(v)) = (self.controls.get(&id), model.get(id)) {
                for e in entries {
                    e.widget.write(v);
                }
            }
        }
        events.stop_capture();
        events.writing.set(false);
    }
    pub fn set_list_items(&self, id: u16, items: &[String], selected: usize) {
        if let Some(Widget::Table(table)) = self.get(id) {
            self.window.ivars().writing.set(true);
            table.reload(items, selected);
            self.window.ivars().writing.set(false);
        }
    }
    pub fn set_control_text(&self, id: u16, text: &str) {
        if let Some(w) = self.get(id) {
            w.text(text);
        }
    }
    pub fn set_grid_colors(&self, id: u16, colors: [u32; 64]) {
        if let Some(Widget::Grid(grid)) = self.get(id) {
            grid.set_colors(colors);
        }
    }
    pub fn set_frame_preview(&self, id: u16, size: (u32, u32), rgba: &[u8]) {
        if let Some(Widget::Preview(view)) = self.get(id) {
            if let Ok(image) = super::text_layer::image(size.0, size.1, rgba) {
                view.setImage(Some(&image));
            }
        }
    }
    pub fn click_control(&self, id: u16) -> bool {
        self.get(id).is_some_and(Widget::click)
    }
    pub fn enter_control_text(&self, id: u16, text: &str) -> bool {
        self.get(id).is_some_and(|w| w.type_text(text))
    }
    pub fn step_float_spin(&self, id: u16, delta: i32) -> bool {
        self.get(id).is_some_and(|w| w.step(delta))
    }
}

impl Drop for PseudoModalDialog {
    fn drop(&mut self) {
        for action in &self.actions {
            unsafe {
                NSNotificationCenter::defaultCenter().removeObserver(action);
            }
        }
        self.window.setDelegate(None);
        detach(&self.window);
        self.window.orderOut(None);
        self.window.close();
        if self.blocker.take().is_some() && self.options.clear_modal_on_drop {
            if let Some(p) = &self.pause {
                p.clear_bits(pause_bits::MODAL);
            }
        }
    }
}

impl PseudoModalDialog {
    /// Drive the native controls and their normal target/delegate callbacks.
    pub fn select_item(&self, id: u16, index: usize) -> bool {
        match self.get(id) {
            Some(Widget::Combo(combo)) if index < combo.numberOfItems() as usize => {
                combo.selectItemAtIndex(index as _);
                unsafe { combo.sendAction_to(combo.action(), combo.target().as_deref()) }
            }
            Some(Widget::Table(table)) if index < table.view.numberOfRows() as usize => {
                table.select(index);
                table.view.selectedRow() == index as isize
            }
            _ => false,
        }
    }

    pub fn move_trackbar(&self, id: u16, position: i64) -> bool {
        let Some(Widget::Slider(slider, _)) = self.get(id) else {
            return false;
        };
        slider.setIntegerValue(position as isize);
        unsafe { slider.sendAction_to(slider.action(), slider.target().as_deref()) }
    }

    /// The glass selection effect hides its label in an offscreen bitmap.
    /// Use AppKit's flat selection for the capture only. Restore the tracking
    /// mode before any further tab selection or control interaction.
    pub(crate) fn capture_png(&self) -> Result<Vec<u8>, String> {
        use objc2_foundation::{NSDate, NSRunLoop};
        if !self.options.hidden {
            return self.capture_content();
        }
        let Some(control) = self
            .tabs
            .subviews()
            .iter()
            .find_map(|v| v.downcast::<NSSegmentedControl>().ok())
        else {
            return self.capture_content();
        };
        let tracking = control.trackingMode();
        let selected = control.selectedSegment();
        control.setTrackingMode(NSSegmentSwitchTracking::SelectAny);
        // Pump the native animation callbacks, which SDL_Delay doesn't run.
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.24));
        app().updateWindows();
        objc2_quartz_core::CATransaction::flush();
        let png = self.capture_content();
        control.setTrackingMode(tracking);
        if control.selectedSegment() != selected {
            return Err("Tab selection changed during capture".into());
        }
        png
    }

    /// Render only the dialog content, without reading other applications' pixels.
    fn capture_content(&self) -> Result<Vec<u8>, String> {
        let root = self.window.contentView().ok_or("Missing content view")?;
        root.layoutSubtreeIfNeeded();
        root.display();
        let region = root.bounds();
        let bitmap = root
            .bitmapImageRepForCachingDisplayInRect(region)
            .ok_or("Cannot capture dialog")?;
        root.cacheDisplayInRect_toBitmapImageRep(region, &bitmap);
        // AppKit's cache excludes the window background and is transparent.
        let opaque = super::text_layer::bitmap(bitmap.pixelsWide() as _, bitmap.pixelsHigh() as _)?;
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&opaque)
            .ok_or("Cannot render window capture")?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        let bounds = rect(0., 0., bitmap.pixelsWide() as _, bitmap.pixelsHigh() as _);
        NSColor::windowBackgroundColor().setFill();
        NSBezierPath::fillRect(bounds);
        unsafe {
            bitmap.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
                bounds,
                NSRect::new(NSPoint::ZERO, bitmap.size()),
                NSCompositingOperation::SourceOver,
                1.,
                false,
                None,
            );
        }
        NSGraphicsContext::restoreGraphicsState_class();
        let data = unsafe {
            opaque.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &objc2_foundation::NSDictionary::new(),
            )
        };
        data.map(|d| d.to_vec())
            .ok_or_else(|| "Cannot encode dialog".into())
    }
}

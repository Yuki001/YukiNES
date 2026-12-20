//! Native AppKit menus. Submenus are refreshed from the desktop snapshot
//! in menuNeedsUpdate, before AppKit starts tracking their items.
use super::{app, id, mtm, ns, subclass};
use crate::host::Popup;
use crate::{pause_bits, MenuItemSpec, MenuSpec, PauseWakeHandle};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, sel, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Selection {
    popup: bool,
    selected: Cell<Option<u16>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "YukiNESTarget"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Selection]
    struct Target;
    unsafe impl NSObjectProtocol for Target {}
    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn update(&self, menu: &NSMenu) {
            subclass::refresh(menu);
        }
        #[unsafe(method(menuWillOpen:))]
        fn opened(&self, menu: &NSMenu) {
            subclass::tracking(menu, true);
        }
        #[unsafe(method(menuDidClose:))]
        fn closed(&self, menu: &NSMenu) {
            subclass::tracking(menu, false);
        }
    }
    impl Target {
        #[unsafe(method(yukiMenu:))]
        fn choose(&self, item: &NSMenuItem) {
            let cmd = item.tag() as u16;
            if self.ivars().popup {
                self.ivars().selected.set(Some(cmd));
            } else {
                subclass::command(cmd);
            }
        }
    }
);

impl Target {
    fn new(popup: bool) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(Selection {
            popup,
            ..Selection::default()
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Strip mnemonic markers while preserving literal ampersands and shortcut
/// hints. SDL's InputRouter owns user-configurable shortcuts, so AppKit must
/// not dispatch those a second time.
pub fn menu_title(text: &str) -> String {
    let mut title = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' if chars.peek() == Some(&'&') => {
                let mut tail = chars.clone();
                tail.next();
                if tail.next().is_some_and(|c| c.is_ascii_alphanumeric())
                    && tail.next() == Some(')')
                {
                    chars = tail;
                } else {
                    title.push(c);
                }
            }
            '&' if chars.peek() == Some(&'&') => {
                chars.next();
                title.push('&');
            }
            '&' => {}
            '\t' => title.push_str("    "),
            _ => title.push(c),
        }
    }
    title
}

#[derive(Default)]
pub struct MenuRegistry {
    items: HashMap<u16, (isize, Retained<NSMenuItem>)>,
    submenus: HashMap<isize, (u16, Retained<NSMenu>)>,
}
impl MenuRegistry {
    pub fn popup_id(&self, handle: isize) -> Option<u16> {
        self.submenus.get(&handle).map(|x| x.0)
    }
    fn remove_children(&mut self, handle: isize) {
        let ids: Vec<_> = self
            .items
            .iter()
            .filter(|(_, v)| v.0 == handle)
            .map(|(&cmd, _)| cmd)
            .collect();
        for cmd in ids {
            if let Some((_, item)) = self.items.remove(&cmd) {
                if let Some(menu) = item.submenu() {
                    self.remove_children(id(&*menu));
                    self.submenus.remove(&id(&*menu));
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct MenuHandle {
    registry: Rc<RefCell<MenuRegistry>>,
    ids: Arc<Mutex<HashSet<u16>>>,
    target: Retained<Target>,
}

impl MenuHandle {
    fn new(popup: bool) -> Self {
        Self {
            registry: Rc::default(),
            ids: Arc::default(),
            target: Target::new(popup),
        }
    }

    fn populate(&self, menu: &NSMenu, specs: &[MenuItemSpec]) {
        menu.setAutoenablesItems(false);
        for spec in specs {
            let (cmd, text, enabled, checked) = match spec {
                MenuItemSpec::Separator => {
                    menu.addItem(&NSMenuItem::separatorItem(mtm()));
                    continue;
                }
                MenuItemSpec::Submenu {
                    id, text, enabled, ..
                }
                | MenuItemSpec::Action { id, text, enabled } => (*id, text, *enabled, false),
                MenuItemSpec::Check {
                    id,
                    text,
                    enabled,
                    checked,
                }
                | MenuItemSpec::Radio {
                    id,
                    text,
                    enabled,
                    checked,
                } => (*id, text, *enabled, *checked),
            };
            let title = ns(&menu_title(text));
            let item = NSMenuItem::new(mtm());
            item.setTitle(&title);
            item.setTag(cmd as isize);
            item.setEnabled(enabled);
            item.setState(checked.into());
            if let MenuItemSpec::Submenu { items, .. } = spec {
                let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm()), &title);
                if !self.target.ivars().popup {
                    sub.setDelegate(Some(ProtocolObject::from_ref(&*self.target)));
                }
                self.registry
                    .borrow_mut()
                    .submenus
                    .insert(id(&*sub), (cmd, sub.clone()));
                self.populate(&sub, items);
                item.setSubmenu(Some(&sub));
            } else {
                unsafe {
                    item.setTarget(Some(&self.target));
                    item.setAction(Some(sel!(yukiMenu:)));
                }
            }
            menu.addItem(&item);
            self.registry
                .borrow_mut()
                .items
                .insert(cmd, (id(menu), item));
        }
    }

    fn sync_ids(&self) {
        if let Ok(mut ids) = self.ids.lock() {
            *ids = self
                .registry
                .borrow()
                .items
                .iter()
                .filter(|(_, (_, item))| item.submenu().is_none())
                .map(|(&cmd, _)| cmd)
                .collect();
        }
    }

    pub fn popup_id(&self, popup: Popup) -> Option<u16> {
        self.registry.borrow().popup_id(popup.raw())
    }
    pub fn owner_of_item(&self, cmd: u16) -> Option<Popup> {
        self.registry.borrow().items.get(&cmd).map(|v| Popup::new(v.0))
    }
    fn item(&self, cmd: u16) -> Option<Retained<NSMenuItem>> {
        self.registry.borrow().items.get(&cmd).map(|v| v.1.clone())
    }
    pub fn item_checked(&self, cmd: u16) -> Option<bool> {
        self.item(cmd).map(|i| i.state() != 0)
    }
    pub(crate) fn refresh_submenu(&self, cmd: u16) -> bool {
        let Some(menu) = self.item(cmd).and_then(|i| i.submenu()) else {
            return false;
        };
        let Some(delegate) = menu.delegate() else {
            return false;
        };
        delegate.menuNeedsUpdate(&menu);
        true
    }
    pub fn item_enabled(&self, cmd: u16) -> Option<bool> {
        self.item(cmd).map(|i| i.isEnabled())
    }
    pub fn submenu_enabled(&self, cmd: u16) -> Option<bool> {
        self.item(cmd).filter(|item| item.submenu().is_some()).map(|item| item.isEnabled())
    }
    pub fn set_submenu_enabled(&self, cmd: u16, enabled: bool) {
        if let Some(item) = self.item(cmd) {
            item.setEnabled(enabled);
        }
    }
    pub fn set_action(&self, cmd: u16, text: &str, enabled: bool) {
        self.set_item(cmd, text, false, enabled);
    }
    pub fn set_item(&self, cmd: u16, text: &str, checked: bool, enabled: bool) {
        if let Some(item) = self.item(cmd) {
            item.setTitle(&ns(&menu_title(text)));
            item.setEnabled(enabled);
            item.setState(checked.into());
        }
    }
    pub fn rebuild(&self, popup: Popup, specs: &[MenuItemSpec]) -> Result<(), String> {
        let handle = popup.raw();
        let menu = self
            .registry
            .borrow()
            .submenus
            .get(&handle)
            .map(|x| x.1.clone())
            .ok_or("Unknown submenu")?;
        self.registry.borrow_mut().remove_children(handle);
        menu.removeAllItems();
        self.populate(&menu, specs);
        self.sync_ids();
        Ok(())
    }
}

pub struct MenuBarHost {
    root: Retained<NSMenu>,
    handle: MenuHandle,
    window_item: Option<Retained<NSMenuItem>>,
    shortcuts: Cell<Option<[u16; 3]>>,
}

impl MenuBarHost {
    pub fn build(spec: &MenuSpec) -> Result<Self, String> {
        let menu = app().mainMenu().ok_or("Missing SDL application menu")?;
        let window_item = app().windowsMenu().and_then(|window_menu| {
            // Keep SDL's standard Close, Minimize and Zoom commands. Fullscreen
            // goes through the desktop to swap the skin and normal surfaces.
            for item in window_menu.itemArray() {
                if item.keyEquivalent().to_string() == "f" {
                    window_menu.removeItem(&item);
                }
            }
            menu.itemArray()
                .iter()
                .find(|item| item.submenu().as_deref() == Some(&window_menu))
        });
        let mut host = Self {
            root: menu,
            handle: MenuHandle::new(false),
            window_item,
            shortcuts: Cell::default(),
        };
        host.rebuild_all(0, spec, true)?;
        Ok(host)
    }

    /// Mac equivalents supplement the configurable SDL shortcuts. The
    /// application menu already has an unbound Preferences item from SDL.
    pub(crate) fn set_shortcuts(&self, open: u16, settings: u16, fullscreen: u16) {
        self.shortcuts.set(Some([open, settings, fullscreen]));
        let cmd = NSEventModifierFlags::Command;
        for (id, key, flags) in [
            (open, "o", cmd),
            (fullscreen, "f", cmd | NSEventModifierFlags::Control),
        ] {
            if let Some(item) = self.handle.item(id) {
                item.setKeyEquivalent(&ns(key));
                item.setKeyEquivalentModifierMask(flags);
            }
        }
        if let Some(application) = self.root.itemAtIndex(0).and_then(|item| item.submenu()) {
            if let Some(pref) = application
                .itemArray()
                .iter()
                .find(|item| item.keyEquivalent().to_string() == ",")
            {
                pref.setTag(settings as isize);
                unsafe {
                    pref.setTarget(Some(&self.handle.target));
                    pref.setAction(Some(sel!(yukiMenu:)));
                }
            }
        }
    }

    /// Exercise AppKit's target/action path without posting global events.
    pub(crate) fn perform_command(&self, cmd: u16) -> bool {
        let Some(item) = self.handle.item(cmd) else {
            return false;
        };
        if !item.isEnabled() || item.submenu().is_some() {
            return false;
        }
        let Some(menu) = (unsafe { item.menu() }) else {
            return false;
        };
        let index = menu.indexOfItem(&item);
        if index < 0 {
            return false;
        }
        menu.performActionForItemAtIndex(index);
        true
    }

    pub(crate) fn registered_ids(&self) -> Arc<Mutex<HashSet<u16>>> {
        self.handle.ids.clone()
    }
    pub fn handle(&self) -> MenuHandle {
        self.handle.clone()
    }
    pub(crate) fn item_text(&self, submenu: u16, index: i32) -> Option<String> {
        let menu = self.handle.item(submenu)?.submenu()?;
        if index < 0 || index as isize >= menu.numberOfItems() {
            return None;
        }
        Some(menu.itemAtIndex(index as isize)?.title().to_string())
    }

    pub fn submenu_handle(&self, cmd: u16) -> Option<Popup> {
        self.handle.item(cmd)?.submenu().map(|m| Popup::new(id(&*m)))
    }

    pub(crate) fn rebuild_all(
        &mut self,
        _owner: isize,
        spec: &MenuSpec,
        _attached: bool,
    ) -> Result<(), String> {
        // Preserve SDL's application menu (Quit, Services, Hide, etc.). macOS
        // keeps a global menu bar, including when the skin is frontmost.
        while self.root.numberOfItems() > 1 {
            self.root.removeItemAtIndex(1);
        }
        *self.handle.registry.borrow_mut() = MenuRegistry::default();
        self.handle.populate(&self.root, &spec.items);
        if let Some(window_item) = &self.window_item {
            self.root.addItem(window_item);
        }
        self.handle.sync_ids();
        if let Some([open, settings, fullscreen]) = self.shortcuts.get() {
            self.set_shortcuts(open, settings, fullscreen);
        }
        Ok(())
    }
}

impl Drop for MenuBarHost {
    fn drop(&mut self) {
        while self.root.numberOfItems() > 1 {
            self.root.removeItemAtIndex(1);
        }
        if let Some(window_item) = &self.window_item {
            self.root.addItem(window_item);
        }
        if let Some(application) = self.root.itemAtIndex(0).and_then(|item| item.submenu()) {
            if let Some(pref) = application
                .itemArray()
                .iter()
                .find(|item| item.keyEquivalent().to_string() == ",")
            {
                unsafe {
                    pref.setAction(None);
                    pref.setTarget(None);
                }
            }
        }
    }
}

pub fn show_popup_menu(
    _owner: isize,
    x: i32,
    y: i32,
    spec: &MenuSpec,
    pause: Option<&PauseWakeHandle>,
) -> Result<Option<u16>, String> {
    let handle = MenuHandle::new(true);
    let menu = NSMenu::new(mtm());
    handle.populate(&menu, &spec.items);
    if let Some(pause) = pause {
        pause.set_bits(pause_bits::MENU);
    }
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(x.into(), y.into()), None);
    if let Some(pause) = pause {
        pause.clear_bits(pause_bits::MENU);
    }
    Ok(handle.target.ivars().selected.get())
}

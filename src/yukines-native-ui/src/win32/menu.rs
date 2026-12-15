use crate::win32::{hwnd_from_isize, to_wide_null};
use crate::{pause_bits, MenuItemSpec, MenuSpec, PauseWakeHandle};
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, CreateMenu, CreatePopupMenu, DeleteMenu, DestroyMenu, DrawMenuBar,
    EnableMenuItem, GetMenuItemCount, GetMenuItemRect, GetMenuState, GetMenuStringW, GetSubMenu, ModifyMenuW, PostMessageW,
    SetForegroundWindow, SetMenu, TrackPopupMenuEx, HMENU, MF_BYCOMMAND, MF_BYPOSITION, MF_CHECKED,
    MF_DISABLED, MF_ENABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
};

/// Command-id -> owning popup handle and popup handle -> logical submenu id.
/// Populated while building the native menu so `WM_INITMENUPOPUP` can refresh exactly the
/// popup that is about to be displayed without relying on recursive `MF_BYCOMMAND` lookups.
#[derive(Default)]
pub struct MenuRegistry {
    owner: HashMap<u16, isize>,
    popup_ids: HashMap<isize, u16>,
}

impl MenuRegistry {
    pub fn popup_id(&self, hmenu: isize) -> Option<u16> {
        self.popup_ids.get(&hmenu).copied()
    }

    pub fn owner_of(&self, id: u16) -> Option<isize> {
        self.owner.get(&id).copied()
    }
}

/// Copyable, `'static` handle used by the Win32 subclass callback to refresh menu state
/// without touching the owning `MenuBarHost` (which lives on the UI thread elsewhere).
#[derive(Clone)]
pub struct MenuHandle {
    root: isize,
    ids: Arc<Mutex<HashSet<u16>>>,
    registry: Arc<Mutex<MenuRegistry>>,
}

impl MenuHandle {
    pub fn raw_hmenu(&self) -> isize {
        self.root
    }

    pub fn popup_id(&self, hmenu: isize) -> Option<u16> {
        self.registry
            .lock()
            .ok()
            .and_then(|registry| registry.popup_id(hmenu))
    }

    pub fn owner_of_item(&self, id: u16) -> Option<isize> {
        self.registry
            .lock()
            .ok()
            .and_then(|registry| registry.owner_of(id))
    }

    pub fn item_enabled(&self, id: u16) -> Option<bool> {
        let menu = self.owner_of(id)?;
        let flags = unsafe { GetMenuState(menu, u32::from(id), MF_BYCOMMAND) };
        (flags != u32::MAX).then_some(flags & (MF_DISABLED | MF_GRAYED) == 0)
    }

    // Win32 identifies a popup by its HMENU, not the logical ID of a leaf command.
    fn submenu_position(&self, id: u16) -> Option<(HMENU, u32)> {
        let registry = self.registry.lock().ok()?;
        let parent = registry.owner_of(id)? as HMENU;
        let (&popup, _) = registry.popup_ids.iter().find(|(_, value)| **value == id)?;
        let index = unsafe {
            (0..GetMenuItemCount(parent)).find(|&i| GetSubMenu(parent, i) as isize == popup)?
        };
        Some((parent, index as u32))
    }

    pub fn submenu_enabled(&self, id: u16) -> Option<bool> {
        let (parent, index) = self.submenu_position(id)?;
        let flags = unsafe { GetMenuState(parent, index, MF_BYPOSITION) };
        (flags != u32::MAX).then_some(flags & (MF_DISABLED | MF_GRAYED) == 0)
    }

    pub fn set_submenu_enabled(&self, id: u16, enabled: bool) {
        let Some((parent, index)) = self.submenu_position(id) else { return };
        unsafe {
            EnableMenuItem(parent, index, MF_BYPOSITION | if enabled { MF_ENABLED } else { MF_GRAYED });
        }
    }

    /// Updates an action item (no check mark) by command id.
    pub fn set_action(&self, id: u16, text: &str, enabled: bool) {
        let Some(menu) = self.owner_of(id) else {
            return;
        };
        let w = to_wide_null(text);
        let flags = MF_BYCOMMAND | MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED };
        unsafe {
            ModifyMenuW(menu, id as u32, flags, id as usize, w.as_ptr());
        }
    }

    /// Updates a check/radio item by command id.
    pub fn set_item(&self, id: u16, text: &str, checked: bool, enabled: bool) {
        let Some(menu) = self.owner_of(id) else {
            return;
        };
        let w = to_wide_null(text);
        let flags = MF_BYCOMMAND
            | MF_STRING
            | if checked { MF_CHECKED } else { MF_UNCHECKED }
            | if enabled { MF_ENABLED } else { MF_GRAYED };
        unsafe {
            ModifyMenuW(menu, id as u32, flags, id as usize, w.as_ptr());
        }
    }

    pub fn set_checked(&self, id: u16, checked: bool) {
        let Some(menu) = self.owner_of(id) else {
            return;
        };
        unsafe {
            CheckMenuItem(
                menu,
                id as u32,
                MF_BYCOMMAND | if checked { MF_CHECKED } else { MF_UNCHECKED },
            );
        }
    }

    pub fn set_enabled(&self, id: u16, enabled: bool) {
        let Some(menu) = self.owner_of(id) else {
            return;
        };
        unsafe {
            EnableMenuItem(
                menu,
                id as u32,
                MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
            );
        }
    }

    /// Replaces the entire content of one popup (used for Recent ROMs / Skins / Shaders /
    /// FDS sides). Called from `WM_INITMENUPOPUP`, which is the documented place to mutate
    /// the popup that is about to become visible.
    pub fn rebuild(&self, hmenu: isize, items: &[MenuItemSpec]) -> Result<(), String> {
        if hmenu == 0 {
            return Err("rebuild called with null popup".to_string());
        }
        let mut ids = self
            .ids
            .lock()
            .map_err(|_| "menu id registry poisoned".to_string())?;
        let mut registry = self
            .registry
            .lock()
            .map_err(|_| "menu registry poisoned".to_string())?;
        unsafe {
            while GetMenuItemCount(hmenu as HMENU) > 0 {
                DeleteMenu(hmenu as HMENU, 0, MF_BYPOSITION);
            }
        }
        populate_menu(
            hmenu as HMENU,
            items,
            &mut ids,
            &mut HashMap::new(),
            &mut registry,
        )
    }

    fn owner_of(&self, id: u16) -> Option<HMENU> {
        self.registry
            .lock()
            .ok()
            .and_then(|registry| registry.owner_of(id))
            .map(|owner| owner as HMENU)
    }
}

pub struct MenuBarHost {
    hmenu: HMENU,
    registered_ids: Arc<Mutex<HashSet<u16>>>,
    registry: Arc<Mutex<MenuRegistry>>,
    submenus_by_id: HashMap<u16, HMENU>,
}

impl MenuBarHost {
    pub fn build(spec: &MenuSpec) -> Result<Self, String> {
        let hmenu = unsafe { CreateMenu() };
        if hmenu.is_null() {
            return Err("CreateMenu failed".to_string());
        }
        let mut ids = HashSet::new();
        let mut submenus = HashMap::new();
        let mut registry = MenuRegistry::default();
        if let Err(error) = populate_menu(
            hmenu,
            &spec.items,
            &mut ids,
            &mut submenus,
            &mut registry,
        ) {
            unsafe { DestroyMenu(hmenu) };
            return Err(error);
        }
        Ok(Self {
            hmenu,
            registered_ids: Arc::new(Mutex::new(ids)),
            registry: Arc::new(Mutex::new(registry)),
            submenus_by_id: submenus,
        })
    }

    pub fn registered_ids(&self) -> Arc<Mutex<HashSet<u16>>> {
        Arc::clone(&self.registered_ids)
    }

    pub fn registry(&self) -> Arc<Mutex<MenuRegistry>> {
        Arc::clone(&self.registry)
    }

    pub fn handle(&self) -> MenuHandle {
        MenuHandle {
            root: self.hmenu as isize,
            ids: Arc::clone(&self.registered_ids),
            registry: Arc::clone(&self.registry),
        }
    }

    pub fn raw_hmenu(&self) -> isize {
        self.hmenu as isize
    }

    pub fn submenu_handle(&self, id: u16) -> Option<isize> {
        self.submenus_by_id.get(&id).map(|&h| h as isize)
    }

    pub fn attach(&self, parent_hwnd: isize) {
        unsafe {
            SetMenu(hwnd_from_isize(parent_hwnd), self.hmenu);
            DrawMenuBar(hwnd_from_isize(parent_hwnd));
        }
    }

    pub fn detach(&self, parent_hwnd: isize) {
        unsafe {
            SetMenu(hwnd_from_isize(parent_hwnd), null_mut());
            DrawMenuBar(hwnd_from_isize(parent_hwnd));
        }
    }

    pub fn set_checked(&self, id: u16, checked: bool) {
        unsafe {
            CheckMenuItem(
                self.hmenu,
                id as u32,
                MF_BYCOMMAND | if checked { MF_CHECKED } else { MF_UNCHECKED },
            );
        }
    }

    pub fn set_enabled(&self, id: u16, enabled: bool) {
        unsafe {
            EnableMenuItem(
                self.hmenu,
                id as u32,
                MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
            );
        }
    }

    pub fn item_text(&self, submenu_id: u16, position: i32) -> Option<String> {
        let sub = *self.submenus_by_id.get(&submenu_id)?;
        let count = unsafe { GetMenuItemCount(sub) };
        if position < 0 || position >= count {
            return None;
        }
        let mut buf = [0u16; 256];
        let len = unsafe {
            GetMenuStringW(
                sub,
                position as u32,
                buf.as_mut_ptr(),
                buf.len() as i32,
                MF_BYPOSITION,
            )
        };
        if len <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    pub fn bar_item_screen_rect(&self, parent_hwnd: isize, index: u32) -> Option<(i32, i32, i32, i32)> {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let ok = unsafe { GetMenuItemRect(hwnd_from_isize(parent_hwnd), self.hmenu, index, &mut r) };
        if ok != 0 {
            Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
        } else {
            None
        }
    }

    pub fn set_action_text(&self, id: u16, text: &str, enabled: bool) {
        let w = to_wide_null(text);
        let flags = MF_BYCOMMAND | MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED };
        unsafe {
            ModifyMenuW(self.hmenu, id as u32, flags, id as usize, w.as_ptr());
        }
    }

    /// Rebuilds the entire menu bar in place (preserving the underlying `HMENU` and shared
    /// `registered_ids`/`registry` handles used by `ParentSubclassGuard` and `MenuHandle`).
    pub fn rebuild_all(
        &mut self,
        parent_hwnd: isize,
        spec: &MenuSpec,
        attached: bool,
    ) -> Result<(), String> {
        let mut ids = self
            .registered_ids
            .lock()
            .map_err(|_| "menu id registry poisoned".to_string())?;
        let mut registry = self
            .registry
            .lock()
            .map_err(|_| "menu registry poisoned".to_string())?;
        unsafe {
            while GetMenuItemCount(self.hmenu) > 0 {
                DeleteMenu(self.hmenu, 0, MF_BYPOSITION);
            }
        }
        ids.clear();
        self.submenus_by_id.clear();
        registry.owner.clear();
        registry.popup_ids.clear();
        populate_menu(
            self.hmenu,
            &spec.items,
            &mut ids,
            &mut self.submenus_by_id,
            &mut registry,
        )?;
        if attached && parent_hwnd != 0 {
            unsafe {
                DrawMenuBar(hwnd_from_isize(parent_hwnd));
            }
        }
        Ok(())
    }
}

impl Drop for MenuBarHost {
    fn drop(&mut self) {
        if !self.hmenu.is_null() {
            unsafe {
                DestroyMenu(self.hmenu);
            }
            self.hmenu = null_mut();
        }
    }
}

pub fn show_popup_menu(
    owner_hwnd: isize,
    screen_x: i32,
    screen_y: i32,
    spec: &MenuSpec,
    pause_wake: Option<&PauseWakeHandle>,
) -> Result<Option<u16>, String> {
    let hpopup = unsafe { CreatePopupMenu() };
    if hpopup.is_null() {
        return Err("CreatePopupMenu failed".to_string());
    }
    let mut ids = HashSet::new();
    let mut submenus = HashMap::new();
    let mut registry = MenuRegistry::default();
    if let Err(e) = populate_menu(
        hpopup,
        &spec.items,
        &mut ids,
        &mut submenus,
        &mut registry,
    ) {
        unsafe { DestroyMenu(hpopup) };
        return Err(e);
    }

    if let Some(pw) = pause_wake {
        pw.set_bits(pause_bits::MENU | pause_bits::CANCEL_RECORD_WAIT);
    }
    let cmd = unsafe {
        SetForegroundWindow(owner_hwnd as HWND);
        let chosen = TrackPopupMenuEx(
            hpopup,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            screen_x,
            screen_y,
            owner_hwnd as HWND,
            std::ptr::null(),
        );
        // MSDN requirement for TrackPopupMenuEx on popup windows: force a task switch/idle
        // transition so subsequent menu invocations do not inherit stale dismissal state.
        PostMessageW(owner_hwnd as HWND, WM_NULL, 0, 0);
        chosen
    };
    if let Some(pw) = pause_wake {
        pw.clear_bits(pause_bits::MENU);
    }
    unsafe {
        DestroyMenu(hpopup);
    }
    if cmd > 0 {
        Ok(Some(cmd as u16))
    } else {
        Ok(None)
    }
}

fn populate_menu(
    parent: HMENU,
    items: &[MenuItemSpec],
    ids: &mut HashSet<u16>,
    submenus: &mut HashMap<u16, HMENU>,
    registry: &mut MenuRegistry,
) -> Result<(), String> {
    for item in items {
        match item {
            MenuItemSpec::Separator => unsafe {
                if AppendMenuW(parent, MF_SEPARATOR, 0, std::ptr::null()) == 0 {
                    return Err("AppendMenuW separator failed".to_string());
                }
            },
            MenuItemSpec::Action { id, text, enabled } => {
                ids.insert(*id);
                registry.owner.insert(*id, parent as isize);
                let w = to_wide_null(text);
                let flags = MF_STRING | if *enabled { MF_ENABLED } else { MF_DISABLED | MF_GRAYED };
                if unsafe { AppendMenuW(parent, flags, *id as usize, w.as_ptr()) } == 0 {
                    return Err("AppendMenuW action failed".to_string());
                }
            }
            MenuItemSpec::Check {
                id,
                text,
                checked,
                enabled,
            }
            | MenuItemSpec::Radio {
                id,
                text,
                checked,
                enabled,
            } => {
                ids.insert(*id);
                registry.owner.insert(*id, parent as isize);
                let w = to_wide_null(text);
                let mut flags = MF_STRING;
                flags |= if *checked { MF_CHECKED } else { MF_UNCHECKED };
                flags |= if *enabled { MF_ENABLED } else { MF_DISABLED | MF_GRAYED };
                if unsafe { AppendMenuW(parent, flags, *id as usize, w.as_ptr()) } == 0 {
                    return Err("AppendMenuW check failed".to_string());
                }
            }
            MenuItemSpec::Submenu { id, text, enabled, items } => {
                let sub = unsafe { CreatePopupMenu() };
                if sub.is_null() {
                    return Err("CreatePopupMenu submenu failed".to_string());
                }
                populate_menu(sub, items, ids, submenus, registry)?;
                submenus.insert(*id, sub);
                registry.popup_ids.insert(sub as isize, *id);
                registry.owner.insert(*id, parent as isize);
                let w = to_wide_null(text);
                let flags = MF_POPUP | MF_STRING | if *enabled { MF_ENABLED } else { MF_GRAYED };
                if unsafe { AppendMenuW(parent, flags, sub as usize, w.as_ptr()) } == 0
                {
                    return Err("AppendMenuW submenu failed".to_string());
                }
            }
        }
    }
    Ok(())
}

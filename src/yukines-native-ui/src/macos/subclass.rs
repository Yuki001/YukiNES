//! Hooks for SDL's existing NSWindow. Keep SDL's delegate in place.
use super::{controls::Action, id, window};
use crate::{pause_bits, PauseWakeHandle, UiEvent};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSNotificationCenter, NSSize};
use std::{
    cell::RefCell,
    collections::HashSet,
    rc::{Rc, Weak},
    sync::{mpsc::Sender, Arc, Mutex},
};

pub type MenuOpeningFn = Box<dyn FnMut(crate::host::Popup)>;

struct Hooks {
    pause: PauseWakeHandle,
    tx: Sender<UiEvent>,
    ids: Arc<Mutex<HashSet<u16>>>,
    opening: RefCell<Option<MenuOpeningFn>>,
    tracking: RefCell<HashSet<isize>>,
}

thread_local! {
    static CURRENT: RefCell<Weak<Hooks>> = const { RefCell::new(Weak::new()) };
}

pub(super) fn refresh(menu: &NSMenu) {
    if let Some(h) = CURRENT.with_borrow(Weak::upgrade) {
        if let Ok(mut cb) = h.opening.try_borrow_mut() {
            if let Some(cb) = cb.as_mut() {
                cb(crate::host::Popup::new(id(menu)));
            }
        }
    }
}

pub(super) fn command(cmd: u16) {
    if let Some(h) = CURRENT.with_borrow(Weak::upgrade) {
        if h.ids.lock().is_ok_and(|ids| ids.contains(&cmd)) && !super::dialog::modal_active() {
            let _ = h.tx.send(UiEvent::MenuCommand(cmd));
        }
    }
}

pub(super) fn tracking(menu: &NSMenu, opening: bool) {
    if let Some(h) = CURRENT.with_borrow(Weak::upgrade) {
        let mut menus = h.tracking.borrow_mut();
        if opening {
            if menus.insert(id(menu)) && menus.len() == 1 {
                h.pause.set_bits(pause_bits::MENU);
                let _ = h.tx.send(UiEvent::MenuOpened);
            }
        } else if menus.remove(&id(menu)) && menus.is_empty() {
            h.pause.clear_bits(pause_bits::MENU);
            let _ = h.tx.send(UiEvent::MenuClosed);
        }
    }
}

pub struct ParentSubclassGuard {
    hooks: Rc<Hooks>,
    owner: Retained<NSWindow>,
    observers: Vec<Retained<Action>>,
}

impl ParentSubclassGuard {
    pub fn install(
        handle: isize,
        pause: PauseWakeHandle,
        tx: Sender<UiEvent>,
        ids: Arc<Mutex<HashSet<u16>>>,
        opening: Option<MenuOpeningFn>,
    ) -> Result<Self, String> {
        let owner = window(handle).ok_or("SDL Cocoa window missing")?;
        let hooks = Rc::new(Hooks {
            pause,
            tx,
            ids,
            opening: RefCell::new(opening),
            tracking: RefCell::default(),
        });
        CURRENT.set(Rc::downgrade(&hooks));
        let mut observers = Vec::new();
        let names = unsafe {
            [
                NSWindowWillStartLiveResizeNotification,
                NSWindowDidEndLiveResizeNotification,
            ]
        };
        for (index, name) in names.into_iter().enumerate() {
            let h = hooks.clone();
            let observer = Action::new(move |_| {
                let event = if index == 0 {
                    h.pause.set_bits(pause_bits::SIZEMOVE);
                    UiEvent::SizeMoveEntered
                } else {
                    h.pause.clear_bits(pause_bits::SIZEMOVE);
                    UiEvent::SizeMoveExited
                };
                let _ = h.tx.send(event);
            });
            observer.observe(&owner, name);
            observers.push(observer);
        }
        Ok(Self {
            hooks,
            owner,
            observers,
        })
    }

    pub fn set_game_aspect(&self, ratio: Option<f64>, _status: isize) {
        super::status_bar::set_aspect(&self.owner, ratio);
        if ratio.is_none() {
            self.owner.setContentResizeIncrements(NSSize::new(1., 1.));
        }
    }
}

impl Drop for ParentSubclassGuard {
    fn drop(&mut self) {
        for observer in &self.observers {
            unsafe {
                NSNotificationCenter::defaultCenter().removeObserver(observer);
            }
        }
        self.hooks
            .pause
            .clear_bits(pause_bits::MENU | pause_bits::SIZEMOVE);
        CURRENT.set(Weak::new());
    }
}

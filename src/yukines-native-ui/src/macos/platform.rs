use super::{app, id, mtm, ns, window, GameView};
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSActivityOptions, NSArray, NSObjectProtocol, NSPoint, NSProcessInfo, NSURL,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
};

thread_local! {
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static ACTIVITY: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const {RefCell::new(None)};
    static BUTTONS: RefCell<(String,String)> = RefCell::new(("OK".to_owned(),"Cancel".to_owned()));
}

pub fn prevent_sleep(active: bool) {
    autoreleasepool(|_| {
        ACTIVITY.with_borrow_mut(|token| {
            if active == token.is_some() {
                return;
            }
            let process = NSProcessInfo::processInfo();
            if active {
                *token = Some(process.beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiated | NSActivityOptions::IdleDisplaySleepDisabled,
                    &ns("YukiNES"),
                ));
            } else if let Some(activity) = token.take() {
                unsafe {
                    process.endActivity(&activity);
                }
            }
        })
    });
}

pub fn set_alert_labels(ok: &str, cancel: &str) {
    BUTTONS.set((ok.to_owned(), cancel.to_owned()));
}

fn alert(owner: isize, title: &str, message: &str, question: bool) -> bool {
    let alert = NSAlert::new(mtm());
    alert.setMessageText(&ns(title));
    alert.setInformativeText(&ns(message));
    BUTTONS.with_borrow(|(ok, cancel)| {
        alert.addButtonWithTitle(&ns(ok));
        if question {
            alert
                .addButtonWithTitle(&ns(cancel))
                .setKeyEquivalent(&ns("\u{1b}"));
        }
    });
    if let Some(w) = window(owner) {
        alert.window().setLevel(w.level() + 1);
    }
    alert.runModal() == NSAlertFirstButtonReturn
}

pub fn confirm(owner: isize, title: &str, message: &str) -> bool {
    alert(owner, title, message, true)
}

pub fn show_notice(owner: isize, title: &str, message: &str) {
    alert(owner, title, message, false);
}

pub fn open_folder(path: &Path) -> Result<(), String> {
    let url = NSURL::from_directory_path(path).ok_or("Invalid directory URL")?;
    NSWorkspace::sharedWorkspace()
        .openURL(&url)
        .then_some(())
        .ok_or_else(|| format!("Cannot open {}", path.display()))
}

fn run_panel(
    panel: &NSSavePanel,
    owner: isize,
    title: &str,
    directory: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    panel.setTitle(Some(&ns(title)));
    panel.setMessage(Some(&ns(title)));
    panel.setCanCreateDirectories(true);
    if let Some(url) = directory.and_then(NSURL::from_directory_path) {
        panel.setDirectoryURL(Some(&url));
    }
    if let Some(w) = window(owner) {
        panel.setLevel(w.level() + 1);
    }
    if panel.runModal() != NSModalResponseOK {
        return Ok(None);
    }
    panel
        .URL()
        .and_then(|url| url.to_file_path())
        .map(Some)
        .ok_or_else(|| "Invalid file URL".into())
}

pub fn choose_folder(owner: isize, title: &str, initial: &Path) -> Result<Option<PathBuf>, String> {
    let panel = NSOpenPanel::openPanel(mtm());
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    run_panel(&panel, owner, title, Some(initial))
}

pub fn choose_file_in(
    owner: isize,
    title: &str,
    label: &str,
    patterns: &str,
    all_files_label: &str,
    save: bool,
    directory: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let panel = if save {
        NSSavePanel::savePanel(mtm())
    } else {
        NSOpenPanel::openPanel(mtm()).into_super()
    };
    let extensions: Vec<_> = patterns
        .split(';')
        .filter_map(|p| p.trim().strip_prefix("*."))
        .filter(|ext| !ext.contains('*'))
        .map(ns)
        .collect();
    // Extension strings support homebrew formats without registered UTIs.
    let accessory = (!extensions.is_empty()).then(|| {
        let types = NSArray::from_retained_slice(&extensions);
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&types));
        panel.setAllowsOtherFileTypes(true);
        super::controls::file_filter(&panel, label, all_files_label, types)
    });
    let picked = run_panel(&panel, owner, title, directory);
    panel.setAccessoryView(None);
    drop(accessory);
    picked
}

pub fn client_to_screen(handle: isize, x: i32, y: i32) -> (i32, i32) {
    let Some(w) = window(handle) else {
        return (x, y);
    };
    let height = w.contentView().map_or(0., |v| v.bounds().size.height);
    let pt = w.convertPointToScreen(NSPoint::new(x.into(), height - y as f64));
    (pt.x.round() as i32, pt.y.round() as i32)
}

pub fn has_foreground(handle: isize) -> bool {
    app().keyWindow().is_some_and(|w| id(&*w) == handle) && app().isActive()
}

pub fn pointer_client(handle: isize) -> Option<((i32, i32), bool)> {
    Some((GameView::lookup(handle)?.pointer(), mouse_buttons().0))
}

pub fn mouse_buttons() -> (bool, bool) {
    let down = NSEvent::pressedMouseButtons();
    (down & 1 != 0, down & 2 != 0)
}

pub fn set_game_cursor_hidden(target: Option<isize>) {
    let hidden = target.is_some();
    if HIDDEN.replace(hidden) != hidden {
        if hidden {
            NSCursor::hide()
        } else {
            NSCursor::unhide()
        }
    }
}

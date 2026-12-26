//! In-process event injection for the desktop probes. Never post system-wide
//! events, move the pointer or depend on Accessibility permission.
use super::{app, id, ns, skin_host::SkinHostWindow, window, GameView};
use objc2_app_kit::{NSEvent, NSEventModifierFlags as Flags, NSEventType, NSWindow};
use objc2_foundation::{NSPoint, NSProcessInfo};
use sdl3_sys::events::{SDL_Event, SDL_EventType, SDL_MouseButtonEvent, SDL_PushEvent};
use sdl3_sys::video::SDL_WindowID;

/// Set before SDL initializes AppKit so even the first window cannot steal focus.
pub fn init_background() -> Result<crate::sdl_host::SdlApp, String> {
    use objc2_app_kit::NSApplicationActivationPolicy;
    use sdl3_sys::hints::{
        SDL_SetHint, SDL_HINT_MAC_BACKGROUND_APP, SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN,
    };
    unsafe {
        if !SDL_SetHint(SDL_HINT_MAC_BACKGROUND_APP, c"1".as_ptr())
            || !SDL_SetHint(SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN, c"0".as_ptr())
        {
            return Err("Cannot configure SDL for background operation".into());
        }
    }
    let sdl = crate::sdl_host::SdlApp::init()?;
    let policy = NSApplicationActivationPolicy::Prohibited;
    if app().activationPolicy() != policy && !app().setActivationPolicy(policy) {
        return Err(format!(
            "Cannot disable AppKit activation (policy {})",
            app().activationPolicy().0
        ));
    }
    check_background()?;
    Ok(sdl)
}

pub fn check_background() -> Result<(), String> {
    let app = app();
    if app.isActive()
        || app
            .windows()
            .iter()
            .any(|w| w.isVisible() || w.isKeyWindow())
    {
        return Err("Background probe became visible or took focus".into());
    }
    Ok(())
}

/// Rasterize only the artwork and bezel. The Metal surface is read back
/// independently, so an opaque game cannot hide a gap under the viewport.
pub fn artwork_rgba(host: &SkinHostWindow) -> Result<(u32, u32, Vec<u8>), String> {
    use objc2_app_kit::NSGraphicsContext;
    use objc2_core_graphics::CGContext;
    objc2::rc::autoreleasepool(|_| {
        let view = host.artwork_view();
        let scale = view
            .window()
            .ok_or("Missing skin window")?
            .backingScaleFactor();
        let size = view.convertRectToBacking(view.bounds()).size;
        let (w, h) = (size.width.round() as i32, size.height.round() as i32);
        let rep = super::text_layer::bitmap(w, h)?;
        let len = w as usize * h as usize * 4;
        // bitmap() owns a tightly packed RGBA plane. Clear uncovered pixels
        // before rendering and copy the result while the bitmap is alive.
        unsafe { std::ptr::write_bytes(rep.bitmapData(), 0, len) };
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)
            .ok_or("Cannot create artwork context")?
            .CGContext();
        CGContext::scale_ctm(Some(&ctx), scale, scale);
        view.layer()
            .ok_or("Missing skin layer")?
            .renderInContext(&ctx);
        let rgba = unsafe { std::slice::from_raw_parts(rep.bitmapData(), len).to_vec() };
        Ok((w as u32, h as u32, rgba))
    })
}

/// Exercise the same SDL application delegate used by Finder's Open With.
pub fn open_document(path: &std::path::Path) -> Result<(), String> {
    use objc2_app_kit::NSApplicationDelegate;
    use objc2_foundation::NSObjectProtocol;
    let path = ns(path.to_str().ok_or("Non-UTF8 document path")?);
    let app = app();
    let delegate = app.delegate().ok_or("Missing application delegate")?;
    if delegate.respondsToSelector(objc2::sel!(application:openFile:))
        && delegate.application_openFile(&app, &path)
    {
        Ok(())
    } else {
        Err("SDL did not accept the document event".into())
    }
}

/// Check the actual hit target, then feed its drop handler a private AppKit
/// pasteboard containing file URLs. Never replace the user's clipboard.
pub fn drop_files(game: isize, paths: &[&std::path::Path]) -> Result<(), String> {
    use super::file_drop::FileDropView;
    use objc2::{define_class, msg_send, rc::Retained, runtime::ProtocolObject, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{NSDragOperation, NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::{NSArray, NSObject, NSURL};

    // Only the two messages used by our own destination are implemented.
    // Never hand this local sender to the system drag manager.
    define_class!(
        #[unsafe(super = NSObject)]
        #[name = "YukiNESProbeFileDrag"]
        #[thread_kind = MainThreadOnly]
        #[ivars = Retained<NSPasteboard>]
        struct FileDrag;
        impl FileDrag {
            #[unsafe(method(draggingSourceOperationMask))]
            fn mask(&self) -> NSDragOperation {
                NSDragOperation::Copy
            }
            #[unsafe(method_id(draggingPasteboard))]
            fn pasteboard(&self) -> Retained<NSPasteboard> {
                self.ivars().clone()
            }
        }
    );

    let game = GameView::lookup(game).ok_or("Missing game view")?;
    let center = game.view.frame().mid();
    let hit = game
        .window
        .contentView()
        .and_then(|view| view.hitTest(center))
        .ok_or("Missing file drop target")?;
    let target = hit
        .downcast_ref::<FileDropView>()
        .ok_or("Viewport intercepted file drop")?;
    if !target
        .registeredDraggedTypes()
        .containsObject(unsafe { NSPasteboardTypeFileURL })
    {
        return Err("Game view does not accept file URLs".into());
    }
    let urls = paths
        .iter()
        .map(|path| {
            NSURL::from_file_path(path)
                .map(ProtocolObject::from_retained)
                .ok_or("Invalid probe file URL")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let board = NSPasteboard::pasteboardWithUniqueName();
    board.clearContents();
    let result = if board.writeObjects(&NSArray::from_retained_slice(&urls)) {
        let this = FileDrag::alloc(super::mtm()).set_ivars(board.clone());
        // The target was checked above. Its three selectors only query the
        // mask and pasteboard on this sender, synchronously on the UI thread.
        let (entered, updated, accepted) = unsafe {
            let sender: Retained<FileDrag> = msg_send![super(this), init];
            let entered: NSDragOperation = msg_send![target, draggingEntered: &*sender];
            let updated: NSDragOperation = msg_send![target, draggingUpdated: &*sender];
            let accepted: bool = msg_send![target, performDragOperation: &*sender];
            (entered, updated, accepted)
        };
        let expected = if super::dialog::modal_active() {
            NSDragOperation::None
        } else {
            NSDragOperation::Copy
        };
        let valid = !expected.is_empty() && paths.iter().any(|path| path.is_file());
        if entered != expected || updated != expected || accepted != valid {
            Err(format!("Unexpected file drop response: {entered:?}, {updated:?}, {accepted}"))
        } else {
            Ok(())
        }
    } else {
        Err("Cannot populate file drop pasteboard".into())
    };
    // The unique pasteboard belongs to this invocation alone.
    let _: () = unsafe { msg_send![&*board, releaseGlobally] };
    result
}

/// Capture the composited layers of one of our own windows, including Metal.
/// No displays or other applications' windows are enumerated. This synchronous
/// path also works on macOS 11, before ScreenCaptureKit was available.
#[allow(deprecated)]
pub fn window_png(owner: isize) -> Option<Vec<u8>> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    use objc2_core_graphics::{
        CGRectNull, CGWindowImageOption, CGWindowListCreateImage, CGWindowListOption,
    };
    let w = window(owner).filter(|w| w.isVisible() && w.windowNumber() > 0)?;
    w.displayIfNeeded();
    let image = CGWindowListCreateImage(
        unsafe { CGRectNull },
        CGWindowListOption::OptionIncludingWindow,
        w.windowNumber() as _,
        CGWindowImageOption::BoundsIgnoreFraming,
    )?;
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
    let data = unsafe {
        bitmap.representationUsingType_properties(
            NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    }?;
    Some(data.to_vec())
}

pub fn open_preferences(owner: crate::host::WindowId) -> Result<(), String> {
    press_key(owner.raw(), 43, ",", false, true)
}

pub fn press_key(
    owner: isize,
    code: u16,
    text: &str,
    control: bool,
    command: bool,
) -> Result<(), String> {
    let window = window(owner).ok_or("Missing key event target")?;
    let mut flags = Flags::empty();
    if control {
        flags |= Flags::Control;
    }
    if command {
        flags |= Flags::Command;
    }
    let key = ns(text);
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown,
        NSPoint::ZERO,
        flags,
        NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        &key,
        &key,
        false,
        code,
    ).ok_or("Could not create local key event")?;
    if command {
        if !app()
            .mainMenu()
            .is_some_and(|menu| menu.performKeyEquivalent(&event))
        {
            return Err(format!("Unhandled Command shortcut {text}"));
        }
    } else {
        window.sendEvent(&event);
    }
    Ok(())
}

fn mouse_sequence(
    window: &NSWindow,
    down: NSPoint,
) -> Result<impl Fn(NSEventType, NSPoint) -> Result<(), String> + '_, String> {
    // NSWindow ignores clicks while ordered out. In that case capture the
    // actual hit view at mouse down and deliver the sequence to that view.
    let target = if window.isVisible() {
        None
    } else {
        Some(
            window
                .contentView()
                .and_then(|v| v.hitTest(down))
                .ok_or("Missing mouse target")?,
        )
    };
    Ok(move |kind, point| {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, point, Flags::empty(), NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(), None, 1, 1, 1.,
        ).ok_or("Could not create local mouse event")?;
        if let Some(view) = &target {
            // The NSEvent constructor may leave buttonNumber at zero even for
            // right clicks. SDL reads that field, not the AppKit selector.
            let event = if matches!(kind, NSEventType::RightMouseDown | NSEventType::RightMouseUp)
                && event.buttonNumber() != 1
            {
                use objc2_core_graphics::{CGEvent, CGEventField};
                let cg = event.CGEvent().ok_or("Missing local mouse event")?;
                CGEvent::set_integer_value_field(Some(&cg), CGEventField::MouseEventButtonNumber, 1);
                NSEvent::eventWithCGEvent(&cg).ok_or("Cannot set right mouse button")?
            } else {
                event
            };
            match kind {
                NSEventType::LeftMouseDown => view.mouseDown(&event),
                NSEventType::LeftMouseDragged => view.mouseDragged(&event),
                NSEventType::LeftMouseUp => view.mouseUp(&event),
                NSEventType::RightMouseDown => view.rightMouseDown(&event),
                NSEventType::RightMouseUp => view.rightMouseUp(&event),
                _ => return Err("Unsupported mouse event".into()),
            }
        } else {
            window.sendEvent(&event);
        }
        Ok(())
    })
}

pub fn right_click_skin(game: isize, at: (i32, i32)) -> Result<(), String> {
    let game = GameView::lookup(game).ok_or("Missing skin view")?;
    let p = NSPoint::new(
        f64::from(at.0) + 0.5,
        game.window.frame().size.height - f64::from(at.1) - 0.5,
    );
    let send = mouse_sequence(&game.window, p)?;
    send(NSEventType::RightMouseDown, p)?;
    send(NSEventType::RightMouseUp, p)
}

/// Deliver a drag through AppKit, including its choice of target view.
/// Keep the simulated cursor in screen coordinates as the window follows it.
pub fn drag_skin(
    game: isize,
    from: (i32, i32),
    delta: (i32, i32),
    should_move: bool,
    mut on_motion: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let game = GameView::lookup(game).ok_or("Missing skin view")?;
    let window = &game.window;
    let start = window.frame();
    let grab = window.convertPointToScreen(NSPoint::new(
        f64::from(from.0) + 0.5,
        start.size.height - f64::from(from.1) - 0.5,
    ));
    let viewport = game.view.frame();
    let send = mouse_sequence(window, window.convertPointFromScreen(grab))?;
    for (kind, dx, dy) in [
        (NSEventType::LeftMouseDown, 0, 0),
        (NSEventType::LeftMouseDragged, delta.0 / 2, delta.1 / 2),
        (NSEventType::LeftMouseDragged, delta.0, delta.1),
        (NSEventType::LeftMouseUp, delta.0, delta.1),
    ] {
        let motion = NSPoint::new(f64::from(dx), -f64::from(dy));
        let cursor = NSPoint::new(grab.x + motion.x, grab.y + motion.y);
        send(kind, window.convertPointFromScreen(cursor))?;
        let mut expected = start;
        if should_move {
            expected.origin.x += motion.x;
            expected.origin.y += motion.y;
        }
        if window.frame() != expected || game.view.frame() != viewport {
            return Err(format!(
                "Skin drag at {from:?} by ({dx}, {dy}): expected {expected:?}, got {:?}, viewport {:?}",
                window.frame(), game.view.frame(),
            ));
        }
        if kind == NSEventType::LeftMouseDragged {
            on_motion()?;
        }
    }
    Ok(())
}

/// Check Cocoa hit testing, then send an event to SDL's own queue. Cocoa's
/// primary mouse coordinates otherwise depend on the real global cursor.
pub fn click(game: isize, window_id: u32, button: u8, menu_button: bool) -> Result<(), String> {
    let game = GameView::lookup(game).ok_or("Missing game view")?;
    let content = game
        .window
        .contentView()
        .ok_or("Missing SDL content view")?;
    let point = if menu_button {
        let input = game.skin.borrow();
        let r = input.as_ref().ok_or("No skin")?.menu_rect();
        NSPoint::new(
            (r.x + r.w / 2).into(),
            content.bounds().size.height - f64::from(r.y + r.h / 2),
        )
    } else {
        let frame = game.view.frame();
        NSPoint::new(
            frame.origin.x + (frame.size.width / 2.).floor(),
            frame.origin.y + (frame.size.height / 2.).floor(),
        )
    };
    if !content.hitTest(point).is_some_and(|hit| hit == game.container) {
        return Err("A subview intercepted SDL mouse input".into());
    }
    let window_id = SDL_WindowID(window_id);
    for down in [true, false] {
        let mut event = SDL_Event::default();
        event.button = SDL_MouseButtonEvent {
            r#type: if down {
                SDL_EventType::MOUSE_BUTTON_DOWN
            } else {
                SDL_EventType::MOUSE_BUTTON_UP
            },
            windowID: window_id,
            button,
            down,
            clicks: 1,
            x: point.x as f32,
            y: (content.bounds().size.height - point.y) as f32,
            ..Default::default()
        };
        if !unsafe { SDL_PushEvent(&mut event) } {
            return Err(format!(
                "SDL event rejected for window {}",
                id(&*game.window)
            ));
        }
    }
    Ok(())
}

use crate::{host::{Dialog, MenuBar, WindowId}, probe::{BindingKey, Image, Shortcut}};

pub fn post_alt_enter(owner: WindowId, down: bool, change_alt: bool) -> Result<(), String> {
    let window = app().keyWindow().ok_or("No key window for Option+Return")?;
    if !owner.has_foreground() || id(&*window) != owner.raw() {
        return Err(format!("Expected {owner:?} to have keyboard focus"));
    }
    let option = Flags::Option | Flags(0x20); // NX_DEVICELALTKEYMASK
    let post = |kind, code, flags, text: &str| -> Result<(), String> {
        let text = ns(text);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, NSPoint::ZERO, flags, NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(), None, &text, &text, false, code,
        ).ok_or("Cannot create Option+Return event")?;
        app().postEvent_atStart(&event, false);
        Ok(())
    };
    if down && change_alt {
        post(NSEventType::FlagsChanged, 58, option, "")?;
    }
    let kind = if down { NSEventType::KeyDown } else { NSEventType::KeyUp };
    post(kind, 36, option, "\r")?;
    if !down && change_alt {
        post(NSEventType::FlagsChanged, 58, Flags::empty(), "")?;
    }
    Ok(())
}

pub fn shortcut(owner: WindowId, key: Shortcut) -> Result<(), String> {
    match key {
        Shortcut::Open => press_key(owner.raw(), 31, "o", false, true),
        Shortcut::Preferences => open_preferences(owner),
        Shortcut::Fullscreen => press_key(owner.raw(), 3, "f", true, true),
    }
}

pub fn refresh_menu(_owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    bar.handle().refresh_submenu(id)
}

pub fn perform_command(_owner: WindowId, bar: &MenuBar, id: u16) -> bool {
    bar.perform_command(id)
}

pub fn binding_key(dialog: &Dialog, _id: u16, key: BindingKey) -> Result<(), String> {
    match key {
        BindingKey::Letter | BindingKey::ModifiedLetter => press_key(dialog.hwnd(), 0, "a", true, false),
        BindingKey::Clear => press_key(dialog.hwnd(), 51, "\u{7f}", false, false),
    }
}

pub fn capture_dialog(dialog: &Dialog, hidden: bool, switched: bool) -> Result<Image, String> {
    use objc2_foundation::{NSDate, NSRunLoop};
    use objc2_quartz_core::CATransaction;
    use std::time::{Duration, Instant};

    if hidden {
        check_background()?;
        return dialog.capture_png().map(Image::Png);
    }

    // AppKit updates the selected tab before the compositor moves the highlight.
    // Give the main run loop time to commit it, then require two stable captures
    // of our own window. A thread sleep also suspends the animation callbacks.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut previous = None;
    let run_loop = NSRunLoop::currentRunLoop();
    loop {
        app().updateWindows();
        CATransaction::flush();
        let interval = if switched && previous.is_none() {
            0.24
        } else {
            0.05
        };
        run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(interval));
        let png = match window_png(dialog.hwnd()) {
            Some(png) => png,
            None => dialog.capture_png()?,
        };
        if previous.as_ref() == Some(&png) {
            return Ok(Image::Png(png));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Dialog tab {} did not settle for capture",
                dialog.current_tab()
            ));
        }
        previous = Some(png);
    }
}

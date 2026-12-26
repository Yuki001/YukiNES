//! One AppKit drop destination for the viewport, artwork and status row.
use super::{app, dialog, mtm};
use crate::UiEvent;
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, ClassType, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSDragOperation, NSDraggingDestination, NSDraggingInfo, NSEvent,
    NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardURLReadingFileURLsOnlyKey, NSView, NSWindow,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSObjectProtocol, NSURLBookmarkResolutionOptions as Options,
    NSURL,
};
use std::{path::PathBuf, sync::mpsc::Sender};

fn first_file(board: &NSPasteboard) -> Option<PathBuf> {
    let classes = NSArray::from_slice(&[NSURL::class()]);
    // NSURL implements NSPasteboardReading. The file-only key takes an NSNumber.
    let urls = unsafe {
        let options = NSDictionary::from_slices(
            &[NSPasteboardURLReadingFileURLsOnlyKey],
            &[NSNumber::new_bool(true).as_ref()],
        );
        board.readObjectsForClasses_options(&classes, Some(&options))?
    };
    urls.iter().find_map(|item| {
        let url = item.downcast_ref::<NSURL>()?;
        let resolved = NSURL::URLByResolvingAliasFileAtURL_options_error(
            url,
            Options::WithoutUI | Options::WithoutMounting,
        )
        .ok()?;
        let path = resolved.to_file_path()?;
        (resolved.isFileURL() && path.is_file()).then_some(path)
    })
}

fn operation(allowed: NSDragOperation) -> NSDragOperation {
    if dialog::modal_active() || app().modalWindow().is_some() {
        return NSDragOperation::None;
    }
    if allowed.contains(NSDragOperation::Copy) {
        NSDragOperation::Copy
    } else {
        allowed & NSDragOperation::Generic
    }
}

define_class!(
    #[unsafe(super = NSView)]
    #[name = "YukiNESFileDropView"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Sender<UiEvent>]
    pub(super) struct FileDropView;
    unsafe impl NSObjectProtocol for FileDropView {}
    unsafe impl NSDraggingDestination for FileDropView {
        #[unsafe(method(draggingEntered:))]
        fn entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            operation(sender.draggingSourceOperationMask())
        }

        #[unsafe(method(draggingUpdated:))]
        fn updated(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            operation(sender.draggingSourceOperationMask())
        }

        #[unsafe(method(performDragOperation:))]
        fn receive(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            !operation(sender.draggingSourceOperationMask()).is_empty()
                && first_file(&sender.draggingPasteboard())
                    .is_some_and(|path| self.ivars().send(UiEvent::OpenFile(path)).is_ok())
        }
    }
    impl FileDropView {
        // NSView normally consumes rightMouseDown instead of forwarding to SDL.
        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            if let Some(content) = self.window().and_then(|w| w.contentView()) {
                content.rightMouseDown(event);
            }
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn can_move_window(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, event: Option<&NSEvent>) -> bool {
            self.window().and_then(|w| w.contentView())
                .is_some_and(|content| content.acceptsFirstMouse(event))
        }
    }
);

pub(super) fn attach(window: &NSWindow, tx: Sender<UiEvent>) -> Result<Retained<NSView>, String> {
    let content = window
        .contentView()
        .ok_or("SDL window has no content view")?;
    content.setWantsLayer(true);
    let this = FileDropView::alloc(mtm()).set_ivars(tx);
    let view: Retained<FileDropView> =
        unsafe { msg_send![super(this), initWithFrame: content.bounds()] };
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    // SDL's window handler relies on the legacy file-name list. Keep its
    // application delegate for Open With, but accept modern file URLs here.
    window.unregisterDraggedTypes();
    view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
    content.addSubview(&view);
    Ok(view.into_super())
}

use super::{mtm, ns};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::AnyObject, sel, DefinedClass, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSNotificationCenter, NSNotificationName, NSObject, NSObjectProtocol, NSString,
};
use std::cell::RefCell;

type Callback = Box<dyn Fn(&AnyObject)>;

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "YukiNESAction"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Callback]
    pub(super) struct Action;
    unsafe impl NSObjectProtocol for Action {}
    impl Action {
        #[unsafe(method(yukiAction:))]
        fn invoke(&self, sender: &AnyObject) {
            (self.ivars())(sender);
        }
    }
);

impl Action {
    pub(super) fn new(callback: impl Fn(&AnyObject) + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(Box::new(callback));
        unsafe { msg_send![super(this), init] }
    }

    pub(super) fn bind(&self, control: &NSControl) {
        unsafe {
            control.setTarget(Some(self));
            control.setAction(Some(sel!(yukiAction:)));
        }
    }

    pub(super) fn observe(&self, object: &AnyObject, name: &NSNotificationName) {
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                self,
                sel!(yukiAction:),
                Some(name),
                Some(object),
            );
        }
    }
}

pub(super) fn file_filter(
    panel: &NSSavePanel,
    label: &str,
    all: &str,
    types: Retained<NSArray<NSString>>,
) -> Retained<Action> {
    let filter = NSPopUpButton::new(mtm());
    filter.addItemWithTitle(&ns(label));
    filter.addItemWithTitle(&ns(all));
    filter.sizeToFit();
    panel.setAccessoryView(Some(&filter));
    if let Some(open) = panel.downcast_ref::<NSOpenPanel>() {
        open.setAccessoryViewDisclosed(true);
    }
    let panel = objc2::Message::retain(panel);
    let action = Action::new(move |sender| {
        if let Some(btn) = sender.downcast_ref::<NSPopUpButton>() {
            #[allow(deprecated)]
            panel.setAllowedFileTypes((btn.indexOfSelectedItem() == 0).then_some(&types));
        }
    });
    action.bind(&filter);
    action
}

thread_local! {
    pub(super) static LABELS: RefCell<[String; 4]> = RefCell::default();
}

pub fn set_key_capture_labels(key: &str, pad: &str, default: &str, none: &str) {
    LABELS.set([key.to_owned(), pad.to_owned(), default.to_owned(), none.to_owned()]);
}

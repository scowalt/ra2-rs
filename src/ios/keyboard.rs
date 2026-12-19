//! Winit's iOS text input reports characters without physical keys. Two zero-sized views
//! share the hardware press handler. Only the child requests text from the system keyboard.
use bevy::prelude::ButtonInput;
use objc2::{
    DeclaredClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
};
use objc2_foundation::{NSObjectProtocol, NSSet, NSString};
use objc2_ui_kit::{
    UIKeyInput, UIKeyboardHIDUsage as Usage, UIPress, UIPressesEvent, UITextInputTraits, UIView,
};
use std::cell::RefCell;

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RA2KeyboardView"]
    #[ivars = RefCell<ButtonInput<isize>>]
    struct KeyboardView;

    impl KeyboardView {
        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(pressesBegan:withEvent:))]
        fn began(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            self.update(presses, true);
            // UIKit also turns these into text or backspace. The editor handles them by key.
            if !presses.iter().filter_map(|p| p.key(self.mtm())).any(|key| matches!(
                key.keyCode(),
                Usage::KeyboardReturnOrEnter | Usage::KeypadEnter | Usage::KeyboardTab
                | Usage::KeyboardDeleteOrBackspace | Usage::KeyboardDeleteForward
            )) {
                unsafe { let _: () = msg_send![super(self), pressesBegan: presses, withEvent: event]; }
            }
        }

        #[unsafe(method(pressesEnded:withEvent:))]
        fn ended(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            self.update(presses, false);
            unsafe { let _: () = msg_send![super(self), pressesEnded: presses, withEvent: event]; }
        }

        #[unsafe(method(pressesCancelled:withEvent:))]
        fn cancelled(&self, presses: &NSSet<UIPress>, event: Option<&UIPressesEvent>) {
            self.update(presses, false);
            unsafe { let _: () = msg_send![super(self), pressesCancelled: presses, withEvent: event]; }
        }
    }
);

impl KeyboardView {
    fn update(&self, presses: &NSSet<UIPress>, down: bool) {
        let mut held = self.ivars().borrow_mut();
        for press in presses.iter() {
            if let Some(key) = press.key(self.mtm()) {
                if down {
                    held.press(key.keyCode().0);
                } else {
                    held.release(key.keyCode().0);
                }
            }
        }
    }
}

define_class!(
    #[unsafe(super(UIView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RA2TextInput"]
    #[ivars = RefCell<Vec<Option<String>>>]
    struct TextInput;

    impl TextInput {
        #[unsafe(method(canBecomeFirstResponder))]
        fn can_become_first_responder(&self) -> bool {
            true
        }
    }

    unsafe impl NSObjectProtocol for TextInput {}
    unsafe impl UITextInputTraits for TextInput {}
    unsafe impl UIKeyInput for TextInput {
        #[unsafe(method(hasText))]
        fn has_text(&self) -> bool { true }

        #[unsafe(method(insertText:))]
        fn insert(&self, text: &NSString) {
            self.ivars().borrow_mut().push(Some(text.to_string()));
        }

        #[unsafe(method(deleteBackward))]
        fn backspace(&self) {
            self.ivars().borrow_mut().push(None);
        }
    }
);

pub(crate) struct Keyboard {
    keys: Retained<KeyboardView>,
    text: Retained<TextInput>,
}

impl Default for Keyboard {
    fn default() -> Self {
        let mtm = MainThreadMarker::new().expect("iOS input runs on the main thread");
        let keys = KeyboardView::alloc(mtm).set_ivars(RefCell::default());
        let keys: Retained<KeyboardView> = unsafe { msg_send![super(keys), init] };
        let text = TextInput::alloc(mtm).set_ivars(RefCell::default());
        let text: Retained<TextInput> = unsafe { msg_send![super(text), init] };
        keys.addSubview(&text);
        Self { keys, text }
    }
}

impl Keyboard {
    pub fn focus(&self, editing: bool) {
        if self.keys.window().is_none() {
            let Some(window) = super::setup::key_window(self.keys.mtm()) else {
                return;
            };
            window.addSubview(&self.keys);
        }
        let target: &UIView = if editing { &self.text } else { &self.keys };
        if !target.isFirstResponder() {
            self.keys.ivars().borrow_mut().reset_all();
            target.becomeFirstResponder();
        }
    }

    pub fn take_text(&self) -> Vec<Option<String>> {
        self.text.ivars().take()
    }

    pub fn pressed(&self, focused: bool) -> Vec<isize> {
        let mut keys = self.keys.ivars().borrow_mut();
        if !focused {
            keys.reset_all();
            self.text.ivars().borrow_mut().clear();
            return Vec::new();
        }
        // A quick tap can start and end between two frames.
        let mut pressed: Vec<_> = keys.get_pressed().copied().collect();
        pressed.extend(keys.get_just_pressed().filter(|&&key| !keys.pressed(key)));
        keys.clear();
        pressed
    }
}

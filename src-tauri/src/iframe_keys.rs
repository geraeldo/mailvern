//! Forwards macOS `WKWebView` key events so in-app shortcuts keep working when focus is inside a
//! sandboxed email `<iframe>`.
//!
//! Email bodies render inside `<iframe sandbox="allow-same-origin">` without scripts, so WebKit
//! neither runs JS listeners inside the frame nor bubbles `keydown` events out to the parent
//! `window`. Standard `NSMenu` shortcuts (`⌘C`, `⌘A`, `⌘W`, `⌘Q`, …) are handled by AppKit before
//! reaching `WKWebView`, so hooking `performKeyEquivalent:` and `keyDown:` on wry's `WKWebView`
//! subclass lets us forward non-menu key presses to the frontend without loosening the iframe
//! sandbox. The frontend ignores these events unless `document.activeElement` is an `<iframe>`.

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::NSString;
use serde::Serialize;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use tauri::Emitter;

const NS_EVENT_TYPE_KEY_DOWN: usize = 10;
const NS_EVENT_MODIFIER_SHIFT: usize = 1 << 17;
const NS_EVENT_MODIFIER_CONTROL: usize = 1 << 18;
const NS_EVENT_MODIFIER_OPTION: usize = 1 << 19;
const NS_EVENT_MODIFIER_COMMAND: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeKeyEvent {
    pub key: String,
    pub code: String,
    pub meta_key: bool,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
}

type KeyDownFn = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject);
type PerformKeyEquivFn = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Bool;

static SUPER: OnceLock<&'static AnyClass> = OnceLock::new();
static ORIG_PERFORM_KEY_EQUIV: OnceLock<PerformKeyEquivFn> = OnceLock::new();
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();
static LAST_EVENT_TS: AtomicU64 = AtomicU64::new(0);

fn named_key(key_code: u16) -> Option<(&'static str, &'static str)> {
    match key_code {
        36 | 76 => Some(("Enter", "Enter")),
        48 => Some(("Tab", "Tab")),
        49 => Some((" ", "Space")),
        51 => Some(("Backspace", "Backspace")),
        53 => Some(("Escape", "Escape")),
        115 => Some(("Home", "Home")),
        116 => Some(("PageUp", "PageUp")),
        117 => Some(("Delete", "Delete")),
        119 => Some(("End", "End")),
        121 => Some(("PageDown", "PageDown")),
        123 => Some(("ArrowLeft", "ArrowLeft")),
        124 => Some(("ArrowRight", "ArrowRight")),
        125 => Some(("ArrowDown", "ArrowDown")),
        126 => Some(("ArrowUp", "ArrowUp")),
        _ => None,
    }
}

fn physical_code(key_code: u16) -> &'static str {
    match key_code {
        0 => "KeyA",
        1 => "KeyS",
        2 => "KeyD",
        3 => "KeyF",
        4 => "KeyH",
        5 => "KeyG",
        6 => "KeyZ",
        7 => "KeyX",
        8 => "KeyC",
        9 => "KeyV",
        11 => "KeyB",
        12 => "KeyQ",
        13 => "KeyW",
        14 => "KeyE",
        15 => "KeyR",
        16 => "KeyY",
        17 => "KeyT",
        18 => "Digit1",
        19 => "Digit2",
        20 => "Digit3",
        21 => "Digit4",
        22 => "Digit6",
        23 => "Digit5",
        25 => "Digit9",
        26 => "Digit7",
        28 => "Digit8",
        29 => "Digit0",
        31 => "KeyO",
        32 => "KeyU",
        34 => "KeyI",
        35 => "KeyP",
        37 => "KeyL",
        38 => "KeyJ",
        40 => "KeyK",
        45 => "KeyN",
        46 => "KeyM",
        _ => "",
    }
}

fn is_usable_char(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(ch) = chars.next() else { return false };
    if chars.next().is_some() {
        return false;
    }
    !ch.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&ch)
}

/// Converts raw macOS `NSEvent` key fields into a DOM-compatible `NativeKeyEvent`.
pub fn build_key_event(
    key_code: u16,
    modifier_flags: usize,
    chars_ignoring_modifiers: Option<&str>,
    chars: Option<&str>,
) -> Option<NativeKeyEvent> {
    let meta_key = (modifier_flags & NS_EVENT_MODIFIER_COMMAND) != 0;
    let ctrl_key = (modifier_flags & NS_EVENT_MODIFIER_CONTROL) != 0;
    let alt_key = (modifier_flags & NS_EVENT_MODIFIER_OPTION) != 0;
    let shift_key = (modifier_flags & NS_EVENT_MODIFIER_SHIFT) != 0;

    let (key, code) = if let Some((k, c)) = named_key(key_code) {
        (k.to_string(), c.to_string())
    } else {
        let raw = chars_ignoring_modifiers
            .filter(|s| is_usable_char(s))
            .or_else(|| chars.filter(|s| is_usable_char(s)))?;
        (raw.to_string(), physical_code(key_code).to_string())
    };

    Some(NativeKeyEvent {
        key,
        code,
        meta_key,
        ctrl_key,
        alt_key,
        shift_key,
    })
}

unsafe fn forward_event(event: *mut AnyObject) {
    if event.is_null() {
        return;
    }
    let ev = &*event;
    let event_type: usize = msg_send![ev, type];
    if event_type != NS_EVENT_TYPE_KEY_DOWN {
        return;
    }
    // AppKit may pass the same NSEvent to both `performKeyEquivalent:` and `keyDown:`.
    let ts: f64 = msg_send![ev, timestamp];
    let bits = ts.to_bits();
    if bits != 0 && LAST_EVENT_TS.swap(bits, Ordering::AcqRel) == bits {
        return;
    }
    let key_code: u16 = msg_send![ev, keyCode];
    let modifier_flags: usize = msg_send![ev, modifierFlags];
    let chars_ign: Option<Retained<NSString>> = msg_send![ev, charactersIgnoringModifiers];
    let chars: Option<Retained<NSString>> = msg_send![ev, characters];
    let chars_ign_str = chars_ign.as_ref().map(|s| s.to_string());
    let chars_str = chars.as_ref().map(|s| s.to_string());
    let Some(payload) = build_key_event(
        key_code,
        modifier_flags,
        chars_ign_str.as_deref(),
        chars_str.as_deref(),
    ) else {
        return;
    };
    if let Some(app) = APP_HANDLE.get() {
        let _ = app.emit_to("main", "native-keydown", payload);
    }
}

unsafe extern "C-unwind" fn key_down(this: &AnyObject, _cmd: Sel, event: *mut AnyObject) {
    forward_event(event);
    if let Some(sup) = SUPER.get() {
        let _: () = msg_send![super(this, sup), keyDown: event];
    }
}

unsafe extern "C-unwind" fn perform_key_equivalent(this: &AnyObject, cmd: Sel, event: *mut AnyObject) -> Bool {
    forward_event(event);
    if let Some(orig) = ORIG_PERFORM_KEY_EQUIV.get() {
        orig(this, cmd, event)
    } else if let Some(sup) = SUPER.get() {
        msg_send![super(this, sup), performKeyEquivalent: event]
    } else {
        Bool::NO
    }
}

/// Installs `keyDown:` and `performKeyEquivalent:` hooks on wry's `WKWebView` subclass once.
pub fn install(webview: *mut c_void, app: tauri::AppHandle) {
    let _ = APP_HANDLE.set(app);
    if webview.is_null() || SUPER.get().is_some() {
        return;
    }
    unsafe {
        let obj = &*(webview as *const AnyObject);
        let cls = obj.class();
        let Some(sup) = cls.superclass() else { return };
        if SUPER.set(sup).is_err() {
            return;
        }
        let cls_mut = cls as *const AnyClass as *mut AnyClass;

        // `WryWebView` inherits `keyDown:` from `WKWebView`, so `class_addMethod` overrides it cleanly.
        let kd_imp: KeyDownFn = key_down;
        let added = objc2::ffi::class_addMethod(
            cls_mut,
            sel!(keyDown:),
            std::mem::transmute::<KeyDownFn, Imp>(kd_imp),
            c"v@:@".as_ptr(),
        );
        if !added.as_bool() {
            eprintln!("iframe_keys: keyDown: already defined on webview class");
        }

        // `WryWebView` defines `performKeyEquivalent:` directly, so replace its IMP and chain to it.
        let pke_imp: PerformKeyEquivFn = perform_key_equivalent;
        let pke_added = objc2::ffi::class_addMethod(
            cls_mut,
            sel!(performKeyEquivalent:),
            std::mem::transmute::<PerformKeyEquivFn, Imp>(pke_imp),
            c"B@:@".as_ptr(),
        );
        if !pke_added.as_bool() {
            let method = objc2::ffi::class_getInstanceMethod(cls_mut, sel!(performKeyEquivalent:));
            if !method.is_null() {
                if let Some(prev) = objc2::ffi::method_setImplementation(
                    method,
                    std::mem::transmute::<PerformKeyEquivFn, Imp>(pke_imp),
                ) {
                    let _ = ORIG_PERFORM_KEY_EQUIV.set(std::mem::transmute::<Imp, PerformKeyEquivFn>(prev));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_cmd_shift_r_and_cmd_r_events() {
        let reply_all = build_key_event(
            15,
            NS_EVENT_MODIFIER_COMMAND | NS_EVENT_MODIFIER_SHIFT,
            Some("R"),
            Some("R"),
        )
        .unwrap();
        assert_eq!(
            reply_all,
            NativeKeyEvent {
                key: "R".into(),
                code: "KeyR".into(),
                meta_key: true,
                ctrl_key: false,
                alt_key: false,
                shift_key: true,
            }
        );

        let reply = build_key_event(15, NS_EVENT_MODIFIER_COMMAND, Some("r"), Some("r")).unwrap();
        assert_eq!(reply.key, "r");
        assert_eq!(reply.code, "KeyR");
        assert!(reply.meta_key);
        assert!(!reply.shift_key);
    }

    #[test]
    fn builds_named_symbol_and_option_events() {
        let sidebar = build_key_event(
            1,
            NS_EVENT_MODIFIER_COMMAND | NS_EVENT_MODIFIER_OPTION,
            Some("s"),
            Some("ß"),
        )
        .unwrap();
        assert_eq!(sidebar.key, "s");
        assert_eq!(sidebar.code, "KeyS");
        assert!(sidebar.meta_key && sidebar.alt_key);

        let hash = build_key_event(20, NS_EVENT_MODIFIER_SHIFT, Some("#"), Some("#")).unwrap();
        assert_eq!(hash.key, "#");
        assert_eq!(hash.code, "Digit3");
        assert!(hash.shift_key);

        let back = build_key_event(51, NS_EVENT_MODIFIER_COMMAND, Some("\x7f"), Some("\x7f")).unwrap();
        assert_eq!(back.key, "Backspace");
        assert_eq!(back.code, "Backspace");
        assert!(back.meta_key);

        let down = build_key_event(125, 0, Some("\u{F701}"), Some("\u{F701}")).unwrap();
        assert_eq!(down.key, "ArrowDown");
        assert_eq!(down.code, "ArrowDown");
    }

    #[test]
    fn ignores_unusable_function_or_control_keys() {
        assert_eq!(build_key_event(122, 0, Some("\u{F704}"), Some("\u{F704}")), None);
        assert_eq!(build_key_event(55, NS_EVENT_MODIFIER_COMMAND, Some(""), Some("")), None);
    }
}

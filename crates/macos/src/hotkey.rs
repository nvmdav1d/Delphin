//! Global hotkey registration via macOS Carbon `RegisterEventHotKey` (no Accessibility permission needed).

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use objc2::MainThreadMarker;

type OSStatus = i32;
type EventTargetRef = *mut c_void;
type EventHandlerCallRef = *mut c_void;
type EventRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;

#[repr(C)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
const CMD_KEY: u32 = 1 << 8;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
const CONTROL_KEY: u32 = 1 << 12;

type EventHandlerUPP = unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        target: EventTargetRef,
        handler: EventHandlerUPP,
        num_types: u32,
        list: *const EventTypeSpec,
        user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> OSStatus;
    fn RegisterEventHotKey(
        hot_key_code: u32,
        hot_key_modifiers: u32,
        hot_key_id: EventHotKeyID,
        target: EventTargetRef,
        options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> OSStatus;
    fn UnregisterEventHotKey(in_hot_key: EventHotKeyRef) -> OSStatus;
}

#[derive(Clone, Copy)]
struct RegisteredHotkey {
    hk_ref: usize,
    key_code: u32,
    modifiers: u32,
}

static HOTKEY_TX: Mutex<Option<smol::channel::Sender<()>>> = Mutex::new(None);
static CURRENT_HOTKEY: Mutex<Option<RegisteredHotkey>> = Mutex::new(None);
static HANDLER_INSTALLED: OnceLock<()> = OnceLock::new();

unsafe extern "C" fn hotkey_callback(
    _next: EventHandlerCallRef,
    _event: EventRef,
    _user_data: *mut c_void,
) -> OSStatus {
    if let Ok(guard) = HOTKEY_TX.try_lock()
        && let Some(tx) = guard.as_ref()
    {
        let _ = tx.try_send(());
    }
    0
}

/// Register a global hotkey (e.g. `"alt-d"`, `"cmd-shift-space"`).
/// Returns a receiver that fires whenever the hotkey is pressed from any app.
pub fn register_global_hotkey(spec: &str) -> Option<smol::channel::Receiver<()>> {
    let (tx, rx) = smol::channel::bounded(8);
    if let Ok(mut guard) = HOTKEY_TX.lock() {
        *guard = Some(tx);
    }
    rebind_global_hotkey(spec).then_some(rx)
}

/// Rebind the global hotkey live (unregisters any previous registration first).
pub fn rebind_global_hotkey(spec: &str) -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Some((key_code, modifiers)) = parse_hotkey(spec) else {
        return false;
    };

    let mut guard = CURRENT_HOTKEY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(prev) = *guard
        && prev.key_code == key_code
        && prev.modifiers == modifiers
    {
        return true;
    }

    unsafe {
        let target = GetApplicationEventTarget();
        if HANDLER_INSTALLED.get().is_none() {
            let event_type = EventTypeSpec {
                event_class: K_EVENT_CLASS_KEYBOARD,
                event_kind: K_EVENT_HOT_KEY_PRESSED,
            };
            let mut handler_ref: EventHandlerRef = std::ptr::null_mut();
            let status = InstallEventHandler(
                target,
                hotkey_callback,
                1,
                &event_type,
                std::ptr::null_mut(),
                &mut handler_ref,
            );
            if status != 0 {
                return false;
            }
            let _ = HANDLER_INSTALLED.set(());
        }

        if let Some(prev) = guard.take() {
            let _ = UnregisterEventHotKey(prev.hk_ref as EventHotKeyRef);
        }
        let hk_id = EventHotKeyID {
            signature: u32::from_be_bytes(*b"DLPH"),
            id: 1,
        };
        let mut hk_ref: EventHotKeyRef = std::ptr::null_mut();
        let status = RegisterEventHotKey(key_code, modifiers, hk_id, target, 0, &mut hk_ref);
        if status != 0 {
            return false;
        }
        *guard = Some(RegisteredHotkey {
            hk_ref: hk_ref as usize,
            key_code,
            modifiers,
        });
    }
    true
}

/// Parse `"alt-d"`, `"ctrl-space"`, `"cmd-shift-t"`, etc. into `(Carbon virtual keycode, Carbon modifier mask)`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut key_code = None;
    let mut is_fn_key = false;
    for raw in spec.split('-') {
        let part = raw.trim().to_ascii_lowercase();
        if part.is_empty() {
            return None;
        }
        match part.as_str() {
            "alt" | "opt" | "option" => mods |= OPTION_KEY,
            "cmd" | "command" | "super" => mods |= CMD_KEY,
            "ctrl" | "control" => mods |= CONTROL_KEY,
            "shift" => mods |= SHIFT_KEY,
            k => {
                if key_code.is_some() {
                    return None;
                }
                is_fn_key = matches!(
                    k,
                    "f1" | "f2"
                        | "f3"
                        | "f4"
                        | "f5"
                        | "f6"
                        | "f7"
                        | "f8"
                        | "f9"
                        | "f10"
                        | "f11"
                        | "f12"
                );
                key_code = Some(mac_keycode(k)?);
            }
        }
    }
    let code = key_code?;
    if mods == 0 && !is_fn_key {
        return None;
    }
    Some((code, mods))
}

fn mac_keycode(key: &str) -> Option<u32> {
    Some(match key {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "equal" | "=" => 24,
        "9" => 25,
        "7" => 26,
        "minus" => 27,
        "8" => 28,
        "0" => 29,
        "rightbracket" | "]" => 30,
        "o" => 31,
        "u" => 32,
        "leftbracket" | "[" => 33,
        "i" => 34,
        "p" => 35,
        "return" | "enter" => 36,
        "l" => 37,
        "j" => 38,
        "quote" | "'" => 39,
        "k" => 40,
        "semicolon" | ";" => 41,
        "backslash" | "\\" => 42,
        "comma" | "," => 43,
        "slash" | "/" => 44,
        "n" => 45,
        "m" => 46,
        "period" | "." => 47,
        "tab" => 48,
        "space" => 49,
        "`" | "grave" => 50,
        "escape" | "esc" => 53,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f3" => 99,
        "f8" => 100,
        "f9" => 101,
        "f11" => 103,
        "f10" => 109,
        "f12" => 111,
        "f1" => 122,
        "f2" => 120,
        "f4" => 118,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alt_d_hotkey() {
        let (code, mods) = parse_hotkey("alt-d").unwrap();
        assert_eq!(code, 2);
        assert_eq!(mods, OPTION_KEY);
        assert_eq!(parse_hotkey("f5"), Some((96, 0)));
    }

    #[test]
    fn rejects_invalid_and_unmodified_hotkeys() {
        assert!(parse_hotkey("foo-d").is_none());
        assert!(parse_hotkey("d").is_none());
        assert!(parse_hotkey("alt-d-x").is_none());
        assert!(parse_hotkey("alt-").is_none());
        assert!(parse_hotkey("").is_none());
    }
}

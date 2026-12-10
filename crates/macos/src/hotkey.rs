//! Global hotkey registration via macOS Carbon `RegisterEventHotKey` (no Accessibility permission needed).

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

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

static HOTKEY_TX: OnceLock<smol::channel::Sender<()>> = OnceLock::new();
static CURRENT_HOTKEY: Mutex<usize> = Mutex::new(0);
static HANDLER_INSTALLED: OnceLock<()> = OnceLock::new();

unsafe extern "C" fn hotkey_callback(
    _next: EventHandlerCallRef,
    _event: EventRef,
    _user_data: *mut c_void,
) -> OSStatus {
    if let Some(tx) = HOTKEY_TX.get() {
        let _ = tx.try_send(());
    }
    0
}

/// Register a global hotkey (e.g. `"alt-d"`, `"cmd-shift-space"`).
/// Returns a receiver that fires whenever the hotkey is pressed from any app.
pub fn register_global_hotkey(spec: &str) -> Option<smol::channel::Receiver<()>> {
    let (tx, rx) = smol::channel::bounded(8);
    let _ = HOTKEY_TX.set(tx);
    rebind_global_hotkey(spec).then_some(rx)
}

/// Rebind the global hotkey live (unregisters any previous registration first).
pub fn rebind_global_hotkey(spec: &str) -> bool {
    let Some((key_code, modifiers)) = parse_hotkey(spec) else {
        return false;
    };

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

        if let Ok(mut guard) = CURRENT_HOTKEY.lock() {
            if *guard != 0 {
                let _ = UnregisterEventHotKey(*guard as EventHotKeyRef);
                *guard = 0;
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
            *guard = hk_ref as usize;
        }
    }
    true
}

/// Parse `"alt-d"`, `"ctrl-space"`, `"cmd-shift-t"`, etc. into `(Carbon virtual keycode, Carbon modifier mask)`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let mut mods = 0u32;
    let mut key_code = None;
    for part in spec.split('-').map(|s| s.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "alt" | "opt" | "option" => mods |= OPTION_KEY,
            "cmd" | "command" | "super" => mods |= CMD_KEY,
            "ctrl" | "control" => mods |= CONTROL_KEY,
            "shift" => mods |= SHIFT_KEY,
            k => key_code = mac_keycode(k),
        }
    }
    Some((key_code?, mods))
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
        "9" => 25,
        "7" => 26,
        "8" => 28,
        "0" => 29,
        "o" => 31,
        "u" => 32,
        "i" => 34,
        "p" => 35,
        "l" => 37,
        "j" => 38,
        "k" => 40,
        "n" => 45,
        "m" => 46,
        "space" => 49,
        "`" | "grave" => 50,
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
    }
}

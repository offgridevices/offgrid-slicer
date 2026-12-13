//! The 3Dconnexion driver's C interface (`3DconnexionClient.framework`,
//! as its published headers `ConnexionClient.h` / `ConnexionClientAPI.h`
//! describe it). This is the only module with `unsafe` code: loading the
//! framework, looking up its functions, and reading the state record the
//! driver hands to the message handler.
#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int, c_uint, c_void};

use crate::Status;

/// Where the driver installs its framework.
const FRAMEWORK: &str = "/Library/Frameworks/3DconnexionClient.framework/3DconnexionClient";

const RTLD_LAZY: c_int = 0x1;
const RTLD_LOCAL: c_int = 0x4;

/// `kConnexionMsgDeviceState`: the four-character code '3dSR'.
const MSG_DEVICE_STATE: c_uint = u32::from_be_bytes(*b"3dSR");
/// `kConnexionCmdHandleButtons` and `kConnexionCmdHandleAxis`.
const CMD_BUTTONS: u16 = 2;
const CMD_AXIS: u16 = 3;
/// `kConnexionClientWildcard` ('****'): with the app's name, the driver
/// sends events while this app is in front.
const CLIENT_WILDCARD: u32 = 0x2A2A_2A2A;
/// `kConnexionClientModeTakeOver`: the app handles the cap itself.
const MODE_TAKE_OVER: u16 = 1;
/// `kConnexionMaskAll` (six axes, eight buttons) and
/// `kConnexionMaskAllButtons`.
const MASK_ALL: u32 = 0x3FFF;
const MASK_ALL_BUTTONS: u32 = 0xFFFF_FFFF;

/// `ConnexionDeviceState`, packed to 2-byte alignment as the header has it.
#[repr(C, packed(2))]
#[derive(Clone, Copy)]
pub(crate) struct DeviceState {
    version: u16,
    client: u16,
    command: u16,
    param: i16,
    value: i32,
    time: u64,
    report: [u8; 8],
    buttons8: u16,
    axis: [i16; 6],
    address: u16,
    buttons: u32,
}

type MessageHandler = extern "C" fn(c_uint, c_uint, *mut c_void);
type DeviceHandler = extern "C" fn(c_uint);
type SetHandlers = extern "C" fn(MessageHandler, DeviceHandler, DeviceHandler, bool) -> i16;
type InstallHandlers = extern "C" fn(MessageHandler, DeviceHandler, DeviceHandler) -> i16;
type Register = extern "C" fn(u32, *const u8, u16, u32) -> u16;
type SetButtonMask = extern "C" fn(u16, u32);

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// Look up `name` in the loaded framework.
fn symbol(handle: *mut c_void, name: &str) -> Option<*mut c_void> {
    let name = CString::new(name).ok()?;
    // SAFETY: `handle` came from a successful dlopen and is never closed;
    // `name` is a valid C string.
    let p = unsafe { dlsym(handle, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

extern "C" fn on_message(_product: c_uint, kind: c_uint, arg: *mut c_void) {
    if kind != MSG_DEVICE_STATE || arg.is_null() {
        return;
    }
    // SAFETY: for this message the driver passes a pointer to a
    // `ConnexionDeviceState`, valid for the call; it is copied out unaligned.
    let s = unsafe { std::ptr::read_unaligned(arg.cast::<DeviceState>()) };
    apply(&s);
}

extern "C" fn on_device(_product: c_uint) {}

/// Take what a state record says.
fn apply(s: &DeviceState) {
    match s.command {
        CMD_AXIS => crate::set_axes(s.axis),
        CMD_BUTTONS => crate::set_buttons(s.buttons),
        _ => {}
    }
}

pub(crate) fn connect(app_name: &str) -> Status {
    let Ok(path) = CString::new(FRAMEWORK) else {
        return Status::NoDriver;
    };
    if !std::path::Path::new(FRAMEWORK).exists() {
        return Status::NoDriver;
    }
    // SAFETY: loading the driver's own framework from its fixed install
    // location; the handle is kept for the life of the app.
    let handle = unsafe { dlopen(path.as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
    if handle.is_null() {
        return Status::Failed("the 3Dconnexion driver could not be loaded".into());
    }
    let result = if let Some(f) = symbol(handle, "SetConnexionHandlers") {
        // SAFETY: the symbol has this signature in ConnexionClientAPI.h.
        let f: SetHandlers = unsafe { std::mem::transmute(f) };
        f(on_message, on_device, on_device, false)
    } else if let Some(f) = symbol(handle, "InstallConnexionHandlers") {
        // SAFETY: the older driver's function, same handlers, no thread flag.
        let f: InstallHandlers = unsafe { std::mem::transmute(f) };
        f(on_message, on_device, on_device)
    } else {
        return Status::Failed("the 3Dconnexion driver is too old".into());
    };
    if result != 0 {
        return Status::Failed(format!("the 3Dconnexion driver refused (error {result})"));
    }
    let Some(register) = symbol(handle, "RegisterConnexionClient") else {
        return Status::Failed("the 3Dconnexion driver is too old".into());
    };
    // SAFETY: the symbol has this signature in ConnexionClientAPI.h.
    let register: Register = unsafe { std::mem::transmute(register) };
    // The name is a Pascal string (length first); the driver keeps the
    // pointer, so it lives for the life of the app.
    let name: &'static [u8] = Box::leak(pascal(app_name).into_boxed_slice());
    let client = register(CLIENT_WILDCARD, name.as_ptr(), MODE_TAKE_OVER, MASK_ALL);
    if client == 0 {
        return Status::Failed("the 3Dconnexion driver did not accept the app".into());
    }
    if let Some(f) = symbol(handle, "SetConnexionClientButtonMask") {
        // SAFETY: the symbol has this signature in ConnexionClientAPI.h.
        let f: SetButtonMask = unsafe { std::mem::transmute(f) };
        f(client, MASK_ALL_BUTTONS);
    }
    Status::Ready
}

/// `name` as a Pascal string: a length byte, then at most 255 bytes.
fn pascal(name: &str) -> Vec<u8> {
    let bytes = &name.as_bytes()[..name.len().min(255)];
    let mut out = Vec::with_capacity(bytes.len() + 1);
    out.push(bytes.len() as u8);
    out.extend_from_slice(bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record's layout matches the header's packing: 48 bytes, the
    /// axes at byte 30 and the 32-bit buttons at byte 44.
    #[test]
    fn device_state_layout_matches_the_header() {
        let _turn = crate::TEST_TURN.lock().unwrap();
        assert_eq!(std::mem::size_of::<DeviceState>(), 48);
        let mut raw = [0u8; 48];
        raw[4..6].copy_from_slice(&CMD_AXIS.to_ne_bytes());
        for (k, v) in [100i16, -200, 300, -50, 60, -70].iter().enumerate() {
            raw[30 + 2 * k..32 + 2 * k].copy_from_slice(&v.to_ne_bytes());
        }
        raw[44..48].copy_from_slice(&5u32.to_ne_bytes());
        // SAFETY: a 48-byte buffer read as the 48-byte packed record.
        let s = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast::<DeviceState>()) };
        let (command, axis, buttons) = (s.command, s.axis, s.buttons);
        assert_eq!(
            (command, axis, buttons),
            (CMD_AXIS, [100, -200, 300, -50, 60, -70], 5)
        );
        apply(&s);
        assert_eq!(crate::state().axes, [100, -200, 300, -50, 60, -70]);
        crate::set_axes([0; 6]);
    }

    #[test]
    fn names_are_pascal_strings() {
        assert_eq!(pascal("offgrid-slicer"), b"\x0eoffgrid-slicer");
        assert_eq!(pascal(&"x".repeat(300)).len(), 256);
    }

    #[test]
    fn the_message_code_is_3dsr() {
        assert_eq!(MSG_DEVICE_STATE, 0x3364_5352);
    }
}

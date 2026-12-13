//! The Windows calls. Each `unsafe` block passes only buffers and structs
//! owned here, with their true sizes, and handles that stay open for the
//! whole call.

#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;

use windows_sys::Win32::Devices::Communication::{
    COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR, PURGE_TXCLEAR, PurgeComm,
    SetCommState, SetCommTimeouts,
};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
};
use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};

/// GetDriveTypeW's answer for a drive one can unplug.
const DRIVE_REMOVABLE: u32 = 2;
/// GetTimeZoneInformation's answers: standard time, daylight saving time.
const TIME_ZONE_ID_STANDARD: u32 = 1;
const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
/// Where Windows lists the serial ports it has.
const SERIALCOMM: &str = r"HARDWARE\DEVICEMAP\SERIALCOMM";

/// `s` as a NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The UTF-16 text in `buf` up to its first NUL.
fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn serial_ports() -> Vec<String> {
    let mut key: HKEY = std::ptr::null_mut();
    let path = wide(SERIALCOMM);
    // SAFETY: `path` is NUL-terminated and outlives the call; `key` is
    // written by the call.
    let opened = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) };
    if opened != ERROR_SUCCESS {
        // No serial port has ever been plugged in: the key does not exist.
        return Vec::new();
    }
    let mut ports = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut name_len = name.len() as u32;
        let mut data = [0u16; 64];
        let mut data_bytes = (data.len() * 2) as u32;
        let mut kind = 0u32;
        // SAFETY: each buffer's length is passed in its own units (name in
        // characters, data in bytes) and both live through the call.
        let r = unsafe {
            RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut data_bytes,
            )
        };
        if r == ERROR_NO_MORE_ITEMS {
            break;
        }
        if r != ERROR_SUCCESS {
            // A value too long for the buffers: not a port name; skip it.
            continue;
        }
        if kind == REG_SZ {
            let chars = (data_bytes as usize / 2).min(data.len());
            let port = from_wide(&data[..chars]);
            if !port.is_empty() {
                ports.push(port);
            }
        }
    }
    // SAFETY: `key` was opened above and is closed once.
    unsafe { RegCloseKey(key) };
    ports
}

pub fn configure_serial(port: &std::fs::File, speed: u32, read_wait_ms: u32) -> io::Result<()> {
    let h = port.as_raw_handle() as HANDLE;
    let check = |ok: i32| {
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    };
    let mut dcb = DCB {
        DCBlength: std::mem::size_of::<DCB>() as u32,
        ..Default::default()
    };
    // SAFETY: `h` is the open port `port` holds; `dcb` is ours, sized above.
    check(unsafe { GetCommState(h, &mut dcb) })?;
    dcb.BaudRate = speed;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    // The flag bits of DCB, as Windows lays them out: fBinary (bit 0),
    // fOutxCtsFlow (bit 2), fDtrControl (bits 4-5, 1 = on),
    // fRtsControl (bits 12-13, 2 = handshake). Everything else off: no
    // parity check, no DSR flow, no XON/XOFF, no character replacement,
    // and errors do not stop the port.
    const BINARY: u32 = 1 << 0;
    const OUTX_CTS_FLOW: u32 = 1 << 2;
    const DTR_ENABLE: u32 = 1 << 4;
    const RTS_HANDSHAKE: u32 = 2 << 12;
    dcb._bitfield = BINARY | OUTX_CTS_FLOW | DTR_ENABLE | RTS_HANDSHAKE;
    // SAFETY: as above.
    check(unsafe { SetCommState(h, &dcb) })?;
    // MAXDWORD for both read intervals with a total constant: a read takes
    // what has arrived at once, or waits up to the constant for the first
    // byte and then returns nothing. Writes do not time out.
    let timeouts = COMMTIMEOUTS {
        ReadIntervalTimeout: u32::MAX,
        ReadTotalTimeoutMultiplier: u32::MAX,
        ReadTotalTimeoutConstant: read_wait_ms,
        WriteTotalTimeoutMultiplier: 0,
        WriteTotalTimeoutConstant: 0,
    };
    // SAFETY: as above.
    check(unsafe { SetCommTimeouts(h, &timeouts) })?;
    // SAFETY: as above.
    check(unsafe { PurgeComm(h, PURGE_RXCLEAR | PURGE_TXCLEAR) })
}

pub fn removable_drives() -> Vec<(String, PathBuf)> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for (i, letter) in ('A'..='Z').enumerate() {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{letter}:\\");
        let root_w = wide(&root);
        // SAFETY: `root_w` is NUL-terminated and outlives the call.
        if unsafe { GetDriveTypeW(root_w.as_ptr()) } != DRIVE_REMOVABLE {
            continue;
        }
        let mut label = [0u16; 261];
        // SAFETY: `label`'s length is passed in characters; the optional
        // outputs are null. A card reader with no card fails here and is
        // left out.
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        if ok == 0 {
            continue;
        }
        let label = from_wide(&label);
        let name = if label.is_empty() {
            format!("{letter}:")
        } else {
            format!("{label} ({letter}:)")
        };
        out.push((name, PathBuf::from(root)));
    }
    out
}

pub fn utc_offset_s() -> Option<i64> {
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: `tz` is ours and written by the call.
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    // UTC = local time + bias (minutes).
    let bias = match id {
        TIME_ZONE_ID_DAYLIGHT => tz.Bias + tz.DaylightBias,
        TIME_ZONE_ID_STANDARD => tz.Bias + tz.StandardBias,
        0 => tz.Bias,
        _ => return None,
    };
    Some(-i64::from(bias) * 60)
}

/// Ask Windows to keep (or stop keeping) the system and display awake for
/// as long as the calling thread runs.
pub fn keep_awake(on: bool) {
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: flags only.
    unsafe { SetThreadExecutionState(flags) };
}

//! Network link to ELEGOO resin printers.
//!
//! - [`discover`] / [`probe`]: find printers (SDCP UDP `M99999` on port 3000,
//!   plus mDNS for ELEGOO's HTTP stack).
//! - [`SdcpClient`]: SDCP V3.0.0 over WebSocket (Saturn 4 Ultra): status,
//!   attributes, files, history, upload, print control, camera URL.
//! - [`StatusWatcher`]: a background thread feeding status to the UI.
//! - [`sdcp_v1`]: the older ELEGOO Wi-Fi (SDCP V1 over MQTT): upload a
//!   file (never starting a print).
//! - [`elegoo5`]: read-only `/info` and `/status` for the HTTP :8080 stack.
//! - [`prusa`]: Prusa SL1 / SL1S: check the printer and upload a file
//!   (never starting a print).
//! - [`others`]: NanoDLP, Mango OS, Photonic3D, Nova3D, Creality Halot and
//!   MKS: discover, check the printer and upload a file (never starting a
//!   print).
//! - [`usb`] and `serial`: printing over USB for printers the computer
//!   drives (G-code over a serial port, layers on the printer's screen).
//! - [`recordings`]: list and download the time-lapse videos an SDCP
//!   printer keeps (reading only).
//! - [`uv_sensor`]: the Mango UV sensor, for measuring the screen's light.
//!
//! Blocking, std-only networking: every operation has a timeout and nothing
//! runs an async runtime.

mod discovery;
pub mod elegoo5;
mod error;
pub mod http;
pub mod others;
pub mod prusa;
pub mod random;
mod rate;
pub mod recordings;
mod sdcp;
pub mod sdcp_v1;
pub mod serial;
mod types;
pub mod usb;
pub mod uv_sensor;
mod watcher;
mod ws;

pub use discovery::{
    DiscoveryOptions, SDCP_DISCOVERY_PORT, broadcast_addresses, discover, discover_with, probe,
    probe_addr,
};
pub use error::{Error, Result};
pub use rate::SendRate;
pub use sdcp::{
    DOCUMENTED_CHUNK, SdcpClient, SdcpEvent, SdcpOptions, UploadPhase, UploadProgress,
    UploadReport, UploadSource, chunk_plan, cmd,
};
pub use types::{
    Attributes, DiscoveredPrinter, FileEntry, HistoryDetail, MachineState, PrintInfo, PrintState,
    PrinterStatus, Protocol, TaskStatus, error_reason_hint, free_name, start_print_ack_meaning,
};
pub use watcher::{StatusWatcher, WatchEvent};

//! Live camera view for ELEGOO SDCP V3 printers (Saturn 4 Ultra).
//!
//! [`CameraFeed::start`] turns the printer's camera on (SDCP Cmd 386),
//! plays its RTSP stream (RTP over the RTSP connection where the server
//! allows it, otherwise UDP, which the Saturn 4 Ultra needs), reassembles the
//! H.264 pictures and decodes them with Apple's hardware decoder
//! (VideoToolbox) into RGBA [`Frame`]s. The UI polls
//! [`CameraFeed::latest`]; stopping tears the stream down and turns the
//! camera off again.
//!
//! Everything except decoding is portable std Rust; decoding is macOS-only
//! and other systems get [`Error::Unsupported`].
//!
//! `unsafe` code is confined to the private `vt` module (VideoToolbox FFI).

mod decode;
mod error;
mod feed;
pub mod h264;
pub mod png;
pub mod rtsp;
pub mod sdp;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod vt;

pub use decode::DecodedImage;
pub use error::{Error, Result};
pub use feed::{CameraFeed, CameraOptions, FeedState, FeedStatus, Frame};

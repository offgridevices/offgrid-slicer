//! Printer file formats: reading, writing and verifying sliced files.

pub mod anet;
pub mod anycubic;
pub mod anycubic_zip;
pub mod bytes;
pub mod chitu;
pub mod creality;
pub mod cxdlpv4;
pub mod error;
pub mod goo;
pub mod images;
pub mod longer;
pub mod makerbase;
pub mod makerbase_v2;
pub mod osf;
pub mod osla;
pub(crate) mod outline;
pub mod png;
pub mod print_file;
pub mod qdt;
pub mod resin_read;
pub mod sparkmaker;
pub mod svgx;
pub mod template_math;
pub mod zips;

pub use error::{FormatError, Result};

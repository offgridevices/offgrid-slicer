use std::fmt;
use std::io;

/// Everything that can go wrong while talking to a printer.
#[derive(Debug)]
pub enum Error {
    /// A socket or file operation failed.
    Io(io::Error),
    /// Nothing arrived in time. The text names the operation.
    Timeout(String),
    /// The printer sent something we cannot use.
    Protocol(String),
    /// An HTTP request returned a non-success status.
    Http { status: u16, body: String },
    /// The printer answered a command with a non-zero `Ack`.
    Rejected {
        cmd: u16,
        ack: i64,
        meaning: Option<&'static str>,
    },
    /// The printer refused an upload chunk.
    Upload(String),
    /// The printer's check of an uploaded file failed (`sdcp/error`).
    FileCheck { code: Option<i64>, detail: String },
    /// The caller's cancel flag was set.
    Cancelled,
    /// The connection to the printer is closed.
    Disconnected,
    /// The caller passed something unusable.
    InvalidInput(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "network or file error: {e}"),
            Error::Timeout(what) => write!(f, "timed out: {what}"),
            Error::Protocol(what) => write!(f, "unexpected reply from printer: {what}"),
            Error::Http { status, body } => write!(f, "printer HTTP error {status}: {body}"),
            Error::Rejected { cmd, ack, meaning } => match meaning {
                Some(m) => write!(f, "printer refused command {cmd}: {m} (Ack {ack})"),
                None => write!(f, "printer refused command {cmd} (Ack {ack})"),
            },
            Error::Upload(what) => write!(f, "upload refused: {what}"),
            Error::FileCheck { code, detail } => match code {
                Some(1) => write!(f, "printer's file check failed: MD5 mismatch ({detail})"),
                Some(2) => write!(f, "printer's file check failed: unknown format ({detail})"),
                _ => write!(f, "printer's file check failed: {detail}"),
            },
            Error::Cancelled => write!(f, "cancelled"),
            Error::Disconnected => write!(f, "connection to the printer was closed"),
            Error::InvalidInput(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Error::Timeout(e.to_string()),
            _ => Error::Io(e),
        }
    }
}

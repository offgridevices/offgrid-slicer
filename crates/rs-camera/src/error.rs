use std::fmt;
use std::io;

/// Everything that can stop the camera feed.
#[derive(Debug)]
pub enum Error {
    /// Hardware video decoding is only implemented on macOS.
    Unsupported(&'static str),
    /// The SDCP link (turning the camera on or off) failed.
    Printer(rs_printer::Error),
    /// A socket operation failed.
    Io(io::Error),
    /// Nothing arrived in time. The text names what was awaited.
    Timeout(String),
    /// The camera server answered an RTSP request with an error status.
    Rtsp {
        method: &'static str,
        status: u16,
        reason: String,
    },
    /// The camera sent something we cannot use.
    Protocol(String),
    /// The video decoder refused the stream (`OSStatus` from VideoToolbox).
    Decoder { what: &'static str, status: i32 },
    /// The camera server closed the connection.
    Disconnected,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "not supported on this system: {what}"),
            Error::Printer(e) => write!(f, "printer: {e}"),
            Error::Io(e) => write!(f, "camera network error: {e}"),
            Error::Timeout(what) => write!(f, "camera timed out: {what}"),
            Error::Rtsp {
                method,
                status: 401,
                ..
            } => write!(
                f,
                "camera asked for a password on {method}; RTSP sign-in is not supported"
            ),
            Error::Rtsp {
                method,
                status,
                reason,
            } => write!(f, "camera refused {method}: {status} {reason}"),
            Error::Protocol(what) => write!(f, "unexpected data from camera: {what}"),
            Error::Decoder { what, status } => {
                write!(f, "video decoder failed to {what} (OSStatus {status})")
            }
            Error::Disconnected => write!(f, "camera closed the connection"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Printer(e) => Some(e),
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Error::Timeout(e.to_string()),
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe => Error::Disconnected,
            _ => Error::Io(e),
        }
    }
}

impl From<rs_printer::Error> for Error {
    fn from(e: rs_printer::Error) -> Self {
        Error::Printer(e)
    }
}

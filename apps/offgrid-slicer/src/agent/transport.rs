//! How agents reach the running app, with only this user allowed in.
//!
//! - macOS and Linux: a Unix socket, `agent.sock`, in the app's settings
//!   folder, which only this user can open (permissions 600).
//! - Windows: a TCP port on 127.0.0.1 only. The app writes the port and a
//!   random key into `agent.json` in its settings folder
//!   (`%APPDATA%\OffGrid Slicer`, which only this user and administrators can
//!   read). A connection must send the key as its first line; the app
//!   answers `ok` and only then takes requests. Anything else is closed.
//!
//! After that the conversation is the same everywhere: one JSON request
//! per line, one JSON answer per line (see `socket.rs`).

use std::path::PathBuf;

#[cfg(unix)]
pub use unix::{Stream, connect, listen};

#[cfg(not(unix))]
pub use keyed::{Stream, connect, listen};

/// The file that says where the app listens: the socket itself on Unix,
/// the port-and-key file elsewhere. The app and `offgrid-slicer mcp` both
/// ask here, so they agree on it.
pub fn address_file() -> Option<PathBuf> {
    let name = if cfg!(unix) {
        "agent.sock"
    } else {
        "agent.json"
    };
    let usual = rs_core::profiles::config_dir()?.join(name);
    Some(fit(usual, &std::env::temp_dir()))
}

/// Longest path a Unix socket takes, in bytes: its address holds 104 on
/// macOS and the BSDs and 108 on Linux, with a closing zero.
#[cfg(unix)]
const SOCKET_PATH_MAX: usize = if cfg!(any(target_os = "linux", target_os = "android")) {
    107
} else {
    103
};

/// `usual`, or when it is too long for a Unix socket (a settings folder
/// deep inside another one), a short name in `temp` (on a Mac, this
/// user's own temporary folder) that is the same for the same `usual`.
#[cfg(unix)]
fn fit(usual: PathBuf, temp: &std::path::Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    if usual.as_os_str().len() <= SOCKET_PATH_MAX {
        return usual;
    }
    // The same build hashes the same path to the same name, and the app
    // and its `mcp` relay are the same program.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    usual.hash(&mut h);
    temp.join(format!("offgrid-slicer-{:016x}.sock", h.finish()))
}

/// The port-and-key file has no length limit.
#[cfg(not(unix))]
fn fit(usual: PathBuf, _temp: &std::path::Path) -> PathBuf {
    usual
}

/// `path` is not in the settings folder: that folder's path was too long.
pub fn is_short_fallback(path: &std::path::Path) -> bool {
    rs_core::profiles::config_dir().is_none_or(|d| !path.starts_with(d))
}

#[cfg(unix)]
mod unix {
    use std::io;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    pub type Stream = UnixStream;

    pub struct Listener(UnixListener);

    /// A connection not yet let in.
    pub struct Incoming(UnixStream);

    /// Listen at `path`. `Ok(None)` when another copy of the app already
    /// answers there.
    pub fn listen(path: &Path) -> Result<Option<Listener>, String> {
        if UnixStream::connect(path).is_ok() {
            return Ok(None);
        }
        // A socket left by a copy of the app that has quit.
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = std::fs::remove_file(path);
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let listener = UnixListener::bind(path).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Ok(Some(Listener(listener)))
    }

    /// Connect to the app listening at `path`.
    pub fn connect(path: &Path) -> io::Result<Stream> {
        UnixStream::connect(path)
    }

    impl Listener {
        pub fn accept(&self) -> io::Result<Incoming> {
            self.0.accept().map(|(s, _)| Incoming(s))
        }
    }

    impl Incoming {
        /// The socket's permissions already decided who may connect.
        pub fn admit(self) -> Option<Stream> {
            Some(self.0)
        }
    }
}

/// The port-and-key connection. Used on Windows; built on every system so
/// its tests run on the Mac too.
#[cfg_attr(unix, allow(dead_code))]
pub(crate) mod keyed {
    use std::io::{self, Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::{Value, json};

    pub type Stream = TcpStream;

    /// How long a new connection has to send its key.
    const KEY_WAIT: Duration = Duration::from_secs(2);
    /// Longest first line taken (the key is 64 characters).
    const LINE_MAX: usize = 128;

    pub struct Listener {
        tcp: TcpListener,
        key: Arc<str>,
    }

    /// A connection not yet let in.
    pub struct Incoming {
        tcp: TcpStream,
        key: Arc<str>,
    }

    /// Listen on a free port of 127.0.0.1 and write it, with a new key, to
    /// `file`. `Ok(None)` when another copy of the app already answers.
    pub fn listen(file: &Path) -> Result<Option<Listener>, String> {
        if connect(file).is_ok() {
            return Ok(None);
        }
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let port = tcp.local_addr().map_err(|e| e.to_string())?.port();
        let mut raw = [0u8; 32];
        rs_printer::random::fill(&mut raw).map_err(|e| e.to_string())?;
        let key: Arc<str> = rs_core::hash::hex(&raw).into();
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = json!({"port": port, "key": &*key, "pid": std::process::id()}).to_string();
        // Written beside, then moved over the old file in one step.
        let part = file.with_extension("json.part");
        std::fs::write(&part, text)
            .and_then(|()| std::fs::rename(&part, file))
            .map_err(|e| e.to_string())?;
        Ok(Some(Listener { tcp, key }))
    }

    /// Connect to the app named in `file` and give it the key.
    pub fn connect(file: &Path) -> io::Result<Stream> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let info: Value = serde_json::from_str(&std::fs::read_to_string(file)?)
            .map_err(|e| bad(&e.to_string()))?;
        let port = info
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .ok_or_else(|| bad("no port"))?;
        let key = info
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("no key"))?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut s = TcpStream::connect_timeout(&addr, KEY_WAIT)?;
        s.set_read_timeout(Some(KEY_WAIT))?;
        s.write_all(format!("{key}\n").as_bytes())?;
        if read_line(&mut s)?.as_deref() != Some("ok") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the app did not take the key",
            ));
        }
        s.set_read_timeout(None)?;
        Ok(s)
    }

    impl Listener {
        pub fn accept(&self) -> io::Result<Incoming> {
            let (tcp, _) = self.tcp.accept()?;
            Ok(Incoming {
                tcp,
                key: self.key.clone(),
            })
        }
    }

    impl Incoming {
        /// The stream, if its first line is the key.
        pub fn admit(mut self) -> Option<Stream> {
            self.tcp.set_read_timeout(Some(KEY_WAIT)).ok()?;
            let line = read_line(&mut self.tcp).ok()??;
            if !same(line.as_bytes(), self.key.as_bytes()) {
                log::warn!("agent connection refused: wrong key");
                return None;
            }
            self.tcp.write_all(b"ok\n").ok()?;
            self.tcp.set_read_timeout(None).ok()?;
            Some(self.tcp)
        }
    }

    /// One line, read a byte at a time so nothing after it is taken from
    /// the stream. `None` at the end of the stream or past `LINE_MAX`.
    fn read_line(s: &mut TcpStream) -> io::Result<Option<String>> {
        let mut line = Vec::new();
        let mut b = [0u8; 1];
        while line.len() <= LINE_MAX {
            if s.read(&mut b)? == 0 {
                return Ok(None);
            }
            if b[0] == b'\n' {
                return Ok(String::from_utf8(line).ok());
            }
            line.push(b[0]);
        }
        Ok(None)
    }

    /// Compare without stopping at the first difference.
    fn same(a: &[u8], b: &[u8]) -> bool {
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::BufRead;

        fn scratch(name: &str) -> std::path::PathBuf {
            let d = std::env::temp_dir().join(format!("rs-keyed-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            d.join("agent.json")
        }

        /// Accept connections in the background, echoing lines back.
        fn serve(l: Listener) {
            std::thread::spawn(move || {
                while let Ok(i) = l.accept() {
                    std::thread::spawn(move || {
                        let Some(s) = i.admit() else { return };
                        let mut out = s.try_clone().unwrap();
                        for line in io::BufReader::new(s).lines().map_while(Result::ok) {
                            out.write_all(format!("{line}\n").as_bytes()).unwrap();
                        }
                    });
                }
            });
        }

        #[test]
        fn the_key_lets_a_client_in_and_requests_flow() {
            let file = scratch("in");
            serve(listen(&file).unwrap().unwrap());
            let mut s = connect(&file).unwrap();
            s.write_all(b"{\"id\":1}\n").unwrap();
            let mut r = io::BufReader::new(s);
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            assert_eq!(line, "{\"id\":1}\n");
            // A second copy of the app sees the first and stays quiet.
            assert!(listen(&file).unwrap().is_none());
        }

        #[test]
        fn a_wrong_key_is_closed_without_an_answer() {
            let file = scratch("wrong");
            serve(listen(&file).unwrap().unwrap());
            let info: Value =
                serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            let port = info["port"].as_u64().unwrap() as u16;
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.write_all(format!("{}\n", "0".repeat(64)).as_bytes())
                .unwrap();
            let mut rest = Vec::new();
            let _ = s.read_to_end(&mut rest);
            assert!(rest.is_empty(), "got {rest:?}");
        }

        #[test]
        fn no_file_or_a_stale_port_means_no_app() {
            let file = scratch("none");
            assert!(connect(&file).is_err());
            // A file left by an app that has quit: its port no longer answers.
            let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = free.local_addr().unwrap().port();
            drop(free);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, json!({"port": port, "key": "k"}).to_string()).unwrap();
            assert!(connect(&file).is_err());
            assert!(listen(&file).unwrap().is_some());
        }
    }
}

#[cfg(all(test, unix))]
mod fit_tests {
    use super::*;

    /// A settings folder deep enough that its socket path is too long
    /// for the system: the app listens at a short, steady name in the
    /// temporary folder instead, and agents reach it there.
    #[test]
    fn a_too_long_socket_path_moves_to_the_temporary_folder() {
        let temp = std::env::temp_dir();
        let short = PathBuf::from("/home/me/.config/OffGrid Slicer/agent.sock");
        assert_eq!(fit(short.clone(), &temp), short);
        let deep = temp
            .join(format!("rs-fit-{}", std::process::id()))
            .join("a-settings-folder-inside-a-long-scratch-folder")
            .join("Library/Application Support/OffGrid Slicer");
        let long = deep.join("agent.sock");
        assert!(long.as_os_str().len() > SOCKET_PATH_MAX);
        let moved = fit(long.clone(), &temp);
        assert!(moved.starts_with(&temp), "{moved:?}");
        assert!(moved.as_os_str().len() <= SOCKET_PATH_MAX, "{moved:?}");
        assert_eq!(fit(long.clone(), &temp), moved, "not the same each time");
        assert_ne!(fit(deep.join("other.sock"), &temp), moved);
        // Listening there works, and a connection gets through.
        let l = listen(&moved).unwrap().expect("nothing else listens there");
        let accepted = std::thread::spawn(move || l.accept().is_ok());
        assert!(connect(&moved).is_ok());
        assert!(accepted.join().unwrap());
        let _ = std::fs::remove_file(&moved);
    }
}

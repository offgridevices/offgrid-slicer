//! `offgrid-slicer mcp`: the Model Context Protocol server AI apps start. It
//! speaks MCP on stdin and stdout and passes each tool call to the running
//! app over the agent socket, opening the app first if it is not running
//! (on the first tool call, never just because an AI app started it), and
//! not while `make install` is replacing the app.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::tools;
use super::transport;

/// Protocol versions this server speaks, newest last.
const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// Serve MCP on stdin and stdout until stdin closes.
pub fn run() {
    let mut app: Option<Connection> = None;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg, &mut app),
            Err(e) => Some(error(Value::Null, -32700, &format!("not JSON: {e}"))),
        };
        if let Some(r) = reply {
            let mut text = r.to_string();
            text.push('\n');
            if out
                .write_all(text.as_bytes())
                .and_then(|()| out.flush())
                .is_err()
            {
                return;
            }
        }
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The answer to one message (none for notifications).
fn handle(msg: &Value, app: &mut Option<Connection>) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match msg
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[VERSIONS.len() - 1]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "offgrid-slicer", "version": env!("CARGO_PKG_VERSION")},
                "instructions": tools::GUIDE,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": tools::catalogue().into_iter().map(|t| json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.schema,
            })).collect::<Vec<_>>()
        }),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            content(call(app, name, args))
        }
        other => return Some(error(id, -32601, &format!("no method {other:?}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// A tool's answer as MCP content: pictures as images, the rest as JSON text.
fn content(answer: Result<Value, String>) -> Value {
    match answer {
        Ok(mut v) => {
            let mut parts = Vec::new();
            if let Some(png) = v.as_object_mut().and_then(|o| o.remove("png_base64")) {
                parts.push(json!({"type": "image", "data": png, "mimeType": "image/png"}));
            }
            parts.push(json!({"type": "text", "text": v.to_string()}));
            json!({"content": parts})
        }
        Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
    }
}

struct Connection {
    reader: BufReader<transport::Stream>,
    writer: transport::Stream,
    next: u64,
}

impl Connection {
    fn open() -> Result<Self, String> {
        let path = transport::address_file().ok_or("no home folder")?;
        let stream = transport::connect(&path).map_err(|e| e.to_string())?;
        Ok(Self {
            reader: BufReader::new(stream.try_clone().map_err(|e| e.to_string())?),
            writer: stream,
            next: 1,
        })
    }

    /// The app's answer, or why there is none.
    fn call(&mut self, method: &str, params: Value) -> Result<Result<Value, String>, Lost> {
        let id = self.next;
        self.next += 1;
        let mut line = json!({"id": id, "method": method, "params": params}).to_string();
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(|e| Lost::Unsent(e.to_string()))?;
        let mut answer = String::new();
        match self.reader.read_line(&mut answer) {
            Ok(0) => return Err(Lost::Unanswered(None)),
            Err(e) => return Err(Lost::Unanswered(Some(e.to_string()))),
            Ok(_) => {}
        }
        let v: Value =
            serde_json::from_str(&answer).map_err(|e| Lost::Unanswered(Some(e.to_string())))?;
        Ok(match v.get("error") {
            Some(e) => Err(e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("failed")
                .to_string()),
            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
        })
    }
}

/// Why a request got no answer.
enum Lost {
    /// It never reached the app (which had quit since the last call).
    Unsent(String),
    /// The app had it, then closed or broke off before answering: it may
    /// have acted, as when the click was "Don't save" on closing.
    Unanswered(Option<String>),
}

/// Run a tool in the app, opening the app if needed. A request is sent
/// again only if it never reached the app, so nothing is done twice.
fn call(app: &mut Option<Connection>, name: &str, args: Value) -> Result<Value, String> {
    for attempt in 0..2 {
        if app.is_none() {
            *app = Some(connect()?);
        }
        let c = app.as_mut().expect("connected above");
        match c.call(name, args.clone()) {
            Ok(answer) => return answer,
            // The app quit since the last call: open it again, once.
            Err(Lost::Unsent(e)) if attempt == 0 => {
                log::warn!("lost the app ({e}); reconnecting");
                eprintln!("offgrid-slicer mcp: {e}; reconnecting");
                *app = None;
            }
            Err(Lost::Unsent(e)) => return Err(e),
            Err(Lost::Unanswered(e)) => {
                *app = None;
                return Err(e.map_or_else(
                    || super::CLOSED.to_string(),
                    |e| format!("{} ({e})", super::CLOSED),
                ));
            }
        }
    }
    Err("could not reach the app".into())
}

/// Connect to the running app, opening it first if it is not running.
fn connect() -> Result<Connection, String> {
    connect_with(Connection::open, install_lock().as_deref(), open_app)
}

/// [`connect`] with its parts: `reach` the running app; else, unless
/// `make install` holds `lock`, `open` it and reach it once it is up.
fn connect_with<C>(
    reach: impl Fn() -> Result<C, String>,
    lock: Option<&Path>,
    open: impl FnOnce() -> Result<(), String>,
) -> Result<C, String> {
    if let Ok(c) = reach() {
        return Ok(c);
    }
    if lock.is_some_and(installing) {
        return Err(INSTALLING.to_string());
    }
    open()?;
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        match reach() {
            Ok(c) => return Ok(c),
            Err(e) if Instant::now() >= until => {
                return Err(format!("OffGrid Slicer did not start: {e}"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// The answer while `make install` runs: opening the app then would stop it.
const INSTALLING: &str = "OffGrid Slicer is being installed (make install is replacing the app), so it was not opened: try again in a minute, when the install has finished.";

/// Where `make install` marks that it runs (`install_lock` in
/// scripts/install-lib.sh): its process number, in the settings folder's
/// `installing`, or in `OFFGRID_SLICER_INSTALL_LOCK` when that is set.
fn install_lock() -> Option<PathBuf> {
    match std::env::var_os("OFFGRID_SLICER_INSTALL_LOCK") {
        Some(p) if !p.is_empty() => Some(p.into()),
        _ => rs_core::profiles::config_dir().map(|d| d.join("installing")),
    }
}

/// Whether a running `make install` holds `lock`: the number in it is a
/// running install script's. A mark left by one stopped by force (its
/// number gone, or since given to another program) holds nothing.
fn installing(lock: &Path) -> bool {
    std::fs::read_to_string(lock)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(install_running)
}

/// Whether process `pid` is an install script (`.../install.sh`).
#[cfg(unix)]
fn install_running(pid: u32) -> bool {
    Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .is_ok_and(|o| {
            o.status.success() && String::from_utf8_lossy(&o.stdout).contains("install.sh")
        })
}

/// The Windows installer marks nothing.
#[cfg(not(unix))]
fn install_running(_: u32) -> bool {
    false
}

/// Open the app this command belongs to.
fn open_app() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe
        .ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"));
    let started = match bundle {
        Some(b) => Command::new("/usr/bin/open").arg(b).status().map(|_| ()),
        None => Command::new(&exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ()),
    };
    started.map_err(|e| format!("could not open OffGrid Slicer: {e}"))
}

/// Standard base64 with padding.
pub fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While `make install` runs, a tool call finds the app closed and
    /// does not open it; a mark no running install holds is ignored; an
    /// app already open is reached as ever.
    #[cfg(unix)]
    #[test]
    fn the_app_is_not_opened_while_make_install_runs() {
        let dir = std::env::temp_dir().join(format!("rs-mcp-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("installing");
        let closed = || Err::<(), String>("not running".into());
        let opened = std::cell::Cell::new(0);
        let open = || {
            opened.set(opened.get() + 1);
            Err("opened (stand-in)".to_string())
        };
        let try_now = || connect_with(closed, Some(&lock), open);

        // No install: the app is opened.
        assert_eq!(try_now(), Err("opened (stand-in)".into()));
        assert_eq!(opened.get(), 1);

        // An install script running, its number in the mark: not opened.
        let script = dir.join("install.sh");
        std::fs::write(&script, "sleep 30\n").unwrap();
        let mut install = Command::new("/bin/sh").arg(&script).spawn().unwrap();
        std::fs::write(&lock, format!("{}\n", install.id())).unwrap();
        assert_eq!(try_now(), Err(INSTALLING.into()));
        assert_eq!(opened.get(), 1, "not opened while installing");
        // The app already open is reached, install or not.
        assert_eq!(connect_with(|| Ok(()), Some(&lock), open), Ok(()));

        // The install stopped by force, its mark left: opened.
        install.kill().unwrap();
        install.wait().unwrap();
        assert_eq!(try_now(), Err("opened (stand-in)".into()));
        assert_eq!(opened.get(), 2, "a stale mark is ignored");

        // A number now another program's (this test's), or no number.
        for text in [std::process::id().to_string(), "not a number".into()] {
            std::fs::write(&lock, text).unwrap();
            try_now().unwrap_err();
        }
        assert_eq!(opened.get(), 4, "only an install script's number holds");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn mcp_lists_tools_and_answers_notifications_with_nothing() {
        let mut none = None;
        let init = handle(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {"protocolVersion": "2025-06-18"}}),
            &mut none,
        )
        .expect("answer");
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(
            handle(
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                &mut none
            )
            .is_none()
        );
        let list = handle(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            &mut none,
        )
        .expect("answer");
        let tools = list["result"]["tools"].as_array().expect("tools");
        assert!(tools.iter().any(|t| t["name"] == "click"));
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
        let bad = handle(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "nope"}),
            &mut none,
        )
        .expect("answer");
        assert_eq!(bad["error"]["code"], -32601);
    }

    #[test]
    fn pictures_become_image_content() {
        let c = content(Ok(json!({"width": 2, "png_base64": "AAAA"})));
        assert_eq!(c["content"][0]["type"], "image");
        assert_eq!(c["content"][1]["text"], "{\"width\":2}");
        let e = content(Err("no".into()));
        assert_eq!(e["isError"], true);
    }
}

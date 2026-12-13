//! What agents talk to: the connection in `transport.rs` (a socket only
//! this user can open, or on Windows a local port with a key). One JSON
//! request per line,
//! `{"id": …, "method": "click", "params": {…}}`, answered with one line,
//! `{"id": …, "result": …}` or `{"id": …, "error": {"message": …}}`.

use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};

use eframe::egui;
use serde_json::{Value, json};

use super::transport::{self, Stream};
use super::{Agent, Listening, Shared};

/// Take requests in the background. Does nothing if another copy of the
/// app already answers. Says where agents connect, or why they cannot.
pub fn listen(shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Listening {
    let Some(path) = transport::address_file() else {
        return Listening::Failed("no home folder".into());
    };
    let listener = match transport::listen(&path) {
        Ok(Some(l)) => l,
        Ok(None) => {
            log::warn!("agent socket in use by another OffGrid Slicer");
            return Listening::Elsewhere;
        }
        Err(e) => {
            log::error!("agent socket {}: {e}", path.display());
            return Listening::Failed(e);
        }
    };
    let short = transport::is_short_fallback(&path);
    if short {
        log::warn!(
            "agent socket at {}: the settings folder's path is too long for a socket",
            path.display()
        );
    }
    let spawned = std::thread::Builder::new()
        .name("agent socket".into())
        .spawn(move || {
            loop {
                let incoming = match listener.accept() {
                    Ok(i) => i,
                    Err(e) => {
                        // Skipped, as before; a pause so a lasting error
                        // does not spin.
                        log::debug!("agent socket accept: {e}");
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }
                };
                let (shared, ctx) = (shared.clone(), ctx.clone());
                let _ = std::thread::Builder::new()
                    .name("agent".into())
                    .spawn(move || {
                        if let Some(stream) = incoming.admit() {
                            serve(stream, &shared, &ctx);
                        }
                    });
            }
        });
    if let Err(e) = spawned {
        log::error!("agent socket: {e}");
        return Listening::Failed(e.to_string());
    }
    if short {
        Listening::Short(path)
    } else {
        Listening::At(path)
    }
}

/// Answer one connection's requests in turn.
fn serve(stream: Stream, shared: &Mutex<Shared>, ctx: &egui::Context) {
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        if line.trim().is_empty() {
            continue;
        }
        let answer = answer(&line, shared, ctx);
        let mut text = answer.to_string();
        text.push('\n');
        if out.write_all(text.as_bytes()).is_err() {
            return;
        }
    }
}

fn answer(line: &str, shared: &Mutex<Shared>, ctx: &egui::Context) -> Value {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({"id": null, "error": {"message": format!("not JSON: {e}")}}),
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return json!({"id": id, "error": {"message": "no method"}});
    };
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
    let rx = Agent::submit(shared, method, params);
    ctx.request_repaint();
    match rx.recv() {
        Ok(Ok(result)) => json!({"id": id, "result": result}),
        Ok(Err(message)) => json!({"id": id, "error": {"message": message}}),
        Err(_) => json!({"id": id, "error": {"message": super::CLOSED}}),
    }
}

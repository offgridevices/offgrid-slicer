//! The printer's recordings for agents: `list_recordings` answers with the
//! list the Recordings section shows; `download_recording` does what its
//! Download, Download all, Cancel and Change… do. Reading only: nothing on
//! the printer is deleted, started or changed. In English, as every agent
//! tool.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::{Value, json};

use super::Pace;
use super::tools::Step;
use crate::app::App;
use crate::recordings::{self, RowState};

/// The printer chosen, or why there is none.
fn chosen(app: &App) -> Result<(), String> {
    if app.printer_ui.selected.is_none() {
        Err("no printer is chosen: pick one on the printer screen (or find it there) first".into())
    } else {
        Ok(())
    }
}

/// How long a call waits for a printer just chosen (or just found, at
/// start) to answer its first history read.
const FIRST_READ: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(15)
};

/// History, sizes and lengths read. Just after the app starts it is still
/// looking for printers (it chooses the one it finds), and then the
/// printer is chosen but not yet asked: an empty list then means "not
/// yet", so wait for the search, and for the first history read for
/// `FIRST_READ` at most.
fn settled(app: &App, since: Instant) -> bool {
    let p = &app.printer_ui;
    if p.selected.is_none() {
        return !p.is_discovering();
    }
    !p.history_loading()
        && !p.recordings.loading()
        && (p.history_read || since.elapsed() >= FIRST_READ)
}

/// Said when the printer has not answered yet, so an empty list is not
/// taken for "no recordings".
const CONNECTING: &str =
    "the printer has not answered yet: the list may be incomplete; call again in a moment";

/// `list_recordings`: once the history and the videos' sizes are read.
pub fn list() -> Step {
    let since = Instant::now();
    Step::Wait(
        Duration::from_secs(30),
        Pace::Poll,
        Box::new(move |app, ctx| {
            if !settled(app, since) {
                ctx.request_repaint();
                return None;
            }
            // With no printer, a Phrozen printer's note still answers.
            let mut out = recordings::json(&app.printer_ui);
            if app.printer_ui.selected.is_some() && !app.printer_ui.history_read {
                out["connecting"] = json!(CONNECTING);
            }
            Some(Ok(out))
        }),
    )
}

/// The task ids `p` names: `all`, a print file or saved name (any case;
/// the newest recording of it), a task id, or an item number from 1.
fn which(app: &App, p: &Value) -> Result<Vec<String>, String> {
    let list = recordings::list(&app.printer_ui);
    if p.get("all").and_then(Value::as_bool) == Some(true) {
        return Ok(list.into_iter().map(|x| x.task_id).collect());
    }
    if let Some(n) = p.get("item").and_then(Value::as_u64) {
        return list
            .get((n as usize).wrapping_sub(1))
            .map(|x| vec![x.task_id.clone()])
            .ok_or_else(|| format!("no recording {n}: there are {}", list.len()));
    }
    let Some(name) = p.get("name").and_then(Value::as_str) else {
        return Err("give name, item or all: true (list_recordings lists them)".into());
    };
    let same = |a: &str| a.trim().eq_ignore_ascii_case(name.trim());
    list.iter()
        .find(|x| same(&x.task_id) || same(&recordings::file_name(x)) || same(&x.print_file))
        .map(|x| vec![x.task_id.clone()])
        .ok_or_else(|| format!("no recording named {name:?}; list_recordings lists them"))
}

/// `download_recording`.
pub fn download(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    if let Some(dir) = p.get("folder").and_then(Value::as_str) {
        let dir = PathBuf::from(dir.trim());
        if !dir.is_absolute() {
            return Step::Done(Err("folder must be a full path".into()));
        }
        recordings::set_folder(app, dir);
    }
    if p.get("cancel").and_then(Value::as_bool) == Some(true) {
        let was = recordings::cancel(&mut app.printer_ui);
        return Step::Done(Ok(json!({ "cancelled": was })));
    }
    let asked = ["all", "item", "name"].iter().any(|k| p.get(*k).is_some());
    if !asked {
        return Step::Done(Ok(recordings::json(&app.printer_ui)));
    }
    let wait = p.get("wait").and_then(Value::as_bool).unwrap_or(true);
    let secs = p
        .get("timeout_s")
        .and_then(Value::as_f64)
        .unwrap_or(600.0)
        .clamp(1.0, 7200.0);
    let p = p.clone();
    let ctx = ctx.clone();
    // The list and the sizes first, so Download all skips what is saved.
    let mut started: Option<Vec<String>> = None;
    let mut skipped: Vec<String> = Vec::new();
    let since = Instant::now();
    Step::Wait(
        Duration::from_secs_f64(secs + 30.0),
        Pace::Poll,
        Box::new(move |app, _| {
            if started.is_none() {
                if !settled(app, since) {
                    ctx.request_repaint();
                    return None;
                }
                if let Err(e) = chosen(app) {
                    return Some(Err(e));
                }
                let ids = match which(app, &p) {
                    Ok(ids) => ids,
                    Err(e) => return Some(Err(e)),
                };
                if let Err(e) = recordings::start(&mut app.printer_ui, &ctx, &ids) {
                    return Some(Err(e));
                }
                // Those already in the folder were skipped.
                let queued = app
                    .printer_ui
                    .recordings
                    .batch
                    .as_ref()
                    .map(|b| b.ids.clone())
                    .unwrap_or_default();
                skipped = ids.into_iter().filter(|id| !queued.contains(id)).collect();
                started = Some(queued);
                if !wait {
                    return Some(Ok(recordings::json(&app.printer_ui)));
                }
            }
            if app.printer_ui.recordings.batch.is_some() {
                ctx.request_repaint();
                return None;
            }
            let ids = started.as_deref().unwrap_or_default();
            let r = &app.printer_ui.recordings;
            let mut saved = Vec::new();
            let mut failed = Vec::new();
            let mut not_done = Vec::new();
            for id in ids {
                match r.state(id) {
                    RowState::Saved(f) => {
                        saved.push(json!({"task_id": id, "saved_as": f.display().to_string()}))
                    }
                    RowState::Failed(e) => failed.push(json!({"task_id": id, "error": e})),
                    _ => not_done.push(json!(id)),
                }
            }
            let mut out = recordings::json(&app.printer_ui);
            out["saved"] = json!(saved);
            out["failed"] = json!(failed);
            out["not_downloaded"] = json!(not_done);
            out["already_in_folder"] = json!(skipped);
            if let Some((m, _)) = &app.message {
                out["message"] = json!(m);
            }
            Some(Ok(out))
        }),
    )
}

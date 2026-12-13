//! The brief "Check before printing" copies for an AI assistant: every
//! problem the Preview card lists, which have a one-click fix, the
//! settings that bear on them, and how to mend them with the app's own
//! agent tools. The card's "Copy for AI" button and the agent tool
//! `print_check_brief` both give this text, so they never drift apart.
//!
//! Plain text in English around the problems' own sentences (as the card
//! shows them). Names only: the project's, the models', the printer and
//! resin profiles'; never a file path, an address or anything personal.

use crate::app::App;
use crate::panels::PrintCheck;
use crate::print_fixes::Fix;
use rs_scene::ObjectKind;

/// The brief for the plate as it is now.
pub fn brief(app: &mut App) -> String {
    let checks = crate::panels::print_checks(app);
    write(app, &checks)
}

/// The brief for `checks`, as the card lists them.
pub fn write(app: &App, checks: &[PrintCheck]) -> String {
    let mut out = Vec::<String>::new();
    out.push(format!(
        "OffGrid Slicer: \"Check before printing\" found {} problem(s) on this plate. \
         Please fix them; the app's own tools for that are named at the end.",
        checks.len()
    ));
    out.push(String::new());
    out.push(format!("Project: {}", crate::panels::print_stem(app)));
    out.push(String::new());
    out.push(r"Problems, as the Preview step lists them:".into());
    for (k, c) in checks.iter().enumerate() {
        out.push(format!("{}. {}", k + 1, c.text));
        out.push(match c.fix {
            Some(f) => format!(
                "   One-click fix: {} (the \"{}\" button; repair_print_problems fix \"{}\")",
                what_it_does(f),
                f.button(),
                f.id()
            ),
            None => {
                r"   No one-click fix: change the plate or a setting as the sentence says.".into()
            }
        });
    }
    out.push(String::new());
    out.extend(settings(app));
    out.push(String::new());
    out.extend(models(app));
    out.push(String::new());
    out.extend(how_to(checks));
    out.join("\n")
}

/// What a one-click fix does, in a few words.
fn what_it_does(f: Fix) -> &'static str {
    match f {
        Fix::Stacked => r"removes the copied supports",
        Fix::Through => {
            r"routes the supports again clear of the model, or removes them where no way down is clear"
        }
        Fix::Pockets => r"drills a drain hole into each closed pocket and suction cup",
        Fix::Arrange => r"packs every model on the plate so all of it fits",
    }
}

/// The settings that bear on what the check looks at: the printer and
/// resin profiles, the layers, the raft, the supports and the inside.
fn settings(app: &App) -> Vec<String> {
    let r = &app.resin;
    let raft = &app.supports.raft;
    let mut out = vec![r"Settings in use:".to_string()];
    out.push(format!("- Printer profile: {}", app.printer.name));
    out.push(format!(
        "- Resin profile: {}",
        format!("{} {}", r.brand, r.name).trim()
    ));
    out.push(format!(
        "- Layer height: {} mm; normal exposure {} s",
        num(r.normal.layer_height_um / 1000.0, 3),
        num(r.normal.exposure_s, 2)
    ));
    out.push(format!(
        "- Bottom layers: {} at {} s, then {} transition layer(s)",
        r.bottom_layer_count,
        num(r.bottom.exposure_s, 2),
        r.transition_layer_count
    ));
    out.push(if raft.enabled {
        // The raft's type as the app names it (its stored kind if unknown).
        let shape =
            rs_supports::RaftShape::parse(&raft.kind).map_or(raft.kind.as_str(), |k| k.label());
        format!("- Raft: on ({shape}, {} mm)", num(raft.size, 2))
    } else {
        r"- Raft: off".into()
    });
    out.push(format!(
        "- Support preset: {}",
        crate::support_presets::in_use(app).unwrap_or_else(|| r"(changed from any preset)".into())
    ));
    out.push(format!(
        "- Supports on the plate: {}",
        app.scene.supports.len()
    ));
    out.push(format!(
        "- Inside of hollow or walled models (Print settings, Inside): {:?}",
        app.settings.prefs.effects.interior
    ));
    out
}

/// Each model by name, with its size and its supports.
fn models(app: &App) -> Vec<String> {
    let models: Vec<_> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .collect();
    let mut out = vec![format!("Models on the plate ({}):", models.len())];
    for o in models {
        let bb = o.world_bounds();
        let size = bb.max - bb.min;
        let key = crate::supports::obj_key(o.id);
        let supports = app
            .scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
            .count();
        out.push(format!(
            "- {}: {} x {} x {} mm, {} support(s){}",
            o.name,
            num(size.x, 1),
            num(size.y, 1),
            num(size.z, 1),
            supports,
            if o.hollow_inner.is_some() {
                r", hollow"
            } else {
                ""
            }
        ));
    }
    out
}

/// How an AI connected to the app's MCP server mends them.
fn how_to(checks: &[PrintCheck]) -> Vec<String> {
    let fixes: Vec<&str> = checks.iter().filter_map(|c| c.fix).map(Fix::id).collect();
    let mut out = vec![
        r"How to fix this with OffGrid Slicer's tools (its MCP server):".to_string(),
        r#"1. get_state: print_problems lists these problems as they are now, print_fixes those with a one-click fix."#.into(),
    ];
    let mut n = 2;
    if !fixes.is_empty() {
        out.push(format!(
            "{n}. repair_print_problems with {{\"fixes\": [{}]}} mends those, as one step that Undo reverses.",
            fixes
                .iter()
                .map(|f| format!("\"{f}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        n += 1;
    }
    if checks.iter().any(|c| c.fix.is_none()) {
        out.push(format!(
            "{n}. For the others: search_settings finds a setting by name and set_value changes it; \
             get_settings gives every printer and resin value; get_supports lists the supports and \
             move_support moves one; support_presets picks a support preset; check_model checks a \
             model's mesh."
        ));
        n += 1;
    }
    out.push(format!(
        "{n}. Then press_key with keys \"Tab\" (or click \"2  Preview\") to slice again, wait_until_idle, and get_state: \
         print_problems is empty once everything is mended."
    ));
    out
}

/// `v` with at most `places` decimals, trailing zeros dropped.
fn num(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::num;

    #[test]
    fn numbers_drop_trailing_zeros() {
        assert_eq!(num(0.05, 3), "0.05");
        assert_eq!(num(2.0, 2), "2");
        assert_eq!(num(-0.0001, 2), "0");
        assert_eq!(num(120.0, 1), "120");
    }
}

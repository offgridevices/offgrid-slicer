//! Local users: each person using OffGrid Slicer on this Mac keeps their own
//! preferences, printer and resin profiles, support presets and recovery
//! copy, with no account and nothing online. The configuration folder itself is the first user;
//! others live in `users/<name>/` inside it, and `active-user.json` says
//! whose settings open.

use crate::i18n::tr;
use std::path::{Path, PathBuf};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::settings_ui::{SettingsUi, write_atomic};
use crate::ui_kit::{Button, Radio, Text, TextField};

/// The user whose settings are the configuration folder itself.
pub const FIRST_USER: &str = "Main";
const USERS_DIR: &str = "users";
const ACTIVE_FILE: &str = "active-user.json";
/// Longest user name.
const MAX_NAME: usize = 40;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Active {
    /// `None` for the first user.
    name: Option<String>,
}

/// A user name as typed, if it can be one: letters, digits, spaces, `-`
/// and `_`, not empty, and not the first user's name.
pub fn clean_name(typed: &str) -> Result<String, String> {
    let name = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(crate::i18n::tr("Type a name").to_string());
    }
    if name.chars().count() > MAX_NAME {
        return Err(crate::i18n::trf("Use at most {} characters", &[&MAX_NAME]));
    }
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        return Err(crate::i18n::tr("Use letters, digits, spaces, - or _").to_string());
    }
    if name.eq_ignore_ascii_case(FIRST_USER) {
        return Err(crate::i18n::trf("{} is already a user", &[&tr(FIRST_USER)]));
    }
    Ok(name)
}

/// The other users, by name.
pub fn list(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join(USERS_DIR)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| clean_name(n).as_deref() == Ok(n.as_str()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The active user (`None`: the first user). A user whose folder is gone
/// falls back to the first.
pub fn active(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(ACTIVE_FILE)).ok()?;
    let a: Active = serde_json::from_str(&text).ok()?;
    a.name.filter(|n| list(root).contains(n))
}

/// The configuration folder of `user` (`None`: the first user).
pub fn dir_for(root: &Path, user: Option<&str>) -> PathBuf {
    match user {
        None => root.to_path_buf(),
        Some(n) => root.join(USERS_DIR).join(n),
    }
}

fn set_active(root: &Path, user: Option<&str>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(&Active {
        name: user.map(str::to_string),
    })
    .map_err(|e| e.to_string())?
        + "\n";
    write_atomic(&root.join(ACTIVE_FILE), text.as_bytes())
}

/// Make a new user's folder; their settings start from the defaults.
pub fn create(root: &Path, typed: &str) -> Result<String, String> {
    let name = clean_name(typed)?;
    if list(root).iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        return Err(crate::i18n::trf("{} is already a user", &[&name]));
    }
    let dir = dir_for(root, Some(&name));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(name)
}

/// The configuration folder the app opens with.
pub fn startup_dir(root: Option<PathBuf>) -> Option<PathBuf> {
    root.map(|r| {
        let user = active(&r);
        dir_for(&r, user.as_deref())
    })
}

/// The Users window.
#[derive(Default)]
pub struct UsersUi {
    pub open: bool,
    /// Name typed for a new user.
    new_name: String,
    error: Option<String>,
}

/// Leave the current user cleanly and open `user`'s settings. The open
/// project stays.
pub fn switch(app: &mut App, root: &Path, user: Option<&str>) -> Result<(), String> {
    crate::settings_ui::clean_exit(app);
    set_active(root, user)?;
    app.settings = SettingsUi::new(Some(dir_for(root, user)));
    // That user's support presets, before their remembered preset is
    // looked up among them.
    app.support_presets = Default::default();
    crate::settings_ui::use_default_profiles(app);
    crate::settings_ui::startup(app);
    app.message = Some((
        crate::i18n::trf(
            "Now using {}'s settings",
            &[&user.unwrap_or(tr(FIRST_USER))],
        ),
        false,
    ));
    Ok(())
}

/// The Users window (Settings › Users…).
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.users.open {
        return;
    }
    let Some(root) = rs_core::profiles::config_dir() else {
        return;
    };
    window_in(app, ctx, &root);
}

pub(crate) fn window_in(app: &mut App, ctx: &egui::Context, root: &Path) {
    let mut open = true;
    let mut pick: Option<Option<String>> = None;
    let current = active(root);
    egui::Window::new(tr("Users"))
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(Text::muted(tr(
                "Each user has their own settings, printer and resin profiles and \
                     support presets. The open project stays when you switch.",
            )));
            ui.add_space(4.0);
            let others = list(root);
            for name in std::iter::once(None).chain(others.iter().map(|n| Some(n.as_str()))) {
                let label = name.unwrap_or(tr(FIRST_USER));
                if Radio::words(current.as_deref() == name, label)
                    .show(ui)
                    .clicked()
                    && current.as_deref() != name
                {
                    pick = Some(name.map(str::to_string));
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let r = TextField::new(&mut app.users.new_name)
                    .hint("New user's name")
                    .width(180.0)
                    .show(ui)
                    .accessible_name(tr("New user's name"));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if Button::new("Add").show(ui).clicked() || enter {
                    match create(root, &app.users.new_name) {
                        Ok(n) => {
                            app.users.new_name.clear();
                            app.users.error = None;
                            pick = Some(Some(n));
                        }
                        Err(e) => app.users.error = Some(e),
                    }
                }
            });
            if let Some(e) = &app.users.error {
                ui.label(Text::warn(e));
            }
        });
    app.users.open = open;
    if let Some(user) = pick
        && let Err(e) = switch(app, root, user.as_deref())
    {
        app.message = Some((crate::i18n::trf("Could not switch user: {}", &[&e]), true));
    }
}

/// "Users…" in the Settings menu, with whose settings are open.
pub fn menu_item(app: &mut App, ui: &mut egui::Ui) {
    let who = rs_core::profiles::config_dir()
        .and_then(|r| active(&r))
        .unwrap_or_else(|| tr(FIRST_USER).to_string());
    // The person whose settings are in use, on the right where a
    // shortcut would be.
    if crate::menus::Item::new(tr("Users…"))
        .key(who)
        .show(ui)
        .on_hover_text(tr("Separate settings for each person using this Mac"))
        .clicked()
    {
        ui.close();
        app.users.open = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs-users-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Each user keeps their own resin; switching back brings it back, and
    /// the open project stays.
    #[test]
    fn switching_users_swaps_their_settings_not_the_project() {
        let root = scratch("switch");
        let mut tough = rs_core::resin::fixture_abs_like_v3_black_50um();
        tough.name = "Tough".into();
        tough.normal.exposure_s = 2.9;
        tough.save(&root.join("resins/Tough.json")).unwrap();
        let prefs = crate::settings_ui::Preferences {
            resin: Some(crate::settings_ui::ProfileRef::User("Tough.json".into())),
            ..Default::default()
        };
        prefs.save(&root).unwrap();
        let mut app = App::bare(None, SettingsUi::new(startup_dir(Some(root.clone()))));
        crate::settings_ui::startup(&mut app);
        assert_eq!(app.resin, tough);
        let block = app.add_mesh(
            "block",
            rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(5.0, 5.0, 5.0)),
            None,
        );

        let sam = create(&root, "Sam").unwrap();
        switch(&mut app, &root, Some(&sam)).unwrap();
        assert_eq!(app.settings.dir(), Some(root.join("users/Sam").as_path()));
        assert_ne!(app.resin, tough, "Sam starts from the defaults");
        assert_eq!(app.resin, rs_core::resin::fixture_abs_like_v3_black_50um());
        assert!(app.scene.object(block).is_some(), "the project stays");
        assert_eq!(
            startup_dir(Some(root.clone())),
            Some(root.join("users/Sam"))
        );

        switch(&mut app, &root, None).unwrap();
        assert_eq!(app.resin, tough);
        assert_eq!(startup_dir(Some(root.clone())), Some(root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(clean_name("  Sam   Lee ").unwrap(), "Sam Lee");
        assert!(clean_name("").is_err());
        assert!(clean_name("../x").is_err());
        assert!(clean_name("main").is_err());
        assert!(clean_name(&"a".repeat(41)).is_err());
    }

    #[test]
    fn users_are_made_listed_and_chosen() {
        let root = scratch("list");
        assert_eq!(startup_dir(Some(root.clone())), Some(root.clone()));
        assert_eq!(create(&root, "Sam").unwrap(), "Sam");
        assert!(
            create(&root, "sam").is_err(),
            "names differ by more than case"
        );
        create(&root, "Alex").unwrap();
        assert_eq!(list(&root), ["Alex", "Sam"]);
        set_active(&root, Some("Sam")).unwrap();
        assert_eq!(active(&root).as_deref(), Some("Sam"));
        assert_eq!(
            startup_dir(Some(root.clone())),
            Some(root.join("users/Sam"))
        );
        // A user removed in Finder falls back to the first.
        std::fs::remove_dir_all(root.join("users/Sam")).unwrap();
        assert_eq!(active(&root), None);
    }
}

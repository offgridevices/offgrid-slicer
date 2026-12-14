//! OffGrid Slicer desktop app.

// Windows: a window program, so no console window opens beside it. Its
// standard input and output still work when a program hands it pipes, as
// AI apps do for `offgrid-slicer mcp`. Debug builds keep the console for
// their messages, and so do test builds (CI runs them on the release build).
#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]

mod add_shape;
mod agent;
mod all_plates;
mod app;
mod app_icon;
mod attach;
mod awake;
mod backup;
mod batch;
mod camera_view;
mod check_brief;
mod context_menu;
mod copy_settings;
mod edit;
mod explain;
mod external;
#[cfg(test)]
#[path = "../../../crates/rs-printer/tests/fake_printer/mod.rs"]
mod fake_printer;
mod file_window;
mod history;
mod i18n;
mod icons;
mod import;
mod jobs;
mod journal;
mod keymap;
mod layer_bar;
mod layer_image;
mod layout;
mod library;
mod limits;
mod logs;
mod low_detail;
mod magic;
mod mask_measure;
mod menus;
mod model_ops;
mod net_printers;
mod notify;
mod objects;
mod onboarding;
mod panels;
mod pen;
mod performance;
mod pixel_layer;
mod plate_grid;
mod plates;
mod print_files;
mod print_fixes;
mod print_live;
mod printer_art;
mod printer_details;
mod printer_list;
mod printer_match;
mod printer_thumbs;
mod printer_ui;
mod problems;
mod project_import;
mod prusa_link;
mod quit;
mod recordings;
mod rename;
mod rows;
mod settings_search;
mod settings_ui;
mod sidebar;
mod simulator;
mod slicing;
mod spacemouse;
mod support_check;
mod support_drag;
mod support_filters;
mod support_placement;
mod support_presets;
mod support_tags;
mod support_tools;
mod supports;
mod tabs;
mod theme;
mod tips;
mod tour;
mod typing;
mod ui_kit;
#[cfg(test)]
mod ui_tests;
#[cfg(test)]
mod ui_tests_align_main;
#[cfg(test)]
mod ui_tests_align_settings;
#[cfg(test)]
mod ui_tests_align_tools;
#[cfg(test)]
mod ui_tests_arrange_hint;
#[cfg(test)]
mod ui_tests_brand;
#[cfg(test)]
mod ui_tests_colour;
#[cfg(test)]
mod ui_tests_errors;
#[cfg(test)]
mod ui_tests_explain;
#[cfg(test)]
mod ui_tests_explain_audit;
#[cfg(test)]
mod ui_tests_export;
#[cfg(test)]
mod ui_tests_fix_bounds;
#[cfg(test)]
mod ui_tests_fix_history;
#[cfg(test)]
mod ui_tests_fix_hollow;
#[cfg(test)]
mod ui_tests_fix_import;
#[cfg(test)]
mod ui_tests_fix_settings;
#[cfg(test)]
mod ui_tests_fix_slicing;
#[cfg(test)]
mod ui_tests_frame_time;
#[cfg(test)]
mod ui_tests_icons;
#[cfg(all(test, target_os = "macos"))]
mod ui_tests_install;
#[cfg(test)]
mod ui_tests_live_supports;
#[cfg(test)]
mod ui_tests_makers_resin;
#[cfg(test)]
mod ui_tests_narrow;
#[cfg(test)]
mod ui_tests_onboarding;
#[cfg(test)]
mod ui_tests_outside;
#[cfg(test)]
mod ui_tests_p_finish;
#[cfg(test)]
mod ui_tests_p_moved;
#[cfg(test)]
mod ui_tests_panel_boxes;
#[cfg(test)]
mod ui_tests_panel_flow;
#[cfg(test)]
mod ui_tests_panel_frame;
#[cfg(test)]
mod ui_tests_panel_width;
#[cfg(test)]
mod ui_tests_perf;
#[cfg(test)]
mod ui_tests_placement_options;
#[cfg(test)]
mod ui_tests_plate_move;
#[cfg(test)]
mod ui_tests_polish;
#[cfg(test)]
mod ui_tests_print_live;
#[cfg(test)]
mod ui_tests_printer;
#[cfg(test)]
mod ui_tests_printer_art;
#[cfg(test)]
mod ui_tests_printer_details;
#[cfg(test)]
mod ui_tests_printer_list;
#[cfg(test)]
mod ui_tests_printer_send;
#[cfg(test)]
mod ui_tests_probe_hollow;
#[cfg(test)]
mod ui_tests_probe_import;
#[cfg(test)]
mod ui_tests_probe_placement;
#[cfg(test)]
mod ui_tests_probe_settings;
#[cfg(test)]
mod ui_tests_probe_slicing;
#[cfg(test)]
mod ui_tests_probe_supports;
#[cfg(test)]
mod ui_tests_public_build;
#[cfg(test)]
mod ui_tests_recordings;
#[cfg(test)]
mod ui_tests_resin;
#[cfg(test)]
mod ui_tests_right_panel;
#[cfg(test)]
mod ui_tests_routed;
#[cfg(test)]
mod ui_tests_save_popup;
#[cfg(test)]
mod ui_tests_save_reload;
#[cfg(test)]
mod ui_tests_search_escape;
#[cfg(test)]
mod ui_tests_selection;
#[cfg(test)]
mod ui_tests_setting_limits;
#[cfg(test)]
mod ui_tests_settings_and_reslice;
#[cfg(test)]
mod ui_tests_settings_search;
#[cfg(test)]
mod ui_tests_sidebar;
#[cfg(test)]
mod ui_tests_support_density;
#[cfg(test)]
mod ui_tests_support_limits;
#[cfg(test)]
mod ui_tests_support_presets;
#[cfg(test)]
mod ui_tests_support_quality;
#[cfg(test)]
mod ui_tests_supports_audit;
#[cfg(test)]
mod ui_tests_supports_on_moved;
#[cfg(test)]
mod ui_tests_tab_preview;
#[cfg(test)]
mod ui_tests_tabs;
#[cfg(test)]
mod ui_tests_tip_drag;
#[cfg(test)]
mod ui_tests_titlebar;
#[cfg(test)]
mod ui_tests_transform_tools;
#[cfg(test)]
mod ui_tests_undo_everything;
#[cfg(test)]
mod ui_tests_update_button;
#[cfg(test)]
mod ui_tests_view;
#[cfg(test)]
mod ui_tests_view_pad;
#[cfg(test)]
mod ui_tests_website_media;
#[cfg(test)]
mod ui_tests_wrong_printer;
mod units;
mod updates;
mod usb;
mod usb_control;
mod usb_print;
mod users;
mod versions;
mod view_tools;
mod viewport;
mod watch;

fn main() -> eframe::Result<()> {
    // Settings saved before the app was renamed (Resin Slicer), copied
    // once into the new settings folder before anything reads it.
    let carried = rs_core::profiles::config_dir().map(|new| {
        let old = new.with_file_name(rs_core::profiles::OLD_APP_FOLDER);
        (rs_core::profiles::carry_over(&old, &new), old)
    });
    let prefs = users::startup_dir(rs_core::profiles::config_dir())
        .map_or_else(Default::default, |d| settings_ui::Preferences::load(&d).0);
    // `offgrid-slicer mcp`: the server AI apps start (see `agent::mcp`).
    let mcp = std::env::args().nth(1).as_deref() == Some("mcp");
    logs::start(
        if mcp {
            logs::Kind::Mcp
        } else {
            logs::Kind::App
        },
        prefs.logs,
    );
    match carried {
        Some((Ok(rs_core::profiles::CarriedOver::Copied(n)), old)) => {
            log::info!("copied {n} settings file(s) from {}", old.display());
        }
        Some((Err(e), old)) => {
            log::error!("could not copy the settings in {}: {e}", old.display());
        }
        _ => {}
    }
    if mcp {
        agent::mcp::run();
        log::info!("the AI app server stopped");
        return Ok(());
    }
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("OffGrid Slicer")
        .with_inner_size([1400.0, 900.0])
        .with_min_inner_size(layout::MIN_WINDOW)
        .with_drag_and_drop(true)
        // macOS: the app's own top bar runs under the window buttons, so
        // the title bar has the app's colours instead of the system's.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    // The half-printed cube, so the Dock and the window switcher show the
    // app's icon even when it runs outside its bundle.
    if let Some(icon) = app_icon::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        // The graphics card and frame pacing chosen in Settings › Performance.
        wgpu_options: performance::wgpu_options(&prefs),
        ..Default::default()
    };
    // Before the window opens, so a model double-clicked in Finder to
    // launch the app is caught too.
    rs_open_files::listen();
    let ran = eframe::run_native(
        "OffGrid Slicer",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    match &ran {
        Ok(()) => log::info!("the app closed"),
        Err(e) => log::error!("the window could not run: {e}"),
    }
    ran
}

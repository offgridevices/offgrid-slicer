//! Fixes from the slicing test campaign, as a person and an agent see them.

use serde_json::json;

use crate::ui_tests::Harness;

/// A fresh, empty folder of its own for one test.
fn folder(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-fix-slicing-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn to_export(h: &mut Harness) {
    h.click("2  Preview");
    h.settle();
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "slicing never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    h.settle();
}

/// SLICING-6: a printer whose files hold whole seconds says, before
/// export, which exposures its file will hold instead, on the Export
/// screen and to an agent.
#[test]
fn whole_second_files_say_which_exposures_they_change() {
    let mut h = Harness::new();
    h.app.printer.file_format = "mdlp".into();
    h.app.resin.bottom.exposure_s = 31.5;
    h.app.resin.normal.exposure_s = 2.25;
    h.app.changed();
    h.add_block([10.0, 10.0, 2.0]);
    to_export(&mut h);
    let bottom = "Makerbase MDLP files hold the bottom exposure as 31 s, not 31.5 s";
    let normal = "Makerbase MDLP files hold the exposure as 2 s, not 2.25 s";
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(checks.iter().any(|c| c == bottom), "{checks:?}");
    assert!(checks.iter().any(|c| c == normal), "{checks:?}");
    assert!(
        h.has(&format!("• {normal}")),
        "not on the Export screen: {:?}",
        h.labels()
    );
    let state = h.agent_ok("get_state", json!({}));
    let said = state["print_problems"].to_string();
    assert!(said.contains(normal) && said.contains(bottom), "{said}");
    // Whole seconds need no word.
    h.app.resin.bottom.exposure_s = 31.0;
    h.app.resin.normal.exposure_s = 2.0;
    h.app.changed();
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        !checks
            .iter()
            .any(|c| c.contains("Makerbase MDLP files hold")),
        "{checks:?}"
    );
    // A GOO printer holds exposures as they are.
    h.app.printer.file_format = String::new();
    h.app.resin.normal.exposure_s = 2.25;
    h.app.changed();
    let checks = crate::panels::export_checks(&mut h.app);
    assert!(
        !checks.iter().any(|c| c.contains("files hold")),
        "{checks:?}"
    );
}

/// SLICING-7: a print file is made beside the old one and swapped in when
/// complete; a write that fails part-way leaves the old file whole and no
/// part file behind.
#[test]
fn a_failed_export_keeps_the_old_file_and_leaves_no_part() {
    use std::io::Write;
    let dir = folder("replace");
    let path = dir.join("plate.goo");
    std::fs::write(&path, b"the good old file").unwrap();
    let r = crate::print_files::replace_file(&path, |f| {
        f.write_all(b"half a fi")?;
        Err(std::io::Error::other("No space left on device"))
    });
    assert!(r.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"the good old file");
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert_eq!(left.len(), 1, "a part file was left: {left:?}");
    // A complete write replaces it.
    crate::print_files::replace_file(&path, |f| f.write_all(b"new")).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// SLICING-7 through the app: an agent's export over an existing file
/// replaces it whole and leaves nothing else in the folder.
#[test]
fn an_export_over_a_file_replaces_it_whole() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 2.0]);
    to_export(&mut h);
    let dir = folder("export");
    let path = dir.join("block.goo");
    std::fs::write(&path, b"an older print").unwrap();
    h.agent_ok(
        "export_print_file",
        json!({"path": path, "overwrite": true}),
    );
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes == *h.app.sliced.as_ref().unwrap().goo);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    // A folder that does not exist: an error, and no file anywhere.
    let missing = dir.join("gone").join("block.ctb");
    let r = h.agent("export_print_file", json!({"path": missing}));
    assert!(r.is_err() || !missing.exists(), "{r:?}");
    assert!(!dir.join("gone").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

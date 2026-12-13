//! Stamps the build with the source it came from, for Help › About and
//! "Check for updates": the commit, whether the source had changes not yet
//! committed, and the folder it was built from. Uses only the system git
//! (by absolute path; on Windows, which has none, the `git` on PATH);
//! without it the stamp says "unknown".

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let program = if cfg!(windows) { "git" } else { "/usr/bin/git" };
    let out = Command::new(program)
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
    let root = Path::new(&manifest)
        .ancestors()
        .nth(2)
        .expect("apps/offgrid-slicer sits two folders down")
        .to_path_buf();
    let commit = git(&root, &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let time = git(&root, &["log", "-1", "--format=%cI"]).unwrap_or_default();
    let changed = git(&root, &["status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=RS_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=RS_BUILD_COMMIT_TIME={time}");
    println!("cargo:rustc-env=RS_BUILD_CHANGED={}", u8::from(changed));
    println!("cargo:rustc-env=RS_SOURCE_DIR={}", root.display());
    // Rebuild the stamp when the checked-out commit moves.
    let git_dir = root.join(".git");
    println!("cargo:rerun-if-changed={}", git_dir.join("HEAD").display());
    println!(
        "cargo:rerun-if-changed={}",
        git_dir.join("refs/heads").display()
    );
    println!("cargo:rerun-if-changed={}", git_dir.join("index").display());
}

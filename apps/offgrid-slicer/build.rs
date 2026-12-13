//! Stamps the build with the source it came from, for Help › About and
//! "Check for updates": the commit, whether the source had changes not yet
//! committed, and the folder it was built from. On Windows it also puts
//! the app's icon, name and version inside the .exe, as File Explorer,
//! the taskbar and Alt+Tab show them. Uses only the system git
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
    #[cfg(windows)]
    windows_resources(&root);
}

/// The .exe's icon and version information, compiled with Microsoft's
/// resource compiler (part of the C++ build tools Rust needs on Windows).
/// Only when building for Windows on Windows: a check for Windows from a
/// Mac has no resource compiler and needs none.
#[cfg(windows)]
fn windows_resources(root: &Path) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").expect("set by cargo");
    println!("cargo:rerun-if-env-changed=OFFGRID_SLICER_RELEASE");
    let release = std::env::var("OFFGRID_SLICER_RELEASE").unwrap_or_else(|_| version.clone());
    // Four numbers for Windows: 0.1.0-57 is 0,1,0,57.
    let mut numbers: Vec<u16> = release
        .split(['.', '-'])
        .map(|n| n.parse().unwrap_or(0))
        .take(4)
        .collect();
    numbers.resize(4, 0);
    let numbers = numbers
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let icon = root.join("assets").join("icon").join("app.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    let icon = icon.display().to_string().replace('\\', "\\\\");
    // Numbers instead of winver.h's names, so no Windows header is needed:
    // 0x40004 is VOS_NT_WINDOWS32, type 1 VFT_APP, 0x409/1200 US English
    // in Unicode.
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "OffGrid Devices"
      VALUE "FileDescription", "OffGrid Slicer"
      VALUE "FileVersion", "{release}"
      VALUE "InternalName", "offgrid-slicer"
      VALUE "OriginalFilename", "offgrid-slicer.exe"
      VALUE "ProductName", "OffGrid Slicer"
      VALUE "ProductVersion", "{release}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo"));
    let file = out.join("offgrid-slicer.rc");
    std::fs::write(&file, rc).expect("write the resource file");
    embed_resource::compile(&file, embed_resource::NONE)
        .manifest_optional()
        .expect("compile the .exe's icon and version");
}

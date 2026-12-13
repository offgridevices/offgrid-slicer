//! Which print file Export writes: the formats are
//! [`rs_formats::print_file`]'s; this adds the app's messages.

use std::borrow::Cow;
use std::path::Path;

use rs_core::PrinterProfile;
pub use rs_formats::print_file::{
    FORMATS, Format, by_id, ending, filters, format_of, stored_exposures, uses_gcode,
};

/// The format a file named `path` is written in for `printer` (see
/// [`rs_formats::print_file::format_for`]).
pub fn format_for(printer: &PrinterProfile, path: &Path) -> Result<Format, String> {
    rs_formats::print_file::format_for(printer, path).ok_or_else(|| {
        crate::i18n::trf(
            "Print files end in .{} or another print file ending, not {}",
            &[&ending(printer), &path.display()],
        )
    })
}

/// The file named `name`, in `format`, made from the sliced `goo` file.
pub fn bytes_as<'a>(
    format: Format,
    name: &Path,
    goo: &'a [u8],
    printer: &PrinterProfile,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Cow<'a, [u8]>, String> {
    rs_formats::print_file::bytes_as(format, name, goo, printer, progress)
        .map_err(|e| e.to_string())
}

/// The file named `name` for `printer`, as the name's ending asks.
pub fn bytes<'a>(
    printer: &PrinterProfile,
    name: &Path,
    goo: &'a [u8],
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Cow<'a, [u8]>, String> {
    bytes_as(format_for(printer, name)?, name, goo, printer, progress)
}

/// Write the sliced `goo` file to `path` for `printer`, as the path's
/// ending asks, through [`replace_file`].
pub fn write(
    printer: &PrinterProfile,
    path: &Path,
    goo: &[u8],
    progress: &(dyn Fn(f64) + Sync),
) -> Result<(), String> {
    use std::io::Write;
    let data = bytes(printer, path, goo, progress)?;
    replace_file(path, |f| f.write_all(&data))
        .map_err(|e| crate::i18n::trf("Could not write {}: {}", &[&path.display(), &e]))
}

/// Make the file at `path` with `write`, into a new hidden file in the
/// same folder that is renamed over `path` once all of it is on the disk.
/// When writing fails (a full disk, a drive pulled out) that new file is
/// removed and `path` stays as it was: never a cut-off print file, never
/// an earlier good one lost.
pub(crate) fn replace_file(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let name = path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut hidden = std::ffi::OsString::from(".");
    hidden.push(name);
    hidden.push(format!(".{}.part", std::process::id()));
    let part = path.with_file_name(hidden);
    // A file left by another run is not ours to remove.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part)?;
    let made = write(&mut file)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&part, path)
        });
    if made.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    made
}

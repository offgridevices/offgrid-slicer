//! Which print file a printer reads, and making it. The slicer always
//! makes a GOO V3 file; every other format is made from it. The printer
//! says which format it reads ([`format_of`]); a file name may ask for
//! another by its ending ([`format_for`]).

use std::borrow::Cow;
use std::path::Path;

use rs_core::PrinterProfile;

use crate::goo::v3::GooV3File;
use crate::makerbase::Kind as MakerbaseKind;
use crate::makerbase_v2::Kind as MakerbaseV2Kind;
use crate::zips::{CwsVariant, Numbering};

/// How a format is made from the sliced GOO file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writer {
    Goo,
    GooV5,
    Prz,
    Sl1,
    Images,
    ChituV2,
    Ctb(u32),
    Fdg,
    Phz,
    Cxdlp,
    CxdlpV4,
    Lgs,
    Photon,
    NanoDlpZip,
    NanoDlp,
    Cws,
    CwsSliceConf,
    ZipGcode,
    Uvj,
    /// Makerbase layout: `.mdlp` or `.gr1`.
    Makerbase(crate::makerbase::Kind),
    /// Makerbase version 2: GR1 v2 / v2.1, MDLP v2 / v2.1.
    MakerbaseV2(crate::makerbase_v2::Kind),
    AnycubicZip,
    Osf,
    Wow,
    Klipper,
    Vdt,
    Vda,
    Anet,
    Svgx,
    Jxs,
    Qdt,
    Osla,
    Wh,
    SparkMakerFhd,
}

/// A print file format a printer can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// Stable id, kept in printer profiles (`PrinterProfile::file_format`).
    pub id: &'static str,
    /// What people call it.
    pub name: &'static str,
    /// The file's ending, without the dot.
    pub ending: &'static str,
    writer: Writer,
}

const fn f(id: &'static str, name: &'static str, ending: &'static str, writer: Writer) -> Format {
    Format {
        id,
        name,
        ending,
        writer,
    }
}

/// Every format, the usual one for an ending first among those sharing it.
pub const FORMATS: &[Format] = &[
    f("goo", "Elegoo GOO", "goo", Writer::Goo),
    f("goo5", "Elegoo GOO V5 (Jupiter 2)", "goo", Writer::GooV5),
    f("prz", "Phrozen PRZ", "prz", Writer::Prz),
    f("sl1", "Prusa SL1", "sl1", Writer::Sl1),
    f("sl1s", "Prusa SL1S", "sl1s", Writer::Sl1),
    f("zip", "Layer images (zip)", "zip", Writer::Images),
    f(
        "nanodlp_zip",
        "NanoDLP layer images (zip)",
        "zip",
        Writer::NanoDlpZip,
    ),
    f(
        "zip_gcode",
        "Layer images and G-code (zip)",
        "zip",
        Writer::ZipGcode,
    ),
    f(
        "klipper",
        "Klipper resin printer (zip)",
        "zip",
        Writer::Klipper,
    ),
    f("vda", "Voxeldance Additive (zip)", "zip", Writer::Vda),
    f("vdt", "Voxeldance Tango (VDT)", "vdt", Writer::Vdt),
    f("nanodlp", "NanoDLP plate", "nanodlp", Writer::NanoDlp),
    f("wh", "Wanhao D8 (WH)", "wh", Writer::Wh),
    f("cws", "Wanhao / NOVA CWS", "cws", Writer::Cws),
    f(
        "cws_conf",
        "CWS with slice.conf",
        "cws",
        Writer::CwsSliceConf,
    ),
    f("uvj", "Vendor-neutral (UVJ)", "uvj", Writer::Uvj),
    f("cbddlp", "Chitu CBDDLP", "cbddlp", Writer::ChituV2),
    f("ctb", "Chitu CTB", "ctb", Writer::Ctb(2)),
    f("ctb3", "Chitu CTB v3", "ctb", Writer::Ctb(3)),
    f(
        "photon",
        "Anycubic Photon (Chitu)",
        "photon",
        Writer::ChituV2,
    ),
    f("fdg", "Voxelab FDG", "fdg", Writer::Fdg),
    f("phz", "Phrozen PHZ", "phz", Writer::Phz),
    f("cxdlp", "Creality Halot (CXDLP)", "cxdlp", Writer::Cxdlp),
    f(
        "cxdlpv4",
        "Creality Halot Mage (CXDLP v4)",
        "cxdlpv4",
        Writer::CxdlpV4,
    ),
    f("osf", "Vlare (OSF)", "osf", Writer::Osf),
    f("csr", "Coolsiga FinderOne (CSR)", "csr", Writer::Osf),
    f("svgx", "FlashForge SVGX", "svgx", Writer::Svgx),
    f("jxs", "Uniformation GKone (JXS)", "jxs", Writer::Jxs),
    f("qdt", "Emake3D Galaxy 1 (QDT)", "qdt", Writer::Qdt),
    f("osla", "Open SLA (OSLA)", "osla", Writer::Osla),
    f("wow", "SparkMaker (WOW)", "wow", Writer::Wow),
    f("fhd", "SparkMaker FHD", "fhd", Writer::SparkMakerFhd),
    f(
        "mdlp",
        "Makerbase MDLP",
        "mdlp",
        Writer::Makerbase(MakerbaseKind::Mdlp),
    ),
    f(
        "gr1",
        "GR1 Workshop",
        "gr1",
        Writer::Makerbase(MakerbaseKind::Gr1),
    ),
    f(
        "gr1v2",
        "Wanhao GR1 v2",
        "gr1",
        Writer::MakerbaseV2(MakerbaseV2Kind::Gr1V2),
    ),
    f(
        "gr1v21",
        "Wanhao GR1 v2.1 (four exposures a layer)",
        "gr1",
        Writer::MakerbaseV2(MakerbaseV2Kind::Gr1V21),
    ),
    f(
        "mdlpv2",
        "Makerbase MDLP v2",
        "mdlp",
        Writer::MakerbaseV2(MakerbaseV2Kind::MdlpV2),
    ),
    f(
        "mdlpv21",
        "Makerbase MDLP v2.1",
        "mdlp",
        Writer::MakerbaseV2(MakerbaseV2Kind::MdlpV21),
    ),
    f("n4", "Anet N4", "n4", Writer::Anet),
    f("n7", "Anet N7", "n7", Writer::Anet),
    f("lgs", "Longer Orange 10", "lgs", Writer::Lgs),
    f("lgs30", "Longer Orange 30", "lgs30", Writer::Lgs),
    f("lgs120", "Longer Orange 120", "lgs120", Writer::Lgs),
    f(
        "pwsz",
        "Anycubic Photon Mono M7 Pro (pwsz)",
        "pwsz",
        Writer::AnycubicZip,
    ),
    f(
        "pm7",
        "Anycubic Photon Mono M7 (pm7)",
        "pm7",
        Writer::AnycubicZip,
    ),
    f(
        "pm7m",
        "Anycubic Photon Mono M7 Max (pm7m)",
        "pm7m",
        Writer::AnycubicZip,
    ),
    f(
        "pm4u",
        "Anycubic Photon Mono 4 Ultra (pm4u)",
        "pm4u",
        Writer::AnycubicZip,
    ),
    f(
        "pp1",
        "Anycubic Photon P1 (pp1)",
        "pp1",
        Writer::AnycubicZip,
    ),
    f(
        "pp1m",
        "Anycubic Photon P1 Max (pp1m)",
        "pp1m",
        Writer::AnycubicZip,
    ),
    f("pws", "Anycubic Photon S (pws)", "pws", Writer::Photon),
    f("pw0", "Anycubic Photon Zero", "pw0", Writer::Photon),
    f("pwx", "Anycubic Photon X", "pwx", Writer::Photon),
    f("pwmo", "Anycubic Photon Mono", "pwmo", Writer::Photon),
    f("pwms", "Anycubic Photon Mono SE", "pwms", Writer::Photon),
    f("pwmx", "Anycubic Photon Mono X", "pwmx", Writer::Photon),
    f("pmsq", "Anycubic Photon Mono SQ", "pmsq", Writer::Photon),
    f("dlp", "Anycubic Photon Ultra", "dlp", Writer::Photon),
    f("pwma", "Anycubic Photon Mono 4K", "pwma", Writer::Photon),
    f(
        "pwmb",
        "Anycubic Photon Mono X 6K / M3 Plus",
        "pwmb",
        Writer::Photon,
    ),
    f("pm3", "Anycubic Photon Mono M3", "pm3", Writer::Photon),
    f(
        "pm3m",
        "Anycubic Photon Mono M3 Max",
        "pm3m",
        Writer::Photon,
    ),
    f(
        "pm3r",
        "Anycubic Photon Mono M3 Premium",
        "pm3r",
        Writer::Photon,
    ),
    f("dl2p", "Anycubic Photon D2", "dl2p", Writer::Photon),
    f("pmx2", "Anycubic Photon Mono X2", "pmx2", Writer::Photon),
    f("pm5", "Anycubic Photon Mono M5", "pm5", Writer::Photon),
    f("pm3n", "Anycubic Photon Mono 2", "pm3n", Writer::Photon),
    f("px6s", "Anycubic Photon Mono X 6Ks", "px6s", Writer::Photon),
    f("pm4n", "Anycubic Photon Mono 4", "pm4n", Writer::Photon),
    f("pm5s", "Anycubic Photon Mono M5S", "pm5s", Writer::Photon),
    f(
        "m5sp",
        "Anycubic Photon Mono M5 Pro",
        "m5sp",
        Writer::Photon,
    ),
    f(
        "photons",
        "Anycubic Photon S (photons)",
        "photons",
        Writer::Photon,
    ),
];

/// The format with id `id`.
pub fn by_id(id: &str) -> Option<Format> {
    FORMATS.iter().copied().find(|f| f.id == id)
}

/// The format `printer` reads: its own choice, else GOO (older saved
/// Prusa profiles say so by their model code).
pub fn format_of(printer: &PrinterProfile) -> Format {
    let id = match (printer.file_format.as_str(), printer.model_code.as_str()) {
        ("", "SL1") => "sl1",
        ("", "SL1S") => "sl1s",
        (id, _) => id,
    };
    by_id(id).unwrap_or(FORMATS[0])
}

/// The ending of the file `printer` prints from.
pub fn ending(printer: &PrinterProfile) -> &'static str {
    format_of(printer).ending
}

/// The format a file named `path` is written in for `printer`: the
/// printer's own when the ending is its, else the usual one for the ending.
/// `None` for any other ending, which is no print file.
pub fn format_for(printer: &PrinterProfile, path: &Path) -> Option<Format> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let own = format_of(printer);
    if own.ending == ext {
        return Some(own);
    }
    FORMATS.iter().copied().find(|f| f.ending == ext)
}

/// The format writes G-code, so the printer's G-code templates apply.
pub fn uses_gcode(format: Format) -> bool {
    matches!(
        format.writer,
        Writer::Cws | Writer::CwsSliceConf | Writer::ZipGcode
    )
}

/// The name and endings for the save dialog's file-type list: the
/// printer's own format first, then layer images.
pub fn filters(printer: &PrinterProfile) -> Vec<(&'static str, &'static str)> {
    let own = format_of(printer);
    let mut out = vec![(own.name, own.ending)];
    if let Some(images) = FORMATS.iter().find(|f| f.writer == Writer::Images)
        && own.ending != images.ending
    {
        out.push((images.name, images.ending));
    }
    out
}

/// The bottom and normal exposures, s, a file of `format` holds for
/// these, when it holds them less exactly (whole seconds or tenths);
/// `None` when it holds them as they are.
pub fn stored_exposures(format: Format, bottom_s: f32, normal_s: f32) -> Option<[f32; 2]> {
    let stored = match format.writer {
        Writer::Makerbase(_) => crate::makerbase::stored_exposures(bottom_s, normal_s),
        Writer::Cxdlp => crate::creality::stored_exposures(bottom_s, normal_s),
        Writer::Anet => crate::anet::stored_exposures(bottom_s, normal_s),
        _ => return None,
    };
    Some(stored)
}

/// The file named `name`, in `format`, made from the sliced `goo` file;
/// G-code driven formats use the printer's `gcode` templates, SL1 files
/// its vat tilt.
pub fn bytes_as<'a>(
    format: Format,
    name: &Path,
    goo: &'a [u8],
    printer: &PrinterProfile,
    progress: &(dyn Fn(f64) + Sync),
) -> crate::Result<Cow<'a, [u8]>> {
    use crate::{anycubic, chitu, goo::v5, images, zips};
    let gcode = &printer.gcode;
    if format.writer == Writer::Goo {
        return Ok(Cow::Borrowed(goo));
    }
    let file = GooV3File::parse(goo)?;
    let job = name
        .file_stem()
        .map_or_else(|| "print".into(), |s| s.to_string_lossy());
    let numbering = Numbering::default();
    match format.writer {
        Writer::Goo => unreachable!("returned above"),
        Writer::GooV5 => v5::goo_v5(&file, progress),
        Writer::Prz => crate::goo::v3::prz(&file, progress),
        Writer::Sl1 => images::sl1(&file, &job, &printer.sl1_tilt, progress),
        Writer::Images => images::png_zip(&file, progress),
        Writer::ChituV2 => images::anti_aliasing_levels(&file)
            .and_then(|aa| chitu::chitu_v2(&file, aa.clamp(1, 16) as u8, progress)),
        Writer::Ctb(version) => chitu::ctb(&file, version, progress),
        Writer::Fdg => chitu::fdg(&file, progress),
        Writer::Phz => chitu::phz(&file, progress),
        Writer::Cxdlp => crate::creality::cxdlp(&file, progress),
        Writer::CxdlpV4 => crate::cxdlpv4::cxdlp_v4(&file, progress),
        Writer::Lgs => crate::longer::lgs(&file, format.ending, progress),
        Writer::Photon => anycubic::photon(&file, format.ending, progress),
        Writer::NanoDlpZip => zips::nanodlp_zip(&file, numbering, progress),
        Writer::NanoDlp => zips::nanodlp(&file, &job, false, numbering, progress),
        Writer::Cws => zips::cws(
            &file,
            &job,
            CwsVariant::Manifest,
            numbering,
            gcode,
            progress,
        ),
        Writer::CwsSliceConf => zips::cws(
            &file,
            &job,
            CwsVariant::SliceConf,
            numbering,
            gcode,
            progress,
        ),
        Writer::ZipGcode => zips::zip_gcode(&file, 0, gcode, progress),
        Writer::Uvj => zips::uvj(&file, progress),
        Writer::Makerbase(kind) => crate::makerbase::makerbase(&file, kind, progress),
        Writer::MakerbaseV2(kind) => crate::makerbase_v2::makerbase_v2(&file, kind, progress),
        Writer::Osf => crate::osf::osf(&file, progress),
        Writer::Wow => crate::sparkmaker::wow(&file, progress),
        Writer::Svgx => crate::svgx::svgx(&file, progress),
        Writer::Jxs => zips::jxs(&file, &job, progress),
        Writer::Qdt => crate::qdt::qdt(&file, progress),
        Writer::Osla => crate::osla::osla(&file, progress),
        Writer::Wh => zips::wh(&file, numbering, gcode, progress),
        Writer::SparkMakerFhd => crate::sparkmaker::fhd(&file, progress),
        Writer::Klipper => zips::klipper(&file, &job, progress),
        Writer::Vdt => zips::vdt(&file, &job, progress),
        Writer::Vda => zips::vda(&file, &job, progress),
        Writer::Anet => crate::anet::anet(&file, format.ending, &job, progress),
        Writer::AnycubicZip => crate::anycubic_zip::photon_zip(&file, format.ending, progress),
    }
    .map(Cow::Owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_every_ending_has_a_usual_format() {
        let mut ids: Vec<_> = FORMATS.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), FORMATS.len());
        for e in crate::anycubic::ENDINGS
            .iter()
            .chain(crate::chitu::ENDINGS)
            .chain(crate::zips::ENDINGS)
            .chain(crate::anycubic_zip::ENDINGS.iter().map(|e| &e.0))
            .chain(crate::anet::ENDINGS.iter().map(|e| &e.0))
            .chain(crate::longer::ENDINGS.iter().map(|e| &e.0))
        {
            assert!(FORMATS.iter().any(|f| f.ending == *e), "{e}");
        }
        assert_eq!(by_id("ctb3").map(|f| f.ending), Some("ctb"));
    }

    #[test]
    fn the_printer_decides_between_formats_sharing_an_ending() {
        let jupiter = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.model_code == "ejup2")
            .unwrap();
        let saturn = PrinterProfile::elegoo_saturn_4_ultra();
        let goo = Path::new("a.goo");
        assert_eq!(format_for(&jupiter, goo).unwrap().id, "goo5");
        assert_eq!(format_for(&saturn, goo).unwrap().id, "goo");
        assert_eq!(format_for(&saturn, Path::new("a.pwmx")).unwrap().id, "pwmx");
        assert_eq!(format_for(&saturn, Path::new("a.ctb")).unwrap().id, "ctb");
        assert!(format_for(&saturn, Path::new("a.stl")).is_none());
        assert_eq!(filters(&jupiter)[0].0, "Elegoo GOO V5 (Jupiter 2)");
    }
}

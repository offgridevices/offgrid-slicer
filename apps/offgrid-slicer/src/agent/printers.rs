//! The printer list for agents: `find_printers` gives the same matches, in
//! the same order, as the printer list window; `choose_printer` does what
//! its Use this printer button does. In English, as every agent tool.

use serde_json::{Value, json};

use crate::app::App;
use crate::printer_list::{Entry, Status, all, search, use_entry};

/// The printer a drawing in `printer_art` shows (`None`: the generic one).
fn drawn(key: &str) -> Option<&'static str> {
    Some(match key {
        "saturn-4-ultra" => "Elegoo Saturn 4 Ultra",
        "mighty-revo-16k-max" => "Phrozen Sonic Mighty Revo 16K MAX",
        "mighty-revo-16k" => "Phrozen Sonic Mighty Revo 16K",
        "mighty-revo-14k" => "Phrozen Sonic Mighty Revo 14K",
        "mighty-8k" => "Phrozen Sonic Mighty 8K",
        _ => return None,
    })
}

/// One entry as `find_printers` gives it.
fn describe(e: &Entry, in_use: bool) -> Value {
    let picture = if e.has_photo() {
        format!("The maker's product photo of the {}", e.name())
    } else {
        match drawn(crate::printer_art::of(&e.code).key) {
            Some(what) => format!("Our drawing of the {what} (no photo)"),
            None => "Our drawing of a resin printer (no photo or drawing of this model)".to_owned(),
        }
    };
    json!({
        "name": e.name(),
        "brand": e.brand,
        "model": e.model,
        "aliases": e.aliases,
        "status": e.status.id(),
        "status_text": e.status.text(),
        "reason": matches!(e.status, Status::NotYet(_)).then(|| e.status.meaning()),
        "pixels": e.facts.pixels,
        "pixel_um": e.facts.pixel_um,
        "build_volume_mm": e.facts.volume_mm,
        "file": e.facts.file,
        "profile": e.profile.as_ref().map(|(_, p)| &p.name),
        "product_page": e.product_page,
        "picture": picture,
        "in_use": in_use,
    })
}

/// `find_printers`: the list's matches for `query`, in its order.
pub fn find(app: &App, query: &str) -> Value {
    let all = all(app);
    let found: Vec<Value> = search(&all, query)
        .into_iter()
        .map(|e| describe(e, e.is(&app.printer)))
        .collect();
    json!({ "query": query, "printers": found })
}

/// `choose_printer`: use the printer named `name` (its name, its profile's
/// or another name of it, any case; else the one printer a search for it
/// finds), as Use this printer does.
pub fn choose(app: &mut App, name: &str, makers_resin: bool) -> Result<Value, String> {
    let all = all(app);
    let same = |a: &str| a.trim().eq_ignore_ascii_case(name.trim());
    let exact = all.iter().find(|e| {
        same(&e.name())
            || e.aliases.iter().any(|a| same(a))
            || e.profile.as_ref().is_some_and(|(_, p)| same(&p.name))
    });
    let e = match exact {
        Some(e) => e,
        None => match search(&all, name).as_slice() {
            [one] => *one,
            [] => {
                return Err(format!(
                    "no printer matches {name:?}; find_printers lists them"
                ));
            }
            more => {
                let names: Vec<String> = more.iter().map(|e| e.name()).collect();
                return Err(format!(
                    "{} printers match: {}",
                    more.len(),
                    names.join(", ")
                ));
            }
        },
    };
    let used = use_entry(app, e, makers_resin)?;
    app.message = Some((used.message(), false));
    Ok(json!({
        "printer": used.printer,
        "profile": app.printer.name,
        "resin": app.resin.identity(),
        "resin_switched": used.resin.is_some(),
    }))
}

#[cfg(test)]
mod drawing_tests {
    #[test]
    fn every_drawing_names_its_printer_for_agents() {
        for d in crate::printer_art::DRAWINGS {
            assert!(super::drawn(d.key).is_some(), "{}", d.key);
        }
        assert_eq!(super::drawn(crate::printer_art::GENERIC.key), None);
    }
}

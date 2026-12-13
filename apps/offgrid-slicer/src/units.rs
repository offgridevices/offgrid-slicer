//! Millimetres or inches for the model's own measurements: its size and
//! position, measuring, the plate's size and the print's height. Support,
//! hollowing and resin settings stay in millimetres. Values are always kept
//! in millimetres; only what is shown and typed changes.

pub const MM_PER_INCH: f64 = 25.4;

thread_local! {
    /// Set from the preferences each frame, on the thread drawing the UI.
    static INCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_inches(on: bool) {
    INCHES.with(|i| i.set(on));
}

pub fn inches() -> bool {
    INCHES.with(std::cell::Cell::get)
}

/// "mm" or "in".
pub fn unit() -> &'static str {
    if inches() { "in" } else { "mm" }
}

/// `mm` in the chosen unit, without the unit: `decimals` places for
/// millimetres, one more for inches.
pub fn num(mm: f64, decimals: usize) -> String {
    if inches() {
        format!("{:.*}", decimals + 1, mm / MM_PER_INCH)
    } else {
        format!("{mm:.decimals$}")
    }
}

/// `mm` in the chosen unit, with it: "12.50 mm", "0.492 in".
pub fn len(mm: f64, decimals: usize) -> String {
    format!("{} {}", num(mm, decimals), unit())
}

/// Width × depth × height.
pub fn size(s: [f64; 3], decimals: usize) -> String {
    format!(
        "{} × {} × {} {}",
        num(s[0], decimals),
        num(s[1], decimals),
        num(s[2], decimals),
        unit()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_in_either_unit() {
        set_inches(false);
        assert_eq!(len(12.5, 2), "12.50 mm");
        assert_eq!(size([25.4, 50.8, 1.0], 1), "25.4 × 50.8 × 1.0 mm");
        set_inches(true);
        assert_eq!(len(12.5, 2), "0.492 in");
        assert_eq!(size([25.4, 50.8, 1.0], 1), "1.00 × 2.00 × 0.04 in");
        set_inches(false);
    }
}

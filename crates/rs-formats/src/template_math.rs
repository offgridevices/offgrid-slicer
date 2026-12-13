//! Arithmetic in printer G-code templates: after placeholders are filled, `(…)` and `{{…}}` are worked out, and
//! a `***` block whose code only returns a value gives that value. Only a
//! calculator runs: numbers, `+ - * / %`, comparisons, `&& || !`, `? :` and
//! the functions abs, acos, asin, atan, ceil, cos, floor, log, max, min,
//! pow, round, sin, sqrt and tan. Anything else is left as written (an
//! inline part in parentheses), and other code
//! blocks become a comment: no template can run a program.

/// A value as written into G-code: at most three decimals, no
/// trailing zeros.
pub fn number_text(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 {
        return "0".into();
    }
    let s = format!("{r:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Work out `(…)` and then `{{…}}` (or `{…}`) parts of `line`.
pub fn expand(line: &str) -> String {
    let once = replace_parts(line, '(', ')', false);
    replace_parts(&once, '{', '}', true)
}

/// A `***` block's value: its code must be `return <expression>` (one
/// statement, `;` optional).
pub fn block_value(code: &str) -> Option<f64> {
    let code = code.trim().trim_end_matches(';').trim();
    let expr = code.strip_prefix("return")?;
    if !expr.starts_with([' ', '(', '\t', '\n']) || expr.contains(';') {
        return None;
    }
    eval(expr)
}

/// Each `open … close` part (the shortest, at least one character inside;
/// with `doubled`, also `{{ … }}`) replaced by its value; one that is not
/// arithmetic is kept, in parentheses.
fn replace_parts(line: &str, open: char, close: char, doubled: bool) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != open {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        // `{{` takes both braces when it can.
        let starts: &[usize] = if doubled && chars.get(i + 1) == Some(&open) {
            &[i + 2, i + 1]
        } else {
            &[i + 1]
        };
        let found = starts.iter().find_map(|&from| {
            let end = (from + 1..chars.len()).find(|&k| chars[k] == close)?;
            Some((from, end))
        });
        let Some((from, end)) = found else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let inner: String = chars[from..end].iter().collect();
        let mut next = end + 1;
        if doubled && chars.get(next) == Some(&close) {
            next += 1;
        }
        match eval(&inner) {
            Some(v) => out.push_str(&number_text(v)),
            None => {
                out.push('(');
                out.push_str(&inner);
                out.push(')');
            }
        }
        i = next;
    }
    out
}

/// The value of an arithmetic expression, or None if it is not one.
pub fn eval(expr: &str) -> Option<f64> {
    let mut p = Parser {
        s: expr.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.ternary()?;
    p.space();
    (p.i == p.s.len()).then_some(v)
}

/// Deepest nesting read, so a hostile template cannot exhaust the stack.
const MAX_DEPTH: u32 = 64;

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    depth: u32,
}

fn truth(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

fn flag(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, token: &str) -> bool {
        self.space();
        if self.s[self.i..].starts_with(token.as_bytes()) {
            self.i += token.len();
            true
        } else {
            false
        }
    }

    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn ternary(&mut self) -> Option<f64> {
        self.deeper(|p| {
            let c = p.or()?;
            if !p.eat("?") {
                return Some(c);
            }
            let a = p.ternary()?;
            if !p.eat(":") {
                return None;
            }
            let b = p.ternary()?;
            Some(if truth(c) { a } else { b })
        })
    }

    fn or(&mut self) -> Option<f64> {
        let mut v = self.and()?;
        while self.eat("||") {
            let w = self.and()?;
            v = if truth(v) { v } else { w };
        }
        Some(v)
    }

    fn and(&mut self) -> Option<f64> {
        let mut v = self.compare()?;
        while self.eat("&&") {
            let w = self.compare()?;
            v = if truth(v) { w } else { v };
        }
        Some(v)
    }

    fn compare(&mut self) -> Option<f64> {
        let mut v = self.sum()?;
        loop {
            // Longest operators first.
            let op = ["===", "!==", "==", "!=", "<=", ">=", "<", ">"]
                .into_iter()
                .find(|op| self.eat(op));
            let Some(op) = op else { return Some(v) };
            let w = self.sum()?;
            v = flag(match op {
                "===" | "==" => v == w,
                "!==" | "!=" => v != w,
                "<=" => v <= w,
                ">=" => v >= w,
                "<" => v < w,
                _ => v > w,
            });
        }
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat("+") {
                v += self.product()?;
            } else if self.eat("-") {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat("*") {
                v *= self.unary()?;
            } else if self.eat("/") {
                v /= self.unary()?;
            } else if self.eat("%") {
                v %= self.unary()?;
            } else {
                return Some(v);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        self.deeper(|p| {
            if p.eat("-") {
                Some(-p.unary()?)
            } else if p.eat("+") {
                p.unary()
            } else if p.eat("!") {
                Some(flag(!truth(p.unary()?)))
            } else {
                p.atom()
            }
        })
    }

    fn atom(&mut self) -> Option<f64> {
        self.space();
        if self.eat("(") {
            let v = self.ternary()?;
            return self.eat(")").then_some(v);
        }
        let start = self.i;
        let c = *self.s.get(self.i)?;
        if c.is_ascii_digit() || c == b'.' {
            while self
                .s
                .get(self.i)
                .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
            {
                self.i += 1;
            }
            if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
                let save = self.i;
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                    self.i += 1;
                }
                if self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                    while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                        self.i += 1;
                    }
                } else {
                    self.i = save;
                }
            }
            return std::str::from_utf8(&self.s[start..self.i])
                .ok()?
                .parse()
                .ok();
        }
        if c.is_ascii_alphabetic() {
            while self.s.get(self.i).is_some_and(u8::is_ascii_alphanumeric) {
                self.i += 1;
            }
            let name = std::str::from_utf8(&self.s[start..self.i]).ok()?;
            match name {
                "true" => return Some(1.0),
                "false" => return Some(0.0),
                _ => {}
            }
            if !self.eat("(") {
                return None;
            }
            let mut args = Vec::new();
            if !self.eat(")") {
                loop {
                    args.push(self.ternary()?);
                    if self.eat(")") {
                        break;
                    }
                    if !self.eat(",") {
                        return None;
                    }
                }
            }
            return call(name, &args);
        }
        None
    }
}

/// The functions templates can call (`rand` is left out: a file should come out
/// the same each time).
fn call(name: &str, a: &[f64]) -> Option<f64> {
    let one = || (a.len() == 1).then(|| a[0]);
    Some(match name {
        "abs" => one()?.abs(),
        "acos" => one()?.acos(),
        "asin" => one()?.asin(),
        "atan" => one()?.atan(),
        "ceil" => one()?.ceil(),
        "cos" => one()?.cos(),
        "floor" => one()?.floor(),
        "log" => one()?.ln(),
        // Halves round up, as JavaScript's Math.round does.
        "round" => (one()? + 0.5).floor(),
        "sin" => one()?.sin(),
        "sqrt" => one()?.sqrt(),
        "tan" => one()?.tan(),
        "pow" if a.len() == 2 => a[0].powf(a[1]),
        "max" => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "min" => a.iter().copied().fold(f64::INFINITY, f64::min),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_is_worked_out() {
        assert_eq!(eval("1 + 2 * 3"), Some(7.0));
        assert_eq!(eval("(1 + 2) * 3"), Some(9.0));
        assert_eq!(eval("-2.5e1 / 5"), Some(-5.0));
        assert_eq!(eval("7 % 4"), Some(3.0));
        assert_eq!(eval("1 < 5 ? 10 : 20"), Some(10.0));
        assert_eq!(eval("0 ? 1 : 0 ? 2 : 3"), Some(3.0));
        assert_eq!(eval("max(2, 9, 4) + min(3, 1) + pow(2, 3)"), Some(18.0));
        assert_eq!(eval("round(2.5) + round(-2.5) + floor(1.9)"), Some(2.0));
        assert_eq!(eval("!0 && 3 || 4"), Some(3.0));
        assert_eq!(eval("2 >= 2 == 1"), Some(1.0));
        for not in [
            "",
            "1 +",
            "rand()",
            "alert(1)",
            "x",
            "1 2",
            "process.exit(1)",
            "max(1",
        ] {
            assert_eq!(eval(not), None, "{not}");
        }
        assert_eq!(eval(&"(".repeat(10_000)), None, "deep nesting is refused");
    }

    #[test]
    fn lines_get_their_parts_worked_out() {
        assert_eq!(expand("G1 Z(2*1.5) F(60*100)"), "G1 Z3 F6000");
        assert_eq!(expand("G4 P{{1000/3}}"), "G4 P333.333");
        assert_eq!(expand("M106 S{255*0.5}"), "M106 S127.5");
        // Not arithmetic: kept, in parentheses.
        assert_eq!(expand("G28 (home all)"), "G28 (home all)");
        assert_eq!(expand("M117 {hello}"), "M117 (hello)");
        // Shortest part first.
        assert_eq!(expand("((1+2)*3)"), "((1+2)*3)");
        assert_eq!(expand("no parts ) ( here"), "no parts ) ( here");
        assert_eq!(number_text(0.1 + 0.2), "0.3");
        assert_eq!(number_text(-0.0001), "0");
        assert_eq!(number_text(1.0 / 0.0), "Infinity");
    }

    #[test]
    fn only_blocks_that_return_a_value_are_worked_out() {
        assert_eq!(block_value("return 5 * 2;"), Some(10.0));
        assert_eq!(block_value("  return (1 + 1)\n"), Some(2.0));
        assert_eq!(block_value("let a = 1; return a;"), None);
        assert_eq!(block_value("returned = 1"), None);
        assert_eq!(block_value("require('fs')"), None);
    }
}

//! A tiny XML tag scanner: enough for 3MF model and relationship parts.
//!
//! It yields start/empty/end tags with their attributes; text content,
//! comments, processing instructions, DOCTYPE and CDATA are skipped. Element
//! and attribute names have their namespace prefix removed.

use crate::error::{MeshError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagKind {
    Start,
    Empty,
    End,
}

#[derive(Debug)]
pub(crate) struct Tag<'a> {
    pub kind: TagKind,
    pub name: &'a str,
    /// Byte offset of `<`.
    pub offset: usize,
    attrs: &'a str,
}

impl<'a> Tag<'a> {
    /// Value of an attribute (local name match), entity-decoded.
    pub fn attr(&self, name: &str) -> Option<String> {
        self.attr_raw(name).map(decode_entities)
    }

    /// Raw attribute value (entities not decoded) — fast path for numbers.
    pub fn attr_raw(&self, name: &str) -> Option<&'a str> {
        let s = self.attrs;
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let ks = i;
            while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
                i += 1;
            }
            let key = &s[ks..i];
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= b.len() || b[i] != b'=' {
                return None;
            }
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= b.len() || (b[i] != b'"' && b[i] != b'\'') {
                return None;
            }
            let q = b[i];
            i += 1;
            let vs = i;
            while i < b.len() && b[i] != q {
                i += 1;
            }
            if i >= b.len() {
                return None;
            }
            let val = &s[vs..i];
            i += 1;
            if local(key) == name {
                return Some(val);
            }
        }
        None
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let ent = &rest[1..end];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Iterator over tags.
pub(crate) struct Scanner<'a> {
    src: &'a str,
    pos: usize,
    format: &'static str,
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a str, format: &'static str) -> Self {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        Self {
            src,
            pos: 0,
            format,
        }
    }

    pub fn next_tag(&mut self) -> Result<Option<Tag<'a>>> {
        let b = self.src.as_bytes();
        loop {
            let Some(rel) = memchr(b'<', &b[self.pos..]) else {
                return Ok(None);
            };
            let start = self.pos + rel;
            let rest = &self.src[start..];
            let skip_to = |pat: &str, what: &str| -> Result<usize> {
                rest.find(pat)
                    .map(|i| start + i + pat.len())
                    .ok_or_else(|| {
                        MeshError::malformed(self.format, start, format!("unterminated {what}"))
                    })
            };
            if rest.starts_with("<!--") {
                self.pos = skip_to("-->", "comment")?;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                self.pos = skip_to("]]>", "CDATA section")?;
                continue;
            }
            if rest.starts_with("<?") {
                self.pos = skip_to("?>", "processing instruction")?;
                continue;
            }
            if rest.starts_with("<!") {
                self.pos = skip_to(">", "declaration")?;
                continue;
            }
            // Find the closing '>' outside quotes.
            let mut i = start + 1;
            let mut quote = 0u8;
            while i < b.len() {
                let c = b[i];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                i += 1;
            }
            if i >= b.len() {
                return Err(MeshError::malformed(self.format, start, "unterminated tag"));
            }
            self.pos = i + 1;
            let mut inner = &self.src[start + 1..i];
            let mut kind = TagKind::Start;
            if let Some(s) = inner.strip_prefix('/') {
                kind = TagKind::End;
                inner = s;
            } else if let Some(s) = inner.strip_suffix('/') {
                kind = TagKind::Empty;
                inner = s;
            }
            let name_end = inner
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(inner.len());
            let name = local(&inner[..name_end]);
            if name.is_empty() {
                return Err(MeshError::malformed(
                    self.format,
                    start,
                    "tag without a name",
                ));
            }
            return Ok(Some(Tag {
                kind,
                name,
                offset: start,
                attrs: &inner[name_end..],
            }));
        }
    }
}

fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&c| c == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_tags_and_attributes() {
        let x = "\u{feff}<?xml version=\"1.0\"?><!-- c --><m:model unit='inch' a=\"x &amp; y &#65;\"><v x=\"1\" y = '2'/></m:model>";
        let mut s = Scanner::new(x, "XML");
        let t = s.next_tag().unwrap().unwrap();
        assert_eq!((t.kind, t.name), (TagKind::Start, "model"));
        assert_eq!(t.attr("unit").as_deref(), Some("inch"));
        assert_eq!(t.attr("a").as_deref(), Some("x & y A"));
        let t = s.next_tag().unwrap().unwrap();
        assert_eq!((t.kind, t.attr_raw("y")), (TagKind::Empty, Some("2")));
        assert_eq!(s.next_tag().unwrap().unwrap().kind, TagKind::End);
        assert!(s.next_tag().unwrap().is_none());
        assert!(Scanner::new("<a b='>", "XML").next_tag().is_err());
    }
}

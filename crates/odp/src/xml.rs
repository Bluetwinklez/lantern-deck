//! Bounded pure-Rust XML reader and escaping helpers for ODF 1.2/1.3 documents.

use crate::OdpError;

const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug)]
pub(crate) struct XmlElem {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<XmlNode>,
}

#[derive(Clone, Debug)]
pub(crate) enum XmlNode {
    Elem(XmlElem),
    Text(String),
}

impl XmlElem {
    pub(crate) fn attr(&self, full_or_local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == full_or_local || local_name(k) == full_or_local)
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn child(&self, name: &str) -> Option<&XmlElem> {
        self.elems().find(|e| e.name == name)
    }

    pub(crate) fn elems(&self) -> impl Iterator<Item = &XmlElem> {
        self.children.iter().filter_map(|n| match n {
            XmlNode::Elem(e) => Some(e),
            XmlNode::Text(_) => None,
        })
    }

    pub(crate) fn text_deep(&self) -> String {
        let mut out = String::new();
        for n in &self.children {
            match n {
                XmlNode::Text(t) => out.push_str(t),
                XmlNode::Elem(e) => out.push_str(&e.text_deep()),
            }
        }
        out
    }
}

pub(crate) fn local_name(raw: &str) -> &str {
    raw.rsplit_once(':').map_or(raw, |(_, l)| l)
}

pub(crate) fn parse_xml(bytes: &[u8]) -> Result<XmlElem, OdpError> {
    let mut p = Parser { src: bytes, pos: 0, depth: 0 };
    p.parse_root()
}

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn parse_root(&mut self) -> Result<XmlElem, OdpError> {
        if self.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.pos += 3;
        }
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() {
                return Err(OdpError::Invalid("empty XML document".into()));
            }
            if self.starts_with(b"<?") {
                self.skip_until(b"?>");
                continue;
            }
            if self.starts_with(b"<!--") {
                self.skip_until(b"-->");
                continue;
            }
            if self.starts_with(b"<!DOCTYPE") {
                self.skip_until(b">");
                continue;
            }
            return self.parse_elem();
        }
    }

    fn parse_elem(&mut self) -> Result<XmlElem, OdpError> {
        if self.depth >= MAX_DEPTH {
            return Err(OdpError::Invalid("XML nesting exceeds limit".into()));
        }
        if !self.consume(b"<") {
            return Err(OdpError::Invalid("expected '<' in XML".into()));
        }
        self.depth += 1;
        let name = self.read_name();
        if name.is_empty() {
            return Err(OdpError::Invalid("empty XML element name".into()));
        }
        let attrs = self.read_attrs()?;
        let self_closing = self.consume(b"/>");
        if !self_closing && !self.consume(b">") {
            return Err(OdpError::Invalid("unterminated XML start tag".into()));
        }
        let mut elem = XmlElem { name, attrs, children: Vec::new() };
        if !self_closing {
            self.read_children(&mut elem)?;
        }
        self.depth = self.depth.saturating_sub(1);
        Ok(elem)
    }

    fn read_children(&mut self, elem: &mut XmlElem) -> Result<(), OdpError> {
        while self.pos < self.src.len() {
            if self.starts_with(b"</") {
                self.pos += 2;
                let _ = self.read_name();
                self.skip_ws();
                let _ = self.consume(b">");
                return Ok(());
            }
            if self.starts_with(b"<!--") {
                self.skip_until(b"-->");
                continue;
            }
            if self.starts_with(b"<![CDATA[") {
                self.pos += 9;
                let start = self.pos;
                self.skip_until(b"]]>");
                let end = self.pos.saturating_sub(3).max(start);
                let text = String::from_utf8_lossy(self.src.get(start..end).unwrap_or_default()).into_owned();
                elem.children.push(XmlNode::Text(text));
                continue;
            }
            if self.starts_with(b"<") {
                elem.children.push(XmlNode::Elem(self.parse_elem()?));
            } else {
                let raw = self.read_text();
                elem.children.push(XmlNode::Text(unescape(&raw)));
            }
        }
        Err(OdpError::Invalid("unclosed XML element".into()))
    }

    fn read_attrs(&mut self) -> Result<Vec<(String, String)>, OdpError> {
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() || self.starts_with(b">") || self.starts_with(b"/>") {
                break;
            }
            let key = self.read_name();
            if key.is_empty() {
                return Err(OdpError::Invalid("malformed XML attribute".into()));
            }
            self.skip_ws();
            if !self.consume(b"=") {
                return Err(OdpError::Invalid("expected '=' in XML attribute".into()));
            }
            self.skip_ws();
            let val = self.read_attr_val()?;
            attrs.push((key, unescape(&val)));
        }
        Ok(attrs)
    }

    fn read_attr_val(&mut self) -> Result<String, OdpError> {
        let Some(&quote) = self.src.get(self.pos) else {
            return Err(OdpError::Invalid("missing attribute quote".into()));
        };
        if quote != b'"' && quote != b'\'' {
            return Err(OdpError::Invalid("expected quoted attribute".into()));
        }
        self.pos += 1;
        let start = self.pos;
        while self.src.get(self.pos).is_some_and(|&b| b != quote) {
            self.pos += 1;
        }
        let s = String::from_utf8_lossy(self.src.get(start..self.pos).unwrap_or_default()).into_owned();
        if self.pos < self.src.len() {
            self.pos += 1;
        }
        Ok(s)
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(&b) = self.src.get(self.pos) {
            if b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-' | b'.') {
                self.pos += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(self.src.get(start..self.pos).unwrap_or_default()).into_owned()
    }

    fn read_text(&mut self) -> String {
        let start = self.pos;
        while let Some(&b) = self.src.get(self.pos) {
            if b == b'<' {
                break;
            }
            self.pos += 1;
        }
        String::from_utf8_lossy(self.src.get(start..self.pos).unwrap_or_default()).into_owned()
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.src.get(self.pos) {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, pat: &[u8]) -> bool {
        self.src.get(self.pos..self.pos + pat.len()).is_some_and(|s| s == pat)
    }

    fn consume(&mut self, pat: &[u8]) -> bool {
        if self.starts_with(pat) {
            self.pos += pat.len();
            true
        } else {
            false
        }
    }

    fn skip_until(&mut self, pat: &[u8]) {
        while self.pos < self.src.len() {
            if self.consume(pat) {
                return;
            }
            self.pos += 1;
        }
    }
}

pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(idx) = rest.find('&') {
        out.push_str(&rest[..idx]);
        rest = &rest[idx + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            break;
        };
        let ent = &rest[..semi];
        rest = &rest[semi + 1..];
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            hex if hex.starts_with("#x") || hex.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&hex[2..], 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            dec if dec.starts_with('#') => {
                if let Some(ch) = dec[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(ent);
                out.push(';');
            }
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn push_escaped(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
}

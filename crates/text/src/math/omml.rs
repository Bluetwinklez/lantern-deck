//! OMML (`<m:oMath>`) XML serializer and bounded parser.

use super::{AccentKind, MAX_DEPTH, MAX_INPUT_BYTES, MathError, MathNode, NaryOp};

const OMML_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

/// Serialize a [`MathNode`] AST into an OMML `<m:oMath>` XML element.
pub fn to_omml(node: &MathNode) -> String {
    let mut out = String::from("<m:oMath xmlns:m=\"");
    out.push_str(OMML_NS);
    out.push_str("\">");
    write_node(node, &mut out);
    out.push_str("</m:oMath>");
    out
}

fn write_node(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(items) => {
            for item in items {
                write_node(item, out);
            }
        }
        MathNode::Ident(s) => write_run(s, false, out),
        MathNode::Num(s) | MathNode::Op(s) | MathNode::Text(s) => write_run(s, true, out),
        MathNode::Frac { num, den } => {
            out.push_str("<m:f><m:num>");
            write_node(num, out);
            out.push_str("</m:num><m:den>");
            write_node(den, out);
            out.push_str("</m:den></m:f>");
        }
        MathNode::Rad { deg, body } => write_rad(deg.as_deref(), body, out),
        MathNode::Sup { base, sup } => {
            out.push_str("<m:sSup><m:e>");
            write_node(base, out);
            out.push_str("</m:e><m:sup>");
            write_node(sup, out);
            out.push_str("</m:sup></m:sSup>");
        }
        MathNode::Sub { base, sub } => {
            out.push_str("<m:sSub><m:e>");
            write_node(base, out);
            out.push_str("</m:e><m:sub>");
            write_node(sub, out);
            out.push_str("</m:sub></m:sSub>");
        }
        MathNode::SubSup { base, sub, sup } => {
            out.push_str("<m:sSubSup><m:e>");
            write_node(base, out);
            out.push_str("</m:e><m:sub>");
            write_node(sub, out);
            out.push_str("</m:sub><m:sup>");
            write_node(sup, out);
            out.push_str("</m:sup></m:sSubSup>");
        }
        MathNode::Nary { op, sub, sup, body } => write_nary(*op, sub.as_deref(), sup.as_deref(), body, out),
        MathNode::Delim { open, close, body } => write_delim(open, close, body, out),
        MathNode::Matrix { rows } => write_matrix(rows, out),
        MathNode::Accent { kind, body } => write_accent(*kind, body, out),
    }
}

fn write_run(text: &str, normal: bool, out: &mut String) {
    out.push_str("<m:r>");
    if normal {
        out.push_str("<m:rPr><m:nor/></m:rPr>");
    }
    if text.starts_with(' ') || text.ends_with(' ') {
        out.push_str("<m:t xml:space=\"preserve\">");
    } else {
        out.push_str("<m:t>");
    }
    push_escaped(text, out);
    out.push_str("</m:t></m:r>");
}

fn write_rad(deg: Option<&MathNode>, body: &MathNode, out: &mut String) {
    out.push_str("<m:rad>");
    if let Some(d) = deg {
        out.push_str("<m:deg>");
        write_node(d, out);
        out.push_str("</m:deg>");
    } else {
        out.push_str("<m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>");
    }
    out.push_str("<m:e>");
    write_node(body, out);
    out.push_str("</m:e></m:rad>");
}

fn write_nary(op: NaryOp, sub: Option<&MathNode>, sup: Option<&MathNode>, body: &MathNode, out: &mut String) {
    out.push_str("<m:nary><m:naryPr><m:chr m:val=\"");
    push_escaped(op.symbol(), out);
    out.push_str("\"/>");
    if sub.is_none() {
        out.push_str("<m:subHide m:val=\"1\"/>");
    }
    if sup.is_none() {
        out.push_str("<m:supHide m:val=\"1\"/>");
    }
    out.push_str("</m:naryPr><m:sub>");
    if let Some(sb) = sub {
        write_node(sb, out);
    }
    out.push_str("</m:sub><m:sup>");
    if let Some(sp) = sup {
        write_node(sp, out);
    }
    out.push_str("</m:sup><m:e>");
    write_node(body, out);
    out.push_str("</m:e></m:nary>");
}

fn write_delim(open: &str, close: &str, body: &MathNode, out: &mut String) {
    out.push_str("<m:d><m:dPr><m:begChr m:val=\"");
    push_escaped(open, out);
    out.push_str("\"/><m:endChr m:val=\"");
    push_escaped(close, out);
    out.push_str("\"/></m:dPr><m:e>");
    write_node(body, out);
    out.push_str("</m:e></m:d>");
}

fn write_matrix(rows: &[Vec<MathNode>], out: &mut String) {
    out.push_str("<m:m>");
    for row in rows {
        out.push_str("<m:mr>");
        for cell in row {
            out.push_str("<m:e>");
            write_node(cell, out);
            out.push_str("</m:e>");
        }
        out.push_str("</m:mr>");
    }
    out.push_str("</m:m>");
}

fn write_accent(kind: AccentKind, body: &MathNode, out: &mut String) {
    if matches!(kind, AccentKind::Overline | AccentKind::Underline) {
        let pos = if kind == AccentKind::Underline { "bot" } else { "top" };
        out.push_str("<m:bar><m:barPr><m:pos m:val=\"");
        out.push_str(pos);
        out.push_str("\"/></m:barPr><m:e>");
        write_node(body, out);
        out.push_str("</m:e></m:bar>");
        return;
    }
    out.push_str("<m:acc><m:accPr><m:chr m:val=\"");
    push_escaped(kind.omml_chr(), out);
    out.push_str("\"/></m:accPr><m:e>");
    write_node(body, out);
    out.push_str("</m:e></m:acc>");
}

fn push_escaped(s: &str, out: &mut String) {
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

/// Minimal bounded XML DOM node used solely for parsing OMML fragments.
#[derive(Debug)]
struct XmlElem {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlElem>,
    text: String,
}

impl XmlElem {
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| local_name(k) == local).map(|(_, v)| v.as_str())
    }

    fn child(&self, local: &str) -> Option<&XmlElem> {
        self.children.iter().find(|c| c.name == local)
    }

    fn text_deep(&self) -> String {
        let mut s = self.text.clone();
        for c in &self.children {
            s.push_str(&c.text_deep());
        }
        s
    }
}

fn local_name(raw: &str) -> &str {
    raw.rsplit_once(':').map_or(raw, |(_, local)| local)
}

struct XmlParser<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> XmlParser<'a> {
    fn parse_root(&mut self) -> Result<XmlElem, MathError> {
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() {
                return Err(MathError::new("Empty OMML XML"));
            }
            if self.starts_with(b"<?") {
                self.skip_until(b"?>");
                continue;
            }
            if self.starts_with(b"<!--") {
                self.skip_until(b"-->");
                continue;
            }
            return self.parse_elem();
        }
    }

    fn parse_elem(&mut self) -> Result<XmlElem, MathError> {
        if self.depth >= MAX_DEPTH {
            return Err(MathError::new("OMML XML nesting is too deep"));
        }
        if !self.consume(b"<") {
            return Err(MathError::new("Expected '<' in OMML XML"));
        }
        self.depth += 1;
        let raw_name = self.read_name();
        if raw_name.is_empty() {
            return Err(MathError::new("Empty tag name in OMML XML"));
        }
        let attrs = self.read_attrs()?;
        let self_closing = self.consume(b"/>");
        if !self_closing && !self.consume(b">") {
            return Err(MathError::new("Unterminated start tag in OMML XML"));
        }
        let mut elem = XmlElem { name: local_name(&raw_name).to_string(), attrs, children: Vec::new(), text: String::new() };
        if !self_closing {
            self.read_children(&mut elem)?;
        }
        self.depth = self.depth.saturating_sub(1);
        Ok(elem)
    }

    fn read_children(&mut self, elem: &mut XmlElem) -> Result<(), MathError> {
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
            if self.starts_with(b"<") {
                elem.children.push(self.parse_elem()?);
            } else {
                let raw = self.read_text();
                elem.text.push_str(&unescape(&raw));
            }
        }
        Err(MathError::new("Unclosed tag in OMML XML"))
    }

    fn read_attrs(&mut self) -> Result<Vec<(String, String)>, MathError> {
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() || self.starts_with(b">") || self.starts_with(b"/>") {
                break;
            }
            let key = self.read_name();
            if key.is_empty() {
                return Err(MathError::new("Malformed attribute in OMML XML"));
            }
            self.skip_ws();
            if !self.consume(b"=") {
                return Err(MathError::new("Expected '=' in OMML attribute"));
            }
            self.skip_ws();
            let val = self.read_attr_val()?;
            attrs.push((key, unescape(&val)));
        }
        Ok(attrs)
    }

    fn read_attr_val(&mut self) -> Result<String, MathError> {
        let Some(&quote) = self.src.get(self.pos) else {
            return Err(MathError::new("Missing attribute quote"));
        };
        if quote != b'"' && quote != b'\'' {
            return Err(MathError::new("Expected quoted attribute value"));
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

fn unescape(s: &str) -> String {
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

/// Parse an OMML `<m:oMath>` (or `<m:oMathPara>` / `<a14:m>`) XML fragment into a [`MathNode`].
pub fn parse_omml(xml: &str) -> Result<MathNode, MathError> {
    if xml.len() > MAX_INPUT_BYTES {
        return Err(MathError::new("OMML XML exceeds maximum length"));
    }
    let mut parser = XmlParser { src: xml.as_bytes(), pos: 0, depth: 0 };
    let root = parser.parse_root()?;
    Ok(convert_elem(&root))
}

fn convert_children(elems: &[XmlElem]) -> MathNode {
    let mut items = Vec::new();
    for c in elems {
        if c.name.ends_with("Pr") {
            continue;
        }
        let node = convert_elem(c);
        if !node.is_empty() {
            items.push(node);
        }
    }
    MathNode::row(items)
}

fn convert_elem(e: &XmlElem) -> MathNode {
    match e.name.as_str() {
        "oMath" | "oMathPara" | "e" | "num" | "den" | "sub" | "sup" | "deg" => convert_children(&e.children),
        "r" => convert_run(e),
        "f" => MathNode::Frac {
            num: Box::new(e.child("num").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
            den: Box::new(e.child("den").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
        },
        "rad" => convert_rad(e),
        "sSup" => MathNode::Sup {
            base: Box::new(e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
            sup: Box::new(e.child("sup").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
        },
        "sSub" => MathNode::Sub {
            base: Box::new(e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
            sub: Box::new(e.child("sub").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
        },
        "sSubSup" => MathNode::SubSup {
            base: Box::new(e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
            sub: Box::new(e.child("sub").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
            sup: Box::new(e.child("sup").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]))),
        },
        "nary" => convert_nary(e),
        "d" => convert_delim(e),
        "m" => convert_matrix(e),
        "acc" => convert_acc(e),
        "bar" => convert_bar(e),
        "func" => convert_func(e),
        _ => convert_children(&e.children),
    }
}

fn convert_run(e: &XmlElem) -> MathNode {
    let normal = e.child("rPr").is_some_and(|pr| pr.child("nor").is_some());
    let text = e.child("t").map(XmlElem::text_deep).unwrap_or_else(|| e.text_deep());
    if text.is_empty() {
        return MathNode::Row(vec![]);
    }
    if normal {
        if text.chars().all(|c| c.is_ascii_digit() || c == '.') && text.chars().any(|c| c.is_ascii_digit()) {
            return MathNode::Num(text);
        }
        if !text.chars().any(char::is_alphanumeric) {
            return MathNode::Op(text);
        }
        return MathNode::Text(text);
    }
    MathNode::Ident(text)
}

fn convert_rad(e: &XmlElem) -> MathNode {
    let hide = e.child("radPr").and_then(|p| p.child("degHide")).and_then(|d| d.attr("val")).is_some_and(|v| v == "1" || v == "true");
    let deg = if hide {
        None
    } else {
        e.child("deg").map(convert_elem).filter(|n| !n.is_empty()).map(Box::new)
    };
    let body = e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]));
    MathNode::Rad { deg, body: Box::new(body) }
}

fn convert_nary(e: &XmlElem) -> MathNode {
    let chr = e.child("naryPr").and_then(|p| p.child("chr")).and_then(|c| c.attr("val")).unwrap_or("∫");
    let op = NaryOp::from_symbol(chr).unwrap_or(NaryOp::Int);
    let sub = e.child("sub").map(convert_elem).filter(|n| !n.is_empty()).map(Box::new);
    let sup = e.child("sup").map(convert_elem).filter(|n| !n.is_empty()).map(Box::new);
    let body = e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]));
    MathNode::Nary { op, sub, sup, body: Box::new(body) }
}

fn convert_delim(e: &XmlElem) -> MathNode {
    let pr = e.child("dPr");
    let open = pr.and_then(|p| p.child("begChr")).and_then(|c| c.attr("val")).unwrap_or("(").to_string();
    let close = pr.and_then(|p| p.child("endChr")).and_then(|c| c.attr("val")).unwrap_or(")").to_string();
    let mut parts = Vec::new();
    for c in &e.children {
        if c.name == "e" {
            let n = convert_elem(c);
            if !n.is_empty() {
                parts.push(n);
            }
        }
    }
    MathNode::Delim { open, close, body: Box::new(MathNode::row(parts)) }
}

fn convert_matrix(e: &XmlElem) -> MathNode {
    let mut rows = Vec::new();
    for mr in &e.children {
        if mr.name == "mr" {
            let cells: Vec<MathNode> = mr.children.iter().filter(|c| c.name == "e").map(convert_elem).collect();
            rows.push(cells);
        }
    }
    MathNode::Matrix { rows }
}

fn convert_acc(e: &XmlElem) -> MathNode {
    let chr = e.child("accPr").and_then(|p| p.child("chr")).and_then(|c| c.attr("val")).unwrap_or("\u{0304}");
    let kind = AccentKind::from_omml_chr(chr);
    let body = e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]));
    MathNode::Accent { kind, body: Box::new(body) }
}

fn convert_bar(e: &XmlElem) -> MathNode {
    let pos = e.child("barPr").and_then(|p| p.child("pos")).and_then(|p| p.attr("val")).unwrap_or("top");
    let kind = if pos == "bot" { AccentKind::Underline } else { AccentKind::Overline };
    let body = e.child("e").map(convert_elem).unwrap_or_else(|| MathNode::Row(vec![]));
    MathNode::Accent { kind, body: Box::new(body) }
}

fn convert_func(e: &XmlElem) -> MathNode {
    let mut items = Vec::new();
    if let Some(f) = e.child("fName") {
        let name = f.text_deep();
        if !name.is_empty() {
            items.push(MathNode::Text(name));
        }
    }
    if let Some(body) = e.child("e") {
        let n = convert_elem(body);
        if !n.is_empty() {
            items.push(n);
        }
    }
    MathNode::row(items)
}

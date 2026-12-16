//! LaTeX math parser, LaTeX serializer, and Unicode linear-text formatter.

use super::{AccentKind, MAX_DEPTH, MAX_INPUT_BYTES, MathError, MathNode, NaryOp};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Cmd(String),
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Caret,
    Underscore,
    Amp,
    NewRow,
    Ident(String),
    Num(String),
    Op(String),
}

fn tokenize(input: &str) -> Result<Vec<Tok>, MathError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(MathError::new("Equation exceeds maximum length"));
    }
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        match c {
            '{' => out.push(Tok::LBrace),
            '}' => out.push(Tok::RBrace),
            '[' => out.push(Tok::LBracket),
            ']' => out.push(Tok::RBracket),
            '^' => out.push(Tok::Caret),
            '_' => out.push(Tok::Underscore),
            '&' => out.push(Tok::Amp),
            '\\' => read_backslash(&mut chars, &mut out),
            d if d.is_ascii_digit() => out.push(Tok::Num(read_number(d, &mut chars))),
            a if a.is_alphabetic() => out.push(Tok::Ident(a.to_string())),
            _ => out.push(Tok::Op(c.to_string())),
        }
    }
    Ok(out)
}

fn read_backslash(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut Vec<Tok>) {
    match chars.peek().copied() {
        Some('\\') => {
            chars.next();
            out.push(Tok::NewRow);
        }
        Some(c) if c.is_ascii_alphabetic() => {
            let mut name = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_ascii_alphabetic() {
                    name.push(ch);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(Tok::Cmd(name));
        }
        Some(c) => {
            chars.next();
            out.push(Tok::Cmd(c.to_string()));
        }
        None => out.push(Tok::Op("\\".into())),
    }
}

fn read_number(first: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut num = String::new();
    num.push(first);
    let mut seen_dot = false;
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            num.push(ch);
            chars.next();
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
            num.push(ch);
            chars.next();
        } else {
            break;
        }
    }
    num
}

struct Parser {
    tokens: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.tokens.get(self.pos).cloned()?;
        self.pos += 1;
        Some(tok)
    }

    fn enter(&mut self) -> Result<(), MathError> {
        if self.depth >= MAX_DEPTH {
            return Err(MathError::new("Equation nesting is too deep"));
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_seq(&mut self, stop: Stop) -> Result<MathNode, MathError> {
        self.enter()?;
        let mut items = Vec::new();
        while let Some(tok) = self.peek() {
            if stop.matches(tok) {
                break;
            }
            let item = self.parse_scripted()?;
            items.push(item);
        }
        self.leave();
        Ok(MathNode::row(items))
    }

    fn parse_scripted(&mut self) -> Result<MathNode, MathError> {
        let mut base = self.parse_atom()?;
        if let MathNode::Nary { op, mut sub, mut sup, .. } = base {
            self.read_scripts(&mut sub, &mut sup)?;
            let body = if matches!(self.peek(), None | Some(Tok::RBrace | Tok::Amp | Tok::NewRow))
                || matches!(self.peek(), Some(Tok::Cmd(c)) if c == "right" || c == "end")
            {
                MathNode::Row(vec![])
            } else {
                self.parse_scripted()?
            };
            return Ok(MathNode::Nary { op, sub, sup, body: Box::new(body) });
        }
        let mut sub = None;
        let mut sup = None;
        self.read_scripts(&mut sub, &mut sup)?;
        base = match (sub, sup) {
            (Some(sb), Some(sp)) => MathNode::SubSup { base: Box::new(base), sub: sb, sup: sp },
            (Some(sb), None) => MathNode::Sub { base: Box::new(base), sub: sb },
            (None, Some(sp)) => MathNode::Sup { base: Box::new(base), sup: sp },
            (None, None) => base,
        };
        Ok(base)
    }

    fn read_scripts(&mut self, sub: &mut Option<Box<MathNode>>, sup: &mut Option<Box<MathNode>>) -> Result<(), MathError> {
        loop {
            match self.peek() {
                Some(Tok::Underscore) if sub.is_none() => {
                    self.next();
                    *sub = Some(Box::new(self.parse_arg()?));
                }
                Some(Tok::Caret) if sup.is_none() => {
                    self.next();
                    *sup = Some(Box::new(self.parse_arg()?));
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_arg(&mut self) -> Result<MathNode, MathError> {
        if matches!(self.peek(), Some(Tok::LBrace)) {
            self.next();
            let node = self.parse_seq(Stop::RBrace)?;
            if matches!(self.peek(), Some(Tok::RBrace)) {
                self.next();
            }
            return Ok(node);
        }
        self.parse_atom()
    }

    fn parse_atom(&mut self) -> Result<MathNode, MathError> {
        let Some(tok) = self.next() else {
            return Ok(MathNode::Row(vec![]));
        };
        match tok {
            Tok::LBrace => {
                let node = self.parse_seq(Stop::RBrace)?;
                if matches!(self.peek(), Some(Tok::RBrace)) {
                    self.next();
                }
                Ok(node)
            }
            Tok::RBrace | Tok::Amp | Tok::NewRow => Ok(MathNode::Row(vec![])),
            Tok::LBracket => Ok(MathNode::Op("[".into())),
            Tok::RBracket => Ok(MathNode::Op("]".into())),
            Tok::Caret => Ok(MathNode::Op("^".into())),
            Tok::Underscore => Ok(MathNode::Op("_".into())),
            Tok::Ident(s) => Ok(MathNode::Ident(s)),
            Tok::Num(s) => Ok(MathNode::Num(s)),
            Tok::Op(s) => Ok(MathNode::Op(s)),
            Tok::Cmd(name) => self.parse_cmd(&name),
        }
    }

    fn parse_cmd(&mut self, name: &str) -> Result<MathNode, MathError> {
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.parse_arg()?;
                let den = self.parse_arg()?;
                Ok(MathNode::Frac { num: Box::new(num), den: Box::new(den) })
            }
            "sqrt" => self.parse_sqrt(),
            "left" => self.parse_delim(),
            "begin" => self.parse_env(),
            "text" | "mathrm" | "mathbf" | "operatorname" => Ok(MathNode::Text(self.parse_raw_text_arg())),
            "hat" => self.parse_accent(AccentKind::Hat),
            "bar" => self.parse_accent(AccentKind::Bar),
            "vec" => self.parse_accent(AccentKind::Vec),
            "dot" => self.parse_accent(AccentKind::Dot),
            "ddot" => self.parse_accent(AccentKind::Ddot),
            "tilde" => self.parse_accent(AccentKind::Tilde),
            "overline" => self.parse_accent(AccentKind::Overline),
            "underline" => self.parse_accent(AccentKind::Underline),
            _ => Ok(cmd_symbol(name)),
        }
    }

    fn parse_sqrt(&mut self) -> Result<MathNode, MathError> {
        let deg = if matches!(self.peek(), Some(Tok::LBracket)) {
            self.next();
            let d = self.parse_seq(Stop::RBracket)?;
            if matches!(self.peek(), Some(Tok::RBracket)) {
                self.next();
            }
            Some(Box::new(d))
        } else {
            None
        };
        let body = self.parse_arg()?;
        Ok(MathNode::Rad { deg, body: Box::new(body) })
    }

    fn parse_accent(&mut self, kind: AccentKind) -> Result<MathNode, MathError> {
        let body = self.parse_arg()?;
        Ok(MathNode::Accent { kind, body: Box::new(body) })
    }

    fn parse_delim(&mut self) -> Result<MathNode, MathError> {
        let open = self.read_delim_char();
        let body = self.parse_seq(Stop::Right)?;
        let close = if matches!(self.peek(), Some(Tok::Cmd(c)) if c == "right") {
            self.next();
            self.read_delim_char()
        } else {
            String::new()
        };
        Ok(MathNode::Delim { open, close, body: Box::new(body) })
    }

    fn read_delim_char(&mut self) -> String {
        match self.next() {
            Some(Tok::Op(s)) if s == "." => String::new(),
            Some(Tok::Op(s)) => s,
            Some(Tok::LBracket) => "[".into(),
            Some(Tok::RBracket) => "]".into(),
            Some(Tok::Cmd(c)) => match c.as_str() {
                "{" | "lbrace" => "{".into(),
                "}" | "rbrace" => "}".into(),
                "|" | "Vert" => "‖".into(),
                "langle" => "⟨".into(),
                "rangle" => "⟩".into(),
                "lfloor" => "⌊".into(),
                "rfloor" => "⌋".into(),
                "lceil" => "⌈".into(),
                "rceil" => "⌉".into(),
                _ => c,
            },
            _ => String::new(),
        }
    }

    fn parse_env(&mut self) -> Result<MathNode, MathError> {
        let env = self.parse_raw_text_arg();
        let mut rows: Vec<Vec<MathNode>> = Vec::new();
        let mut cur_row: Vec<MathNode> = Vec::new();
        loop {
            let cell = self.parse_seq(Stop::Cell)?;
            cur_row.push(cell);
            match self.peek() {
                Some(Tok::Amp) => {
                    self.next();
                }
                Some(Tok::NewRow) => {
                    self.next();
                    rows.push(cur_row);
                    cur_row = Vec::new();
                }
                Some(Tok::Cmd(c)) if c == "end" => {
                    self.next();
                    let _ = self.parse_raw_text_arg();
                    rows.push(cur_row);
                    break;
                }
                None => {
                    rows.push(cur_row);
                    break;
                }
                _ => {
                    self.next();
                }
            }
        }
        let matrix = MathNode::Matrix { rows };
        let wrap = match env.as_str() {
            "pmatrix" => Some(("(", ")")),
            "bmatrix" => Some(("[", "]")),
            "Bmatrix" => Some(("{", "}")),
            "vmatrix" => Some(("|", "|")),
            "Vmatrix" => Some(("‖", "‖")),
            "cases" => Some(("{", "")),
            _ => None,
        };
        Ok(match wrap {
            Some((open, close)) => MathNode::Delim { open: open.into(), close: close.into(), body: Box::new(matrix) },
            None => matrix,
        })
    }

    fn parse_raw_text_arg(&mut self) -> String {
        if !matches!(self.peek(), Some(Tok::LBrace)) {
            return match self.next() {
                Some(Tok::Ident(s) | Tok::Num(s) | Tok::Op(s) | Tok::Cmd(s)) => s,
                _ => String::new(),
            };
        }
        self.next();
        let mut s = String::new();
        let mut depth = 1usize;
        while let Some(tok) = self.next() {
            match tok {
                Tok::LBrace => {
                    depth += 1;
                    s.push('{');
                }
                Tok::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    s.push('}');
                }
                Tok::Ident(v) | Tok::Num(v) | Tok::Op(v) => s.push_str(&v),
                Tok::Cmd(c) => s.push_str(&c),
                Tok::LBracket => s.push('['),
                Tok::RBracket => s.push(']'),
                Tok::Caret => s.push('^'),
                Tok::Underscore => s.push('_'),
                Tok::Amp => s.push('&'),
                Tok::NewRow => s.push_str("\\\\"),
            }
        }
        s
    }
}

#[derive(Clone, Copy)]
enum Stop {
    Eof,
    RBrace,
    RBracket,
    Right,
    Cell,
}

impl Stop {
    fn matches(self, tok: &Tok) -> bool {
        match self {
            Self::Eof => false,
            Self::RBrace => matches!(tok, Tok::RBrace),
            Self::RBracket => matches!(tok, Tok::RBracket),
            Self::Right => matches!(tok, Tok::Cmd(c) if c == "right"),
            Self::Cell => matches!(tok, Tok::Amp | Tok::NewRow) || matches!(tok, Tok::Cmd(c) if c == "end"),
        }
    }
}

fn cmd_symbol(name: &str) -> MathNode {
    if let Some(op) = nary_cmd(name) {
        return MathNode::Nary { op, sub: None, sup: None, body: Box::new(MathNode::Row(vec![])) };
    }
    if let Some(g) = greek_cmd(name) {
        return MathNode::Ident(g.into());
    }
    if let Some(op) = operator_cmd(name) {
        return MathNode::Op(op.into());
    }
    if is_named_func(name) {
        return MathNode::Text(name.into());
    }
    match name {
        "quad" | "qquad" => MathNode::Text("  ".into()),
        "," | ";" | ":" | " " => MathNode::Text(" ".into()),
        "!" => MathNode::Row(vec![]),
        "{" | "}" | "%" | "$" | "#" | "&" | "_" => MathNode::Op(name.into()),
        _ => MathNode::Ident(name.into()),
    }
}

fn nary_cmd(name: &str) -> Option<NaryOp> {
    match name {
        "sum" => Some(NaryOp::Sum),
        "prod" => Some(NaryOp::Prod),
        "coprod" => Some(NaryOp::Coprod),
        "int" => Some(NaryOp::Int),
        "iint" => Some(NaryOp::Iint),
        "iiint" => Some(NaryOp::Iiint),
        "oint" => Some(NaryOp::Oint),
        "bigcup" => Some(NaryOp::Union),
        "bigcap" => Some(NaryOp::Inter),
        _ => None,
    }
}

fn greek_cmd(name: &str) -> Option<&'static str> {
    match name {
        "alpha" => Some("α"),
        "beta" => Some("β"),
        "gamma" => Some("γ"),
        "delta" => Some("δ"),
        "epsilon" => Some("ϵ"),
        "varepsilon" => Some("ε"),
        "zeta" => Some("ζ"),
        "eta" => Some("η"),
        "theta" => Some("θ"),
        "vartheta" => Some("ϑ"),
        "iota" => Some("ι"),
        "kappa" => Some("κ"),
        "lambda" => Some("λ"),
        "mu" => Some("μ"),
        "nu" => Some("ν"),
        "xi" => Some("ξ"),
        "pi" => Some("π"),
        "rho" => Some("ρ"),
        "varrho" => Some("ϱ"),
        "sigma" => Some("σ"),
        "tau" => Some("τ"),
        "upsilon" => Some("υ"),
        "phi" => Some("ϕ"),
        "varphi" => Some("φ"),
        "chi" => Some("χ"),
        "psi" => Some("ψ"),
        "omega" => Some("ω"),
        "Gamma" => Some("Γ"),
        "Delta" => Some("Δ"),
        "Theta" => Some("Θ"),
        "Lambda" => Some("Λ"),
        "Xi" => Some("Ξ"),
        "Pi" => Some("Π"),
        "Sigma" => Some("Σ"),
        "Upsilon" => Some("Υ"),
        "Phi" => Some("Φ"),
        "Psi" => Some("Ψ"),
        "Omega" => Some("Ω"),
        _ => None,
    }
}

fn operator_cmd(name: &str) -> Option<&'static str> {
    match name {
        "pm" => Some("±"),
        "mp" => Some("∓"),
        "times" => Some("×"),
        "div" => Some("÷"),
        "cdot" => Some("·"),
        "ast" => Some("∗"),
        "star" => Some("⋆"),
        "circ" => Some("∘"),
        "bullet" => Some("•"),
        "leq" | "le" => Some("≤"),
        "geq" | "ge" => Some("≥"),
        "neq" | "ne" => Some("≠"),
        "approx" => Some("≈"),
        "equiv" => Some("≡"),
        "sim" => Some("∼"),
        "simeq" => Some("≃"),
        "cong" => Some("≅"),
        "propto" => Some("∝"),
        "ll" => Some("≪"),
        "gg" => Some("≫"),
        "in" => Some("∈"),
        "notin" => Some("∉"),
        "subset" => Some("⊂"),
        "subseteq" => Some("⊆"),
        "supset" => Some("⊃"),
        "supseteq" => Some("⊇"),
        "cup" => Some("∪"),
        "cap" => Some("∩"),
        "emptyset" | "varnothing" => Some("∅"),
        "forall" => Some("∀"),
        "exists" => Some("∃"),
        "neg" | "lnot" => Some("¬"),
        "land" | "wedge" => Some("∧"),
        "lor" | "vee" => Some("∨"),
        "to" | "rightarrow" => Some("→"),
        "leftarrow" | "gets" => Some("←"),
        "leftrightarrow" => Some("↔"),
        "Rightarrow" | "implies" => Some("⇒"),
        "Leftarrow" => Some("⇐"),
        "Leftrightarrow" | "iff" => Some("⇔"),
        "mapsto" => Some("↦"),
        "infty" => Some("∞"),
        "partial" => Some("∂"),
        "nabla" => Some("∇"),
        "angle" => Some("∠"),
        "perp" => Some("⊥"),
        "parallel" => Some("∥"),
        "triangle" => Some("△"),
        "degree" => Some("°"),
        "ldots" | "dots" => Some("…"),
        "cdots" => Some("⋯"),
        "vdots" => Some("⋮"),
        "ddots" => Some("⋱"),
        _ => None,
    }
}

fn is_named_func(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "log"
            | "ln"
            | "exp"
            | "det"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "lim"
            | "gcd"
            | "mod"
    )
}

/// Parse a LaTeX math string into a [`MathNode`] AST.
pub fn parse_latex(input: &str) -> Result<MathNode, MathError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MathError::new("Equation is empty"));
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser { tokens, pos: 0, depth: 0 };
    parser.parse_seq(Stop::Eof)
}

/// Serialize a [`MathNode`] AST back to LaTeX math syntax.
pub fn to_latex(node: &MathNode) -> String {
    let mut out = String::new();
    write_latex(node, &mut out);
    out
}

fn write_latex(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(items) => {
            for (i, item) in items.iter().enumerate() {
                if i > 0 && needs_space(items.get(i - 1), item) {
                    out.push(' ');
                }
                write_latex(item, out);
            }
        }
        MathNode::Ident(s) => write_symbol_latex(s, out),
        MathNode::Num(s) => out.push_str(s),
        MathNode::Op(s) => write_symbol_latex(s, out),
        MathNode::Text(s) => {
            if is_named_func(s) {
                out.push('\\');
                out.push_str(s);
            } else {
                out.push_str("\\text{");
                out.push_str(s);
                out.push('}');
            }
        }
        MathNode::Frac { num, den } => {
            out.push_str("\\frac{");
            write_latex(num, out);
            out.push_str("}{");
            write_latex(den, out);
            out.push('}');
        }
        MathNode::Rad { deg, body } => {
            out.push_str("\\sqrt");
            if let Some(d) = deg {
                out.push('[');
                write_latex(d, out);
                out.push(']');
            }
            out.push('{');
            write_latex(body, out);
            out.push('}');
        }
        MathNode::Sup { base, sup } => {
            write_latex(base, out);
            out.push_str("^{");
            write_latex(sup, out);
            out.push('}');
        }
        MathNode::Sub { base, sub } => {
            write_latex(base, out);
            out.push_str("_{");
            write_latex(sub, out);
            out.push('}');
        }
        MathNode::SubSup { base, sub, sup } => {
            write_latex(base, out);
            out.push_str("_{");
            write_latex(sub, out);
            out.push_str("}^{");
            write_latex(sup, out);
            out.push('}');
        }
        MathNode::Nary { op, sub, sup, body } => {
            out.push_str(op.latex());
            if let Some(sb) = sub {
                out.push_str("_{");
                write_latex(sb, out);
                out.push('}');
            }
            if let Some(sp) = sup {
                out.push_str("^{");
                write_latex(sp, out);
                out.push('}');
            }
            if !body.is_empty() {
                out.push(' ');
                write_latex(body, out);
            }
        }
        MathNode::Delim { open, close, body } => {
            out.push_str("\\left");
            out.push_str(if open.is_empty() { "." } else { open });
            write_latex(body, out);
            out.push_str("\\right");
            out.push_str(if close.is_empty() { "." } else { close });
        }
        MathNode::Matrix { rows } => {
            out.push_str("\\begin{matrix}");
            for (ri, row) in rows.iter().enumerate() {
                if ri > 0 {
                    out.push_str(" \\\\ ");
                }
                for (ci, cell) in row.iter().enumerate() {
                    if ci > 0 {
                        out.push_str(" & ");
                    }
                    write_latex(cell, out);
                }
            }
            out.push_str("\\end{matrix}");
        }
        MathNode::Accent { kind, body } => {
            out.push_str(kind.latex());
            out.push('{');
            write_latex(body, out);
            out.push('}');
        }
    }
}

fn needs_space(prev: Option<&MathNode>, cur: &MathNode) -> bool {
    matches!(prev, Some(MathNode::Op(_))) || matches!(cur, MathNode::Op(_))
}

fn write_symbol_latex(s: &str, out: &mut String) {
    let mapped = match s {
        "α" => Some("\\alpha"),
        "β" => Some("\\beta"),
        "γ" => Some("\\gamma"),
        "δ" => Some("\\delta"),
        "ε" => Some("\\varepsilon"),
        "θ" => Some("\\theta"),
        "λ" => Some("\\lambda"),
        "μ" => Some("\\mu"),
        "π" => Some("\\pi"),
        "σ" => Some("\\sigma"),
        "φ" => Some("\\varphi"),
        "ω" => Some("\\omega"),
        "Δ" => Some("\\Delta"),
        "Σ" => Some("\\Sigma"),
        "Ω" => Some("\\Omega"),
        "±" => Some("\\pm"),
        "×" => Some("\\times"),
        "÷" => Some("\\div"),
        "·" => Some("\\cdot"),
        "≤" => Some("\\leq"),
        "≥" => Some("\\geq"),
        "≠" => Some("\\neq"),
        "≈" => Some("\\approx"),
        "∞" => Some("\\infty"),
        "→" => Some("\\to"),
        "⇒" => Some("\\Rightarrow"),
        _ => None,
    };
    if let Some(cmd) = mapped {
        out.push_str(cmd);
    } else {
        out.push_str(s);
    }
}

/// Produce a readable single-line Unicode representation for `Run.text` (search, clipboard, fallback).
pub fn to_linear(node: &MathNode) -> String {
    let mut out = String::new();
    write_linear(node, &mut out);
    out
}

fn write_linear(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(items) => {
            for item in items {
                write_linear(item, out);
            }
        }
        MathNode::Ident(s) | MathNode::Num(s) | MathNode::Text(s) => out.push_str(s),
        MathNode::Op(s) => {
            if matches!(s.as_str(), "+" | "-" | "=" | "<" | ">" | "≤" | "≥" | "≠" | "±" | "×" | "÷" | "≈" | "→" | "⇒") {
                out.push(' ');
                out.push_str(s);
                out.push(' ');
            } else {
                out.push_str(s);
            }
        }
        MathNode::Frac { num, den } => {
            out.push('(');
            write_linear(num, out);
            out.push_str(")/(");
            write_linear(den, out);
            out.push(')');
        }
        MathNode::Rad { deg, body } => {
            if let Some(d) = deg {
                write_linear(d, out);
            }
            out.push('√');
            out.push('(');
            write_linear(body, out);
            out.push(')');
        }
        MathNode::Sup { base, sup } => {
            write_linear(base, out);
            out.push('^');
            write_linear(sup, out);
        }
        MathNode::Sub { base, sub } => {
            write_linear(base, out);
            out.push('_');
            write_linear(sub, out);
        }
        MathNode::SubSup { base, sub, sup } => {
            write_linear(base, out);
            out.push('_');
            write_linear(sub, out);
            out.push('^');
            write_linear(sup, out);
        }
        MathNode::Nary { op, sub, sup, body } => {
            out.push_str(op.symbol());
            if let Some(sb) = sub {
                out.push('_');
                write_linear(sb, out);
            }
            if let Some(sp) = sup {
                out.push('^');
                write_linear(sp, out);
            }
            if !body.is_empty() {
                out.push(' ');
                write_linear(body, out);
            }
        }
        MathNode::Delim { open, close, body } => {
            out.push_str(open);
            write_linear(body, out);
            out.push_str(close);
        }
        MathNode::Matrix { rows } => {
            out.push('[');
            for (ri, row) in rows.iter().enumerate() {
                if ri > 0 {
                    out.push_str("; ");
                }
                for (ci, cell) in row.iter().enumerate() {
                    if ci > 0 {
                        out.push_str(", ");
                    }
                    write_linear(cell, out);
                }
            }
            out.push(']');
        }
        MathNode::Accent { body, .. } => write_linear(body, out),
    }
}

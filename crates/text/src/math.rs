//! LaTeX and Office Math Markup Language (OMML) equation AST, converters, and box layout.
//!
//! Converts between LaTeX math syntax and OMML (`<m:oMath>`) XML, produces a readable Unicode
//! linear form for `Run.text` (search, clipboard, PDF text layer), and lays out structured math
//! boxes (fractions, radicals, scripts, large n-ary operators, delimiters, matrices, accents)
//! into positioned [`GlyphRun`](super::GlyphRun)s and [`Deco`](super::Deco) rules.

mod latex;
pub(crate) mod layout;
mod omml;

use std::fmt;

pub use latex::{parse_latex, to_latex, to_linear};
pub use omml::{parse_omml, to_omml};

/// Maximum nesting depth accepted by the LaTeX and OMML parsers.
pub(crate) const MAX_DEPTH: usize = 32;
/// Maximum input byte length accepted by the LaTeX and OMML parsers.
pub(crate) const MAX_INPUT_BYTES: usize = 16 * 1024;

/// Error returned when parsing LaTeX or OMML math input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathError {
    pub message: String,
}

impl MathError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MathError {}

/// A large n-ary operator (`\sum`, `\prod`, `\int`, …).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NaryOp {
    Sum,
    Prod,
    Coprod,
    Int,
    Iint,
    Iiint,
    Oint,
    Union,
    Inter,
}

impl NaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Sum => "∑",
            Self::Prod => "∏",
            Self::Coprod => "∐",
            Self::Int => "∫",
            Self::Iint => "∬",
            Self::Iiint => "∭",
            Self::Oint => "∮",
            Self::Union => "⋃",
            Self::Inter => "⋂",
        }
    }

    pub fn latex(self) -> &'static str {
        match self {
            Self::Sum => "\\sum",
            Self::Prod => "\\prod",
            Self::Coprod => "\\coprod",
            Self::Int => "\\int",
            Self::Iint => "\\iint",
            Self::Iiint => "\\iiint",
            Self::Oint => "\\oint",
            Self::Union => "\\bigcup",
            Self::Inter => "\\bigcap",
        }
    }

    pub fn from_symbol(s: &str) -> Option<Self> {
        match s.trim() {
            "∑" => Some(Self::Sum),
            "∏" => Some(Self::Prod),
            "∐" => Some(Self::Coprod),
            "∫" => Some(Self::Int),
            "∬" => Some(Self::Iint),
            "∭" => Some(Self::Iiint),
            "∮" => Some(Self::Oint),
            "⋃" => Some(Self::Union),
            "⋂" => Some(Self::Inter),
            _ => None,
        }
    }
}

/// Accent placed over or under a base expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentKind {
    Hat,
    Bar,
    Vec,
    Dot,
    Ddot,
    Tilde,
    Overline,
    Underline,
}

impl AccentKind {
    pub fn omml_chr(self) -> &'static str {
        match self {
            Self::Hat => "\u{0302}",
            Self::Bar | Self::Overline => "\u{0304}",
            Self::Vec => "\u{20D7}",
            Self::Dot => "\u{0307}",
            Self::Ddot => "\u{0308}",
            Self::Tilde => "\u{0303}",
            Self::Underline => "\u{0332}",
        }
    }

    pub fn display_mark(self) -> &'static str {
        match self {
            Self::Hat => "^",
            Self::Bar | Self::Overline | Self::Underline => "¯",
            Self::Vec => "→",
            Self::Dot => "˙",
            Self::Ddot => "¨",
            Self::Tilde => "~",
        }
    }

    pub fn latex(self) -> &'static str {
        match self {
            Self::Hat => "\\hat",
            Self::Bar => "\\bar",
            Self::Vec => "\\vec",
            Self::Dot => "\\dot",
            Self::Ddot => "\\ddot",
            Self::Tilde => "\\tilde",
            Self::Overline => "\\overline",
            Self::Underline => "\\underline",
        }
    }

    pub fn from_omml_chr(s: &str) -> Self {
        match s.trim() {
            "\u{0302}" | "^" | "ˆ" => Self::Hat,
            "\u{20D7}" | "→" => Self::Vec,
            "\u{0307}" | "˙" | "." => Self::Dot,
            "\u{0308}" | "¨" => Self::Ddot,
            "\u{0303}" | "~" | "˜" => Self::Tilde,
            "\u{0332}" | "_" => Self::Underline,
            _ => Self::Bar,
        }
    }
}

/// Structured math expression tree shared by LaTeX, OMML, and box layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathNode {
    /// Horizontal sequence of child expressions.
    Row(Vec<MathNode>),
    /// Italicized variable or symbol identifier (`x`, `α`).
    Ident(String),
    /// Upright numeric literal (`42`, `3.14`).
    Num(String),
    /// Upright operator or punctuation (`+`, `=`, `±`).
    Op(String),
    /// Upright roman text or named function (`sin`, `\text{if }`).
    Text(String),
    /// Stacked fraction (`\frac{num}{den}`).
    Frac { num: Box<MathNode>, den: Box<MathNode> },
    /// Radical (`\sqrt{body}` or `\sqrt[deg]{body}`).
    Rad { deg: Option<Box<MathNode>>, body: Box<MathNode> },
    /// Superscript (`base^{sup}`).
    Sup { base: Box<MathNode>, sup: Box<MathNode> },
    /// Subscript (`base_{sub}`).
    Sub { base: Box<MathNode>, sub: Box<MathNode> },
    /// Combined subscript and superscript (`base_{sub}^{sup}`).
    SubSup { base: Box<MathNode>, sub: Box<MathNode>, sup: Box<MathNode> },
    /// Large n-ary operator with optional limits and body.
    Nary { op: NaryOp, sub: Option<Box<MathNode>>, sup: Option<Box<MathNode>>, body: Box<MathNode> },
    /// Delimited expression (`\left( ... \right)`).
    Delim { open: String, close: String, body: Box<MathNode> },
    /// Grid of rows and cells (`\begin{matrix}...\end{matrix}`).
    Matrix { rows: Vec<Vec<MathNode>> },
    /// Accented expression (`\hat{x}`, `\overline{AB}`).
    Accent { kind: AccentKind, body: Box<MathNode> },
}

impl MathNode {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Row(items) => items.is_empty(),
            Self::Ident(s) | Self::Num(s) | Self::Op(s) | Self::Text(s) => s.is_empty(),
            Self::Matrix { rows } => rows.is_empty(),
            _ => false,
        }
    }

    pub(crate) fn row(mut items: Vec<MathNode>) -> MathNode {
        if items.len() == 1
            && let Some(one) = items.pop()
        {
            return one;
        }
        MathNode::Row(items)
    }
}

/// Convert a LaTeX math expression into an OMML `<m:oMath>` XML string.
pub fn latex_to_omml(latex: &str) -> Result<String, MathError> {
    let ast = parse_latex(latex)?;
    Ok(to_omml(&ast))
}

/// Convert an OMML `<m:oMath>` XML string into a LaTeX math expression.
pub fn omml_to_latex(omml: &str) -> Result<String, MathError> {
    let ast = parse_omml(omml)?;
    Ok(to_latex(&ast))
}

/// Convert a LaTeX math expression into `(omml_xml, linear_unicode_text)`.
pub fn compile_latex(latex: &str) -> Result<(String, String), MathError> {
    let ast = parse_latex(latex)?;
    Ok((to_omml(&ast), to_linear(&ast)))
}

#[cfg(test)]
mod tests {
    use super::{MAX_DEPTH, compile_latex, parse_latex, parse_omml, to_latex, to_omml};

    #[test]
    fn latex_omml_round_trip_fraction_and_sum() {
        let src = r"\frac{a}{b} + \sum_{i=1}^{n} x_i";
        let ast = parse_latex(src).ok();
        assert!(ast.is_some());
        if let Some(ast) = ast {
            let xml = to_omml(&ast);
            assert!(xml.contains("<m:f>"));
            assert!(xml.contains("<m:nary>"));
            let back = parse_omml(&xml).ok();
            assert_eq!(back, Some(ast));
        }
    }

    #[test]
    fn latex_omml_round_trip_radical_and_matrix() {
        let src = r"\sqrt[3]{x^2 + 1} = \begin{pmatrix} a & b \\ c & d \end{pmatrix}";
        let ast = parse_latex(src).ok();
        assert!(ast.is_some());
        if let Some(ast) = ast {
            let xml = to_omml(&ast);
            assert!(xml.contains("<m:rad>"));
            assert!(xml.contains("<m:m>"));
            let back = parse_omml(&xml).ok();
            assert_eq!(back, Some(ast.clone()));
            let latex_back = to_latex(&ast);
            assert!(latex_back.contains(r"\sqrt[3]"));
            assert!(latex_back.contains(r"\begin{matrix}"));
        }
    }

    #[test]
    fn linear_text_for_quadratic_formula() {
        let compiled = compile_latex(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}").ok();
        assert!(compiled.is_some());
        if let Some((omml, linear)) = compiled {
            assert!(omml.starts_with("<m:oMath"));
            assert!(linear.contains("±"));
            assert!(linear.contains("√"));
        }
    }

    #[test]
    fn rejects_excessive_nesting() {
        let deep = format!("{}{}", "{".repeat(MAX_DEPTH + 4), "}".repeat(MAX_DEPTH + 4));
        assert!(parse_latex(&deep).is_err());
    }

    #[test]
    fn math_box_layout_produces_rules_and_expanded_bounds() {
        use lantern_deck_geom::{Rect, Xfrm};
        use lantern_deck_model::defaults;
        use lantern_deck_model::resolve::Ctx;
        use lantern_deck_model::text::{Paragraph, Run, RunKind, TextBody};
        use lantern_deck_model::{LayoutType, Presentation};

        let mut p = Presentation::default();
        let Some(lay_id) = defaults::layout_of_kind(&p, LayoutType::TitleAndContent) else {
            return;
        };
        let Some(mut s) = defaults::new_slide(&mut p, lay_id) else {
            return;
        };
        let mut sh = s.shapes.remove(1);
        sh.xfrm = Some(Xfrm::new(0.0, 0.0, 400.0, 200.0));

        let plain_body = TextBody::from_text("x");
        sh.text = Some(plain_body.clone());
        s.shapes = vec![sh.clone()];
        p.slides = vec![std::sync::Arc::new(s.clone())];
        let Some(ctx) = Ctx::for_slide(&p, &p.slides[0]) else {
            return;
        };
        let opts = crate::Opts { rect: Rect::new(0.0, 0.0, 400.0, 200.0), fields: &crate::NoFields, prompt_color: None, no_shrink: false };
        let plain = crate::layout(&ctx, &sh, &plain_body, &opts);

        let compiled = compile_latex(r"\frac{a}{b} + \sqrt{x^2 + 1} + \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}");
        assert!(compiled.is_ok());
        let Ok((omml, linear)) = compiled else {
            return;
        };
        let math_body = TextBody {
            paragraphs: vec![Paragraph {
                runs: vec![Run { text: linear, props: Default::default(), kind: RunKind::Math { omml } }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let laid = crate::layout(&ctx, &sh, &math_body, &opts);
        assert!(!laid.runs.is_empty());
        assert!(laid.decos.len() >= 2, "expected fraction bar and radical overbar");
        assert!(laid.content_height > plain.content_height);
    }
}

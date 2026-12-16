//! Box-model math layout converting a [`MathNode`] tree into positioned [`GlyphRun`]s and [`Deco`] rules.

use std::sync::Arc;

use lantern_deck_fonts::{FontDb, FontFace};
use lantern_deck_geom::Rect;

use super::{AccentKind, MathNode, NaryOp};
use crate::breaking::measure_str;
use crate::run::{Deco, DecoLine, GlyphRun};
use crate::style::Style;
use crate::TextLayout;

/// Positioned glyph run inside a laid-out math box, relative to `(0, 0)` on the equation baseline.
#[derive(Clone)]
pub(crate) struct MathGlyphItem {
    face: Arc<FontFace>,
    size: f64,
    fake_italic: bool,
    glyphs: Vec<(u32, f64, f64)>,
}

/// Positioned horizontal or vertical rule (fraction bar, radical overbar, overline/underline),
/// relative to `(0, 0)` on the equation baseline.
#[derive(Clone, Copy)]
pub(crate) struct MathRuleItem {
    rect: Rect,
}

/// Measured and positioned math box, with `(0, 0)` at the left edge on the math baseline.
#[derive(Clone)]
pub(crate) struct MathBox {
    pub(crate) width: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    pub(crate) glyphs: Vec<MathGlyphItem>,
    pub(crate) rules: Vec<MathRuleItem>,
}

impl MathBox {
    fn empty() -> Self {
        Self { width: 0.0, ascent: 0.0, descent: 0.0, glyphs: Vec::new(), rules: Vec::new() }
    }

    fn shift(&mut self, dx: f64, dy: f64) {
        for item in &mut self.glyphs {
            for g in &mut item.glyphs {
                g.1 += dx;
                g.2 += dy;
            }
        }
        for rule in &mut self.rules {
            rule.rect = Rect::new(rule.rect.x0 + dx, rule.rect.y0 + dy, rule.rect.x1 + dx, rule.rect.y1 + dy);
        }
    }

    fn append_shifted(&mut self, mut other: MathBox, dx: f64, dy: f64) {
        other.shift(dx, dy);
        self.glyphs.extend(other.glyphs);
        self.rules.extend(other.rules);
    }
}

/// Typographic metrics derived from the base font size (aligned with OpenType MATH table defaults).
#[derive(Clone, Copy)]
struct MathMetrics {
    axis_height: f64,
    rule_thickness: f64,
    script_scale: f64,
    min_size: f64,
    frac_gap: f64,
    op_pad: f64,
}

impl MathMetrics {
    fn for_size(size: f64) -> Self {
        Self {
            axis_height: size * 0.28,
            rule_thickness: (size * 0.055).max(0.6),
            script_scale: 0.68,
            min_size: 5.0,
            frac_gap: (size * 0.14).max(1.2),
            op_pad: size * 0.16,
        }
    }
}

struct MathCtx<'a> {
    roman: &'a Arc<FontFace>,
    italic: Arc<FontFace>,
    fake_italic: bool,
    style_name: &'static str,
}

impl<'a> MathCtx<'a> {
    fn new(st: &'a Style) -> Self {
        let db = FontDb::global();
        let italic_style = if st.face.weight >= 550.0 { "Bold Italic" } else { "Italic" };
        let italic = db.document_face(&st.face.family, italic_style);
        let fake_italic = !italic.italic;
        Self { roman: &st.face, italic, fake_italic, style_name: st.style_name }
    }

    fn script_size(&self, size: f64, m: MathMetrics) -> f64 {
        (size * m.script_scale).max(m.min_size)
    }
}

/// Measure and lay out `node` into a [`MathBox`] at the base style `st`.
pub(crate) fn layout_math(node: &MathNode, st: &Style) -> MathBox {
    let ctx = MathCtx::new(st);
    layout_node(node, &ctx, st.size)
}

fn layout_node(node: &MathNode, ctx: &MathCtx<'_>, size: f64) -> MathBox {
    let m = MathMetrics::for_size(size);
    match node {
        MathNode::Row(items) => layout_row(items, ctx, size),
        MathNode::Ident(s) => layout_text(s, ctx, size, true),
        MathNode::Num(s) | MathNode::Text(s) => layout_text(s, ctx, size, false),
        MathNode::Op(s) => layout_op(s, ctx, size, m),
        MathNode::Frac { num, den } => layout_frac(num, den, ctx, size, m),
        MathNode::Rad { deg, body } => layout_rad(deg.as_deref(), body, ctx, size, m),
        MathNode::Sup { base, sup } => layout_scripts(base, None, Some(sup), ctx, size, m),
        MathNode::Sub { base, sub } => layout_scripts(base, Some(sub), None, ctx, size, m),
        MathNode::SubSup { base, sub, sup } => layout_scripts(base, Some(sub), Some(sup), ctx, size, m),
        MathNode::Nary { op, sub, sup, body } => layout_nary(*op, sub.as_deref(), sup.as_deref(), body, ctx, size, m),
        MathNode::Delim { open, close, body } => layout_delim(open, close, body, ctx, size, m),
        MathNode::Matrix { rows } => layout_matrix(rows, ctx, size, m),
        MathNode::Accent { kind, body } => layout_accent(*kind, body, ctx, size, m),
    }
}

fn layout_row(items: &[MathNode], ctx: &MathCtx<'_>, size: f64) -> MathBox {
    let mut out = MathBox::empty();
    let mut x = 0.0;
    for item in items {
        let b = layout_node(item, ctx, size);
        out.ascent = out.ascent.max(b.ascent);
        out.descent = out.descent.max(b.descent);
        let w = b.width;
        out.append_shifted(b, x, 0.0);
        x += w;
    }
    out.width = x;
    out
}

fn layout_text(text: &str, ctx: &MathCtx<'_>, size: f64, italic: bool) -> MathBox {
    if text.is_empty() {
        return MathBox::empty();
    }
    let preferred = if italic { &ctx.italic } else { ctx.roman };
    let chars: Vec<char> = text.chars().collect();
    let db = FontDb::global();
    let face = if lantern_deck_fonts::covers_cluster(preferred, &chars) {
        preferred.clone()
    } else {
        db.cascade(&chars, std::slice::from_ref(preferred), ctx.style_name)
    };
    let (w, placed) = measure_str(&face, size, text);
    let scale = size / face.upem.max(1.0);
    let ascent = (face.ascent * scale).max(size * 0.72);
    let descent = (face.descent.abs() * scale).max(size * 0.22);
    let glyphs = placed.into_iter().map(|(gid, gx)| (gid, gx, 0.0)).collect();
    let fake_italic = italic && ctx.fake_italic && !face.italic;
    MathBox {
        width: w,
        ascent,
        descent,
        glyphs: vec![MathGlyphItem { face, size, fake_italic, glyphs }],
        rules: Vec::new(),
    }
}

fn layout_op(op: &str, ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    let mut b = layout_text(op, ctx, size, false);
    let spaced = matches!(op, "+" | "-" | "=" | "<" | ">" | "≤" | "≥" | "≠" | "±" | "∓" | "×" | "÷" | "≈" | "≡" | "→" | "⇒" | "⇔");
    if spaced {
        b.shift(m.op_pad, 0.0);
        b.width += m.op_pad * 2.0;
    }
    b
}

fn layout_frac(num: &MathNode, den: &MathNode, ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    let inner_size = (size * 0.84).max(m.min_size);
    let nb = layout_node(num, ctx, inner_size);
    let db = layout_node(den, ctx, inner_size);
    let pad = size * 0.1;
    let bar_w = nb.width.max(db.width) + pad * 2.0;
    let bar_y = -m.axis_height;
    let num_y = bar_y - m.rule_thickness * 0.5 - m.frac_gap - nb.descent;
    let den_y = bar_y + m.rule_thickness * 0.5 + m.frac_gap + db.ascent;
    let mut out = MathBox {
        width: bar_w,
        ascent: (-num_y + nb.ascent).max(size * 0.8),
        descent: (den_y + db.descent).max(size * 0.3),
        glyphs: Vec::new(),
        rules: vec![MathRuleItem {
            rect: Rect::new(pad * 0.5, bar_y - m.rule_thickness * 0.5, bar_w - pad * 0.5, bar_y + m.rule_thickness * 0.5),
        }],
    };
    let num_x = (bar_w - nb.width) * 0.5;
    let den_x = (bar_w - db.width) * 0.5;
    out.append_shifted(nb, num_x, num_y);
    out.append_shifted(db, den_x, den_y);
    out
}

fn layout_rad(deg: Option<&MathNode>, body: &MathNode, ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    let bb = layout_node(body, ctx, size);
    let rad_size = (bb.ascent + bb.descent).max(size);
    let sym = layout_text("√", ctx, rad_size * 0.95, false);
    let mut out = MathBox::empty();
    let mut x = 0.0;
    if let Some(d) = deg {
        let db = layout_node(d, ctx, (size * 0.56).max(m.min_size));
        let dy = -(bb.ascent * 0.55);
        out.ascent = out.ascent.max(-dy + db.ascent);
        let dw = db.width;
        out.append_shifted(db, 0.0, dy);
        x += (dw - size * 0.12).max(dw * 0.65);
    }
    let sym_w = sym.width.max(size * 0.5);
    let bar_y = -(bb.ascent + m.frac_gap * 0.8);
    let sym_y = bar_y + sym.ascent;
    out.ascent = out.ascent.max(-bar_y + m.rule_thickness);
    out.descent = out.descent.max(bb.descent).max(sym_y + sym.descent);
    out.append_shifted(sym, x, sym_y.min(0.0));
    let body_x = x + sym_w + size * 0.06;
    let body_w = bb.width;
    out.append_shifted(bb, body_x, 0.0);
    out.rules.push(MathRuleItem {
        rect: Rect::new(x + sym_w * 0.82, bar_y, body_x + body_w + size * 0.08, bar_y + m.rule_thickness),
    });
    out.width = body_x + body_w + size * 0.1;
    out
}

fn layout_scripts(
    base: &MathNode,
    sub: Option<&MathNode>,
    sup: Option<&MathNode>,
    ctx: &MathCtx<'_>,
    size: f64,
    m: MathMetrics,
) -> MathBox {
    let bb = layout_node(base, ctx, size);
    let s_size = ctx.script_size(size, m);
    let mut out = MathBox { width: bb.width, ascent: bb.ascent, descent: bb.descent, glyphs: Vec::new(), rules: Vec::new() };
    let sx = bb.width + size * 0.04;
    let base_asc = bb.ascent;
    let base_desc = bb.descent;
    out.append_shifted(bb, 0.0, 0.0);
    let mut script_w = 0.0f64;
    if let Some(sp) = sup {
        let sb = layout_node(sp, ctx, s_size);
        let sy = -(base_asc * 0.55).max(size * 0.36);
        out.ascent = out.ascent.max(-sy + sb.ascent);
        script_w = script_w.max(sb.width);
        out.append_shifted(sb, sx, sy);
    }
    if let Some(sb_node) = sub {
        let sb = layout_node(sb_node, ctx, s_size);
        let sy = (base_desc * 0.5 + size * 0.24).max(size * 0.24);
        out.descent = out.descent.max(sy + sb.descent);
        script_w = script_w.max(sb.width);
        out.append_shifted(sb, sx, sy);
    }
    out.width = sx + script_w;
    out
}

fn layout_nary(
    op: NaryOp,
    sub: Option<&MathNode>,
    sup: Option<&MathNode>,
    body: &MathNode,
    ctx: &MathCtx<'_>,
    size: f64,
    m: MathMetrics,
) -> MathBox {
    let op_size = size * 1.45;
    let ob = layout_text(op.symbol(), ctx, op_size, false);
    let lim_size = ctx.script_size(size, m);
    let sub_b = sub.map(|n| layout_node(n, ctx, lim_size));
    let sup_b = sup.map(|n| layout_node(n, ctx, lim_size));
    let col_w = ob
        .width
        .max(sub_b.as_ref().map_or(0.0, |b| b.width))
        .max(sup_b.as_ref().map_or(0.0, |b| b.width));
    let mut out = MathBox::empty();
    let op_y = (ob.ascent - ob.descent) * 0.5 - m.axis_height;
    let op_top = op_y - ob.ascent;
    let op_bot = op_y + ob.descent;
    out.ascent = (-op_top).max(size * 0.8);
    out.descent = op_bot.max(size * 0.3);
    let ob_w = ob.width;
    out.append_shifted(ob, (col_w - ob_w) * 0.5, op_y);
    if let Some(sp) = sup_b {
        let sy = op_top - m.frac_gap * 0.6 - sp.descent;
        out.ascent = out.ascent.max(-sy + sp.ascent);
        let w = sp.width;
        out.append_shifted(sp, (col_w - w) * 0.5, sy);
    }
    if let Some(sb) = sub_b {
        let sy = op_bot + m.frac_gap * 0.6 + sb.ascent;
        out.descent = out.descent.max(sy + sb.descent);
        let w = sb.width;
        out.append_shifted(sb, (col_w - w) * 0.5, sy);
    }
    let body_b = layout_node(body, ctx, size);
    let gap = if body_b.width > 0.0 { size * 0.16 } else { 0.0 };
    out.ascent = out.ascent.max(body_b.ascent);
    out.descent = out.descent.max(body_b.descent);
    let bw = body_b.width;
    out.append_shifted(body_b, col_w + gap, 0.0);
    out.width = col_w + gap + bw;
    out
}

fn layout_delim(open: &str, close: &str, body: &MathNode, ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    let bb = layout_node(body, ctx, size);
    let target_h = (bb.ascent + bb.descent).max(size);
    let delim_size = target_h.clamp(size, size * 2.6);
    let mut out = MathBox::empty();
    let mut x = 0.0;
    let dy = ((bb.descent - bb.ascent) * 0.5 + m.axis_height) * 0.35;
    if !open.is_empty() {
        let ob = layout_text(open, ctx, delim_size, false);
        out.ascent = out.ascent.max(-dy + ob.ascent);
        out.descent = out.descent.max(dy + ob.descent);
        let ow = ob.width;
        out.append_shifted(ob, x, dy);
        x += ow + size * 0.05;
    }
    out.ascent = out.ascent.max(bb.ascent);
    out.descent = out.descent.max(bb.descent);
    let bw = bb.width;
    out.append_shifted(bb, x, 0.0);
    x += bw;
    if !close.is_empty() {
        x += size * 0.05;
        let cb = layout_text(close, ctx, delim_size, false);
        out.ascent = out.ascent.max(-dy + cb.ascent);
        out.descent = out.descent.max(dy + cb.descent);
        let cw = cb.width;
        out.append_shifted(cb, x, dy);
        x += cw;
    }
    out.width = x;
    out
}

fn layout_matrix(rows: &[Vec<MathNode>], ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    if rows.is_empty() {
        return MathBox::empty();
    }
    let cell_size = (size * 0.88).max(m.min_size);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut grid: Vec<Vec<MathBox>> = Vec::with_capacity(rows.len());
    let mut col_w = vec![0.0f64; cols];
    let mut row_asc = vec![cell_size * 0.7; rows.len()];
    let mut row_desc = vec![cell_size * 0.25; rows.len()];
    for (ri, row) in rows.iter().enumerate() {
        let mut laid = Vec::with_capacity(row.len());
        for (ci, cell) in row.iter().enumerate() {
            let b = layout_node(cell, ctx, cell_size);
            if let Some(cw) = col_w.get_mut(ci) {
                *cw = cw.max(b.width);
            }
            if let Some(ra) = row_asc.get_mut(ri) {
                *ra = ra.max(b.ascent);
            }
            if let Some(rd) = row_desc.get_mut(ri) {
                *rd = rd.max(b.descent);
            }
            laid.push(b);
        }
        grid.push(laid);
    }
    let col_gap = size * 0.5;
    let row_gap = size * 0.28;
    let total_w = col_w.iter().sum::<f64>() + col_gap * cols.saturating_sub(1) as f64;
    let total_h: f64 = row_asc.iter().zip(&row_desc).map(|(a, d)| a + d).sum::<f64>() + row_gap * rows.len().saturating_sub(1) as f64;
    let top_y = -m.axis_height - total_h * 0.5;
    let mut out = MathBox { width: total_w, ascent: (-top_y).max(size * 0.7), descent: (top_y + total_h).max(size * 0.25), glyphs: Vec::new(), rules: Vec::new() };
    let mut y = top_y;
    for (ri, row) in grid.into_iter().enumerate() {
        let ra = row_asc.get(ri).copied().unwrap_or(0.0);
        let rd = row_desc.get(ri).copied().unwrap_or(0.0);
        let baseline = y + ra;
        let mut x = 0.0;
        for (ci, cell) in row.into_iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(0.0);
            let cx = x + (cw - cell.width) * 0.5;
            out.append_shifted(cell, cx, baseline);
            x += cw + col_gap;
        }
        y += ra + rd + row_gap;
    }
    out
}

fn layout_accent(kind: AccentKind, body: &MathNode, ctx: &MathCtx<'_>, size: f64, m: MathMetrics) -> MathBox {
    let bb = layout_node(body, ctx, size);
    let mut out = MathBox { width: bb.width, ascent: bb.ascent, descent: bb.descent, glyphs: Vec::new(), rules: Vec::new() };
    let bw = bb.width;
    let ba = bb.ascent;
    let bd = bb.descent;
    out.append_shifted(bb, 0.0, 0.0);
    if matches!(kind, AccentKind::Overline | AccentKind::Bar) {
        let y = -(ba + m.frac_gap * 0.7);
        out.rules.push(MathRuleItem { rect: Rect::new(0.0, y, bw, y + m.rule_thickness) });
        out.ascent = out.ascent.max(-y + m.rule_thickness);
        return out;
    }
    if kind == AccentKind::Underline {
        let y = bd + m.frac_gap * 0.5;
        out.rules.push(MathRuleItem { rect: Rect::new(0.0, y, bw, y + m.rule_thickness) });
        out.descent = out.descent.max(y + m.rule_thickness);
        return out;
    }
    let mark = layout_text(kind.display_mark(), ctx, (size * 0.78).max(m.min_size), false);
    let mx = (bw - mark.width) * 0.5;
    let my = -(ba * 0.65);
    out.ascent = out.ascent.max(-my + mark.ascent);
    out.append_shifted(mark, mx, my);
    out
}

/// Emit a laid-out [`MathBox`] at `(ox, base_y)` into `TextLayout`.
///
/// The first emitted `GlyphRun` carries `chars = span_chars` so PDF text search maps cleanly to
/// the equation's linear text once; subsequent runs in the same equation carry an empty `chars`
/// range to avoid duplicate copy/search text.
pub(crate) fn emit_math_box(
    mb: &MathBox,
    ox: f64,
    base_y: f64,
    para: usize,
    span_chars: (usize, usize),
    st: &Style,
    out: &mut TextLayout,
) {
    let mut first = true;
    for item in &mb.glyphs {
        if item.glyphs.is_empty() {
            continue;
        }
        let glyphs: Vec<(u32, f64, f64)> = item.glyphs.iter().map(|&(gid, gx, gy)| (gid, ox + gx, base_y + gy)).collect();
        let (chars, cells) = if first {
            first = false;
            (span_chars, vec![(span_chars.0, ' ')])
        } else {
            ((span_chars.0, span_chars.0), Vec::new())
        };
        out.runs.push(GlyphRun {
            face: item.face.clone(),
            size: item.size,
            color: st.color,
            glyphs,
            cells,
            fake_bold: st.fake_bold,
            fake_italic: item.fake_italic,
            outline: st.outline,
            para,
            chars,
            link: st.link,
            alpha: st.alpha,
            gradient: st.gradient.clone(),
            effects: st.effects,
            upright: false,
        });
    }
    for rule in &mb.rules {
        out.decos.push(Deco {
            rect: Rect::new(ox + rule.rect.x0, base_y + rule.rect.y0, ox + rule.rect.x1, base_y + rule.rect.y1),
            color: st.color,
            behind: false,
            para,
            line: DecoLine::Solid,
        });
    }
}

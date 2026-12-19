// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! The editor paints the slide as a texture. Describe its objects separately so assistive
//! technology can read them without adding hit targets or changing canvas keyboard focus.

use egui::accesskit::{Node, Role, TextPosition, TextSelection};
use egui::{Context, Id, Rect, Response, WidgetInfo};
use lantern_deck_engine::{DocState, Target, TextSel, cmd};
use lantern_deck_geom::{Affine, Point, Rect as SlideRect};
use lantern_deck_model::{Shape, ShapeId, ShapeKind, text::TextBody};

use super::Xf;
use crate::i18n::{Message, tr, tr_format};

pub(super) fn report(resp: &Response, st: &DocState, xf: Xf, slide_rect: Rect, clip: Rect) {
    if st.selection.target != Target::Slides {
        return;
    }
    let Some(slide) = st.current_slide() else { return };
    resp.widget_info(|| {
        WidgetInfo::labeled(Role::Group, resp.enabled(), tr_format(Message::SlideNumberLabel, &[&st.doc.slide_number(st.selection.slide)]))
    });
    if resp.ctx.accesskit_node_builder(resp.id, |node| set_bounds(node, slide_rect.intersect(clip))).is_none() {
        return;
    }

    let scope = resp.id.with(("slide_content", st.uid, slide.id));
    let text = st.selection.text.as_ref().filter(|text| !text.notes);
    let active_shape = text.map(|text| text.shape).or_else(|| st.selection.shapes.first().copied());
    let mut tree = SlideTree { ctx: &resp.ctx, st, xf, clip, scope, text, active_shape, active_node: None };
    tree.shapes(&slide.shapes, resp.id, Affine::IDENTITY, 0);
    if let Some(active) = tree.active_node {
        resp.ctx.accesskit_node_builder(resp.id, |node| node.set_active_descendant(active.accesskit_id()));
    }
}

struct SlideTree<'a> {
    ctx: &'a Context,
    st: &'a DocState,
    xf: Xf,
    clip: Rect,
    scope: Id,
    text: Option<&'a TextSel>,
    active_shape: Option<ShapeId>,
    active_node: Option<Id>,
}

impl SlideTree<'_> {
    fn shapes(&mut self, shapes: &[Shape], parent: Id, to_slide: Affine, depth: usize) {
        if depth > 64 {
            return;
        }
        for shape in shapes.iter().filter(|shape| !shape.hidden && !shape.decorative) {
            let id = self.scope.with(shape.id);
            let x = cmd::xfrm_of(&self.st.doc, &self.st.selection, shape);
            if !x.is_finite() {
                continue;
            }
            let transform = to_slide * x.affine();
            let bounds = self.bounds(transform, SlideRect::new(0.0, 0.0, x.w, x.h));
            self.ctx.register_accesskit_parent(id, parent);
            self.ctx.accesskit_node_builder(id, |node| {
                node.set_role(match &shape.kind {
                    ShapeKind::Picture { .. } => Role::Image,
                    ShapeKind::Table(_) => Role::Table,
                    _ => Role::Group,
                });
                node.set_label(shape_name(shape));
                if !shape.descr.trim().is_empty() {
                    node.set_description(shape.descr.as_str());
                }
                node.set_selected(self.st.selection.shapes.contains(&shape.id));
                set_bounds(node, bounds);
            });
            if self.active_shape == Some(shape.id) {
                self.active_node = Some(id);
            }
            let editing = self.text.filter(|text| text.shape == shape.id);
            if let Some(body) = &shape.text {
                let text_id = id.with("text");
                if report_text(self.ctx, id, text_id, body, editing.filter(|text| text.cell.is_none()), bounds) {
                    self.active_node = Some(text_id);
                }
            }
            match &shape.kind {
                ShapeKind::Group { children, child } => {
                    let space = SlideRect::new(child.x, child.y, child.x + child.w, child.y + child.h);
                    self.shapes(children, id, to_slide * lantern_deck_geom::group_child_affine(&x, space), depth + 1);
                }
                ShapeKind::Table(table) => {
                    let heights = cmd::table_drawn_heights(&self.st.doc, &self.st.selection, table);
                    let mut current_row = None;
                    for (row, col, rect) in lantern_deck_render::table_cell_rects(table, &heights) {
                        let Some(cell) = table.cell(row, col) else { continue };
                        let row_id = id.with(("row", row));
                        if current_row != Some(row) {
                            current_row = Some(row);
                            self.ctx.register_accesskit_parent(row_id, id);
                            self.ctx.accesskit_node_builder(row_id, |node| {
                                node.set_role(Role::Row);
                                node.set_row_index(row);
                            });
                        }
                        let cell_id = row_id.with(("cell", col));
                        let bounds = self.bounds(transform, rect);
                        self.ctx.register_accesskit_parent(cell_id, row_id);
                        self.ctx.accesskit_node_builder(cell_id, |node| {
                            node.set_role(Role::Cell);
                            node.set_column_index(col);
                            if let Some((table, (r0, c0), (r1, c1))) = self.st.selection.cells
                                && table == shape.id
                            {
                                node.set_selected((r0.min(r1)..=r0.max(r1)).contains(&row) && (c0.min(c1)..=c0.max(c1)).contains(&col));
                            }
                            set_bounds(node, bounds);
                        });
                        let text_id = cell_id.with("text");
                        if report_text(self.ctx, cell_id, text_id, &cell.text, editing.filter(|text| text.cell == Some((row, col))), bounds) {
                            self.active_node = Some(text_id);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn bounds(&self, transform: Affine, rect: SlideRect) -> Rect {
        let rect = transform.transform_rect_bbox(rect);
        let min = self.xf.to_screen(Point::new(rect.x0, rect.y0));
        let max = self.xf.to_screen(Point::new(rect.x1, rect.y1));
        Rect::from_min_max(min, max).intersect(self.clip)
    }
}

fn shape_name(shape: &Shape) -> String {
    for name in [&shape.title, &shape.name] {
        if !name.trim().is_empty() {
            return name.clone();
        }
    }
    match &shape.kind {
        ShapeKind::Picture { .. } => tr(Message::Picture).to_owned(),
        ShapeKind::Group { .. } => tr(Message::Group).to_owned(),
        ShapeKind::Table(_) => tr(Message::Table).to_owned(),
        ShapeKind::Chart(_) => tr(Message::Chart).to_owned(),
        ShapeKind::Shape if shape.text_box => tr(Message::TextBox).to_owned(),
        _ => tr_format(Message::Shape, &[&shape.id]),
    }
}

fn set_bounds(node: &mut Node, rect: Rect) {
    if rect.is_positive() {
        node.set_bounds(egui::accesskit::Rect { x0: rect.left().into(), y0: rect.top().into(), x1: rect.right().into(), y1: rect.bottom().into() });
    }
}

/// Return whether this text is being edited and should become the canvas's active descendant.
fn report_text(ctx: &Context, parent: Id, id: Id, body: &TextBody, editing: Option<&TextSel>, bounds: Rect) -> bool {
    if body.is_empty() && editing.is_none() {
        return false;
    }
    let run_id = |paragraph| id.with(("paragraph", paragraph));
    let position = |(paragraph, character): (usize, usize)| {
        body.paragraphs.get(paragraph).map(|p| TextPosition {
            node: run_id(paragraph).accesskit_id(),
            character_index: character.min(p.char_len()),
        })
    };
    ctx.register_accesskit_parent(id, parent);
    ctx.accesskit_node_builder(id, |node| {
        if editing.is_some() {
            node.set_role(Role::MultilineTextInput);
            node.set_label(tr(Message::Text));
        } else {
            node.set_role(Role::Label);
        }
        node.set_value(body.text());
        set_bounds(node, bounds);
        if let Some(text) = editing
            && let (Some(anchor), Some(focus)) = (position(text.anchor), position(text.caret))
        {
            node.set_text_selection(TextSelection { anchor, focus });
        }
    });
    if editing.is_some() {
        // Model positions count Unicode scalar values within each paragraph. Include separators
        // in the run values so a range crossing paragraphs reads back with its line breaks.
        for (index, paragraph) in body.paragraphs.iter().enumerate() {
            let mut text = paragraph.text();
            if index + 1 < body.paragraphs.len() {
                text.push('\n');
            }
            let run = run_id(index);
            ctx.register_accesskit_parent(run, id);
            ctx.accesskit_node_builder(run, |node| {
                node.set_role(Role::TextRun);
                node.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
                node.set_value(text);
            });
        }
    }
    editing.is_some()
}

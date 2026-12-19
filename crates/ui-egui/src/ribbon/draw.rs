// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::{Icon, SlideApp, Ui, big_button, big_button_ex, group, json, run};
use crate::i18n::{Message, tr};

// ---------- Draw ----------

pub(super) fn draw(app: &mut SlideApp, ui: &mut Ui) {
    use lantern_deck_engine::ToolKind;
    let cur = app.session.tool.kind.clone();
    group(ui, |ui| {
        let sel = matches!(cur, ToolKind::Select);
        if big_button_ex(ui, Icon::LassoSelect, tr(Message::Select), true, false, sel).0.clicked() {
            app.session.set_tool(ToolKind::Select);
        }
        let er = matches!(&cur, ToolKind::Ink { mode, .. } if mode == "eraser");
        if big_button_ex(ui, Icon::Eraser, tr(Message::Eraser), true, false, er).0.clicked() {
            app.session.set_tool(ToolKind::Ink { mode: "eraser".into(), color: lantern_deck_color::Rgba::BLACK, width: 2.0 });
        }
    });
    group(ui, |ui| {
        let pens: [(Icon, &str, &str, lantern_deck_color::Rgba, f64); 5] = [
            (Icon::Pen, tr(Message::BlackPen), "pen", lantern_deck_color::Rgba::rgb(20, 20, 20), 1.5),
            (Icon::Pen, tr(Message::RedPen), "pen", lantern_deck_color::Rgba::rgb(0xD8, 0x3F, 0x3F), 1.5),
            (Icon::Pen, tr(Message::BluePen), "pen", lantern_deck_color::Rgba::rgb(0x2E, 0x6F, 0xD8), 1.5),
            (Icon::Pencil, tr(Message::Pencil), "pen", lantern_deck_color::Rgba::rgb(90, 90, 90), 1.0),
            (Icon::HighlighterPen, tr(Message::Highlighter), "highlighter", lantern_deck_color::Rgba::rgb(255, 230, 0), 10.0),
        ];
        for (icon, label, mode, color, width) in pens {
            let on = matches!(&cur, ToolKind::Ink { mode: m, color: c, .. } if m == mode && *c == color);
            if big_button_ex(ui, icon, label, true, false, on).0.clicked() {
                app.session.set_tool(ToolKind::Ink { mode: mode.into(), color, width });
            }
        }
    });
    group(ui, |ui| {
        let has_ink = app.session.doc().is_ok_and(|d| d.shapes().iter().any(|s| matches!(s.kind, lantern_deck_model::ShapeKind::Ink { .. })));
        let r = big_button(ui, Icon::InkToShape, tr(Message::InkToShapeMultiline), has_ink);
        if r.on_hover_text(tr(Message::InkToShapeTurnDrawnLinesRectanglesOvalsAndTriangles)).clicked() {
            app.session.set_tool(ToolKind::Select);
            run(app, "draw.inkToShape", json!({}));
        }
        let r = big_button(ui, Icon::InkToText, tr(Message::InkToTextMultiline), false);
        let _ = r.on_hover_text(tr(Message::InkToTextComingSoon));
        let r = big_button(ui, Icon::InkToMath, tr(Message::InkToMathMultiline), false);
        let _ = r.on_hover_text(tr(Message::InkToMathComingSoon));
    });
}

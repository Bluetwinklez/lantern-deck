// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::{Hit, SlideApp, json};
use crate::i18n::{Message, tr};

pub(super) fn context_menu(app: &mut SlideApp, resp: &egui::Response) {
    // Right-clicking a vertex in Edit Points picks it for the point menu.
    if resp.secondary_clicked()
        && let Some(Hit::Vertex { path, index, .. }) = app.session.tool.hover.clone()
    {
        app.session.tool.edit_vertex = Some((path, index));
    }
    // Real clicks only: with the canvas focused, egui's own context menu would close on Enter and Space.
    let open = if resp.secondary_clicked() { Some(true) } else { resp.clicked_by(egui::PointerButton::Primary).then_some(false) };
    egui::Popup::context_menu(resp).open_memory(open.map(egui::SetOpenCommand::Bool)).show(|ui| {
        let editing = app.session.active().and_then(|d| app.session.tool.editing_points(d).and_then(|id| d.shape(id).cloned()));
        if let Some(sh) = editing {
            edit_points_menu(app, ui, &sh);
            return;
        }
        // A misspelt word under the pointer: its suggestions, then Ignore All and Add to Dictionary.
        if let Some(w) = app.squiggles.menu_word.clone() {
            spelling_menu(app, ui, &w);
        }
        let has_sel = app.session.active().is_some_and(|d| !d.selection.shapes.is_empty());
        for (l, id) in [(tr(Message::Cut), "edit.cut"), (tr(Message::Copy), "edit.copy"), (tr(Message::Paste), "edit.paste")] {
            if ui.add_enabled(crate::ribbon::enabled(app, id), egui::Button::new(l)).clicked() {
                let _ = app.run(id, json!({}));
                ui.close();
            }
        }
        ui.separator();
        // Right-clicking the text being edited keeps it (`PointerKind::ContextClick`): text items.
        let editing = app.session.active().is_some_and(|d| d.selection.text.as_ref().is_some_and(|t| !t.notes));
        if editing {
            text_items(app, ui);
        } else if has_sel {
            shape_items(app, ui);
        } else {
            slide_items(app, ui);
        }
    });
}

fn edit_points_menu(app: &mut SlideApp, ui: &mut egui::Ui, sh: &lantern_deck_model::Shape) {
    if let Some((path, index)) = app.session.tool.edit_segment {
        let cur = lantern_deck_engine::cmd::points::segment_kind_of(sh, path, index);
        for (l, k) in [(tr(Message::StraightSegment), "straight"), (tr(Message::CurvedSegment), "curved")] {
            if ui.radio(cur == Some(k), l).clicked() {
                let _ = app.run("shape.segmentType", json!({"path": path, "segment": index, "type": k}));
                ui.close();
            }
        }
        // Each of these renumbers the points, so the picked segment is dropped.
        if ui.button(tr(Message::AddPoint)).clicked() {
            let t = app.session.tool.edit_segment_t.unwrap_or(0.5);
            let _ = app.run("shape.addPoint", json!({"path": path, "segment": index, "t": t}));
            app.session.tool.edit_segment = None;
            ui.close();
        }
        let closed = lantern_deck_engine::cmd::points::closed_at(sh, path, index);
        if ui.add_enabled(closed == Some(true), egui::Button::new(tr(Message::DeleteSegment))).clicked() {
            let _ = app.run("shape.deleteSegment", json!({"path": path, "segment": index}));
            app.session.tool.edit_segment = None;
            ui.close();
        }
        // Open Path opens the outline at the segment's start point.
        let (label, id, at) = match closed {
            Some(false) => (tr(Message::ClosePath), "shape.closePath", index),
            _ => (tr(Message::OpenPath), "shape.openPath", lantern_deck_engine::cmd::points::segment_start_of(sh, path, index).unwrap_or(index)),
        };
        if ui.button(label).clicked() {
            let _ = app.run(id, json!({"path": path, "index": at}));
            app.session.tool.edit_segment = None;
            ui.close();
        }
        ui.separator();
    } else if let Some((path, index)) = app.session.tool.edit_vertex {
        let cur = lantern_deck_engine::cmd::points::kind_of(sh, path, index);
        for (l, k) in [(tr(Message::SmoothPoint), "smooth"), (tr(Message::StraightPoint), "straight"), (tr(Message::CornerPoint), "corner")] {
            if ui.radio(cur == Some(k), l).clicked() {
                let _ = app.run("shape.pointType", json!({"path": path, "index": index, "type": k}));
                ui.close();
            }
        }
        if ui.button(tr(Message::DeletePoint)).clicked() {
            let _ = app.run("shape.deletePoint", json!({"path": path, "index": index}));
            app.session.tool.edit_vertex = None;
            ui.close();
        }
        let (label, id) = match lantern_deck_engine::cmd::points::closed_at(sh, path, index) {
            Some(false) => (tr(Message::ClosePath), "shape.closePath"),
            _ => (tr(Message::OpenPath), "shape.openPath"),
        };
        if ui.button(label).clicked() {
            let _ = app.run(id, json!({"path": path, "index": index}));
            // The points are numbered from the new start now.
            app.session.tool.edit_vertex = None;
            ui.close();
        }
        ui.separator();
    }
    if ui.button(tr(Message::ExitEditPoints)).clicked() {
        let _ = app.run("shape.editPoints", json!({"on": false}));
        ui.close();
    }
}

fn spelling_menu(app: &mut SlideApp, ui: &mut egui::Ui, w: &crate::squiggles::MenuWord) {
    if let Some(from) = w.delete_from {
        if ui.button(egui::RichText::new(tr(Message::DeleteRepeatedWord)).strong()).clicked() {
            let cut: String = format!("{}{}", " ".repeat(w.start - from), w.word);
            // The gap is spaces; take it from the text so tabs or no-break spaces match.
            let gap = app
                .session
                .active()
                .and_then(|st| match w.tag {
                    crate::squiggles::Tag::Shape { id, para } => st.shape(id)?.text.as_ref()?.paragraphs.get(para).map(|p| p.text()),
                    crate::squiggles::Tag::Cell { id, row, col, para } => match &st.shape(id)?.kind {
                        lantern_deck_model::ShapeKind::Table(tb) => tb.cell(row, col)?.text.paragraphs.get(para).map(|p| p.text()),
                        _ => None,
                    },
                    crate::squiggles::Tag::Notes { .. } => None,
                })
                .map(|t| t.chars().skip(from).take(w.start + w.word.chars().count() - from).collect::<String>())
                .unwrap_or(cut);
            let mut p = json!({"para": 0, "start": from, "word": gap, "to": ""});
            if let Some(o) = p.as_object_mut() {
                match w.tag {
                    crate::squiggles::Tag::Shape { id, para } => {
                        o.insert("shape".into(), json!(id));
                        o.insert("para".into(), json!(para));
                    }
                    crate::squiggles::Tag::Cell { id, row, col, para } => {
                        o.insert("shape".into(), json!(id));
                        o.insert("row".into(), json!(row));
                        o.insert("col".into(), json!(col));
                        o.insert("para".into(), json!(para));
                    }
                    crate::squiggles::Tag::Notes { .. } => {}
                }
            }
            let _ = app.run("review.spellingChange", p);
            app.squiggles.menu_word = None;
            ui.close();
        }
    } else if w.suggestions.is_empty() {
        ui.label(egui::RichText::new(tr(Message::NoSpellingSuggestions)).weak());
    }
    for to in &w.suggestions {
        if ui.button(egui::RichText::new(to).strong()).clicked() {
            let p = match w.tag {
                crate::squiggles::Tag::Shape { id, para } => json!({"shape": id, "para": para, "start": w.start, "word": w.word, "to": to}),
                crate::squiggles::Tag::Cell { id, row, col, para } => {
                    json!({"shape": id, "row": row, "col": col, "para": para, "start": w.start, "word": w.word, "to": to})
                }
                crate::squiggles::Tag::Notes { .. } => json!({}),
            };
            let _ = app.run("review.spellingChange", p);
            app.squiggles.menu_word = None;
            ui.close();
        }
    }
    if ui.button(tr(Message::IgnoreAll)).clicked() {
        app.squiggles.ignore(&w.word);
        app.squiggles.menu_word = None;
        ui.close();
    }
    if ui.button(tr(Message::AddToDictionary)).clicked() {
        if let Err(e) = app.session.execute("review.addToDictionary", &json!({"word": w.word})) {
            app.set_status(e.to_string());
        }
        app.squiggles.menu_word = None;
        ui.close();
    }
    ui.separator();
}

fn text_items(app: &mut SlideApp, ui: &mut egui::Ui) {
    if ui.button(tr(Message::ParagraphMenu)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("paragraph"));
        ui.close();
    }
    for (l, id) in [(tr(Message::Bullets), "format.bullets"), (tr(Message::Numbering), "format.numbering")] {
        if ui.add_enabled(crate::ribbon::enabled(app, id), egui::Button::new(l)).clicked() {
            let _ = app.run(id, json!({}));
            ui.close();
        }
    }
    if ui.button(tr(Message::LinkMenu)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("hyperlink"));
        ui.close();
    }
    ui.separator();
    if ui.button(tr(Message::FormatShape)).clicked() {
        let _ = app.run("view.pane", json!({"pane": "format"}));
        ui.close();
    }
}

fn shape_items(app: &mut SlideApp, ui: &mut egui::Ui) {
    if ui.button(tr(Message::EditText)).clicked() {
        let _ = app.run("text.edit", json!({}));
        ui.close();
    }
    if crate::ribbon::enabled(app, "shape.editPoints")
        && app.session.active().is_some_and(|d| d.selection.shapes.len() == 1 && d.selected_shapes().iter().all(|s| !s.is_line()))
        && ui.button(tr(Message::EditPoints)).clicked()
    {
        let _ = app.run("shape.editPoints", json!({"on": true}));
        ui.close();
    }
    if ui.button(tr(Message::FontMenu)).clicked() {
        let _ = app.run("format.fontDialog", json!({}));
        ui.close();
    }
    if ui.button(tr(Message::ParagraphMenu)).clicked() {
        let _ = app.run("format.paragraphDialog", json!({}));
        ui.close();
    }
    ui.menu_button(tr(Message::BringToFront), |ui| {
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::BringToFront, tr(Message::BringToFront), "arrange.bringToFront", json!({}));
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::BringForward, tr(Message::BringForward), "arrange.bringForward", json!({}));
    });
    ui.menu_button(tr(Message::SendToBack), |ui| {
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::SendToBack, tr(Message::SendToBack), "arrange.sendToBack", json!({}));
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::SendBackward, tr(Message::SendBackward), "arrange.sendBackward", json!({}));
    });
    ui.menu_button(tr(Message::Group), |ui| {
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::Group, tr(Message::Group), "arrange.group", json!({}));
        crate::ribbon::menu_item(app, ui, crate::icons::Icon::Ungroup, tr(Message::Ungroup), "arrange.ungroup", json!({}));
    });
    let locked = app.session.active().is_some_and(|d| d.selected_shapes().iter().all(|s| s.locked));
    if ui.button(if locked { tr(Message::Unlock) } else { tr(Message::Lock) }).clicked() {
        let _ = app.run("shape.lock", json!({"locked": !locked}));
        ui.close();
    }
    let picture =
        app.session.active().is_some_and(|d| d.selected_shapes().iter().any(|s| matches!(s.kind, lantern_deck_model::ShapeKind::Picture { .. })));
    if picture && ui.button(tr(Message::ChangePictureMenu)).clicked() {
        let _ = app.run("app.changePictureDialog", json!({}));
        ui.close();
    }
    if ui.button(tr(Message::LinkMenu)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("hyperlink"));
        ui.close();
    }
    if ui.button(tr(Message::EditAltText)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("altText"));
        ui.close();
    }
    if ui.button(tr(Message::SetAsDefaultShape)).clicked() {
        let _ = app.run("shape.setDefault", json!({}));
        ui.close();
    }
    if ui.button(tr(Message::SizeAndPositionMenu)).clicked() {
        let _ = app.run("shape.sizePosition", json!({}));
        ui.close();
    }
    if ui.button(tr(Message::FormatShape)).clicked() {
        let _ = app.run("view.pane", json!({"pane": "format"}));
        ui.close();
    }
}

fn slide_items(app: &mut SlideApp, ui: &mut egui::Ui) {
    ui.menu_button(tr(Message::Layout), |ui| {
        let layouts: Vec<(String, u32)> = app
            .session
            .active()
            .and_then(|d| d.doc.masters.first().map(|m| m.layouts.iter().map(|l| (l.name.clone(), l.id.0)).collect()))
            .unwrap_or_default();
        for (n, id) in layouts {
            if ui.button(n).clicked() {
                let _ = app.run("slide.layout", json!({"layout": id}));
                ui.close();
            }
        }
    });
    ui.menu_button(tr(Message::GridAndGuides), |ui| {
        let mut on = app.ui.guides;
        if ui.checkbox(&mut on, tr(Message::Guides)).clicked() {
            let _ = app.run("view.guides", json!({"on": on}));
        }
        for (label, vertical) in [(tr(Message::AddVerticalGuide), true), (tr(Message::AddHorizontalGuide), false)] {
            if ui.button(label).clicked() {
                let _ = app.run("guide.add", json!({"vertical": vertical}));
                let _ = app.run("view.guides", json!({"on": true}));
                ui.close();
            }
        }
    });
    if ui.button(tr(Message::ResetSlide)).clicked() {
        let _ = app.run("slide.reset", json!({}));
        ui.close();
    }
    if ui.button(tr(Message::FormatBackgroundMenu)).clicked() {
        let _ = app.run("view.pane", json!({"pane": "background"}));
        ui.close();
    }
    if ui.button(tr(Message::NewComment)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("comment"));
        ui.close();
    }
}

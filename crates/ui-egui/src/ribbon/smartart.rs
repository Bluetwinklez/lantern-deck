// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::arrange::arrange_group;
use super::galleries::smartart_gallery;
use super::{Icon, SlideApp, Ui, Value, big_button, group, json, rows, run, small_button, small_button_ex, widgets};
use crate::i18n::{Message, tr};

/// SmartArt Design: Create Graphic (Text Pane, Add Shape, Promote, Demote, Remove) and Layouts.
pub(super) fn smartart_design(app: &mut SlideApp, ui: &mut Ui) {
    let sel = app.session.active().and_then(lantern_deck_engine::cmd::smartart::selected);
    let row = app.ui.smartart_row;
    let (gid, n, kind, style, colors) = match &sel {
        Some((id, d)) => (Some(id.0), d.nodes.len(), d.kind.clone(), d.style.clone(), d.colors.clone()),
        None => (None, 0, String::new(), String::new(), String::new()),
    };
    let at = row.min(n.saturating_sub(1));
    group(ui, |ui| {
        if big_button(ui, Icon::SmartArt, tr(Message::TextPaneMultiline), gid.is_some()).on_hover_text(tr(Message::TypeAndOrganiseTheDiagramSText)).clicked() {
            run(app, "view.pane", json!({"pane": "smartart", "toggle": true}));
        }
        rows(ui, |ui| {
            let (main, arrow) = small_button_ex(ui, Icon::Plus, tr(Message::AddShape), gid.is_some(), false, true);
            if let Some(arrow) = arrow {
                widgets::split_menu(&main, &arrow, |ui| {
                    for (label, pos) in [
                        (tr(Message::AddShapeAfter), "after"),
                        (tr(Message::AddShapeBefore), "before"),
                        (tr(Message::AddShapeAbove), "above"),
                        (tr(Message::AddShapeBelow), "below"),
                        (tr(Message::AddAssistant), "assistant"),
                    ] {
                        if ui.button(label).clicked() {
                            let index = if n == 0 { Value::Null } else { json!(at) };
                            run(app, "smartArt.addNode", json!({"id": gid, "index": index, "position": pos}));
                        }
                    }
                });
            }
            if small_button(ui, Icon::DecreaseIndent, tr(Message::Promote), n > 0, false).clicked() {
                run(app, "smartArt.promote", json!({"id": gid, "index": at}));
            }
            if small_button(ui, Icon::IncreaseIndent, tr(Message::Demote), n > 0, false).clicked() {
                run(app, "smartArt.demote", json!({"id": gid, "index": at}));
            }
        });
        let pictures = kind.starts_with("picture");
        if small_button(ui, Icon::Picture, tr(Message::InsertPicture), pictures && n > 0, false)
            .on_hover_text(tr(Message::PutAPictureInTheSelectedNodeSPicturePlaceholder))
            .clicked()
        {
            run(app, "app.smartArtPictureDialog", json!({"id": gid, "index": at}));
        }
    });
    group(ui, |ui| {
        let (main, arrow) = small_button_ex(ui, Icon::Layout, tr(Message::Layouts), gid.is_some(), false, true);
        let outline = sel.as_ref().map(|(_, d)| d.nodes.clone());
        if let Some(arrow) = arrow {
            widgets::split_menu(&main, &arrow, |ui| {
                smartart_gallery(app, ui, "smartArt.layout", json!({"id": gid}), &kind, (&style, &colors), outline.as_deref());
            });
        }
        let (main, arrow) = small_button_ex(ui, Icon::Layout, tr(Message::Convert), gid.is_some(), false, true);
        if let Some(arrow) = arrow {
            widgets::split_menu(&main, &arrow, |ui| {
                if ui.button(tr(Message::ConvertToText)).clicked() {
                    run(app, "smartArt.toText", json!({"id": gid}));
                }
                if ui.button(tr(Message::ConvertToShapes)).clicked() {
                    run(app, "smartArt.toShapes", json!({"id": gid}));
                }
            });
        }
    });
    group(ui, |ui| {
        let (main, arrow) = small_button_ex(ui, Icon::ChangeChartType, tr(Message::ChangeColors), gid.is_some(), false, true);
        if let Some(arrow) = arrow {
            widgets::split_menu(&main, &arrow, |ui| {
                for (k, label) in lantern_deck_engine::cmd::smartart::COLORS {
                    if matches!(k, "range23" | "accent1" | "accent1Grad") {
                        ui.separator();
                    }
                    let on = colors == k || (colors.is_empty() && k == "colorful");
                    if ui.selectable_label(on, label).clicked() {
                        run(app, "smartArt.colors", json!({"id": gid, "colors": k}));
                    }
                }
            });
        }
        let (main, arrow) = small_button_ex(ui, Icon::SmartArt, tr(Message::DiagramStyles), gid.is_some(), false, true);
        if let Some(arrow) = arrow {
            widgets::split_menu(&main, &arrow, |ui| {
                for (k, label) in lantern_deck_engine::cmd::smartart::STYLES {
                    if k == "polished" {
                        ui.separator();
                        ui.label(tr(Message::Label3D));
                    }
                    let on = style == k || (style.is_empty() && k == "flat");
                    if ui.selectable_label(on, label).clicked() {
                        run(app, "smartArt.style", json!({"id": gid, "style": k}));
                    }
                }
            });
        }
    });
    arrange_group(app, ui);
}

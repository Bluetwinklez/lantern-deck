// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::files::task;
use super::{Backstage, Icon, Outcome, Page, RichText, Sense, SlideApp, Tokens, Ui, Value, dim, heading, json, theme, vec2};
use crate::i18n::{Message, english, tr, tr_format};

/// Save As and Change File Type: (id for [`SlideApp::export_as`], label, detail).
const SAVE_TYPE_MESSAGES: [(&str, Message, Message); 10] = [
    ("pptx", Message::SaveTypeOpenXml, Message::SaveTypeOpenXmlDetail),
    ("ldeck", Message::SaveTypeLantern, Message::SaveTypeLanternDetail),
    ("odp", Message::ExportOdp, Message::OdpSaveDetail),
    ("pdf", Message::SaveTypePdf, Message::SaveTypePdfDetail),
    ("outline", Message::SaveTypeOutline, Message::SaveTypeOutlineDetail),
    ("rtf", Message::SaveTypeRtf, Message::SaveTypeRtfDetail),
    ("png", Message::SaveTypePng, Message::SaveTypePngDetail),
    ("jpeg", Message::SaveTypeJpeg, Message::SaveTypeJpegDetail),
    ("pngAll", Message::SaveTypeAllPng, Message::SaveTypeAllPngDetail),
    ("jpegAll", Message::SaveTypeAllJpeg, Message::SaveTypeAllJpegDetail),
];

// English file descriptions for callers that need stable format metadata.
pub const SAVE_TYPES: [(&str, &str, &str); 10] = {
    let mut types = [("", "", ""); SAVE_TYPE_MESSAGES.len()];
    let mut i = 0;
    while i < types.len() {
        let (id, label, detail) = SAVE_TYPE_MESSAGES[i];
        types[i] = (id, english(label), english(detail));
        i += 1;
    }
    types
};

pub(super) fn save_types() -> [(&'static str, &'static str, &'static str); 10] {
    SAVE_TYPE_MESSAGES.map(|(id, label, detail)| (id, tr(label), tr(detail)))
}

/// Info page properties: (`file.properties` key, label, hint).
pub(super) const PROPERTIES: [(&str, Message, Message); 7] = [
    ("title", Message::Title, Message::AddATitle),
    ("subject", Message::Subject, Message::SpecifyTheSubject),
    ("keywords", Message::Tags, Message::AddATag),
    ("category", Message::Categories, Message::AddACategory),
    ("company", Message::Company, Message::SpecifyTheCompany),
    ("comments", Message::Comments, Message::AddComments),
    ("author", Message::Author, Message::AddAnAuthor),
];

/// Info: the presentation's name and location, Inspect and Manage on the left, its properties
/// (editable, through `file.properties`) on the right.
pub(super) fn info(app: &mut SlideApp, ui: &mut Ui, bs: &mut Backstage) {
    let t = Tokens::get(ui.ctx());
    let Ok(v) = app.session.execute("file.info", &json!({})) else {
        dim(ui, tr(Message::NoPresentationIsOpen));
        return;
    };
    let path = v.get("path").and_then(Value::as_str).map(str::to_string);
    let title = v.get("title").and_then(Value::as_str).unwrap_or("").to_string();
    let dirty = v.get("dirty").and_then(Value::as_bool).unwrap_or(false);
    ui.label(RichText::new(&title).font(theme::font(24.0)).color(t.accent));
    match &path {
        Some(p) => dim(ui, p),
        None => dim(ui, tr(Message::NotSavedYet)),
    }
    if let Some(p) = &path {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tr(Message::CopyPath)).clicked() {
                ui.ctx().copy_text(p.clone());
                app.set_status(tr(Message::CopiedThePath));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(dir) = std::path::Path::new(p).parent()
                && ui.button(tr(Message::OpenFileLocation)).clicked()
            {
                let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
                app.open_file_path(dir);
            }
        });
    }
    ui.add_space(20.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(440.0);
            if task(
                ui,
                Icon::Accessibility,
                tr(Message::CheckForIssues),
                tr(Message::InspectPresentation),
                tr(Message::InspectPresentationHint),
                true,
            ) {
                let _ = app.run("app.dialog", json!({"id": "accessibility"}));
            }
            let (detail, can_revert) = match (dirty, path.is_some()) {
                (false, _) => (tr(Message::ThereAreNoUnsavedChanges), false),
                (true, true) => (tr(Message::RevertUnsavedHint), true),
                (true, false) => (tr(Message::ThisPresentationHasNeverBeenSaved), false),
            };
            if task(ui, Icon::ResetSlide, tr(Message::Revert), tr(Message::ManagePresentation), detail, can_revert) {
                let _ = app.run("file.revert", json!({}));
            }
        });
        ui.add_space(30.0);
        ui.vertical(|ui| {
            heading(ui, tr(Message::Properties));
            let props = v.get("properties").cloned().unwrap_or_default();
            let size = v.get("bytes").and_then(Value::as_u64).map(format_bytes);
            egui::Grid::new("backstage_props").num_columns(2).spacing(vec2(18.0, 7.0)).show(ui, |ui| {
                let row = |ui: &mut Ui, k: &str, val: String| {
                    ui.label(RichText::new(k).color(t.text_dim));
                    ui.label(val);
                    ui.end_row();
                };
                if let Some(s) = size {
                    row(ui, tr(Message::Size), s);
                }
                row(ui, tr(Message::Slides), v.get("slides").and_then(Value::as_u64).unwrap_or(0).to_string());
                row(ui, tr(Message::HiddenSlides), v.get("hiddenSlides").and_then(Value::as_u64).unwrap_or(0).to_string());
                for (i, (key, label, hint)) in PROPERTIES.iter().enumerate() {
                    let saved = props.get(*key).and_then(Value::as_str).unwrap_or("").to_string();
                    let Some(draft) = bs.props.get_mut(i) else { continue };
                    let l = ui.label(RichText::new(tr(*label)).color(t.text_dim));
                    let id = ui.make_persistent_id(("backstage_prop", *key));
                    let resp = ui.add(egui::TextEdit::singleline(draft).id(id).hint_text(tr(*hint)).desired_width(300.0)).labelled_by(l.id);
                    if resp.lost_focus() && *draft != saved {
                        // Commit first: a click on another field takes the focus before this one is drawn.
                        let mut p = serde_json::Map::new();
                        p.insert((*key).to_string(), json!(draft.clone()));
                        let _ = app.run("file.properties", Value::Object(p));
                    } else if !resp.has_focus() && *draft != saved {
                        // Show the presentation's value unless the field is being edited (undo...).
                        draft.clone_from(&saved);
                        ui.ctx().request_repaint();
                    }
                    ui.end_row();
                }
                row(ui, tr(Message::Location), path.clone().unwrap_or_else(|| tr(Message::NotSavedYet).into()));
            });
        });
    });
}

/// Commits what the Info page's property fields hold and the presentation does not: a side-menu
/// action such as Save runs before the field that is being left is drawn again (#422).
pub(super) fn commit_props(app: &mut SlideApp, bs: &Backstage) {
    if bs.page != Page::Info {
        return;
    }
    let Ok(v) = app.session.execute("file.info", &json!({})) else { return };
    let mut p = serde_json::Map::new();
    for ((key, _, _), draft) in PROPERTIES.iter().zip(&bs.props) {
        if v["properties"].get(*key).and_then(Value::as_str).unwrap_or("") != *draft {
            p.insert((*key).to_string(), json!(draft));
        }
    }
    if !p.is_empty() {
        let _ = app.run("file.properties", Value::Object(p));
    }
}

/// `1234567` → `1.2 MB`.
pub fn format_bytes(b: u64) -> String {
    match b {
        0..1024 => tr_format(Message::SizeBytes, &[&b]),
        1024..1_048_576 => tr_format(Message::SizeKilobytes, &[&format!("{:.1}", b as f64 / 1024.0)]),
        _ => tr_format(Message::SizeMegabytes, &[&format!("{:.1}", b as f64 / 1_048_576.0)]),
    }
}

/// Save As: the file type, then the system Save dialog (desktop) or a download (web). A
/// presentation saved as .pptx, .ldeck or .odp takes the new file; the other types are copies.
pub(super) fn save_as(app: &mut SlideApp, ui: &mut Ui, bs: &mut Backstage, out: &mut Outcome) {
    let t = Tokens::get(ui.ctx());
    let (title, path) = app.session.active().map(|d| (d.title(), d.path.clone())).unwrap_or_default();
    ui.label(RichText::new(&title).font(theme::font(15.0)).color(t.text));
    dim(ui, path.as_deref().unwrap_or(tr(Message::NotSavedYet)));
    ui.add_space(14.0);
    let types = save_types();
    let current = types.iter().find(|s| s.0 == bs.file_type).map_or(types[0].1, |s| s.1);
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("backstage_save_type")
            .width(340.0)
            // Every type in view: at the default height the last ones were behind a scroll.
            .height(f32::INFINITY)
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (id, label, _) in types {
                    if ui.selectable_label(bs.file_type == id, label).clicked() {
                        bs.file_type = id;
                    }
                }
            })
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr(Message::SaveAsType)));
        // A page that keeps the files (`host_save`) saves; plain web downloads.
        let web = app.services.pick_save.is_none() && app.services.host_save.is_none();
        let label = if web { tr(Message::Download) } else { tr(Message::Save) };
        let save = ui.add(egui::Button::new(RichText::new(label).color(t.accent_text)).fill(t.accent).min_size(vec2(84.0, 26.0)));
        if save
            .on_hover_text(if web {
                tr(Message::DownloadTheFile)
            } else if app.services.host_save.is_some() {
                tr(Message::SaveToThePage)
            } else {
                tr(Message::ChooseWhereToSave)
            })
            .clicked()
        {
            let fmt = bs.file_type;
            let done = if matches!(fmt, "pptx" | "ldeck" | "odp") {
                // A save bumps the revision, also one under the same name that leaves the path
                // and the dirty flag as they were; a cancelled dialog or a failed save doesn't.
                let snapshot = |app: &SlideApp| app.session.active().map(|d| (d.path.clone(), d.is_dirty(), d.revision));
                let before = snapshot(app);
                app.save_as_dialog(fmt);
                web || app.dialog.as_ref().is_some_and(|d| d.id == "odpSave") || snapshot(app) != before
            } else {
                app.export_as(fmt, json!({}))
            };
            if done {
                out.close = true;
            }
        }
    });
    ui.add_space(8.0);
    if let Some((_, _, detail)) = types.iter().find(|s| s.0 == bs.file_type) {
        dim(ui, detail);
    }
}

/// Product information, project links, credits and appearance preferences.
pub(super) fn about(app: &mut SlideApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    // Side by side needs 480 + 40 + 340 points; stack the columns when the page is narrower.
    let layout = if ui.available_width() >= 860.0 { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
    ui.with_layout(layout, |ui| {
        ui.vertical(|ui| {
            ui.set_width(480.0);
            heading(ui, tr(Message::ProductInformation));
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                crate::dialogs::paint_logo(ui.painter(), r);
                ui.label(RichText::new(tr(Message::LanternDeck)).font(theme::bold(24.0)).color(t.text));
            });
            dim(ui, &crate::dialogs::version_line());
            dim(ui, tr(Message::OpenSourceNotice));
            ui.add_space(14.0);
            if task(ui, Icon::Help, tr(Message::Credits), tr(Message::Credits), tr(Message::CreditsDescription), true) {
                let _ = app.run("app.about", json!({}));
            }
            ui.hyperlink_to(tr(Message::ReportAnIssue), lantern_deck_engine::links::DISCORD);
            ui.hyperlink_to(tr(Message::SourceCode), lantern_deck_engine::links::GITHUB);
        });
        ui.add_space(40.0);
        ui.vertical(|ui| {
            ui.set_width(340.0);
            heading(ui, tr(Message::Appearance));
            let dark = app.ui.brightness == theme::Brightness::Dark;
            egui::ComboBox::from_id_salt("backstage_appearance")
                .width(260.0)
                .selected_text(if dark { tr(Message::Dark) } else { tr(Message::Light) })
                .show_ui(ui, |ui| {
                    for (on, label) in [(false, tr(Message::Light)), (true, tr(Message::Dark))] {
                        if ui.selectable_label(dark == on, label).clicked() {
                            let _ = app.run("view.dark", json!({"on": on}));
                        }
                    }
                })
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr(Message::Appearance)));
        });
    });
}

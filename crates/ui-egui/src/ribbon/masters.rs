// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::{Icon, SlideApp, Target, Ui, big, big_button, group, json, rows, run};
use crate::i18n::{Message, tr, tr_format};

/// Preserve, and whether the open master or layout has a title or any footer placeholder.
fn master_checks(app: &SlideApp) -> (bool, bool, bool) {
    let Some(st) = app.session.active() else { return (false, false, false) };
    let preserve = match st.selection.target {
        Target::Master { master } => st.doc.masters.get(master).is_some_and(|m| m.preserve),
        Target::Layout { master, layout } => st.doc.masters.get(master).and_then(|m| m.layouts.get(layout)).is_some_and(|l| l.preserve),
        Target::Slides | Target::Handout | Target::NotesMaster => false,
    };
    let title = st.shapes().iter().any(|sh| sh.ph_type().is_some_and(|k| k.is_title()));
    let footers = st.shapes().iter().any(|sh| sh.ph_type().is_some_and(|k| k.is_footer_kind()));
    (preserve, title, footers)
}

pub(super) fn slide_master(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        big(app, ui, Icon::NewSlide, tr(Message::InsertLayoutMultiline), "master.insertLayout", json!({}));
        big(app, ui, Icon::DeleteSlide, tr(Message::Delete), "master.deleteLayout", json!({}));
        big(app, ui, Icon::Layout, tr(Message::Rename), "app.dialog", json!({"id": "renameLayout"}));
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            let (preserve, title, footers) = master_checks(app);
            let mut on = preserve;
            if ui.checkbox(&mut on, tr(Message::Preserve)).changed() {
                run(app, "master.preserve", json!({"preserve": on}));
            }
            let mut on = title;
            if ui.checkbox(&mut on, tr(Message::Title)).changed() {
                run(app, "master.placeholders", json!({"title": on}));
            }
            let mut on = footers;
            if ui.checkbox(&mut on, tr(Message::Footers)).changed() {
                run(app, "master.placeholders", json!({"footers": on}));
            }
        });
    });
    group(ui, |ui| {
        let r = big_button(ui, Icon::Table, tr(Message::InsertPlaceholderMultiline), true);
        egui::Popup::menu(&r).show(|ui| {
            for (l, k) in
                [(tr(Message::Content), "content"), (tr(Message::Text), "text"), (tr(Message::Picture), "picture"), (tr(Message::Chart), "chart"), (tr(Message::Table), "table"), (tr(Message::Media), "media")]
            {
                if ui.button(l).clicked() {
                    run(app, "master.insertPlaceholder", json!({"kind": k}));
                }
            }
        });
    });
    group(ui, |ui| {
        let r = big_button(ui, Icon::Themes, tr(Message::Themes), true);
        egui::Popup::menu(&r).show(|ui| {
            for th in lantern_deck_model::theme::builtin_themes() {
                if ui.button(&th.name).clicked() {
                    run(app, "design.theme", json!({"name": th.name}));
                }
            }
            ui.separator();
            if ui.button(tr(Message::BrowseForThemes)).clicked() {
                run(app, "app.browseThemeDialog", json!({}));
            }
        });
        big(app, ui, Icon::FormatBackground, tr(Message::BackgroundStylesMultiline), "view.pane", json!({"pane": "background"}));
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Close, tr(Message::CloseMasterViewMultiline), true).clicked() {
            run(app, "view.closeMaster", json!({}));
        }
    });
}

pub(super) fn notes_master(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        use lantern_deck_model::PhType;
        let shown = |app: &SlideApp, k: PhType| {
            app.session.active().and_then(|d| d.doc.notes_master.as_ref()).is_some_and(|m| m.shapes.iter().any(|s| s.ph_type() == Some(k)))
        };
        for col in [
            [(tr(Message::Header), "header", PhType::Header), (tr(Message::SlideImage), "slideImage", PhType::SlideImage), (tr(Message::Footer), "footer", PhType::Footer)],
            [(tr(Message::Date), "date", PhType::Date), (tr(Message::BodyPlaceholder), "body", PhType::Body), (tr(Message::PageNumber), "pageNumber", PhType::SlideNum)],
        ] {
            rows(ui, |ui| {
                for (label, key, k) in col {
                    let mut on = shown(app, k);
                    if ui.checkbox(&mut on, label).changed() {
                        run(app, "notes.placeholders", json!({ key: on }));
                    }
                }
            });
        }
    });
    group(ui, |ui| {
        big(app, ui, Icon::FormatBackground, tr(Message::BackgroundStylesMultiline), "view.pane", json!({"pane": "background"}));
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Close, tr(Message::CloseMasterViewMultiline), true).clicked() {
            run(app, "view.closeMaster", json!({}));
        }
    });
}

pub(super) fn handout_master(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        let r = big_button(ui, Icon::Layout, &tr_format(Message::SlidesPerPageMultiline, &[&app.ui.handout_per_page]), true);
        egui::Popup::menu(&r).show(|ui| {
            for n in [1u8, 2, 3, 4, 6, 9] {
                if ui.selectable_label(app.ui.handout_per_page == n, tr_format(if n == 1 { Message::HandoutOneSlide } else { Message::HandoutSlideCount }, &[&n])).clicked() {
                    app.ui.handout_per_page = n;
                }
            }
        });
    });
    group(ui, |ui| {
        let shown = |app: &SlideApp, k: lantern_deck_model::PhType| {
            app.session.active().and_then(|d| d.doc.handout_master.as_ref()).is_some_and(|m| m.shapes.iter().any(|s| s.ph_type() == Some(k)))
        };
        rows(ui, |ui| {
            use lantern_deck_model::PhType;
            for (label, key, k) in [
                (tr(Message::Header), "header", PhType::Header),
                (tr(Message::Date), "date", PhType::Date),
                (tr(Message::Footer), "footer", PhType::Footer),
                (tr(Message::PageNumber), "pageNumber", PhType::SlideNum),
            ] {
                let mut on = shown(app, k);
                if ui.checkbox(&mut on, label).changed() {
                    run(app, "handout.placeholders", json!({ key: on }));
                }
            }
        });
    });
    group(ui, |ui| {
        big(app, ui, Icon::FormatBackground, tr(Message::BackgroundStylesMultiline), "view.pane", json!({"pane": "background"}));
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Close, tr(Message::CloseMasterViewMultiline), true).clicked() {
            run(app, "view.closeMaster", json!({}));
        }
    });
}

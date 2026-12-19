// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use crate::i18n::{Message, tr};
use super::{DATE_KINDS, Dialog, SlideApp, Tokens, Ui, buttons, check, json};

const DATE_LANGS: &[(&str, Message)] = &[
    ("en-US", Message::EnglishUnitedStates),
    ("en-GB", Message::EnglishUnitedKingdom),
    ("fr-FR", Message::FrenchFrance),
    ("ja-JP", Message::Japanese),
    ("sv-SE", Message::Swedish),
];

/// Samples `field_text` can compute for `lang`. Named months and AM/PM exist for English only;
/// other languages keep the numeric date and the 24-hour times.
pub(super) fn date_rows(lang: &str) -> Vec<(&'static str, String)> {
    let now = lantern_deck_text::datetime::DateTime::now_local();
    let mut rows = Vec::new();
    for kind in DATE_KINDS {
        if let Some(now) = now
            && let Some(sample) = lantern_deck_text::datetime::field_text(kind, Some(lang), now)
        {
            rows.push((kind, sample));
        }
    }
    if rows.is_empty() {
        rows.push(("datetime1", "datetime1".into()));
    }
    rows
}

/// Render language and format controls; OK applies `insert.dateTime`, and the return value says
/// whether the dialog should close.
pub(super) fn date_time_dialog(app: &mut SlideApp, ui: &mut Ui, d: &mut Dialog) -> bool {
    ui.set_min_width(440.0);
    ui.label(tr(Message::AvailableFormats));
    let lang = d.get("language", "en-US");
    let rows = date_rows(&lang);
    if !rows.iter().any(|(k, _)| *k == d.get("format", "datetime1"))
        && let Some((k, _)) = rows.first()
    {
        d.fields.insert("format".into(), (*k).to_string());
    }
    let format = d.get("format", "datetime1");
    egui::ScrollArea::vertical().max_height(280.0).min_scrolled_height(220.0).auto_shrink([false, false]).show(ui, |ui| {
        for (kind, sample) in &rows {
            if ui.selectable_label(format == *kind, sample).clicked() {
                d.fields.insert("format".into(), (*kind).to_string());
            }
        }
    });
    let lang_label = DATE_LANGS.iter().find(|(k, _)| *k == lang).map_or(Message::EnglishUnitedStates, |(_, label)| *label);
    ui.horizontal(|ui| {
        ui.label(tr(Message::LanguageLabel));
        let opened = egui::ComboBox::from_id_salt("date-lang").selected_text(tr(lang_label)).width(240.0).show_ui(ui, |ui| {
            for (k, l) in DATE_LANGS {
                if ui.selectable_label(lang == *k, tr(*l)).clicked() {
                    d.fields.insert("language".into(), (*k).to_string());
                }
            }
        });
        let shown = tr(lang_label).to_string();
        opened.response.widget_info(move || {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr(Message::Language));
            info.current_text_value = Some(shown.clone());
            info
        });
    });
    ui.label(
        egui::RichText::new(tr(Message::DateTimeFormatsHelp))
            .size(11.0)
            .color(Tokens::get(ui.ctx()).text_dim),
    );
    let update = check(ui, d, tr(Message::UpdateAutomatically), "update", true);
    let (ok, cancel) = buttons(ui, tr(Message::Ok));
    if ok {
        let lang = d.get("language", "en-US");
        let mut format = d.get("format", "datetime1");
        let probe = lantern_deck_text::datetime::DateTime::new(2026, 10, 9, 20, 5, 7);
        if lantern_deck_text::datetime::field_text(&format, Some(&lang), probe).is_none() {
            format = "datetime1".into();
        }
        return app.run("insert.dateTime", json!({"format": format, "update": update, "language": lang})).is_ok();
    }
    cancel
}

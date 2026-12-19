use super::{Dialog, SlideApp, Value, json, theme};
use crate::LanguagePreference;
use crate::i18n::{Message, tr};

pub(super) fn interface_language(app: &mut SlideApp, ui: &mut egui::Ui) {
    let current = app.ui.interface_language;
    ui.horizontal(|ui| {
        let label = ui.label(tr(Message::InterfaceLanguage));
        let _ = egui::ComboBox::from_id_salt("interface_language")
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for choice in [LanguagePreference::System, LanguagePreference::English, LanguagePreference::Ukrainian] {
                    ui.selectable_value(&mut app.ui.interface_language, choice, choice.label());
                }
            })
            .response
            .labelled_by(label.id);
    });
}

/// What the Preferences dialog can change, as it was when the dialog opened.
pub(super) fn preferences_snapshot(app: &SlideApp) -> Value {
    json!({
        "dark": app.ui.brightness == theme::Brightness::Dark,
        "uiScale": app.ui.ui_scale,
        "highContrast": app.ui.high_contrast,
        "reducedMotion": app.ui.reduced_motion,
        "interfaceLanguage": app.ui.interface_language,
        "prefs": serde_json::to_value(&app.session.prefs).unwrap_or(Value::Null),
    })
}

/// Puts back the settings the Preferences dialog opened with (Cancel, Esc, the close button).
pub(super) fn restore_preferences(app: &mut SlideApp, d: &Dialog) {
    let Some(before) = d.params.get("before") else { return };
    if let Some(dark) = before.get("dark").and_then(Value::as_bool)
        && dark != (app.ui.brightness == theme::Brightness::Dark)
    {
        let _ = app.run("view.dark", json!({ "on": dark }));
    }
    if let Some(value) = before.get("highContrast").and_then(Value::as_bool) {
        app.ui.high_contrast = value;
    }
    if let Some(value) = before.get("reducedMotion").and_then(Value::as_bool) {
        app.ui.reduced_motion = value;
    }
    if let Some(scale) = before.get("uiScale").and_then(Value::as_f64) {
        app.ui.ui_scale = scale as f32;
    }
    if let Some(language) = before.get("interfaceLanguage").cloned().and_then(|v| serde_json::from_value(v).ok()) {
        app.ui.interface_language = language;
    }
    if let Some(prefs) = before.get("prefs").and_then(|p| serde_json::from_value(p.clone()).ok()) {
        app.session.prefs = prefs;
    }
}

#[cfg(test)]
mod tests {
    use super::{Dialog, LanguagePreference, SlideApp, json, preferences_snapshot, restore_preferences};
    use crate::Services;
    use lantern_deck_engine::Session;

    #[test]
    fn cancel_restores_the_interface_language() {
        let mut app = SlideApp::new(Session::new(), Services::default());
        let mut dialog = Dialog::new("preferences");
        dialog.params = json!({ "before": preferences_snapshot(&app) });

        app.ui.interface_language = LanguagePreference::Ukrainian;
        restore_preferences(&mut app, &dialog);

        assert_eq!(app.ui.interface_language, LanguagePreference::System);
    }
}

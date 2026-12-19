// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::{Icon, SlideApp, Ui, big, big_button, big_button_ex, group, json, rows, run};
use crate::i18n::{Message, tr};
use crate::show::MonitorChoice;

// ---------- Slide Show / Record / Review / View ----------

pub(super) fn slide_show(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        if big_button(ui, Icon::PlayFromStart, tr(Message::PlayFromStartMultiline), true).clicked() {
            app.start_show(app.show_start_index(), false);
        }
        if big_button(ui, Icon::PlayFromCurrent, tr(Message::PlayFromCurrentSlideMultiline), true).clicked() {
            let i = app.session.active().map(|d| d.selection.slide).unwrap_or(0);
            app.start_show(i, false);
        }
        let on = app.ui.presenter_view;
        if big_button_ex(ui, Icon::PresenterView, tr(Message::PresenterViewMultiline), true, false, on).0.clicked() {
            app.ui.presenter_view = !on;
        }
        big(app, ui, Icon::CustomShow, tr(Message::CustomShowMultiline), "app.dialog", json!({"id": "customShow"}));
    });
    group(ui, |ui| {
        big(app, ui, Icon::SetUpShow, tr(Message::SetUpSlideShowMultiline), "app.dialog", json!({"id": "setupShow"}));
        let hidden = app.session.active().and_then(|d| d.current_slide().map(|s| s.hidden)).unwrap_or(false);
        if big_button_ex(ui, Icon::HideSlide, tr(Message::HideSlideMultiline), true, false, hidden).0.clicked() {
            run(app, "slide.hide", json!({}));
        }
    });
    group(ui, |ui| {
        if big_button(ui, Icon::RehearseTimings, tr(Message::RehearseTimingsMultiline), true).clicked() {
            app.start_show(app.show_start_index(), false);
            if let Some(s) = app.show.as_mut() {
                s.rehearse = true;
            }
        }
        narration_button(app, ui);
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            let mut use_t = app.session.active().is_none_or(|d| d.doc.show.use_timings);
            if ui.checkbox(&mut use_t, tr(Message::UseTimings)).changed() {
                run(app, "show.setup", json!({"useTimings": use_t}));
            }
            let mut narr = app.session.active().is_none_or(|d| !d.doc.show.without_narration);
            if ui.checkbox(&mut narr, tr(Message::PlayNarrations)).changed() {
                run(app, "show.setup", json!({"noNarration": !narr}));
            }
            let mut mc = app.session.active().is_none_or(|d| d.doc.show.show_media_controls);
            if ui.checkbox(&mut mc, tr(Message::ShowMediaControls)).changed() {
                run(app, "show.setup", json!({"showMediaControls": mc}));
            }
        });
    });
    if app.services.show_displays.is_some() {
        group(ui, |ui| rows(ui, |ui| monitor_picker(app, ui)));
    }
}

fn monitor_picker(app: &mut SlideApp, ui: &mut Ui) {
    let displays = app.show_displays();
    let current = app.show_monitor;
    egui::ComboBox::from_id_salt("slide_show_monitor")
        .selected_text(match current {
            MonitorChoice::Automatic => tr(Message::Automatic).to_owned(),
            MonitorChoice::Primary => tr(Message::Primary).to_owned(),
            MonitorChoice::Display(index) => displays
                .iter()
                .find(|display| display.index == index)
                .map_or_else(|| tr(Message::Automatic).to_owned(), display_label),
        })
        .show_ui(ui, |ui| {
            for (choice, label, target) in [
                (MonitorChoice::Automatic, Message::Automatic, "automatic"),
                (MonitorChoice::Primary, Message::Primary, "primary"),
            ] {
                if ui.selectable_label(current == choice, tr(label)).clicked() {
                    run(app, "show.monitor", json!({"target": target}));
                }
            }
            for display in displays {
                if ui.selectable_label(current == MonitorChoice::Display(display.index), display_label(&display)).clicked() {
                    run(app, "show.monitor", json!({"target": display.index}));
                }
            }
        })
        .response
        .on_hover_text(tr(Message::ShowMonitor));
}

fn display_label(display: &crate::show::Display) -> String {
    display.name.as_deref().filter(|name| !name.is_empty()).map_or_else(
        || format!("{} {}", tr(Message::UnnamedDisplay), display.index.saturating_add(1)),
        str::to_owned,
    )
}

pub(super) fn record(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        narration_button(app, ui);
        let r = big_button(ui, Icon::Cameo, tr(Message::CameraOverlay), false);
        let _ = r.on_hover_text(tr(Message::CameraCaptureIsNotAvailableYet));
        if big_button(ui, Icon::PlayFromStart, tr(Message::FromBeginningMultiline), true).clicked() {
            app.start_show(app.show_start_index(), false);
            if let Some(s) = app.show.as_mut() {
                s.rehearse = true;
            }
        }
        if big_button(ui, Icon::PlayFromCurrent, tr(Message::FromCurrentSlideMultiline), true).clicked() {
            let i = app.session.active().map(|d| d.selection.slide).unwrap_or(0);
            app.start_show(i, false);
            if let Some(s) = app.show.as_mut() {
                s.rehearse = true;
            }
        }
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Help, tr(Message::LearnMoreMultiline), true).clicked() {
            app.open_url(lantern_deck_engine::links::APP_PAGE);
        }
    });
}

fn narration_button(app: &mut SlideApp, ui: &mut Ui) {
    let enabled = app.session.active().is_some_and(|d| !d.doc.slides.is_empty());
    if big_button(ui, Icon::Record, tr(Message::RecordNarration), enabled).on_hover_text(tr(Message::NarrationSetup)).clicked() {
        run(app, "app.dialog", json!({"id": "narrationSetup"}));
    }
}

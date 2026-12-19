// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::{Dialog, SlideApp, Ui, Value, check, field, json, num, seed_once, vec2};
use crate::i18n::{Message, tr, tr_format};

/// Motion export settings as `file.export` params. Video shares the slide timeline with GIF.
pub(super) fn motion_options(app: &SlideApp, ui: &mut Ui, d: &mut Dialog, video: bool) -> Result<Value, String> {
    use lantern_deck_engine::gif_export::{MAX_SECONDS, MIN_SECONDS};
    let n = app.session.active().map_or(0, |s| s.doc.slides.len());
    let width = if video { Ok(video_width(ui, d)) } else { gif_width(ui, d) };
    field(ui, d, tr(Message::SecondsPerSlide), "gifSeconds", "5");
    let n_text = n.max(1).to_string();
    field(ui, d, tr(Message::FromSlide), "gifFrom", "1");
    field(ui, d, tr(Message::ToSlide), "gifTo", &n_text);
    let forever = !video && check(ui, d, tr(Message::LoopForever), "gifLoop", true);
    let hidden = check(ui, d, tr(Message::IncludeHiddenSlides), "gifHidden", false);
    let (animate_key, timings_key) = if video { ("videoAnimateTransitions", "videoSlideTimings") } else { ("gifAnimateTransitions", "gifSlideTimings") };
    let animate = check(ui, d, tr(Message::GifAnimateTransitions), animate_key, video);
    let use_timings = video && app.session.active().is_some_and(|s| s.doc.show.use_timings);
    let timings = check(ui, d, tr(Message::GifUseSlideTimings), timings_key, use_timings);
    if timings {
        ui.label(tr(Message::GifUseSlideTimingsHint));
    }
    if video {
        ui.label(tr(Message::ExportVideoAudioHelp));
    }

    let seconds = num(d, "gifSeconds", f64::NAN);
    if lantern_deck_engine::gif_export::check_seconds(seconds).is_err() {
        return Err(tr_format(Message::ExportSecondsRange, &[&MIN_SECONDS, &MAX_SECONDS]));
    }
    let mut p = json!({
        "width": width?, "secondsPerSlide": seconds, "loop": forever, "includeHidden": hidden,
        "animateTransitions": animate, "useSlideTimings": timings,
    });
    let (from, to) = (num(d, "gifFrom", 1.0).round(), num(d, "gifTo", n as f64).round());
    if !(from >= 1.0 && from <= to && to <= n as f64) {
        return Err(tr_format(Message::ExportSlideRange, &[&n]));
    }
    if from > 1.0 || to < n as f64 {
        p["slides"] = json!(((from as usize - 1)..(to as usize)).collect::<Vec<_>>());
    }
    Ok(p)
}

fn video_width(ui: &mut Ui, d: &mut Dialog) -> Value {
    let choices = [("720p", tr(Message::Video720p)), ("1080p", tr(Message::Video1080p)), ("4K", tr(Message::Video4k))];
    seed_once(d, "videoSize", "720p".into());
    super::choice(ui, d, "video_size", tr(Message::ExportVideoResolution), "videoSize", &choices);
    let width = match d.get("videoSize", "720p").as_str() {
        "1080p" => 1920,
        "4K" => 3840,
        _ => 1280,
    };
    json!(width)
}

fn gif_width(ui: &mut Ui, d: &mut Dialog) -> Result<Value, String> {
    use lantern_deck_engine::gif_export::{MAX_WIDTH, MIN_WIDTH, SIZE_PRESETS};
    let size = d.get("gifSize", "medium");
    let size_label = |k: &str| match k {
        "small" => tr(Message::Small640PxWide),
        "large" => tr(Message::Large1280PxWide),
        "extraLarge" => tr(Message::ExtraLarge1920PxWide),
        "custom" => tr(Message::CustomWidth),
        _ => tr(Message::Medium960PxWide),
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let field = ui.add_sized(vec2(120.0, 20.0), egui::Label::new(tr(Message::SizeLabel)));
        let combo = egui::ComboBox::from_id_salt("gif_size").selected_text(size_label(&size)).show_ui(ui, |ui| {
            for k in SIZE_PRESETS.iter().map(|(k, _)| *k).chain(["custom"]) {
                if ui.selectable_label(size == k, size_label(k)).clicked() {
                    d.fields.insert("gifSize".into(), k.into());
                }
            }
        });
        let _ = combo.response.labelled_by(field.id);
    });
    if size == "custom" {
        field(ui, d, tr(Message::WidthPixels), "gifWidth", "960");
        let w = num(d, "gifWidth", 960.0).round();
        if !(f64::from(MIN_WIDTH)..=f64::from(MAX_WIDTH)).contains(&w) {
            return Err(tr_format(Message::ExportWidthRange, &[&MIN_WIDTH, &MAX_WIDTH]));
        }
        Ok(json!(w as u32))
    } else {
        Ok(json!(size))
    }
}

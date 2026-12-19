// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use std::sync::Arc;
use std::time::Duration;

use lantern_deck_engine::cmd::ideas::{apply_idea, ideas_for};
use lantern_deck_engine::{Selection, Target};
use lantern_deck_model::{Presentation, theme::builtin_themes};
use lantern_deck_render::{RenderOpts, render_slide};

use super::{Color32, CornerRadius, Rect, Sense, SlideApp, Stroke, Tokens, Ui, json, pos2, run, vec2};
use crate::i18n::{Message, tr};

const DEBOUNCE_MS: f64 = 180.0;

#[derive(Clone, Copy, PartialEq, Eq)]
struct IdeaKey {
    uid: u64,
    revision: u64,
    slide: usize,
    target: Target,
    px: u32,
    max_side: u32,
}

enum Choice {
    Layout(&'static str),
    Theme,
}

struct Thumbnail<T> {
    choice: Choice,
    label: String,
    image: T,
    size: egui::Vec2,
}

struct Ideas<T> {
    has_layouts: bool,
    thumbs: Vec<Thumbnail<T>>,
}

#[derive(Default)]
pub(crate) struct IdeaThumbs {
    ready: Option<(IdeaKey, Ideas<egui::TextureHandle>)>,
    requested: Option<(IdeaKey, f64)>,
    #[cfg(not(target_arch = "wasm32"))]
    work: Option<(IdeaKey, std::sync::mpsc::Receiver<Ideas<egui::ColorImage>>)>,
}

impl IdeaThumbs {
    /// Take a document snapshot only when the requested key has settled and a job can start.
    fn schedule(&mut self, ctx: &egui::Context, key: IdeaKey, now: f64, snapshot: impl FnOnce() -> Arc<Presentation>) -> Option<Arc<Presentation>> {
        if self.ready.as_ref().is_some_and(|(cached, _)| *cached == key) {
            self.requested = None;
            return None;
        }
        let since = match self.requested {
            Some((requested, since)) if requested == key => since,
            _ => {
                self.requested = Some((key, now));
                now
            }
        };
        let remaining = DEBOUNCE_MS - (now - since);
        if remaining > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(remaining / 1000.0));
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.work.is_some() {
            return None;
        }
        Some(snapshot())
    }

    fn update(&mut self, ctx: &egui::Context, key: IdeaKey, snapshot: impl FnOnce() -> Arc<Presentation>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.poll(ctx, key);
        let Some(doc) = self.schedule(ctx, key, crate::now_ms(), snapshot) else { return };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let wake_ctx = ctx.clone();
            let viewport = ctx.viewport_id();
            match crate::opening::start_job_with_wake(
                "design-ideas",
                move || render_ideas(&doc, key),
                move || wake_ctx.request_repaint_of(viewport),
            ) {
                Ok(rx) => self.work = Some((key, rx)),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => ctx.request_repaint_after(Duration::from_millis(100)),
                Err(err) => {
                    log::warn!("cannot start Design Ideas worker: {err}");
                    self.ready = Some((key, Ideas { has_layouts: false, thumbs: Vec::new() }));
                }
            }
        }
        // The web build has no worker threads.
        #[cfg(target_arch = "wasm32")]
        self.upload(ctx, key, render_ideas(&doc, key));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll(&mut self, ctx: &egui::Context, key: IdeaKey) {
        use std::sync::mpsc::TryRecvError;

        let Some((started, rx)) = self.work.take() else { return };
        match rx.try_recv() {
            Ok(ideas) if started == key => self.upload(ctx, key, ideas),
            Err(TryRecvError::Empty) => self.work = Some((started, rx)),
            Err(TryRecvError::Disconnected) if started == key => {
                log::warn!("Design Ideas worker disconnected");
                self.ready = Some((key, Ideas { has_layouts: false, thumbs: Vec::new() }));
            }
            _ => {}
        }
    }

    fn upload(&mut self, ctx: &egui::Context, key: IdeaKey, ideas: Ideas<egui::ColorImage>) {
        let thumbs = ideas
            .thumbs
            .into_iter()
            .map(|Thumbnail { choice, label, image, size }| {
                let image = crate::textures::upload_editor(ctx, format!("idea-{label}"), image);
                Thumbnail { choice, label, image, size }
            })
            .collect();
        self.ready = Some((key, Ideas { has_layouts: ideas.has_layouts, thumbs }));
    }
}

fn render_ideas(source: &Presentation, key: IdeaKey) -> Ideas<egui::ColorImage> {
    let Some(slide) = source.slides.get(key.slide) else { return Ideas { has_layouts: false, thumbs: Vec::new() } };
    let ideas = ideas_for(source, key.slide);
    let mut doc = source.clone();
    let mut thumbs = Vec::new();
    let (px, h) = crate::textures::fit_size(
        (key.px, (key.px as f64 * doc.slide_size.height / doc.slide_size.width.max(1.0)).clamp(1.0, 1e9) as u32),
        key.max_side,
    );
    let opts = RenderOpts { scale: px as f64 / doc.slide_size.width.max(1.0), size: Some((px, h)), ..Default::default() };
    let mut render = |doc: &Presentation, choice, label| {
        let img = render_slide(doc, key.slide, &opts);
        thumbs.push(Thumbnail {
            choice,
            label,
            image: crate::textures::to_color_image(&img, false),
            size: vec2(px as f32, h as f32),
        });
    };
    let sel = Selection { slide: key.slide, target: key.target, ..Default::default() };
    for &(id, label) in &ideas {
        if apply_idea(&mut doc, &sel, key.slide, id).is_ok() {
            render(&doc, Choice::Layout(id), label.into());
        }
        doc.slides[key.slide] = Arc::clone(slide);
    }
    for theme in builtin_themes() {
        let label = theme.name.clone();
        if let Some(master) = doc.masters.first_mut() {
            Arc::make_mut(master).theme = theme;
        }
        render(&doc, Choice::Theme, label);
    }
    Ideas { has_layouts: !ideas.is_empty(), thumbs }
}

/// Render per-slide Design Ideas and whole-presentation theme thumbnails.
pub(super) fn designer(app: &mut SlideApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(tr(Message::DesignIdeasHint)).color(t.text_dim));
    ui.add_space(6.0);
    let Some(st) = app.session.active() else { return };
    let w = ui.available_width() - 8.0;
    let ppp = ui.ctx().pixels_per_point();
    let key = IdeaKey {
        uid: st.uid,
        revision: st.revision,
        slide: st.selection.slide,
        target: st.selection.target,
        px: (w * ppp).round().max(16.0) as u32,
        max_side: crate::textures::max_side(ui.ctx()),
    };
    app.idea_thumbs.update(ui.ctx(), key, || Arc::clone(&st.doc));
    let Some((_, ideas)) = app.idea_thumbs.ready.as_ref().filter(|(cached, _)| *cached == key) else { return };

    if !ideas.has_layouts {
        ui.label(egui::RichText::new(tr(Message::DesignIdeasEmpty)).color(t.text_dim));
    }
    let mut action = None;
    for thumb in ideas.thumbs.iter().take_while(|thumb| matches!(thumb.choice, Choice::Layout(_))) {
        if let Choice::Layout(id) = &thumb.choice
            && paint_thumb(ui, thumb, w, ppp, &t)
        {
            action = Some(("design.applyIdea", json!({"id": id})));
        }
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new(tr(Message::ThemesWholePresentation)).color(t.text_dim));
    ui.add_space(4.0);
    for thumb in ideas.thumbs.iter().filter(|thumb| matches!(thumb.choice, Choice::Theme)) {
        if paint_thumb(ui, thumb, w, ppp, &t) {
            action = Some(("design.theme", json!({"name": thumb.label})));
        }
    }
    if let Some((id, params)) = action {
        run(app, id, params);
    }
}

fn paint_thumb(ui: &mut Ui, thumb: &Thumbnail<egui::TextureHandle>, w: f32, ppp: f32, t: &Tokens) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(w, w * thumb.size.y / thumb.size.x.max(1.0)), Sense::click());
    // On the physical pixel grid, one texel per device pixel (#184).
    let at = crate::textures::device_pixel_rect(r, ppp);
    let at = Rect::from_min_size(at.min, thumb.size / ppp);
    ui.painter().image(thumb.image.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    ui.painter().rect_stroke(
        at,
        CornerRadius::same(2),
        Stroke::new(if resp.hovered() { 2.5 } else { 1.0 }, if resp.hovered() { t.accent } else { t.border }),
        egui::StrokeKind::Outside,
    );
    let clicked = resp.on_hover_text(thumb.label.as_str()).clicked();
    ui.add_space(8.0);
    clicked
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{Arc, DEBOUNCE_MS, IdeaKey, IdeaThumbs, Ideas, Presentation, Target};

    #[test]
    fn design_ideas_do_not_clone_the_document_per_frame() {
        let ctx = egui::Context::default();
        let doc = Arc::new(Presentation::default());
        let mut cache = IdeaThumbs::default();
        let clones = Cell::new(0);
        let snapshot = || {
            clones.set(clones.get() + 1);
            Arc::clone(&doc)
        };
        let key = IdeaKey { uid: 1, revision: 1, slide: 0, target: Target::Slides, px: 320, max_side: 4096 };
        let edited = IdeaKey { revision: 2, ..key };
        assert!(cache.schedule(&ctx, key, 0.0, snapshot).is_none());
        assert!(cache.schedule(&ctx, edited, 50.0, snapshot).is_none());
        assert!(cache.schedule(&ctx, edited, DEBOUNCE_MS, snapshot).is_none());
        assert_eq!(clones.get(), 0);
        assert!(cache.schedule(&ctx, edited, 50.0 + DEBOUNCE_MS, snapshot).is_some());
        let result = Ideas { has_layouts: false, thumbs: Vec::new() };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            cache.work = Some((edited, rx));
            for frame in 1..=10 {
                assert!(cache.schedule(&ctx, edited, 50.0 + DEBOUNCE_MS + f64::from(frame), snapshot).is_none());
            }
            assert!(tx.send(Ideas { has_layouts: false, thumbs: Vec::new() }).is_ok());
            cache.poll(&ctx, key);
            assert!(cache.ready.is_none(), "a result for a different revision is discarded");

            let (tx, rx) = std::sync::mpsc::channel();
            cache.work = Some((edited, rx));
            assert!(tx.send(result).is_ok());
            cache.poll(&ctx, edited);
        }
        #[cfg(target_arch = "wasm32")]
        cache.upload(&ctx, edited, result);
        for frame in 11..=20 {
            assert!(cache.schedule(&ctx, edited, 50.0 + DEBOUNCE_MS + f64::from(frame), snapshot).is_none());
        }
        assert_eq!(clones.get(), 1);
    }
}

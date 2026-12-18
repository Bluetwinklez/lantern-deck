// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Rendered slides as GPU textures: the canvas slide and thumbnails, cached by the slide's and its
//! master's `Arc` identity (an unchanged slide keeps its `Arc`, so it never re-renders).
//!
//! The canvas texture covers the slide plus whatever of the slide's drawing reaches off it and is
//! in view (PowerPoint's Normal view shows off-slide objects; thumbnails clip to the slide).

use std::collections::HashMap;
use std::sync::Arc;

use lantern_deck_geom::Rect;
use lantern_deck_model::{Master, Presentation, ShapeId, Slide};
use lantern_deck_render::{Image, Region, RenderOpts};
use egui::{ColorImage, TextureFilter, TextureHandle, TextureOptions, TextureWrapMode};

#[derive(Clone, PartialEq)]
struct Key {
    slide: usize,
    master: usize,
    size: (u32, u32),
    edit: bool,
    extra: u64,
    /// The pasteboard region the slide's drawing calls for (canvas only).
    want: Region,
    editing_text: Option<ShapeId>,
}

struct Entry {
    key: Key,
    tex: TextureHandle,
    /// The region the texture covers (at least `key.want`).
    region: Region,
    // Keep the Arcs alive so their addresses can't be reused while cached.
    _slide: Arc<Slide>,
    _master: Option<Arc<Master>>,
    stamp: u64,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct RenderWork {
    canvas: Option<(RenderRequest, std::sync::mpsc::Receiver<CanvasPixels>)>,
    canvas_ready: Option<(RenderRequest, CanvasPixels)>,
    thumb: Option<(RenderRequest, std::sync::mpsc::Receiver<ColorImage>)>,
    thumb_ready: Option<(RenderRequest, ColorImage)>,
}

#[cfg(not(target_arch = "wasm32"))]
struct RenderRequest {
    key: Key,
    revision: (u64, u64),
    index: usize,
    visible: Region,
    max_side: u32,
    generation: u64,
    // Keep the keyed slide and master addresses alive while a request is in flight.
    snapshot: Arc<Presentation>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PartialEq for RenderRequest {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.revision == other.revision && self.index == other.index
            && self.visible == other.visible && self.max_side == other.max_side && self.generation == other.generation
            && Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }
}

struct CanvasPixels {
    image: ColorImage,
    drawn: Rect,
    want: Region,
    region: Region,
    renders: u64,
    ms: f64,
}

#[derive(PartialEq, Eq)]
struct MasterKey {
    target: lantern_deck_engine::Target,
    size: (u32, u32),
    visible: Region,
    texture_limit: u32,
    editing_text: Option<ShapeId>,
}

struct MasterEntry {
    doc: Arc<Presentation>,
    key: MasterKey,
    region: Region,
    texture: TextureHandle,
}

impl MasterEntry {
    fn matches(&self, doc: &Arc<Presentation>, key: &MasterKey) -> bool {
        Arc::ptr_eq(&self.doc, doc) && self.key == *key
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct LayoutThumbKey {
    document: (u64, u64), // (uid, revision)
    master: usize,
    layout: Option<usize>,
    size: (u32, u32),
}

#[derive(Default)]
pub struct Textures {
    canvas: Option<Entry>,
    master: Option<MasterEntry>,
    layout_thumbs: HashMap<LayoutThumbKey, (TextureHandle, u64)>,
    #[cfg(test)]
    layout_thumb_renders: u64,
    canvas_owner: Option<(u64, lantern_deck_model::SlideId)>,
    revision: Option<(u64, u64)>,
    generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    work: Option<RenderWork>,
    /// How far the canvas slide's shapes reach (from their boxes), for the slide and master `Arc`s
    /// held (kept alive so their addresses can't be reused).
    estimate: Option<(Arc<Slide>, Option<Arc<Master>>, Rect)>,
    /// How far the last canvas render of a slide (by index) actually drew: text spilling out of
    /// its box shows there.
    drawn: Option<(usize, Rect)>,
    /// Canvas renders so far (tests, performance checks).
    pub canvas_renders: u64,
    thumbs: HashMap<usize, Entry>,
    /// Thumbnails actually rendered, over the life of this cache. The number *held*
    /// ([`Textures::thumb_count`]) cannot see a pane that renders the same rows over and over --
    /// the cache thrash behind #969 -- because the count settles while the work does not.
    thumb_renders: u64,
    /// SmartArt gallery pictures by layout, style and colours (and, for hover previews, the
    /// outline's hash).
    smartart: HashMap<String, TextureHandle>,
    clock: u64,
    pub last_render_ms: f64,
}

impl Textures {
    /// SmartArt gallery pictures cached so far (tests).
    pub fn smartart_cached(&self) -> usize {
        self.smartart.len()
    }

    /// A SmartArt layout drawn small for a gallery (`nodes` for a preview of the selected
    /// graphic's own outline), cached; `look` is the layout kind, style and colours; drawn with the active presentation's theme.
    pub fn smartart(
        &mut self,
        ctx: &egui::Context,
        p: &lantern_deck_model::Presentation,
        slide: usize,
        (kind, style, colors): (&str, &str, &str),
        nodes: Option<&[lantern_deck_model::DiagramNode]>,
        width_px: u32,
    ) -> Option<TextureHandle> {
        let mut key = format!("{kind}|{style}|{colors}|{width_px}");
        if let Some(n) = nodes {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for x in n {
                (x.text.as_str(), x.level).hash(&mut h);
            }
            key.push_str(&format!("|{:x}", h.finish()));
        }
        if let Some(t) = self.smartart.get(&key) {
            return Some(t.clone());
        }
        let mut s = p.slides.get(slide).or_else(|| p.slides.first())?.as_ref().clone();
        let g = lantern_deck_engine::cmd::smartart::preview(kind, style, colors, nodes);
        let id = g.id;
        s.shapes = vec![g];
        let img = lantern_deck_render::render_shape(p, &s, id, width_px as f64 / 336.0)?;
        let tex = upload(ctx, format!("smartart-{key}"), to_color_image(&img, false));
        if self.smartart.len() > 300 {
            self.smartart.clear();
        }
        self.smartart.insert(key, tex.clone());
        Some(tex)
    }
}

/// Snap `rect` onto the physical pixel grid.
///
/// The editor draws the slide as a texture of device pixels. A rect that starts or ends
/// between pixels is sampled with a linear filter, so every glyph edge is a blend of two
/// texels and small text looks soft. On a Retina display that offset is half a point, which
/// is the whole edge of an editing-size glyph. The slide show draws much larger glyphs, so
/// the same blend is not visible there (#184).
pub fn device_pixel_rect(rect: egui::Rect, ppp: f32) -> egui::Rect {
    if !ppp.is_finite() || ppp <= 0.0 || !rect.is_finite() {
        return rect;
    }
    let snap = |v: f32| {
        let p = v * ppp;
        if p.is_finite() { p.round() / ppp } else { v }
    };
    let min = egui::pos2(snap(rect.min.x), snap(rect.min.y));
    let step = 1.0 / ppp;
    let max = egui::pos2(snap(rect.max.x).max(min.x + step), snap(rect.max.y).max(min.y + step));
    egui::Rect::from_min_max(min, max)
}

/// Editor slide textures. Nearest magnification keeps a texel that is stretched by a
/// fraction of a pixel from blurring the glyph; minification still blends when many texels
/// share a screen pixel.
pub fn editor_texture_options() -> TextureOptions {
    TextureOptions {
        magnification: TextureFilter::Nearest,
        minification: TextureFilter::Linear,
        wrap_mode: TextureWrapMode::ClampToEdge,
        mipmap_mode: None,
    }
}

pub fn to_color_image(img: &Image, grayscale: bool) -> ColorImage {
    let w = img.width as usize;
    let h = img.height as usize;
    let mut px = Vec::with_capacity(w * h);
    for c in img.pixels.as_chunks::<4>().0 {
        let (r, g, b, a) = (c[0], c[1], c[2], c[3]);
        if grayscale {
            let y = ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8;
            px.push(egui::Color32::from_rgba_premultiplied(y, y, y, a));
        } else {
            px.push(egui::Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    px.resize(w * h, egui::Color32::TRANSPARENT);
    ColorImage::new([w, h], px)
}

/// The largest texture side the renderer (GPU or software fallback) takes; egui panics on
/// a bigger texture.
pub fn max_side(ctx: &egui::Context) -> u32 {
    ctx.input(|i| i.max_texture_side).clamp(1, u32::MAX as usize) as u32
}

/// `(w, h)` scaled down, keeping its shape, so neither side exceeds `max` (and none is 0).
/// Render sizes go through this so a huge display, DPI or slide shape doesn't render a
/// picture the GPU can't hold.
pub fn fit_size((w, h): (u32, u32), max: u32) -> (u32, u32) {
    let (w, h, max) = (w.max(1), h.max(1), max.max(1));
    let big = w.max(h);
    if big <= max {
        return (w, h);
    }
    let k = max as f64 / big as f64;
    (((w as f64 * k).floor() as u32).clamp(1, max), ((h as f64 * k).floor() as u32).clamp(1, max))
}

/// `img` shrunk by whole-pixel box averaging until both sides fit `max`.
pub fn shrink_to(img: ColorImage, max: u32) -> ColorImage {
    let [w, h] = img.size;
    let max = max.max(1) as usize;
    if w <= max && h <= max {
        return img;
    }
    let f = w.max(h).div_ceil(max);
    let (nw, nh) = (w.div_ceil(f).max(1), h.div_ceil(f).max(1));
    let mut px = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in y * f..((y + 1) * f).min(h) {
                for sx in x * f..((x + 1) * f).min(w) {
                    if let Some(c) = img.pixels.get(sy * w + sx) {
                        for (a, v) in acc.iter_mut().zip(c.to_array()) {
                            *a += v as u32;
                        }
                        n += 1;
                    }
                }
            }
            let n = n.max(1);
            px.push(egui::Color32::from_rgba_premultiplied((acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8, (acc[3] / n) as u8));
        }
    }
    ColorImage::new([nw, nh], px)
}

/// Upload a texture, shrunk to the renderer's limit if need be.
pub fn upload(ctx: &egui::Context, name: impl Into<String>, img: ColorImage) -> TextureHandle {
    ctx.load_texture(name, shrink_to(img, max_side(ctx)), TextureOptions::LINEAR)
}

/// Replace a texture's picture, shrunk to the renderer's limit if need be.
pub fn replace(ctx: &egui::Context, tex: &mut TextureHandle, img: ColorImage) {
    tex.set(shrink_to(img, max_side(ctx)), TextureOptions::LINEAR);
}

/// [`upload`] for editor slide pictures, drawn on the device pixel grid with
/// [`editor_texture_options`] (#184).
pub fn upload_editor(ctx: &egui::Context, name: impl Into<String>, img: ColorImage) -> TextureHandle {
    ctx.load_texture(name, shrink_to(img, max_side(ctx)), editor_texture_options())
}

/// [`replace`] for editor slide pictures (#184).
pub fn replace_editor(ctx: &egui::Context, tex: &mut TextureHandle, img: ColorImage) {
    tex.set(shrink_to(img, max_side(ctx)), editor_texture_options());
}

fn master_of(p: &Presentation, slide: &Slide) -> Option<Arc<Master>> {
    p.masters.iter().find(|m| m.layout(slide.layout).is_some()).cloned()
}

fn same(a: &Option<Arc<Master>>, b: &Option<Arc<Master>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Mix the preview playhead into the canvas cache key. Zero means "no preview", so a playhead of
/// 0s still misses the at-rest texture (entrances start hidden).
fn anim_key(anim: Option<(&lantern_deck_anim::Timeline, f64)>) -> u64 {
    let Some((_, t)) = anim else { return 0 };
    let ms = if t.is_finite() { (t * 1000.0).clamp(0.0, 1.0e12) as u64 } else { 0 };
    ms.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn threads() -> u16 {
    if cfg!(target_arch = "wasm32") { 0 } else { std::thread::available_parallelism().map(|n| n.get().min(8) as u16).unwrap_or(0) }
}

fn canvas_key(
    slide: &Arc<Slide>,
    master: &Option<Arc<Master>>,
    size: (u32, u32),
    edit: bool,
    extra: u64,
    want: Region,
    editing_text: Option<ShapeId>,
) -> Key {
    Key {
        slide: Arc::as_ptr(slide) as usize,
        master: master.as_ref().map(|m| Arc::as_ptr(m) as usize).unwrap_or(0),
        size,
        edit,
        extra,
        want,
        editing_text,
    }
}

#[allow(clippy::too_many_arguments)]
fn canvas_pixels(
    p: &Presentation,
    index: usize,
    size: (u32, u32),
    visible: Region,
    want: Region,
    max_side: u32,
    scale: f64,
    estimate: Rect,
    edit: bool,
    grayscale: bool,
    gif_times: &[(ShapeId, f64)],
    editing_text: Option<ShapeId>,
    anim: Option<(&lantern_deck_anim::Timeline, f64)>,
) -> CanvasPixels {
    let t0 = crate::now_ms();
    let render = |region: Region| {
        let state_of = |id: ShapeId| anim.map(|(tl, time)| crate::preview::shape_state_at(tl, id, time)).unwrap_or_default();
        let state: Option<&dyn Fn(ShapeId) -> lantern_deck_render::ShapeState> = if anim.is_some() { Some(&state_of) } else { None };
        let opts = RenderOpts {
            scale,
            edit,
            gif_times,
            threads: threads(),
            offset: region.offset(),
            size: Some(region.size()),
            state,
            editing_text,
            ..Default::default()
        };
        lantern_deck_render::render_slide_drawn(p, index, &opts)
    };
    let (mut img, drawn) = render(want);
    let mut renders = 1;
    let mut region = want;
    // Text spilling out of its box can reach further than the boxes said. Once drawn, the
    // region it calls for is known (and is next frame's key): render again only if it shows
    // more than this render covered.
    let want = fit_texture(lantern_deck_render::pasteboard_region(size, scale, estimate.union(drawn), visible), visible, max_side);
    if !region.contains(&want) {
        region = want;
        img = render(region).0;
        renders += 1;
    }
    CanvasPixels { image: to_color_image(&img, grayscale), drawn, want, region, renders, ms: crate::now_ms() - t0 }
}

impl Textures {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn enable_background(&mut self) {
        self.work = Some(RenderWork::default());
    }

    pub(crate) fn begin_frame(&mut self, revision: Option<(u64, u64)>) {
        self.revision = revision;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(work) = &mut self.work {
            use std::sync::mpsc::TryRecvError;
            work.canvas_ready = None;
            if let Some((request, rx)) = work.canvas.take() {
                match rx.try_recv() {
                    Ok(pixels) if Some(request.revision) == revision && request.generation == self.generation => {
                        work.canvas_ready = Some((request, pixels));
                    }
                    Err(TryRecvError::Empty) => work.canvas = Some((request, rx)),
                    _ => {}
                }
            }
            work.thumb_ready = None;
            if let Some((request, rx)) = work.thumb.take() {
                match rx.try_recv() {
                    Ok(image) if Some(request.revision) == revision && request.generation == self.generation => {
                        work.thumb_ready = Some((request, image));
                    }
                    Err(TryRecvError::Empty) => work.thumb = Some((request, rx)),
                    _ => {}
                }
            }
        }
    }

    /// The canvas texture for slide `index`, the slide being `size` pixels, and the region it
    /// covers: the slide, grown over the pasteboard to show what reaches off the slide within
    /// `visible` (the canvas, in pixels from the slide's top-left corner). `extra` changes with the
    /// GIF frames. `editing_text` replaces its placeholder prompt with gray empty list markers.
    #[allow(clippy::too_many_arguments)]
    pub fn slide(
        &mut self,
        ctx: &egui::Context,
        p: &Presentation,
        index: usize,
        size: (u32, u32),
        visible: Region,
        edit: bool,
        extra: u64,
        grayscale: bool,
        gif_times: &[(ShapeId, f64)],
        editing_text: Option<ShapeId>,
        anim: Option<(&lantern_deck_anim::Timeline, f64)>,
    ) -> Option<(TextureHandle, Region)> {
        self.slide_inner(ctx, p, None, index, size, visible, edit, extra, grayscale, gif_times, editing_text, anim)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn slide_snapshot(
        &mut self,
        ctx: &egui::Context,
        p: &Arc<Presentation>,
        index: usize,
        size: (u32, u32),
        visible: Region,
        edit: bool,
        extra: u64,
        grayscale: bool,
        gif_times: &[(ShapeId, f64)],
        editing_text: Option<ShapeId>,
        anim: Option<(&lantern_deck_anim::Timeline, f64)>,
    ) -> Option<(TextureHandle, Region)> {
        self.slide_inner(ctx, p, Some(p), index, size, visible, edit, extra, grayscale, gif_times, editing_text, anim)
    }

    #[allow(clippy::too_many_arguments)]
    fn slide_inner(
        &mut self,
        ctx: &egui::Context,
        p: &Presentation,
        snapshot: Option<&Arc<Presentation>>,
        index: usize,
        size: (u32, u32),
        visible: Region,
        edit: bool,
        extra: u64,
        grayscale: bool,
        gif_times: &[(ShapeId, f64)],
        editing_text: Option<ShapeId>,
        anim: Option<(&lantern_deck_anim::Timeline, f64)>,
    ) -> Option<(TextureHandle, Region)> {
        #[cfg(target_arch = "wasm32")]
        let _ = snapshot;
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(snapshot), Some(revision)) = (snapshot, self.revision)
            && self.work.is_some() && gif_times.is_empty() && anim.is_none()
        {
            return self.canvas_job(ctx, snapshot, revision, index, size, visible, edit, extra, grayscale, editing_text);
        }
        let slide = p.slides.get(index)?.clone();
        let master = master_of(p, &slide);
        let scale = size.0 as f64 / p.slide_size.width.max(1.0);
        let estimate = match &self.estimate {
            Some((s, m, r)) if Arc::ptr_eq(s, &slide) && same(m, &master) => *r,
            _ => {
                let r = lantern_deck_render::slide_extent(p, index);
                self.estimate = Some((slide.clone(), master.clone(), r));
                r
            }
        };
        let reach = match self.drawn {
            Some((i, d)) if i == index => estimate.union(d),
            _ => estimate,
        };
        let max_side = max_side(ctx);
        let want = fit_texture(lantern_deck_render::pasteboard_region(size, scale, reach, visible), visible, max_side);
        let key = canvas_key(&slide, &master, size, edit, extra ^ grayscale as u64 ^ anim_key(anim), want, editing_text);
        if let Some(e) = &self.canvas && e.key == key && self.canvas_owner.is_none() {
            return Some((e.tex.clone(), e.region));
        }
        let pixels = canvas_pixels(p, index, size, visible, want, max_side, scale, estimate, edit, grayscale, gif_times, editing_text, anim);
        let key = Key { want: pixels.want, ..key };
        Some(self.install_canvas(ctx, key, index, None, slide, master, pixels))
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    fn canvas_job(
        &mut self,
        ctx: &egui::Context,
        doc: &Arc<Presentation>,
        revision: (u64, u64),
        index: usize,
        size: (u32, u32),
        visible: Region,
        edit: bool,
        extra: u64,
        grayscale: bool,
        editing_text: Option<ShapeId>,
    ) -> Option<(TextureHandle, Region)> {
        let slide = doc.slides.get(index)?.clone();
        let master = master_of(doc, &slide);
        let owner = Some((revision.0, slide.id));
        let key = canvas_key(&slide, &master, size, edit, extra ^ grayscale as u64, visible, editing_text);
        if let Some(e) = &self.canvas && e.key == key && self.canvas_owner == owner {
            return Some((e.tex.clone(), e.region));
        }
        let limit = max_side(ctx);
        let work = self.work.as_mut()?;
        let request = RenderRequest { key: key.clone(), revision, index, visible, max_side: limit, generation: self.generation, snapshot: doc.clone() };
        if let Some((_, pixels)) = work.canvas_ready.take().filter(|(pending, _)| *pending == request) {
            return Some(self.install_canvas(ctx, key, index, owner, slide, master, pixels));
        }
        if work.canvas.is_none() {
            let doc = doc.clone();
            let drawn = self.drawn.filter(|(i, _)| *i == index && self.canvas_owner == owner).map(|(_, drawn)| drawn);
            match crate::opening::start_job("lantern-deck-canvas", move || {
                let scale = size.0 as f64 / doc.slide_size.width.max(1.0);
                let estimate = lantern_deck_render::slide_extent(&doc, index);
                let reach = drawn.map_or(estimate, |drawn| estimate.union(drawn));
                let want = fit_texture(lantern_deck_render::pasteboard_region(size, scale, reach, visible), visible, limit);
                canvas_pixels(&doc, index, size, visible, want, limit, scale, estimate, edit, grayscale, &[], editing_text, None)
            }) {
                Ok(rx) => work.canvas = Some((request, rx)),
                Err(e) => log::warn!("Couldn't start canvas render: {e}"),
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        // Paint the last accepted image while the current revision rasterizes.
        self.canvas.as_ref().filter(|e| {
            self.canvas_owner == owner && e.key.size == size && e.key.editing_text == editing_text && e.key.extra == key.extra
        }).map(|e| (e.tex.clone(), e.region))
    }

    #[allow(clippy::too_many_arguments)]
    fn install_canvas(
        &mut self,
        ctx: &egui::Context,
        key: Key,
        index: usize,
        owner: Option<(u64, lantern_deck_model::SlideId)>,
        slide: Arc<Slide>,
        master: Option<Arc<Master>>,
        pixels: CanvasPixels,
    ) -> (TextureHandle, Region) {
        let CanvasPixels { image, drawn, region, renders, ms, .. } = pixels;
        self.drawn = Some((index, drawn));
        self.canvas_owner = owner;
        self.canvas_renders += renders;
        self.last_render_ms = ms;
        let tex = match self.canvas.take() {
            Some(mut e) => {
                replace_editor(ctx, &mut e.tex, image);
                e.tex
            }
            None => upload_editor(ctx, "slide-canvas", image),
        };
        self.canvas = Some(Entry { key, tex: tex.clone(), region, _slide: slide, _master: master, stamp: 0 });
        (tex, region)
    }

    /// The editor master or layout preview. Snapshot changes include master edits, undo, theme
    /// edits and document-level media changes. Selection matters only when it changes text paint.
    pub(crate) fn master_snapshot(
        &mut self,
        ctx: &egui::Context,
        doc: &Arc<Presentation>,
        target: lantern_deck_engine::Target,
        size: (u32, u32),
        visible: Region,
        editing_text: Option<ShapeId>,
    ) -> Option<(TextureHandle, Region)> {
        use lantern_deck_engine::Target;
        let key = MasterKey { target, size, visible, texture_limit: max_side(ctx), editing_text };
        if let Some(entry) = self.master.as_ref().filter(|entry| entry.matches(doc, &key)) {
            return Some((entry.texture.clone(), entry.region));
        }
        let page;
        let (source, master, layout) = match target {
            Target::Master { master } => (doc.as_ref(), master, None),
            Target::Layout { master, layout } => (doc.as_ref(), master, Some(layout)),
            Target::Handout | Target::NotesMaster => {
                page = lantern_deck_engine::master_page(doc, target)?;
                (&page, 0, None)
            }
            Target::Slides => return None,
        };
        let scale = size.0 as f64 / source.slide_size.width.max(1.0);
        let region = fit_texture(
            lantern_deck_render::pasteboard_region(size, scale, lantern_deck_render::layout_extent(source, master, layout), visible),
            visible,
            key.texture_limit,
        );
        let opts = RenderOpts { scale, edit: true, editing_text, offset: region.offset(), size: Some(region.size()), ..Default::default() };
        let image = to_color_image(&lantern_deck_render::render_layout(source, master, layout, &opts), false);
        let texture = match self.master.take() {
            Some(mut entry) => {
                replace_editor(ctx, &mut entry.texture, image);
                entry.texture
            }
            None => upload_editor(ctx, "master-canvas", image),
        };
        self.master = Some(MasterEntry { doc: doc.clone(), key, region, texture: texture.clone() });
        Some((texture, region))
    }

    /// A master or layout thumbnail shared by the master pane and the ribbon galleries.
    pub(crate) fn layout_thumb(
        &mut self,
        ctx: &egui::Context,
        doc: &Presentation,
        document: (u64, u64),
        master: usize,
        layout: Option<usize>,
        size: (u32, u32),
    ) -> TextureHandle {
        let size = fit_size(size, max_side(ctx));
        let key = LayoutThumbKey { document, master, layout, size };
        self.clock += 1;
        if let Some((texture, stamp)) = self.layout_thumbs.get_mut(&key) {
            *stamp = self.clock;
            return texture.clone();
        }
        let opts = RenderOpts { scale: size.0 as f64 / doc.slide_size.width.max(1.0), edit: true, size: Some(size), ..Default::default() };
        let image = to_color_image(&lantern_deck_render::render_layout(doc, master, layout, &opts), false);
        #[cfg(test)]
        {
            self.layout_thumb_renders += 1;
        }
        let texture = upload_editor(ctx, format!("layout-thumb-{master}-{layout:?}"), image);
        self.layout_thumbs.insert(key, (texture.clone(), self.clock));
        if self.layout_thumbs.len() > 256 {
            let mut by_age: Vec<_> = self.layout_thumbs.iter().map(|(&key, (_, stamp))| (key, *stamp)).collect();
            by_age.sort_unstable_by_key(|&(_, stamp)| stamp);
            for (key, _) in by_age.into_iter().take(64) {
                self.layout_thumbs.remove(&key);
            }
        }
        texture
    }

    /// Cached thumbnails (bounded; soak tests check it).
    pub fn thumb_count(&self) -> usize {
        self.thumbs.len()
    }

    /// How many thumbnails this cache has rendered, ever. A pane that is done asks for no more:
    /// the number stops climbing, which is what tells a thrashing pane from a settled one.
    pub fn thumb_renders(&self) -> u64 {
        self.thumb_renders
    }

    /// Force the canvas to re-render next time (fonts loaded, theme changed in place…).
    pub fn invalidate(&mut self) {
        self.canvas = None;
        self.master = None;
        self.layout_thumbs.clear();
        self.canvas_owner = None;
        self.generation = self.generation.wrapping_add(1);
        self.estimate = None;
        self.drawn = None;
        self.thumbs.clear();
    }

    /// A thumbnail texture; renders at most `budget` new thumbnails per frame. Over budget it
    /// returns the slide's previous thumbnail if there is one (and asks for another frame), else
    /// None, so the caller draws a placeholder.
    /// When `grayscale` is true, the thumbnail renders in black-and-white (matching Grayscale view).
    pub fn thumb(
        &mut self,
        ctx: &egui::Context,
        p: &Presentation,
        index: usize,
        width_px: u32,
        grayscale: bool,
        budget: &mut u32,
    ) -> Option<TextureHandle> {
        self.thumb_inner(ctx, p, None, index, width_px, grayscale, budget)
    }

    pub(crate) fn thumb_snapshot(
        &mut self,
        ctx: &egui::Context,
        p: &Arc<Presentation>,
        index: usize,
        width_px: u32,
        grayscale: bool,
        budget: &mut u32,
    ) -> Option<TextureHandle> {
        self.thumb_inner(ctx, p, Some(p), index, width_px, grayscale, budget)
    }

    #[allow(clippy::too_many_arguments)]
    fn thumb_inner(
        &mut self,
        ctx: &egui::Context,
        p: &Presentation,
        snapshot: Option<&Arc<Presentation>>,
        index: usize,
        width_px: u32,
        grayscale: bool,
        budget: &mut u32,
    ) -> Option<TextureHandle> {
        #[cfg(target_arch = "wasm32")]
        let _ = snapshot;
        let slide = p.slides.get(index)?.clone();
        let master = master_of(p, &slide);
        let h = (width_px as f64 * p.slide_size.height / p.slide_size.width.max(1.0)).round().max(1.0) as u32;
        let key = Key {
            slide: Arc::as_ptr(&slide) as usize,
            master: master.as_ref().map(|m| Arc::as_ptr(m) as usize).unwrap_or(0),
            size: (width_px, h),
            edit: false,
            extra: grayscale as u64,
            want: Region::slide(width_px, h),
            editing_text: None,
        };
        self.clock += 1;
        let clock = self.clock;
        if let Some(e) = self.thumbs.get_mut(&key.slide)
            && e.key == key
        {
            e.stamp = clock;
            return Some(e.tex.clone());
        }
        if *budget == 0 {
            // Keep showing the stale thumbnail while the new one waits; request a repaint to finish rendering.
            ctx.request_repaint();
            return self.thumbs.get(&key.slide).map(|e| e.tex.clone());
        }
        let limit = max_side(ctx);
        let size = fit_size((width_px, h), limit);
        #[cfg(not(target_arch = "wasm32"))]
        let background = if let (Some(snapshot), Some(revision), Some(work)) = (snapshot, self.revision, &mut self.work) {
            let request = RenderRequest {
                key: key.clone(), revision, index, visible: key.want, max_side: limit, generation: self.generation, snapshot: snapshot.clone(),
            };
            if work.thumb_ready.as_ref().is_some_and(|(ready, _)| *ready == request) {
                work.thumb_ready.take().map(|(_, image)| image)
            } else {
                if work.thumb.is_none() && work.canvas.is_none() {
                    let doc = snapshot.clone();
                    match crate::opening::start_job("lantern-deck-thumbnail", move || thumb_pixels(&doc, index, size, grayscale)) {
                        Ok(rx) => work.thumb = Some((request, rx)),
                        Err(e) => log::warn!("Couldn't start thumbnail render: {e}"),
                    }
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                return self.thumbs.get(&key.slide).map(|e| e.tex.clone());
            }
        } else {
            None
        };
        #[cfg(target_arch = "wasm32")]
        let background: Option<ColorImage> = None;
        *budget -= 1;
        let image = background.unwrap_or_else(|| thumb_pixels(p, index, size, grayscale));
        self.thumb_renders += 1;
        let tex = upload_editor(ctx, format!("thumb-{index}"), image);
        // Drop the old entry for this slide address; entries for slides that no longer exist age out.
        let region = key.want;
        self.thumbs.insert(key.slide, Entry { key, tex: tex.clone(), region, _slide: slide, _master: master, stamp: clock });
        if self.thumbs.len() > 600 {
            let mut v: Vec<(usize, u64)> = self.thumbs.iter().map(|(k, e)| (*k, e.stamp)).collect();
            v.sort_by_key(|x| x.1);
            for (k, _) in v.into_iter().take(200) {
                self.thumbs.remove(&k);
            }
        }
        Some(tex)
    }
}

fn thumb_pixels(p: &Presentation, index: usize, size: (u32, u32), grayscale: bool) -> ColorImage {
    let scale = size.0 as f64 / p.slide_size.width.max(1.0);
    let img = lantern_deck_render::render_slide(p, index, &RenderOpts { scale, size: Some(size), threads: 0, ..Default::default() });
    to_color_image(&img, grayscale)
}

#[cfg(test)]
mod tests {
    use super::device_pixel_rect;
    use egui::{Rect, pos2, vec2};

    fn on_grid(v: f32, ppp: f32) -> bool {
        let px = v * ppp;
        (px - px.round()).abs() < 1e-3
    }

    #[test]
    fn a_retina_slide_rect_lands_on_device_pixels() {
        let ppp = 2.0;
        let r = Rect::from_min_size(pos2(10.3, 20.25), vec2(100.2, 50.4));
        let s = device_pixel_rect(r, ppp);
        assert!(on_grid(s.min.x, ppp) && on_grid(s.min.y, ppp) && on_grid(s.max.x, ppp) && on_grid(s.max.y, ppp));
        assert!(s.width() > 0.0 && s.height() > 0.0);
        // One texture pixel per device pixel: the snapped size is an integer pixel count.
        let px = ((s.width() * ppp).round() as u32, (s.height() * ppp).round() as u32);
        assert!((s.width() / px.0 as f32 * ppp - 1.0).abs() < 1e-3);
        assert!((s.height() / px.1 as f32 * ppp - 1.0).abs() < 1e-3);
        let aligned = Rect::from_min_max(pos2(1.0, 2.5), pos2(80.0, 40.0));
        assert_eq!(device_pixel_rect(aligned, ppp), aligned);
    }

    #[test]
    fn to_color_image_turns_colors_to_grayscale_when_flag_is_set() {
        let img = lantern_deck_render::Image { width: 2, height: 1, pixels: vec![0, 0, 255, 255, 255, 0, 0, 255] };
        let color = super::to_color_image(&img, false);
        assert_eq!(color.pixels[0], egui::Color32::from_rgba_premultiplied(0, 0, 255, 255));
        assert_eq!(color.pixels[1], egui::Color32::from_rgba_premultiplied(255, 0, 0, 255));

        let gray = super::to_color_image(&img, true);
        assert_eq!(gray.pixels[0].r(), gray.pixels[0].g());
        assert_eq!(gray.pixels[0].g(), gray.pixels[0].b());
        assert_eq!(gray.pixels[1].r(), gray.pixels[1].g());
        assert_eq!(gray.pixels[1].g(), gray.pixels[1].b());
    }

    #[test]
    fn a_bad_scale_does_not_move_the_rect() {
        let r = Rect::from_min_size(pos2(3.0, 4.0), vec2(10.0, 12.0));
        assert_eq!(device_pixel_rect(r, 0.0), r);
        assert_eq!(device_pixel_rect(r, f32::NAN), r);
    }
}

/// `r` cut to at most `max` pixels a side, keeping as much of `visible` as fits.
pub(crate) fn fit_texture(mut r: Region, visible: Region, max: u32) -> Region {
    fn axis(start: &mut i32, len: &mut u32, vis: i32, max: u32) {
        if *len > max {
            let hi = *start as i64 + (*len - max) as i64;
            *start = (vis as i64).clamp(*start as i64, hi) as i32;
            *len = max;
        }
    }
    axis(&mut r.x, &mut r.w, visible.x, max);
    axis(&mut r.y, &mut r.h, visible.y, max);
    r
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    #[test]
    fn canvas_textures_stay_within_the_texture_limit() {
        let r = Region { x: -100, y: -50, w: 5000, h: 1000 };
        let f = fit_texture(r, Region { x: 300, y: 0, w: 800, h: 600 }, 2048);
        assert_eq!((f.x, f.y, f.w, f.h), (300, -50, 2048, 1000));
        // Visible past the far end: the cut is pinned there.
        let f = fit_texture(r, Region { x: 4800, y: 0, w: 800, h: 600 }, 2048);
        assert_eq!((f.x, f.w), (-100 + 5000 - 2048, 2048));
        assert_eq!(fit_texture(r, r, 8192), r);
    }

    #[test]
    fn render_sizes_and_pictures_shrink_to_the_limit_keeping_their_shape() {
        assert_eq!(fit_size((195, 10920), 2048), (36, 2048));
        assert_eq!(fit_size((3000, 1500), 2048), (2048, 1024));
        assert_eq!(fit_size((800, 600), 2048), (800, 600));
        assert_eq!(fit_size((0, 0), 0), (1, 1));
        // A 5000 × 3 picture: half red, half blue, averaged down to 1667 × 1.
        let img = ColorImage::new(
            [5000, 3],
            (0..3)
                .flat_map(|y| (0..5000).map(move |x| (x, y)))
                .map(|(x, _)| if x < 2500 { egui::Color32::RED } else { egui::Color32::BLUE })
                .collect(),
        );
        let small = shrink_to(img, 2048);
        assert_eq!(small.size, [1667, 1]);
        assert_eq!(small.pixels[0], egui::Color32::RED);
        assert_eq!(small.pixels[1666], egui::Color32::BLUE);
        let ok = ColorImage::filled([10, 10], egui::Color32::WHITE);
        assert_eq!(shrink_to(ok.clone(), 2048).size, ok.size);
    }
}

#[cfg(test)]
mod render_cache_tests {
    use super::*;
    use lantern_deck_engine::{Session, Target};

    #[test]
    #[allow(clippy::unwrap_used)]
    fn second_frame_renders_zero_layout_thumbnails() {
        let session = Session::with_new();
        let st = session.active().unwrap();
        let layouts = st.doc.masters[0].layouts.len();
        assert!(layouts > 0);
        let ctx = egui::Context::default();
        let mut textures = Textures::default();
        let paint = |textures: &mut Textures, document, size| {
            let before = textures.layout_thumb_renders;
            let mut ids = Vec::new();
            ctx.run_ui(egui::RawInput::default(), |ui| {
                ids.clear();
                for layout in std::iter::once(None).chain((0..layouts).map(Some)) {
                    ids.push(textures.layout_thumb(ui.ctx(), &st.doc, document, 0, layout, size).id());
                }
            }).textures_delta.clear();
            (ids, textures.layout_thumb_renders - before)
        };

        let document = (st.uid, st.revision);
        let size = (192, 108);
        let (ids, rendered) = paint(&mut textures, document, size);
        assert_eq!(rendered, layouts as u64 + 1);
        assert_eq!(paint(&mut textures, document, size), (ids, 0));
        assert_eq!(paint(&mut textures, document, (256, 144)).1, rendered);
        assert_eq!(paint(&mut textures, (st.uid, st.revision + 1), size).1, rendered);
        assert_eq!(paint(&mut textures, (st.uid ^ 1, st.revision), size).1, rendered);
        textures.invalidate();
        assert_eq!(paint(&mut textures, document, size).1, rendered);
    }

    #[test]
    fn master_cache_reuses_the_texture_and_invalidates_on_paint_inputs() {
        let session = Session::with_new();
        let doc = session.active().unwrap().doc.clone();
        let edited = Arc::new((*doc).clone());
        let ctx = egui::Context::default();
        let mut textures = Textures::default();
        let target = Target::Master { master: 0 };
        let size = (320, 180);
        let visible = Region::slide(size.0, size.1);
        let mut paint = |doc: &Arc<Presentation>, visible, editing| {
            let mut texture = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                texture = textures.master_snapshot(ui.ctx(), doc, target, size, visible, editing).map(|(tex, _)| tex.id());
            });
            let id = texture.unwrap();
            let uploaded = output.textures_delta.set.iter().any(|(uploaded, _)| *uploaded == id);
            // No renderer applies these in the test: drop them on purpose.
            output.textures_delta.clear();
            (id, uploaded)
        };

        let (id, uploaded) = paint(&doc, visible, None);
        assert!(uploaded);
        assert_eq!(paint(&doc, visible, None), (id, false));
        assert_eq!(paint(&doc, Region { x: 1, ..visible }, None), (id, true));
        assert_eq!(paint(&doc, visible, Some(ShapeId(1))), (id, true));
        assert_eq!(paint(&edited, visible, Some(ShapeId(1))), (id, true));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn canvas_completion_is_dropped_after_document_revision_changes() {
        let session = Session::with_new();
        let st = session.active().unwrap();
        let doc = &st.doc;
        let slide = &doc.slides[0];
        let revision = (st.uid, st.revision);
        let visible = Region::slide(320, 180);
        let mut textures = Textures::default();
        textures.enable_background();
        let (tx, rx) = std::sync::mpsc::channel();
        let key = canvas_key(slide, &master_of(doc, slide), (320, 180), true, 0, visible, None);
        let request = RenderRequest { key, revision, index: 0, visible, max_side: 1024, generation: 0, snapshot: doc.clone() };
        textures.work.as_mut().unwrap().canvas = Some((request, rx));
        tx.send(CanvasPixels {
            image: ColorImage::filled([1, 1], egui::Color32::WHITE),
            drawn: lantern_deck_render::slide_extent(doc, 0),
            want: visible,
            region: visible,
            renders: 1,
            ms: 0.0,
        }).ok().unwrap();

        textures.begin_frame(Some((st.uid, st.revision + 1)));
        let work = textures.work.as_ref().unwrap();
        assert!(work.canvas.is_none());
        assert!(work.canvas_ready.is_none());
    }
}

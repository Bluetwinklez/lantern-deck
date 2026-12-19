// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Prepare and paint artwork in slide stacking order.

use super::krilla;
use krilla::geom::{Size, Transform};
use krilla::image::Image;
use krilla::paint::{FillRule, LineCap, LineJoin, Stroke};
use krilla::surface::Surface;
use kurbo::{Affine, BezPath, Rect, Shape as _};
use lantern_deck_model::resolve::{self, Ctx, Owner};
use lantern_deck_model::style::{Compound, LineAlign};
use lantern_deck_model::{Fill, Geom, Presentation, Rgba, Shape, ShapeKind};
use lantern_deck_render::{self as render, FillMode, PlacedLink, PlacedText, RenderOpts};
use lantern_deck_text::datetime::DateTime;

use super::{Exporter, PdfOptions, Result, check_cancelled, fill_clear, opaque, raster_scale, solid, straight, tf, to_path};

pub(super) struct RenderedSlide<'a> {
    backdrop: Backdrop,
    layers: Vec<Layer<'a>>,
    pub(super) links: Vec<PlacedLink>,
    scale: f64,
    now: Option<DateTime>,
}

#[derive(Default)]
enum Backdrop {
    #[default]
    Blank,
    Solid(Rgba),
    Raster(render::Image),
}

struct Layer<'a> {
    art: Artwork<'a>,
    text: Vec<PlacedText>,
}

enum Artwork<'a> {
    Vector(Vector),
    Raster(Option<Raster>),
    Deferred { shape: &'a Shape, owner: Owner },
}

struct Vector {
    transform: Affine,
    paths: Vec<VectorPath>,
    stroke: Option<VectorStroke>,
}

struct VectorPath {
    path: BezPath,
    fill: Option<Rgba>,
    even_odd: bool,
    stroke: bool,
}

struct VectorStroke {
    color: Rgba,
    width: f32,
    cap: LineCap,
    join: LineJoin,
}

struct Raster {
    image: render::Image,
    // Placement relative to the full raster canvas, in fractions of its width and height.
    rect: Rect,
}

impl Default for RenderedSlide<'_> {
    fn default() -> Self {
        Self { backdrop: Backdrop::Blank, layers: Vec::new(), links: Vec::new(), scale: 1.0, now: None }
    }
}

pub(super) fn prepare<'a>(
    pres: &'a Presentation,
    opts: &PdfOptions,
    i: usize,
    b: Rect,
    now: Option<DateTime>,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<RenderedSlide<'a>> {
    check_cancelled(is_cancelled)?;
    let slide = &pres.slides[i];
    let Some(ctx) = Ctx::for_slide(pres, slide) else { return Ok(RenderedSlide::default()) };
    let size = (pres.slide_size.width.max(1.0), pres.slide_size.height.max(1.0));
    let scale = raster_scale(b.width(), size, opts.dpi);
    let ropts = RenderOpts { scale, now, ..Default::default() };
    let (fill, ph) = resolve::background(&ctx, Some(slide));
    let backdrop = match fill {
        Fill::Solid { color } => {
            let c = ctx.color(&color, ph);
            let over_white = |v| ((u32::from(v) * u32::from(c.a) + 255 * u32::from(255 - c.a) + 127) / 255) as u8;
            Backdrop::Solid(Rgba::rgb(over_white(c.r), over_white(c.g), over_white(c.b)))
        }
        Fill::None | Fill::Background | Fill::Group => Backdrop::Solid(Rgba::WHITE),
        _ => {
            let mut image = render::render_export_layer(pres, i, None, &ropts);
            opaque(&mut image.pixels);
            Backdrop::Raster(image)
        }
    };
    let mut out = RenderedSlide { backdrop, scale, now, ..Default::default() };
    // Stop queuing rasters after retaining about one canvas of crops. The last crop can go
    // over by at most one canvas. The writer renders later layers as it reaches them.
    let mut budget = ((size.0 * scale).ceil() * (size.1 * scale).ceil() * 4.0) as usize;
    let mut add_shapes = |owner: &Ctx, shapes: &'a [Shape], placeholders: bool| -> Result<()> {
        for shape in shapes.iter().filter(|s| !s.hidden && (placeholders || s.ph.is_none())) {
            check_cancelled(is_cancelled)?;
            let mut placed = render::place_export_shape(owner, i, shape, &ropts);
            out.links.append(&mut placed.links);
            let art = if let Some(vector) = vector_shape(owner, shape, &placed.texts, scale) {
                Artwork::Vector(vector)
            } else if budget != 0 {
                let raster = raster_layer(pres, i, (owner, shape), &ropts, &out.backdrop);
                budget = budget.saturating_sub(raster.as_ref().map_or(0, |r| r.image.pixels.len()));
                Artwork::Raster(raster)
            } else {
                Artwork::Deferred { shape, owner: owner.owner }
            };
            if !opts.text_layer && !matches!(art, Artwork::Vector(_)) {
                placed.texts.clear();
            }
            out.layers.push(Layer { art, text: placed.texts });
        }
        Ok(())
    };

    let (show_layout, show_master) = resolve::show_master_shapes(slide, ctx.layout);
    if show_master {
        add_shapes(&Ctx::for_master(pres, ctx.master), &ctx.master.shapes, false)?;
    }
    if show_layout && let Some(layout) = ctx.layout {
        add_shapes(&Ctx::for_layout(pres, ctx.master, layout), &layout.shapes, false)?;
    }
    add_shapes(&ctx, &slide.shapes, true)?;
    check_cancelled(is_cancelled)?;
    Ok(out)
}

fn vector_shape(ctx: &Ctx, shape: &Shape, texts: &[PlacedText], scale: f64) -> Option<Vector> {
    if !matches!(shape.kind, ShapeKind::Shape | ShapeKind::Connector { .. })
        || resolve::effects(ctx, shape).0.is_some_and(|e| !e.is_empty())
    {
        return None;
    }
    let x = resolve::xfrm(ctx, shape);
    let transform = x.affine();
    if !x.is_finite() || transform.as_coeffs().iter().any(|&v| !(v as f32).is_finite()) {
        return None;
    }
    let geo = render::shape_geometry(shape, x.w, x.h);
    if !render::drawable(&geo, Affine::scale(scale) * transform, x.w, x.h)
        || (!texts.is_empty() && render::text_warp(ctx, shape, geo.text_rect).is_some())
        || texts.iter().flat_map(|t| &t.layout.runs).any(|r| {
            r.gradient.is_some() || r.outline.is_some() || r.effects.is_some() || r.upright || r.face.is_color()
        })
    {
        return None;
    }
    let (fill, ph) = resolve::fill(ctx, shape);
    let color = match fill {
        None | Some(Fill::None) => None,
        Some(Fill::Solid { color }) => Some(ctx.color(&color, ph)),
        _ => return None,
    };
    let (line, ph) = resolve::line(ctx, shape);
    let stroke = match &line.fill {
        None | Some(Fill::None) => None,
        Some(Fill::Solid { color }) => {
            use lantern_deck_model::style::{LineCap as Cap, LineJoin as Join};
            if line.dash.is_some()
                || line.align == Some(LineAlign::Inside)
                || line.compound.is_some_and(|c| c != Compound::Single)
                || [&line.head, &line.tail].into_iter().flatten().any(|e| e.kind != "none")
            {
                return None;
            }
            let join = line.join.unwrap_or_else(|| match &shape.geom {
                Geom::Preset { name, .. } if render::mitred_by_default(name) => Join::Miter,
                _ => Join::Round,
            });
            let width = line.width.unwrap_or(0.75).max(0.5 / scale.max(1e-6)) as f32;
            if !width.is_finite() {
                return None;
            }
            Some(VectorStroke {
                color: ctx.color(color, ph),
                width,
                cap: match line.cap.unwrap_or_default() {
                    Cap::Flat => LineCap::Butt,
                    Cap::Round => LineCap::Round,
                    Cap::Square => LineCap::Square,
                },
                join: match join {
                    Join::Round => LineJoin::Round,
                    Join::Bevel => LineJoin::Bevel,
                    Join::Miter => LineJoin::Miter,
                },
            })
        }
        _ => return None,
    };
    let paths = geo
        .paths
        .into_iter()
        .map(|p| VectorPath {
            path: p.path,
            fill: color.filter(|_| p.fill != FillMode::None).map(|c| render::shade(c, p.fill)),
            even_odd: p.even_odd,
            stroke: p.stroke,
        })
        .collect();
    Some(Vector { transform, paths, stroke })
}

fn raster_layer(pres: &Presentation, i: usize, item: (&Ctx, &Shape), opts: &RenderOpts, back: &Backdrop) -> Option<Raster> {
    let mut image = render::render_export_layer(pres, i, Some(item), opts);
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (y, row) in image.pixels.chunks_exact(w * 4).enumerate() {
        let mut visible = row.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 0);
        if let Some((first, _)) = visible.next() {
            left = left.min(first);
            right = right.max(visible.next_back().map_or(first, |(x, _)| x) + 1);
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if bottom == 0 {
        return None;
    }
    // Leave one clear pixel for image interpolation. Coverage is measured after drawing, so
    // shadows, strokes and overflowing text are included without guessing at their extent.
    let (left, top, right, bottom) = (left.saturating_sub(1), top.saturating_sub(1), (right + 1).min(w), (bottom + 1).min(h));
    let (cw, ch) = (right - left, bottom - top);
    for (dst, y) in (top..bottom).enumerate() {
        let start = (y * w + left) * 4;
        let end = start + cw * 4;
        let row = &mut image.pixels[start..end];
        match back {
            Backdrop::Raster(bg) => {
                if let Some(bg) = bg.pixels.get(start..end) {
                    fill_clear(row, bg);
                }
            }
            Backdrop::Solid(c) => {
                for px in row.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] == 0) {
                    px[..3].copy_from_slice(&[c.r, c.g, c.b]);
                }
            }
            Backdrop::Blank => {}
        }
        image.pixels.copy_within(start..end, dst * cw * 4);
    }
    image.pixels.truncate(cw * ch * 4);
    image.pixels.shrink_to_fit();
    straight(&mut image.pixels);
    image.width = cw as u32;
    image.height = ch as u32;
    let rect = Rect::new(left as f64 / w as f64, top as f64 / h as f64, right as f64 / w as f64, bottom as f64 / h as f64);
    Some(Raster { image, rect })
}

impl Exporter<'_> {
    pub(super) fn artwork(
        &mut self,
        s: &mut Surface,
        index: usize,
        b: Rect,
        slide: RenderedSlide<'_>,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let w = self.pres.slide_size.width.max(1.0);
        let k = b.width() / w;
        let view = Affine::translate((b.x0, b.y0)) * Affine::scale(k);
        let Some(clip) = to_path(&b.to_path(0.1)) else { return Ok(()) };
        s.push_clip_path(&clip, &FillRule::NonZero);
        match &slide.backdrop {
            Backdrop::Solid(c) => {
                s.set_fill(Some(solid(*c, 1.0)));
                s.draw_path(&clip);
                s.set_fill(None);
            }
            Backdrop::Raster(image) if image.width > 0 && image.height > 0 => {
                draw_image(s, self.backdrops.image(image), b);
            }
            _ => {}
        }
        let paint = (|| {
            for layer in slide.layers {
                check_cancelled(is_cancelled)?;
                match layer.art {
                    Artwork::Vector(v) => {
                        v.draw(s, view);
                        for t in &layer.text {
                            self.vector_text(s, t, view)?;
                        }
                        continue;
                    }
                    Artwork::Raster(Some(r)) => r.draw(s, b),
                    Artwork::Raster(None) => {}
                    Artwork::Deferred { shape, owner } => {
                        let pres = self.pres;
                        let Some(ctx) = Ctx::for_slide(pres, &pres.slides[index]) else { continue };
                        let owner = match owner {
                            Owner::Slide => ctx,
                            Owner::Master => Ctx::for_master(pres, ctx.master),
                            Owner::Layout => {
                                let Some(layout) = ctx.layout else { continue };
                                Ctx::for_layout(pres, ctx.master, layout)
                            }
                        };
                        let opts = RenderOpts { scale: slide.scale, now: slide.now, ..Default::default() };
                        if let Some(r) = raster_layer(pres, index, (&owner, shape), &opts, &slide.backdrop) {
                            r.draw(s, b);
                        }
                    }
                }
                for t in &layer.text {
                    self.text_layer(s, t, view, false)?;
                }
            }
            Ok(())
        })();
        s.pop();
        paint
    }
}

impl Vector {
    fn draw(self, s: &mut Surface, view: Affine) {
        s.push_transform(&tf(view * self.transform));
        for p in &self.paths {
            if let Some(c) = p.fill
                && let Some(path) = to_path(&p.path)
            {
                let rule = if p.even_odd { FillRule::EvenOdd } else { FillRule::NonZero };
                s.set_fill(Some(krilla::paint::Fill { rule, ..solid(c, 1.0) }));
                s.draw_path(&path);
            }
        }
        s.set_fill(None);
        if let Some(stroke) = self.stroke {
            let fill = solid(stroke.color, 1.0);
            s.set_stroke(Some(Stroke {
                paint: fill.paint,
                opacity: fill.opacity,
                width: stroke.width,
                line_cap: stroke.cap,
                line_join: stroke.join,
                miter_limit: 8.0,
                ..Default::default()
            }));
            for p in self.paths.iter().filter(|p| p.stroke) {
                if let Some(path) = to_path(&p.path) {
                    s.draw_path(&path);
                }
            }
            s.set_stroke(None);
        }
        s.pop();
    }
}

impl Raster {
    fn draw(self, s: &mut Surface, slide: Rect) {
        let r = self.rect;
        let dest = Rect::new(
            slide.x0 + r.x0 * slide.width(),
            slide.y0 + r.y0 * slide.height(),
            slide.x0 + r.x1 * slide.width(),
            slide.y0 + r.y1 * slide.height(),
        );
        draw_image(s, Image::from_rgba8(self.image.pixels, self.image.width, self.image.height), dest);
    }
}

fn draw_image(s: &mut Surface, image: Image, dest: Rect) {
    if let Some(size) = Size::from_wh(dest.width() as f32, dest.height() as f32) {
        s.push_transform(&Transform::from_translate(dest.x0 as f32, dest.y0 as f32));
        s.draw_image(image, size);
        s.pop();
    }
}

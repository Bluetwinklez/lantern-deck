//! OpenDocument Presentation (`.odp`) 1.2/1.3 reader and writer.
//!
//! Pure Rust, wasm-safe, bounded decompression, and strict `xlink:href` path confinement.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod chart;
mod export;
mod import;
mod timing;
mod xml;

use std::io::{Cursor, Read};

use thiserror::Error;

pub use export::export;
pub use import::{import, import_cancellable};

use lantern_deck_model::PhType;

fn presentation_class(kind: PhType) -> &'static str {
    match kind {
        PhType::Title | PhType::CtrTitle => "title",
        PhType::SubTitle => "subtitle",
        PhType::Body => "outline",
        PhType::Obj | PhType::Diagram => "object",
        PhType::Chart => "chart",
        PhType::Table => "table",
        PhType::Picture | PhType::ClipArt => "graphic",
        PhType::Media => "object",
        PhType::Date => "date-time",
        PhType::Footer => "footer",
        PhType::SlideNum => "page-number",
        PhType::Header => "header",
        PhType::SlideImage => "page",
    }
}

/// Standard ODF Presentation MIME type.
pub const MIMETYPE: &str = "application/vnd.oasis.opendocument.presentation";

/// Features that may be simplified or omitted by an ODP save.
pub const SAVE_LOSSES: &[&str] = &[
    "Audio, video, ink, 3D models, connectors, equations and embedded objects",
    "Groups, custom geometry, rotations, image cropping, complex fills, effects and theme data",
    "Advanced text, table and chart formatting, and specialized chart types and data",
    "Comments, custom shows, slide actions and other presentation settings",
    "Animation sounds, advanced effect settings and animations targeting omitted shapes",
    "Sections and some animation and transition effects may look different or be unavailable in other apps",
];

pub(crate) const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_MEDIA_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_SLIDES: usize = 500;
pub(crate) const MAX_SHAPES: usize = 2_000;

/// Errors returned by ODP import or export.
#[derive(Debug, Error)]
pub enum OdpError {
    #[error("invalid ODP archive: {0}")]
    Invalid(String),
    #[error("zip error: {0}")]
    Zip(String),
    #[error("io error: {0}")]
    Io(String),
}

/// Returns `true` when `bytes` looks like an OpenDocument Presentation (`.odp`) archive.
pub fn sniff(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"PK\x03\x04") {
        return false;
    }
    let Ok(mut z) = zip::ZipArchive::new(Cursor::new(bytes)) else {
        return false;
    };
    if let Ok(f) = z.by_name("mimetype") {
        let mut s = String::new();
        if f.take(128).read_to_string(&mut s).is_ok() && s.trim() == MIMETYPE {
            return true;
        }
    }
    if let Ok(f) = z.by_name("content.xml") {
        let mut buf = String::new();
        if f.take(4096).read_to_string(&mut buf).is_ok() && buf.contains("office:presentation") {
            return true;
        }
    }
    false
}

/// Confine an archive-internal `xlink:href` so it cannot escape the ODP package.
///
/// Rejects empty paths, absolute paths, Windows drive letters, URL schemes (`http:`, `file:`, …),
/// backslashes, NUL bytes, and any `..` parent-directory traversal segment.
pub fn confine_href(href: &str) -> Option<String> {
    let trimmed = href.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return None;
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    if parts.is_empty() { None } else { Some(parts.join("/")) }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lantern_deck_color::Rgba;
    use lantern_deck_geom::Xfrm;
    use lantern_deck_model::anim::Transition;
    use lantern_deck_model::style::PictureFill;
    use lantern_deck_model::table::{Cell, Row, Table};
    use lantern_deck_model::text::{Action, Align, Bullet, Hyperlink, ParaProps, Paragraph, Run, RunKind, RunProps, TextBody};
    use lantern_deck_model::{Background, ColorRef, Fill, LayoutType, Line, PhType, Presentation, SchemeSlot, Shape, ShapeId, ShapeKind, defaults};

    use super::{MIMETYPE, confine_href, export, import, sniff};

    #[test]
    fn confines_xlink_href_against_traversal_and_schemes() {
        assert_eq!(confine_href("Pictures/logo.png").as_deref(), Some("Pictures/logo.png"));
        assert_eq!(confine_href("./Pictures/a.jpg").as_deref(), Some("Pictures/a.jpg"));
        assert_eq!(confine_href("../secret.png"), None);
        assert_eq!(confine_href("Pictures/../../etc/passwd"), None);
        assert_eq!(confine_href("/etc/passwd"), None);
        assert_eq!(confine_href("file:///etc/passwd"), None);
        assert_eq!(confine_href("https://example.com/a.png"), None);
        assert_eq!(confine_href(r"Pictures\evil.png"), None);
        assert_eq!(confine_href("C:evil.png"), None);
    }

    #[test]
    fn round_trips_odp_titles_layouts_and_fills() -> Result<(), super::OdpError> {
        let mut p = Presentation::default();
        let (second_master, next) = defaults::build_master(p.slide_size, Default::default(), p.next_id + 1);
        p.next_id = next;
        p.masters.push(Arc::new(second_master));
        p.slides.clear();
        let solid = ColorRef::rgb(Rgba { r: 18, g: 52, b: 86, a: 128 });
        let fill = Fill::solid(solid.clone());
        let stroke = Line::solid(solid, 2.75);
        let title_xfrm = Xfrm::new(30.0, 40.0, 500.0, 65.0);
        let mut expected = Vec::new();
        for (index, kind, title) in [(0, LayoutType::Title, "Opening & overview"), (1, LayoutType::TwoContent, "Results")] {
            let marker_id = ShapeId(p.alloc_id().ok_or_else(|| super::OdpError::Invalid("test shape ID".into()))?);
            let master = Arc::make_mut(&mut p.masters[index]);
            master.name = format!("Master & {}", index + 1);
            master.background = Some(Background::Fill { fill: fill.clone() });
            master.shapes.push(Shape {
                id: marker_id,
                name: "Master marker".into(),
                xfrm: Some(Xfrm::new(10.0, 10.0, 20.0, 20.0)),
                fill: Some(Fill::solid(ColorRef::scheme(SchemeSlot::Accent1))),
                line: Some(Line::none()),
                ..Default::default()
            });
            let marker_fill = Fill::solid(ColorRef::rgb(master.scheme().get(SchemeSlot::Accent1)));
            let layout = master.layouts.iter_mut().find(|l| l.kind == kind)
                .ok_or_else(|| super::OdpError::Invalid("test layout missing".into()))?;
            layout.name = format!("Layout & {}", index + 1);
            let title_slot = layout.shapes.iter_mut().find(|s| s.ph_type().is_some_and(PhType::is_title))
                .ok_or_else(|| super::OdpError::Invalid("test layout title missing".into()))?;
            title_slot.xfrm = Some(title_xfrm);
            title_slot.fill = Some(fill.clone());
            let layout_id = layout.id;
            expected.push((master.name.clone(), layout.name.clone(), marker_fill, kind, title, title_slot.ph.clone()));
            let mut slide = defaults::new_slide(&mut p, layout_id)
                .ok_or_else(|| super::OdpError::Invalid("test slide missing".into()))?;
            let title_box = slide.shapes.iter_mut().find(|s| s.ph_type().is_some_and(PhType::is_title))
                .ok_or_else(|| super::OdpError::Invalid("test slide title missing".into()))?;
            title_box.text = Some(TextBody::from_text(title));
            title_box.line = Some(stroke.clone());
            slide.show_master_shapes = index == 0;
            p.slides.push(Arc::new(slide));
        }
        let back = import(&export(&p)?)?;
        assert_eq!(back.masters.len(), 2);
        for (original, restored) in p.masters.iter().zip(&back.masters) {
            assert_eq!(original.layouts.len(), restored.layouts.len());
        }
        assert_eq!(back.slides.len(), expected.len());
        for (slide, (master_name, layout_name, marker_fill, kind, title, ph)) in back.slides.iter().zip(expected) {
            let (master, layout) = back.layout(slide.layout)
                .ok_or_else(|| super::OdpError::Invalid("round-tripped layout missing".into()))?;
            assert_eq!(master.name, master_name);
            assert_eq!(master.background, Some(Background::Fill { fill: fill.clone() }));
            assert_eq!(layout.name, layout_name);
            assert_eq!(layout.kind, kind);
            let title_slot = layout.shapes.iter().find(|s| s.ph_type().is_some_and(PhType::is_title))
                .ok_or_else(|| super::OdpError::Invalid("round-tripped layout title missing".into()))?;
            assert_eq!(title_slot.xfrm, Some(title_xfrm));
            assert_eq!(title_slot.fill.as_ref(), Some(&fill));
            let marker = master.shapes.iter().find(|s| s.name == "Master marker")
                .ok_or_else(|| super::OdpError::Invalid("round-tripped master marker missing".into()))?;
            assert_eq!(marker.fill, Some(marker_fill));
            assert_eq!(marker.line, Some(Line::none()));
            assert_eq!(slide.title(), title);
            assert_eq!(slide.show_master_shapes, kind == LayoutType::Title);
            let title_box = slide.shapes.iter().find(|s| s.ph_type().is_some_and(PhType::is_title))
                .ok_or_else(|| super::OdpError::Invalid("round-tripped slide title missing".into()))?;
            assert_eq!(title_box.ph, ph);
            assert_eq!(title_box.xfrm, Some(title_xfrm));
            assert_eq!(title_box.fill.as_ref(), Some(&fill));
            assert_eq!(title_box.line.as_ref(), Some(&stroke));
        }
        Ok(())
    }

    #[test]
    fn round_trips_odp_slides_text_tables_images_links_notes_and_transitions() {
        let mut p = Presentation::default();
        p.props.title = "Quarterly Review".into();
        let media_id = p.add_media("dot.png".into(), "image/png".into(), vec![0x89, b'P', b'N', b'G']);
        assert!(media_id.is_some());
        let Some(media_id) = media_id else {
            return;
        };

        let mut text_shape = Shape {
            id: ShapeId(p.alloc_id().unwrap_or(10)),
            xfrm: Some(Xfrm::new(40.0, 40.0, 400.0, 120.0)),
            text_box: true,
            text: Some(TextBody {
                paragraphs: vec![
                    Paragraph {
                        props: ParaProps { align: Some(Align::Center), ..Default::default() },
                        runs: vec![Run {
                            text: "Hello ODP".into(),
                            props: RunProps {
                                bold: Some(true),
                                italic: Some(true),
                                size: Some(24.0),
                                fill: Some(Fill::solid(ColorRef::rgb(Rgba { r: 0x11, g: 0x22, b: 0x33, a: 255 }))),
                                link: Some(Hyperlink {
                                    action: Action::Url { url: "https://example.org".into() },
                                    tooltip: String::new(),
                                    highlight_click: false,
                                    sound: None,
                                    stop_sound: false,
                                    zoom_return: None,
                                }),
                                ..Default::default()
                            },
                            kind: RunKind::Text,
                        }],
                        ..Default::default()
                    },
                    Paragraph {
                        props: ParaProps { bullet: Some(Bullet::Char { char: "•".into() }), ..Default::default() },
                        runs: vec![Run::new("Bullet item")],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        text_shape.name = "TitleBox".into();

        let table_shape = Shape {
            id: ShapeId(p.alloc_id().unwrap_or(11)),
            xfrm: Some(Xfrm::new(40.0, 180.0, 300.0, 100.0)),
            kind: ShapeKind::Table(Table {
                cols: vec![150.0, 150.0],
                rows: vec![Row { height: 50.0, cells: vec![Cell::new("A1"), Cell::new("B1")] }],
                ..Default::default()
            }),
            ..Default::default()
        };

        let pic_shape = Shape {
            id: ShapeId(p.alloc_id().unwrap_or(12)),
            xfrm: Some(Xfrm::new(360.0, 180.0, 120.0, 90.0)),
            kind: ShapeKind::Picture { fill: PictureFill { media: media_id, ..Default::default() } },
            ..Default::default()
        };

        if let Some(sl) = p.slides.first_mut() {
            let s = Arc::make_mut(sl);
            s.name = "Intro".into();
            s.transition = Some(Transition { kind: "fade".into(), duration_ms: 800, ..Default::default() });
            s.notes = TextBody::from_text("Speaker note text");
            s.has_notes_slide = true;
            s.shapes = vec![text_shape, table_shape, pic_shape];
        }

        let bytes = export(&p);
        assert!(bytes.is_ok());
        let Ok(bytes) = bytes else {
            return;
        };
        assert!(sniff(&bytes));

        // Verify mimetype is stored uncompressed at index 0.
        let z = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).ok();
        assert!(z.is_some());
        if let Some(mut z) = z
            && let Ok(first) = z.by_index(0)
        {
            assert_eq!(first.name(), "mimetype");
            assert_eq!(first.compression(), zip::CompressionMethod::Stored);
            assert_eq!(first.size() as usize, MIMETYPE.len());
        }

        let back = import(&bytes);
        assert!(back.is_ok());
        let Ok(back) = back else {
            return;
        };
        assert_eq!(back.props.title, "Quarterly Review");
        assert_eq!(back.slides.len(), 1);
        let sl = &back.slides[0];
        assert_eq!(sl.name, "Intro");
        assert_eq!(sl.transition.as_ref().map(|t| t.kind.as_str()), Some("fade"));
        let notes_text: String = sl.notes.paragraphs.iter().flat_map(|pa| pa.runs.iter()).map(|r| r.text.as_str()).collect();
        assert!(notes_text.contains("Speaker note text"));
        assert_eq!(sl.shapes.len(), 3);
        assert!(matches!(sl.shapes[1].kind, ShapeKind::Table(_)));
        assert!(matches!(sl.shapes[2].kind, ShapeKind::Picture { .. }));
        assert_eq!(back.media.len(), 1);
    }

    #[test]
    fn round_trips_odp_chart_five_animations_and_three_sections() -> Result<(), Box<dyn std::error::Error>> {
        use lantern_deck_model::anim::TextBuild;
        use lantern_deck_model::chart::{Chart, ChartType, Series};
        use lantern_deck_model::{AnimClass, AnimStart, Animation, Section};

        let mut p = Presentation::default();
        let layout = defaults::layout_of_kind(&p, LayoutType::Blank).ok_or("blank layout")?;
        p.slides.clear();
        let transitions = ["morph", "cover", "uncover", "cut"];
        for (kind, option) in transitions.into_iter().zip(["words", "r", "u", ""]) {
            let mut slide = defaults::new_slide(&mut p, layout).ok_or("slide id")?;
            slide.transition = Some(Transition {
                kind: kind.into(),
                option: option.into(),
                duration_ms: if kind == "cut" { 0 } else { 1475 },
                advance_on_click: false,
                advance_after_ms: Some(2401),
                ..Default::default()
            });
            p.slides.push(Arc::new(slide));
        }
        let chart_id = ShapeId(p.alloc_id().ok_or("chart id")?);
        let trigger = ShapeId(p.alloc_id().ok_or("trigger id")?);
        let chart = Chart {
            kind: ChartType::Bar,
            title: Some("Revenue & expenses".into()),
            categories: vec!["North".into(), "<South>".into(), "".into()],
            series: vec![
                Series { name: "Actual".into(), values: vec![Some(2.5), None, Some(-8.0)], ..Default::default() },
                Series { name: "Plan".into(), values: vec![Some(4.0)], ..Default::default() },
            ],
            ..Default::default()
        };
        let slide = Arc::make_mut(&mut p.slides[0]);
        slide.shapes = vec![
            Shape { id: chart_id, name: "Chart".into(), kind: ShapeKind::Chart(Box::new(chart.clone())), ..Default::default() },
            Shape { id: trigger, name: "Start".into(), ..Default::default() },
        ];
        slide.animations = vec![
            Animation { shape: chart_id, effect: "appear".into(), duration_ms: 0, ..Default::default() },
            Animation { shape: chart_id, class: AnimClass::Emphasis, effect: "spin".into(), amount: Some(90.0),
                start: AnimStart::WithPrevious, delay_ms: 321, repeat: 2, auto_reverse: true, ..Default::default() },
            Animation { shape: chart_id, class: AnimClass::Path, effect: "lines".into(), path: Some("M 0 0 L 0.25 0 E".into()),
                trigger: Some(trigger), delay_ms: 80, rewind: true, ..Default::default() },
            Animation { shape: trigger, text_build: TextBuild::ByParagraph, paragraph: Some(0),
                start: AnimStart::AfterPrevious, ..Default::default() },
            Animation { shape: chart_id, class: AnimClass::Exit, effect: "fadeOut".into(), ..Default::default() },
        ];
        p.sections = vec![
            Section { name: "Opening & context".into(), slides: vec![p.slides[0].id, p.slides[1].id] },
            Section { name: "Results".into(), slides: vec![p.slides[2].id, p.slides[3].id] },
            Section { name: "Appendix".into(), slides: vec![] },
        ];

        let bytes = export(&p)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes))?;
        assert!(zip.by_name("Object1/content.xml").is_ok());
        let back = import(&bytes)?;
        assert_eq!(back.slides.len(), 4);
        let slide = &back.slides[0];
        assert_eq!(slide.shapes.len(), 2);
        assert!(matches!(&slide.shapes[0].kind, ShapeKind::Chart(actual) if **actual == chart));
        let mut expected = p.slides[0].animations.clone();
        for a in &mut expected {
            a.shape = if a.shape == trigger { slide.shapes[1].id } else { slide.shapes[0].id };
            a.trigger = a.trigger.map(|_| slide.shapes[1].id);
        }
        assert_eq!(slide.animations, expected);
        let mut sections = p.sections.clone();
        sections[0].slides = vec![back.slides[0].id, back.slides[1].id];
        sections[1].slides = vec![back.slides[2].id, back.slides[3].id];
        assert_eq!(back.sections, sections);
        for (written, reopened) in p.slides.iter().zip(&back.slides) {
            assert_eq!(reopened.transition, written.transition);
        }
        Ok(())
    }
}

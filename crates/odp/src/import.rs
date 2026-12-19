//! OpenDocument Presentation (`.odp`) 1.2/1.3 importer.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use lantern_deck_color::Rgba;
use lantern_deck_geom::{Size, Xfrm};
use lantern_deck_model::anim::Transition;
use lantern_deck_model::style::PictureFill;
use lantern_deck_model::table::{Cell, Row, Table};
use lantern_deck_model::text::{Action, Align, Bullet, Hyperlink, ParaProps, Paragraph, Run, RunKind, RunProps, TextBody};
use lantern_deck_model::{Background, ColorRef, Fill, Geom, Layout, LayoutId, LayoutType, Line, Master, MasterId, MediaId, PhType, Placeholder, Presentation, Section, Shape, ShapeId, ShapeKind, Slide, SlideId, defaults};

use crate::xml::{XmlElem, XmlNode, parse_xml};
use crate::{MAX_MEDIA_BYTES, MAX_SHAPES, MAX_SLIDES, MAX_TOTAL_BYTES, MAX_XML_BYTES, OdpError, chart, confine_href, timing};

#[derive(Clone, Default)]
struct StyleMap {
    text: HashMap<String, RunProps>,
    para: HashMap<String, ParaProps>,
    graphic_fill: HashMap<String, Fill>,
    graphic_line: HashMap<String, Line>,
    page: HashMap<String, PageStyle>,
}

#[derive(Clone)]
struct PageStyle {
    background: Option<Background>,
    transition: Option<Transition>,
    show_master_shapes: bool,
}

/// Import an `.odp` archive into a [`Presentation`].
pub fn import(bytes: &[u8]) -> Result<Presentation, OdpError> {
    import_cancellable(bytes, &|| false)
}

pub fn import_cancellable(bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<Presentation, OdpError> {
    let check = || {
        if cancelled() { Err(OdpError::Io(std::io::Error::from(std::io::ErrorKind::Interrupted).to_string())) } else { Ok(()) }
    };
    check()?;
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| OdpError::Zip(e.to_string()))?;
    let mut budget = MAX_TOTAL_BYTES;
    let content_bytes = read_zip_limited(&mut z, "content.xml", MAX_XML_BYTES, &mut budget)?;
    check()?;
    let content = parse_xml(&content_bytes)?;
    let styles_xml = read_zip_limited(&mut z, "styles.xml", MAX_XML_BYTES, &mut budget).ok().and_then(|b| parse_xml(&b).ok());

    let slide_size = styles_xml.as_ref().and_then(extract_page_size).unwrap_or(defaults::WIDE);
    let mut styles = StyleMap::default();
    if let Some(sx) = &styles_xml {
        collect_styles(sx, &mut styles);
    }
    collect_styles(&content, &mut styles);

    let mut pres = defaults::blank_presentation(slide_size, Default::default(), false);
    if let Some(meta_bytes) = read_zip_limited(&mut z, "meta.xml", MAX_XML_BYTES, &mut budget).ok()
        && let Ok(meta) = parse_xml(&meta_bytes)
    {
        apply_meta(&meta, &mut pres);
    }
    let mut media_cache: HashMap<String, MediaId> = HashMap::new();
    let masters = styles_xml.as_ref().map_or_else(HashMap::new, |root| {
        import_masters(root, &styles, &mut z, &mut budget, &mut media_cache, &mut pres)
    });
    let ordered_defs: Vec<(&str, &XmlElem)> = styles_xml.iter().chain(std::iter::once(&content))
        .flat_map(|root| root.elems())
        .filter(|block| matches!(block.name.as_str(), "office:styles" | "office:automatic-styles"))
        .flat_map(XmlElem::elems)
        .filter(|el| el.name == "style:presentation-page-layout")
        .filter_map(|el| Some((el.attr("style:name")?, el)))
        .collect();
    let layout_defs: HashMap<_, _> = ordered_defs.iter().copied().collect();
    let mut layouts = HashMap::new();
    // The ownership hint also preserves layouts that aren't used by any slide.
    for (name, def) in ordered_defs {
        check()?;
        if let Some(&master) = def.attr("lantern:master-page-name").and_then(|n| masters.get(n)) {
            layouts.entry((master, name)).or_insert_with(|| import_layout(&mut pres, master, def, &styles));
        }
    }
    let mut slides = Vec::new();
    if let Some(body) = content.child("office:body").and_then(|b| b.child("office:presentation")) {
        let mut slide_ids = HashMap::new();
        for page in body.elems().filter(|e| e.name == "draw:page").take(MAX_SLIDES) {
            check()?;
            let master = page.attr("draw:master-page-name").and_then(|name| masters.get(name)).copied().unwrap_or(0);
            let layout = page.attr("presentation:presentation-page-layout-name")
                .and_then(|name| layout_defs.get(name).map(|def| (name, *def)))
                .map(|(name, def)| *layouts.entry((master, name)).or_insert_with(|| import_layout(&mut pres, master, def, &styles)))
                .unwrap_or_else(|| blank_layout(&mut pres, master));
            let slide = parse_page(page, layout, &styles, &mut z, &mut budget, &mut media_cache, &mut pres);
            if let Some(id) = page.attr("xml:id") {
                slide_ids.insert(id, slide.id);
            }
            slides.push(Arc::new(slide));
        }
        if let Some(sections) = body.child("lantern:sections") {
            pres.sections = sections.elems().filter(|e| e.name == "lantern:section").map(|section| Section {
                name: section.attr("lantern:name").unwrap_or_default().into(),
                slides: section.elems().filter(|e| e.name == "lantern:slide")
                    .filter_map(|e| slide_ids.get(e.attr("lantern:ref")?).copied()).collect(),
            }).collect();
        }
    }
    if slides.is_empty() {
        let blank_layout = blank_layout(&mut pres, 0);
        if let Some(s) = defaults::new_slide(&mut pres, blank_layout) {
            slides.push(Arc::new(s));
        }
    }
    pres.slides = slides;
    pres.fix_next_id();
    check()?;
    Ok(pres)
}

fn import_masters(
    root: &XmlElem,
    styles: &StyleMap,
    z: &mut zip::ZipArchive<Cursor<&[u8]>>,
    budget: &mut u64,
    media_cache: &mut HashMap<String, MediaId>,
    pres: &mut Presentation,
) -> HashMap<String, usize> {
    let mut names = HashMap::new();
    let mut masters = Vec::new();
    let Some(block) = root.child("office:master-styles") else { return names };
    for el in block.elems().filter(|el| el.name == "style:master-page").take(MAX_SLIDES) {
        let Some(name) = el.attr("style:name") else { continue };
        let Some(id) = pres.alloc_id() else { break };
        let shapes = el.elems()
            .filter_map(|shape| parse_shape_elem(shape, styles, z, budget, media_cache, pres))
            .take(MAX_SHAPES)
            .collect();
        let name_text = el.attr("style:display-name").unwrap_or(name).to_string();
        let (title_style, body_style, other_style) = defaults::master_styles();
        let background = el.attr("draw:style-name").and_then(|n| styles.page.get(n)).and_then(|s| s.background.clone());
        names.insert(name.to_string(), masters.len());
        masters.push(Arc::new(Master { id: MasterId(id), name: name_text, shapes, background, title_style, body_style, other_style, ..Default::default() }));
    }
    if !masters.is_empty() {
        pres.masters = masters;
    }
    names
}

fn import_layout(pres: &mut Presentation, master: usize, def: &XmlElem, styles: &StyleMap) -> LayoutId {
    let Some(id) = pres.alloc_id().map(LayoutId) else { return blank_layout(pres, master) };
    let name = def.attr("style:display-name").or_else(|| def.attr("style:name")).unwrap_or("").to_string();
    let shapes: Vec<Shape> = def.elems().filter(|el| el.name == "presentation:placeholder").take(MAX_SHAPES)
        .filter_map(|el| {
            let ph = parse_placeholder(el, "presentation:object")?;
            let style = el.attr("lantern:graphic-style-name");
            Some(Shape {
                id: ShapeId(pres.alloc_id()?),
                name: el.attr("lantern:display-name").unwrap_or_default().to_string(),
                ph: Some(ph),
                xfrm: Some(parse_xfrm(el)),
                fill: style.and_then(|n| styles.graphic_fill.get(n)).cloned(),
                line: style.and_then(|n| styles.graphic_line.get(n)).cloned(),
                text: Some(TextBody::default()),
                ..Default::default()
            })
        })
        .collect();
    let kind = def.attr("lantern:layout-kind").map(LayoutType::from_xml).unwrap_or_else(|| {
        let classes: Vec<PhType> = shapes.iter().filter_map(Shape::ph_type).filter(|ph| !ph.is_footer_kind()).collect();
        match classes.as_slice() {
            [] => LayoutType::Blank,
            [PhType::Title] => LayoutType::TitleOnly,
            [PhType::Title, PhType::SubTitle] => LayoutType::Title,
            [PhType::Title, PhType::Body | PhType::Obj] => LayoutType::TitleAndContent,
            [PhType::Title, PhType::Body | PhType::Obj, PhType::Body | PhType::Obj] => LayoutType::TwoContent,
            _ => LayoutType::Custom,
        }
    });
    Arc::make_mut(&mut pres.masters[master]).layouts.push(Layout { id, name, kind, shapes, show_master_shapes: true, ..Default::default() });
    id
}

fn blank_layout(pres: &mut Presentation, master: usize) -> LayoutId {
    if let Some(layout) = pres.masters[master].layouts.iter().find(|layout| layout.kind == LayoutType::Blank) {
        return layout.id;
    }
    let Some(id) = pres.alloc_id().map(LayoutId) else { return LayoutId::default() };
    Arc::make_mut(&mut pres.masters[master]).layouts.push(Layout {
        id, name: "Blank".into(), kind: LayoutType::Blank, show_master_shapes: true, ..Default::default()
    });
    id
}

fn read_zip_limited(
    z: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
    max_entry: u64,
    budget: &mut u64,
) -> Result<Vec<u8>, OdpError> {
    let f = z.by_name(name).map_err(|e| OdpError::Invalid(format!("{name}: {e}")))?;
    let limit = max_entry.min(*budget);
    if f.size() > limit {
        return Err(OdpError::Invalid(format!("{name} exceeds size limit")));
    }
    let mut out = Vec::new();
    f.take(limit.saturating_add(1)).read_to_end(&mut out).map_err(|e| OdpError::Invalid(format!("{name}: {e}")))?;
    if out.len() as u64 > limit {
        return Err(OdpError::Invalid(format!("{name} exceeds size limit")));
    }
    *budget = budget.saturating_sub(out.len() as u64);
    Ok(out)
}

fn extract_page_size(styles: &XmlElem) -> Option<Size> {
    let auto = styles.child("office:automatic-styles")?;
    for pl in auto.elems().filter(|e| e.name == "style:page-layout") {
        if let Some(props) = pl.child("style:page-layout-properties") {
            let w = props.attr("fo:page-width").and_then(parse_len_pt)?;
            let h = props.attr("fo:page-height").and_then(parse_len_pt)?;
            if w > 10.0 && h > 10.0 {
                return Some(Size::new(w.clamp(72.0, 4032.0), h.clamp(72.0, 4032.0)));
            }
        }
    }
    None
}

fn apply_meta(root: &XmlElem, pres: &mut Presentation) {
    let Some(meta) = root.child("office:meta") else { return };
    if let Some(t) = meta.child("dc:title") {
        pres.props.title = t.text_deep();
    }
    if let Some(c) = meta.child("dc:creator") {
        pres.props.author = c.text_deep();
    }
    if let Some(s) = meta.child("dc:subject") {
        pres.props.subject = s.text_deep();
    }
}

fn collect_styles(root: &XmlElem, out: &mut StyleMap) {
    for container in ["office:styles", "office:automatic-styles"] {
        let Some(block) = root.child(container) else { continue };
        for st in block.elems().filter(|e| e.name == "style:style") {
            let Some(name) = st.attr("style:name") else { continue };
            if let Some(tp) = st.child("style:text-properties") {
                out.text.insert(name.to_string(), parse_text_props(tp));
            }
            if let Some(pp) = st.child("style:paragraph-properties") {
                out.para.insert(name.to_string(), parse_para_props(pp));
            }
            if let Some(gp) = st.child("style:graphic-properties") {
                if let Some(fill) = parse_graphic_fill(gp) {
                    out.graphic_fill.insert(name.to_string(), fill);
                }
                if let Some(line) = parse_graphic_line(gp) {
                    out.graphic_line.insert(name.to_string(), line);
                }
            }
            if let Some(dp) = st.child("style:drawing-page-properties") {
                out.page.insert(name.to_string(), PageStyle {
                    background: parse_graphic_fill(dp).map(|fill| Background::Fill { fill }),
                    transition: timing::read_transition(dp),
                    show_master_shapes: dp.attr("presentation:background-objects-visible") != Some("false"),
                });
            }
        }
    }
}

fn parse_text_props(el: &XmlElem) -> RunProps {
    let mut rp = RunProps::default();
    if let Some(w) = el.attr("fo:font-weight") {
        rp.bold = Some(w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
    }
    if let Some(s) = el.attr("fo:font-style") {
        rp.italic = Some(s == "italic" || s == "oblique");
    }
    if let Some(sz) = el.attr("fo:font-size").and_then(parse_len_pt) {
        rp.size = Some(sz.clamp(4.0, 400.0));
    }
    if let Some(f) = el.attr("fo:font-family").or_else(|| el.attr("style:font-name")) {
        let clean = f.trim_matches('\'').trim_matches('"').trim();
        if !clean.is_empty() {
            rp.font = Some(clean.to_string());
        }
    }
    if let Some(rgb) = el.attr("fo:color").and_then(parse_hex_color) {
        rp.fill = Some(Fill::solid(ColorRef::rgb(rgb)));
    }
    rp
}

fn parse_para_props(el: &XmlElem) -> ParaProps {
    let mut pp = ParaProps::default();
    if let Some(a) = el.attr("fo:text-align") {
        pp.align = match a {
            "center" => Some(Align::Center),
            "end" | "right" => Some(Align::Right),
            "justify" => Some(Align::Justify),
            "start" | "left" => Some(Align::Left),
            _ => None,
        };
    }
    pp
}

fn parse_graphic_fill(el: &XmlElem) -> Option<Fill> {
    if el.attr("draw:fill") == Some("none") {
        return Some(Fill::None);
    }
    let mut rgb = el.attr("draw:fill-color").and_then(parse_hex_color)?;
    rgb.a = parse_opacity(el.attr("draw:opacity"));
    Some(Fill::solid(ColorRef::rgb(rgb)))
}

fn parse_graphic_line(el: &XmlElem) -> Option<Line> {
    if el.attr("draw:stroke") == Some("none") {
        return Some(Line::none());
    }
    let mut rgb = el.attr("svg:stroke-color").and_then(parse_hex_color)?;
    rgb.a = parse_opacity(el.attr("svg:stroke-opacity"));
    let width = el.attr("svg:stroke-width").and_then(parse_len_pt).unwrap_or(1.0).max(0.0);
    Some(Line::solid(ColorRef::rgb(rgb), width))
}

fn parse_opacity(value: Option<&str>) -> u8 {
    let opacity = value.and_then(|s| {
        let s = s.trim();
        if let Some(percent) = s.strip_suffix('%') {
            percent.trim().parse::<f64>().ok().map(|v| v / 100.0)
        } else {
            s.parse::<f64>().ok()
        }
    });
    (opacity.filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8
}

fn parse_placeholder(el: &XmlElem, class_attr: &str) -> Option<Placeholder> {
    let kind = match el.attr(class_attr)? {
        "title" => PhType::Title,
        "subtitle" => PhType::SubTitle,
        "outline" | "text" => PhType::Body,
        "object" => PhType::Obj,
        "chart" => PhType::Chart,
        "table" => PhType::Table,
        "graphic" => PhType::Picture,
        "date-time" => PhType::Date,
        "footer" => PhType::Footer,
        "page-number" => PhType::SlideNum,
        "header" => PhType::Header,
        "page" => PhType::SlideImage,
        _ => return None,
    };
    Some(Placeholder {
        kind: el.attr("lantern:placeholder-kind").map_or(kind, PhType::from_xml),
        idx: el.attr("lantern:placeholder-index").and_then(|n| n.parse().ok()).unwrap_or(0),
        vertical: el.attr("lantern:vertical") == Some("true"),
        ..Default::default()
    })
}

fn parse_page(
    page: &XmlElem,
    layout: LayoutId,
    styles: &StyleMap,
    z: &mut zip::ZipArchive<Cursor<&[u8]>>,
    budget: &mut u64,
    media_cache: &mut HashMap<String, MediaId>,
    pres: &mut Presentation,
) -> Slide {
    let id = SlideId(pres.alloc_id().unwrap_or(1));
    let name = page.attr("draw:name").unwrap_or("").to_string();
    let style = page.attr("draw:style-name").and_then(|n| styles.page.get(n));
    let mut shapes = Vec::new();
    let mut shape_ids = HashMap::new();
    let mut notes = TextBody::default();
    let mut has_notes_slide = false;

    for el in page.elems() {
        if el.name == "presentation:notes" {
            let mut paras = Vec::new();
            for frame in el.elems().filter(|c| c.name == "draw:frame") {
                if let Some(tb) = frame.child("draw:text-box") {
                    collect_paragraphs(tb, styles, 0, &mut paras);
                }
            }
            if !paras.is_empty() {
                notes.paragraphs = paras;
                has_notes_slide = true;
            }
            continue;
        }
        if shapes.len() >= MAX_SHAPES {
            break;
        }
        if let Some(sh) = parse_shape_elem(el, styles, z, budget, media_cache, pres) {
            if let Some(id) = el.attr("xml:id").or_else(|| el.attr("draw:id")) {
                shape_ids.insert(id, sh.id);
            }
            shapes.push(sh);
        }
    }

    Slide {
        id, layout, name, shapes, notes, has_notes_slide,
        hidden: page.attr("presentation:visibility") == Some("hidden"),
        animations: timing::read_animations(page, &shape_ids),
        background: style.and_then(|s| s.background.clone()),
        transition: style.and_then(|s| s.transition.clone()),
        show_master_shapes: style.is_none_or(|s| s.show_master_shapes),
        ..Default::default()
    }
}

fn parse_shape_elem(
    el: &XmlElem,
    styles: &StyleMap,
    z: &mut zip::ZipArchive<Cursor<&[u8]>>,
    budget: &mut u64,
    media_cache: &mut HashMap<String, MediaId>,
    pres: &mut Presentation,
) -> Option<Shape> {
    let xfrm = parse_xfrm(el);
    let style_name = el.attr("draw:style-name").or_else(|| el.attr("presentation:style-name"));
    let fill = style_name.and_then(|n| styles.graphic_fill.get(n)).cloned();
    let line = style_name.and_then(|n| styles.graphic_line.get(n)).cloned();
    let name = el.attr("draw:name").unwrap_or("").to_string();
    let ph = parse_placeholder(el, "presentation:class");

    match el.name.as_str() {
        "draw:frame" => {
            if let Some(object) = el.child("draw:object")
                && let Some(path) = object.attr("xlink:href").and_then(confine_href)
                && let Ok(bytes) = read_zip_limited(z, &format!("{path}/content.xml"), MAX_XML_BYTES, budget)
                && let Some(chart) = chart::read_chart(&bytes)
            {
                let id = ShapeId(pres.alloc_id()?);
                return Some(Shape { id, name, xfrm: Some(xfrm), ph, fill, line, kind: ShapeKind::Chart(Box::new(chart)), ..Default::default() });
            }
            if let Some(img) = el.child("draw:image") {
                let href = img.attr("xlink:href")?;
                let confined = confine_href(href)?;
                let media_id = load_media(&confined, z, budget, media_cache, pres)?;
                let id = ShapeId(pres.alloc_id()?);
                return Some(Shape {
                    id,
                    name,
                    xfrm: Some(xfrm),
                    ph,
                    fill,
                    line,
                    kind: ShapeKind::Picture { fill: PictureFill { media: media_id, ..Default::default() } },
                    ..Default::default()
                });
            }
            if let Some(tbl) = el.child("table:table") {
                let id = ShapeId(pres.alloc_id()?);
                let table = parse_table(tbl, xfrm.w, xfrm.h, styles);
                return Some(Shape { id, name, xfrm: Some(xfrm), ph, fill, line, kind: ShapeKind::Table(table), ..Default::default() });
            }
            if let Some(tb) = el.child("draw:text-box") {
                let id = ShapeId(pres.alloc_id()?);
                let mut paras = Vec::new();
                collect_paragraphs(tb, styles, 0, &mut paras);
                return Some(Shape {
                    id,
                    name,
                    xfrm: Some(xfrm),
                    ph,
                    kind: ShapeKind::Shape,
                    geom: Geom::Preset { name: "rect".into(), adj: vec![] },
                    fill,
                    line,
                    text: Some(TextBody { paragraphs: paras, ..Default::default() }),
                    text_box: true,
                    ..Default::default()
                });
            }
            None
        }
        "draw:custom-shape" | "draw:rect" | "draw:ellipse" | "draw:circle" | "draw:line" => {
            let id = ShapeId(pres.alloc_id()?);
            let preset = match el.name.as_str() {
                "draw:ellipse" | "draw:circle" => "ellipse",
                "draw:line" => "line",
                _ => "rect",
            };
            let mut paras = Vec::new();
            collect_paragraphs(el, styles, 0, &mut paras);
            let text = (!paras.is_empty()).then(|| TextBody { paragraphs: paras, ..Default::default() });
            Some(Shape {
                id,
                name,
                xfrm: Some(xfrm),
                ph,
                kind: ShapeKind::Shape,
                geom: Geom::Preset { name: preset.into(), adj: vec![] },
                fill,
                line,
                text,
                ..Default::default()
            })
        }
        _ => None,
    }
}

fn load_media(
    confined: &str,
    z: &mut zip::ZipArchive<Cursor<&[u8]>>,
    budget: &mut u64,
    cache: &mut HashMap<String, MediaId>,
    pres: &mut Presentation,
) -> Option<MediaId> {
    if let Some(&existing) = cache.get(confined) {
        return Some(existing);
    }
    let data = read_zip_limited(z, confined, MAX_MEDIA_BYTES, budget).ok()?;
    let file_name = confined.rsplit('/').next().unwrap_or("image.png").to_string();
    let ct = content_type_for(&file_name);
    let id = pres.add_media(&file_name, ct, data)?;
    cache.insert(confined.to_string(), id);
    Some(id)
}

fn content_type_for(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".jpg") || l.ends_with(".jpeg") {
        "image/jpeg"
    } else if l.ends_with(".gif") {
        "image/gif"
    } else if l.ends_with(".svg") {
        "image/svg+xml"
    } else if l.ends_with(".webp") {
        "image/webp"
    } else {
        "image/png"
    }
}

fn parse_table(el: &XmlElem, total_w: f64, total_h: f64, styles: &StyleMap) -> Table {
    let mut rows = Vec::new();
    let mut max_cols = 0usize;
    for row_el in el.elems().filter(|c| c.name == "table:table-row") {
        let mut cells = Vec::new();
        for c in row_el.elems() {
            if c.name == "table:table-cell" {
                let repeat = c.attr("table:number-columns-repeated").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(64);
                let grid_span = c.attr("table:number-columns-spanned").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).max(1);
                let row_span = c.attr("table:number-rows-spanned").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).max(1);
                let mut paras = Vec::new();
                collect_paragraphs(c, styles, 0, &mut paras);
                let cell = Cell { text: TextBody { paragraphs: paras, ..Default::default() }, grid_span, row_span, ..Default::default() };
                for _ in 0..repeat {
                    cells.push(cell.clone());
                }
            } else if c.name == "table:covered-table-cell" {
                cells.push(Cell { h_merge: true, grid_span: 1, row_span: 1, ..Default::default() });
            }
        }
        max_cols = max_cols.max(cells.len());
        rows.push(Row { height: 0.0, cells });
    }
    let cols_count = max_cols.max(1);
    let col_w = (total_w.max(72.0)) / cols_count as f64;
    let row_h = if rows.is_empty() { 36.0 } else { (total_h.max(36.0)) / rows.len() as f64 };
    for r in &mut rows {
        r.height = row_h;
        while r.cells.len() < cols_count {
            r.cells.push(Cell::new(""));
        }
    }
    Table { cols: vec![col_w; cols_count], rows, first_row: true, band_row: true, ..Default::default() }
}

fn collect_paragraphs(el: &XmlElem, styles: &StyleMap, list_level: u8, out: &mut Vec<Paragraph>) {
    for child in el.elems() {
        match child.name.as_str() {
            "text:p" | "text:h" => {
                let mut props = child.attr("text:style-name").and_then(|n| styles.para.get(n)).cloned().unwrap_or_default();
                let def_props = child.attr("text:style-name").and_then(|n| styles.text.get(n)).cloned().unwrap_or_default();
                if list_level > 0 {
                    props.bullet = Some(Bullet::Char { char: "•".into() });
                }
                let mut runs = Vec::new();
                collect_runs(child, styles, &def_props, None, &mut runs);
                out.push(Paragraph { level: list_level.saturating_sub(1).min(8), props, runs, def_props, ..Default::default() });
            }
            "text:list" => {
                for item in child.elems().filter(|c| c.name == "text:list-item") {
                    collect_paragraphs(item, styles, list_level.saturating_add(1).min(9), out);
                }
            }
            _ => {}
        }
    }
}

fn collect_runs(el: &XmlElem, styles: &StyleMap, inherited: &RunProps, link: Option<&Hyperlink>, out: &mut Vec<Run>) {
    for node in &el.children {
        match node {
            XmlNode::Text(t) if !t.is_empty() => {
                let mut props = inherited.clone();
                if let Some(hl) = link {
                    props.link = Some(hl.clone());
                }
                out.push(Run { text: t.clone(), props, kind: RunKind::Text });
            }
            XmlNode::Elem(child) => match child.name.as_str() {
                "text:span" => {
                    let mut merged = inherited.clone();
                    if let Some(st) = child.attr("text:style-name").and_then(|n| styles.text.get(n)) {
                        merge_run_props(&mut merged, st);
                    }
                    collect_runs(child, styles, &merged, link, out);
                }
                "text:a" => {
                    let href = child.attr("xlink:href").unwrap_or("").to_string();
                    let hl = (!href.is_empty()).then(|| Hyperlink {
                        action: Action::Url { url: href },
                        tooltip: String::new(),
                        highlight_click: false,
                        sound: None,
                        stop_sound: false,
                        zoom_return: None,
                    });
                    collect_runs(child, styles, inherited, hl.as_ref().or(link), out);
                }
                "text:line-break" => {
                    out.push(Run { text: String::new(), props: inherited.clone(), kind: RunKind::Break });
                }
                "text:s" => {
                    let n = child.attr("text:c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(64);
                    out.push(Run { text: " ".repeat(n), props: inherited.clone(), kind: RunKind::Text });
                }
                "text:tab" => {
                    out.push(Run { text: "\t".into(), props: inherited.clone(), kind: RunKind::Text });
                }
                _ => collect_runs(child, styles, inherited, link, out),
            },
            _ => {}
        }
    }
}

fn merge_run_props(dst: &mut RunProps, src: &RunProps) {
    if src.font.is_some() {
        dst.font = src.font.clone();
    }
    if src.size.is_some() {
        dst.size = src.size;
    }
    if src.bold.is_some() {
        dst.bold = src.bold;
    }
    if src.italic.is_some() {
        dst.italic = src.italic;
    }
    if src.fill.is_some() {
        dst.fill = src.fill.clone();
    }
}

fn parse_xfrm(el: &XmlElem) -> Xfrm {
    let x = el.attr("svg:x").or_else(|| el.attr("svg:x1")).and_then(parse_len_pt).unwrap_or(36.0);
    let y = el.attr("svg:y").or_else(|| el.attr("svg:y1")).and_then(parse_len_pt).unwrap_or(36.0);
    let w = el
        .attr("svg:width")
        .and_then(parse_len_pt)
        .or_else(|| el.attr("svg:x2").and_then(parse_len_pt).map(|x2| (x2 - x).abs()))
        .unwrap_or(240.0)
        .max(1.0);
    let h = el
        .attr("svg:height")
        .and_then(parse_len_pt)
        .or_else(|| el.attr("svg:y2").and_then(parse_len_pt).map(|y2| (y2 - y).abs()))
        .unwrap_or(80.0)
        .max(1.0);
    Xfrm::new(x, y, w, h)
}

pub(crate) fn parse_len_pt(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(v) = s.strip_suffix("pt") {
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite())
    } else if let Some(v) = s.strip_suffix("in") {
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * 72.0)
    } else if let Some(v) = s.strip_suffix("cm") {
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * (72.0 / 2.54))
    } else if let Some(v) = s.strip_suffix("mm") {
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * (72.0 / 25.4))
    } else if let Some(v) = s.strip_suffix("px") {
        v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * 0.75)
    } else {
        s.parse::<f64>().ok().filter(|n| n.is_finite())
    }
}

fn parse_hex_color(raw: &str) -> Option<Rgba> {
    let hex = raw.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Rgba { r, g, b, a: 255 })
}


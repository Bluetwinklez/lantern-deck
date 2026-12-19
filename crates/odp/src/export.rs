//! OpenDocument Presentation (`.odp`) 1.2/1.3 exporter.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Write};

use lantern_deck_model::resolve::{self, Ctx};
use lantern_deck_model::style::ColorBase;
use lantern_deck_model::table::Table;
use lantern_deck_model::text::{Action, Align, Paragraph, RunKind, RunProps, TextBody};
use lantern_deck_model::{ColorRef, Fill, Geom, MediaId, Placeholder, Presentation, Rgba, Shape, ShapeId, ShapeKind, Slide, Theme, Transition, Xfrm};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::xml::push_escaped;
use crate::{MIMETYPE, OdpError, chart, presentation_class, timing};

/// Export a [`Presentation`] as an ODF 1.2/1.3 `.odp` archive.
pub fn export(p: &Presentation) -> Result<Vec<u8>, OdpError> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // ODF requires `mimetype` uncompressed at index 0.
    z.start_file("mimetype", stored).map_err(|e| OdpError::Zip(e.to_string()))?;
    z.write_all(MIMETYPE.as_bytes()).map_err(|e| OdpError::Io(e.to_string()))?;

    let mut media_paths: HashMap<MediaId, (String, String)> = HashMap::new();
    for (idx, item) in p.media.iter().enumerate() {
        if item.data.is_empty() {
            continue;
        }
        let ext = ext_for_media(&item.name, &item.content_type);
        let path = format!("Pictures/media_{}.{ext}", idx + 1);
        z.start_file(&path, deflated).map_err(|e| OdpError::Zip(e.to_string()))?;
        z.write_all(&item.data).map_err(|e| OdpError::Io(e.to_string()))?;
        media_paths.insert(item.id, (path, item.content_type.clone()));
    }

    let mut charts = Vec::new();
    let styles_xml = build_styles_xml(p, &media_paths, &mut charts);
    let meta_xml = build_meta_xml(p);
    let content_xml = build_content_xml(p, &media_paths, &mut charts);
    let manifest_xml = build_manifest_xml(&media_paths, charts.len());
    for (index, body) in charts.into_iter().enumerate() {
        let body = body?;
        z.start_file(format!("Object{}/content.xml", index + 1), deflated).map_err(|e| OdpError::Zip(e.to_string()))?;
        z.write_all(body.as_bytes()).map_err(|e| OdpError::Io(e.to_string()))?;
    }

    for (name, body) in [
        ("styles.xml", styles_xml),
        ("meta.xml", meta_xml),
        ("content.xml", content_xml),
        ("META-INF/manifest.xml", manifest_xml),
    ] {
        z.start_file(name, deflated).map_err(|e| OdpError::Zip(e.to_string()))?;
        z.write_all(body.as_bytes()).map_err(|e| OdpError::Io(e.to_string()))?;
    }

    let cursor = z.finish().map_err(|e| OdpError::Zip(e.to_string()))?;
    Ok(cursor.into_inner())
}

fn ext_for_media(name: &str, ct: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".jpg") || l.ends_with(".jpeg") || ct.contains("jpeg") {
        "jpg"
    } else if l.ends_with(".gif") || ct.contains("gif") {
        "gif"
    } else if l.ends_with(".svg") || ct.contains("svg") {
        "svg"
    } else if l.ends_with(".webp") || ct.contains("webp") {
        "webp"
    } else {
        "png"
    }
}

fn build_manifest_xml(media_paths: &HashMap<MediaId, (String, String)>, chart_count: usize) -> String {
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
         <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{MIMETYPE}\"/>\
         <manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
         <manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/>\
         <manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>"
    );
    for (path, ct) in media_paths.values() {
        xml.push_str("<manifest:file-entry manifest:full-path=\"");
        push_escaped(path, &mut xml);
        xml.push_str("\" manifest:media-type=\"");
        push_escaped(ct, &mut xml);
        xml.push_str("\"/>");
    }
    for index in 1..=chart_count {
        let _ = write!(xml,
            "<manifest:file-entry manifest:full-path=\"Object{index}/\" manifest:media-type=\"{}\"/>\
             <manifest:file-entry manifest:full-path=\"Object{index}/content.xml\" manifest:media-type=\"text/xml\"/>",
            chart::MIMETYPE);
    }
    xml.push_str("</manifest:manifest>");
    xml
}

fn build_meta_xml(p: &Presentation) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <office:document-meta xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" office:version=\"1.2\"><office:meta>",
    );
    if !p.props.title.is_empty() {
        xml.push_str("<dc:title>");
        push_escaped(&p.props.title, &mut xml);
        xml.push_str("</dc:title>");
    }
    if !p.props.author.is_empty() {
        xml.push_str("<dc:creator>");
        push_escaped(&p.props.author, &mut xml);
        xml.push_str("</dc:creator>");
    }
    if !p.props.subject.is_empty() {
        xml.push_str("<dc:subject>");
        push_escaped(&p.props.subject, &mut xml);
        xml.push_str("</dc:subject>");
    }
    xml.push_str("</office:meta></office:document-meta>");
    xml
}

fn build_styles_xml(p: &Presentation, media_paths: &HashMap<MediaId, (String, String)>, charts: &mut Vec<Result<String, OdpError>>) -> String {
    let w = p.slide_size.width;
    let h = p.slide_size.height;
    let mut styles = ExportStyles::new("Master", charts);
    let mut masters = String::new();
    let mut layouts = String::new();
    for master in &p.masters {
        let master_name = format!("Master{}", master.id.0);
        let ctx = Ctx::for_master(p, master);
        let _ = write!(masters, "<style:master-page style:name=\"{master_name}\" style:page-layout-name=\"PM1\"");
        if master.background.is_some()
            && let Some(style) = styles.add_page_style(None, Some((&ctx, None)), true)
        {
            let _ = write!(masters, " draw:style-name=\"{style}\"");
        }
        masters.push_str(" style:display-name=\"");
        push_escaped(&master.name, &mut masters);
        masters.push_str("\">");
        for shape in &master.shapes {
            write_shape(shape, Some(&ctx), media_paths, &mut styles, &mut masters);
        }
        masters.push_str("</style:master-page>");
        for layout in &master.layouts {
            let _ = write!(layouts,
                "<style:presentation-page-layout style:name=\"Layout{}\" lantern:master-page-name=\"{master_name}\" lantern:layout-kind=\"{}\" style:display-name=\"",
                layout.id.0, layout.kind.xml());
            push_escaped(&layout.name, &mut layouts);
            layouts.push_str("\">");
            let ctx = Ctx::for_layout(p, master, layout);
            for shape in &layout.shapes {
                if let Some(ph) = &shape.ph {
                    layouts.push_str("<presentation:placeholder");
                    write_placeholder_attrs(ph, "presentation:object", &mut layouts);
                    write_geometry(resolve::xfrm(&ctx, shape), &mut layouts);
                    let style = styles.add_graphic_style(shape, Some(&ctx));
                    let _ = write!(layouts, " lantern:graphic-style-name=\"{style}\" lantern:display-name=\"");
                    push_escaped(&shape.name, &mut layouts);
                    layouts.push('"');
                    layouts.push_str("/>");
                }
            }
            layouts.push_str("</style:presentation-page-layout>");
        }
    }
    if p.masters.is_empty() {
        masters.push_str("<style:master-page style:name=\"Default\" style:page-layout-name=\"PM1\"/>");
    }
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <office:document-styles xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
         xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
         xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
         xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\" \
         xmlns:lantern=\"urn:lantern:deck:odp:1.0\" office:version=\"1.2\">\
         <office:styles>{layouts}</office:styles>\
         <office:automatic-styles>\
         <style:page-layout style:name=\"PM1\">\
         <style:page-layout-properties fo:page-width=\"{w:.2}pt\" fo:page-height=\"{h:.2}pt\" style:print-orientation=\"landscape\"/>\
         </style:page-layout>"
    );
    for style in &styles.entries {
        xml.push_str(style);
    }
    let _ = write!(xml, "</office:automatic-styles><office:master-styles>{masters}</office:master-styles></office:document-styles>");
    xml
}

struct ExportStyles<'a> {
    entries: Vec<String>,
    counter: usize,
    prefix: &'static str,
    charts: &'a mut Vec<Result<String, OdpError>>,
    shape_ids: HashSet<ShapeId>,
}

impl<'a> ExportStyles<'a> {
    fn new(prefix: &'static str, charts: &'a mut Vec<Result<String, OdpError>>) -> Self {
        Self { entries: Vec::new(), counter: 0, prefix, charts, shape_ids: HashSet::new() }
    }

    fn next_name(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{}{prefix}{}", self.prefix, self.counter)
    }

    fn add_graphic_style(&mut self, shape: &Shape, ctx: Option<&Ctx<'_>>) -> String {
        let (fill, fill_color) = ctx.map_or_else(|| (shape.fill.clone(), None), |ctx| resolve::fill(ctx, shape));
        let (line, line_color) = ctx.map_or_else(|| (shape.line.clone().unwrap_or_default(), None), |ctx| resolve::line(ctx, shape));
        let color = |c: &ColorRef, substitute: Option<Rgba>| {
            ctx.map_or_else(|| c.resolve(&Theme::default().colors, substitute), |ctx| ctx.color(c, substitute))
        };
        let mut attrs = String::new();
        if let Some(Fill::Solid { color: c }) = fill {
            write_solid_fill(&mut attrs, color(&c, fill_color));
        } else {
            attrs.push_str(" draw:fill=\"none\"");
        }
        if let Some(Fill::Solid { color: c }) = line.fill {
            let Rgba { r, g, b, a, .. } = color(&c, line_color);
            let width = line.width.unwrap_or(1.0);
            let _ = write!(
                attrs,
                " draw:stroke=\"solid\" svg:stroke-color=\"#{r:02x}{g:02x}{b:02x}\" svg:stroke-width=\"{width}pt\" svg:stroke-opacity=\"{}%\"",
                f64::from(a) * 100.0 / 255.0
            );
        } else {
            attrs.push_str(" draw:stroke=\"none\"");
        }
        let name = self.next_name("gr");
        self.entries.push(format!(
            "<style:style style:name=\"{name}\" style:family=\"graphic\"><style:graphic-properties{attrs}/></style:style>"
        ));
        name
    }

    fn add_text_style(&mut self, rp: &RunProps) -> Option<String> {
        let mut attrs = String::new();
        if rp.bold == Some(true) {
            attrs.push_str(" fo:font-weight=\"bold\"");
        }
        if rp.italic == Some(true) {
            attrs.push_str(" fo:font-style=\"italic\"");
        }
        if let Some(sz) = rp.size {
            attrs.push_str(&format!(" fo:font-size=\"{sz:.1}pt\""));
        }
        if let Some(font) = &rp.font {
            attrs.push_str(" fo:font-family=\"");
            push_escaped(font, &mut attrs);
            attrs.push('"');
        }
        if let Some(Fill::Solid { color }) = &rp.fill
            && let ColorBase::Rgb { rgb } = &color.base
        {
            attrs.push_str(&format!(" fo:color=\"#{:02x}{:02x}{:02x}\"", rgb.r, rgb.g, rgb.b));
        }
        if attrs.is_empty() {
            return None;
        }
        let name = self.next_name("T");
        self.entries.push(format!("<style:style style:name=\"{name}\" style:family=\"text\"><style:text-properties{attrs}/></style:style>"));
        Some(name)
    }

    fn add_para_style(&mut self, align: Option<Align>) -> Option<String> {
        let val = match align? {
            Align::Left => "start",
            Align::Center => "center",
            Align::Right => "end",
            Align::Justify | Align::Distributed | Align::ThaiDistributed | Align::JustLow => "justify",
        };
        let name = self.next_name("P");
        self.entries.push(format!(
            "<style:style style:name=\"{name}\" style:family=\"paragraph\"><style:paragraph-properties fo:text-align=\"{val}\"/></style:style>"
        ));
        Some(name)
    }

    fn add_page_style(&mut self, transition: Option<&Transition>, background: Option<(&Ctx<'_>, Option<&Slide>)>, show_master: bool) -> Option<String> {
        let mut attrs = String::new();
        if let Some(t) = transition {
            timing::write_transition(t, &mut attrs);
        }
        if let Some((ctx, slide)) = background {
            let (fill, substitute) = resolve::background(ctx, slide);
            match fill {
                Fill::Solid { color } => write_solid_fill(&mut attrs, ctx.color(&color, substitute)),
                Fill::None => attrs.push_str(" draw:fill=\"none\""),
                _ => {}
            }
        }
        if !show_master {
            attrs.push_str(" presentation:background-objects-visible=\"false\"");
        }
        if attrs.is_empty() {
            return None;
        }
        let name = self.next_name("dp");
        self.entries.push(format!(
            "<style:style style:name=\"{name}\" style:family=\"drawing-page\">\
             <style:drawing-page-properties{attrs}/>\
             </style:style>"
        ));
        Some(name)
    }
}

fn build_content_xml(p: &Presentation, media_paths: &HashMap<MediaId, (String, String)>, charts: &mut Vec<Result<String, OdpError>>) -> String {
    let mut styles = ExportStyles::new("", charts);
    let mut body = String::new();
    for (idx, slide) in p.slides.iter().enumerate() {
        write_slide(p, slide, idx, media_paths, &mut styles, &mut body);
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <office:document-content \
         xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
         xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
         xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
         xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\" \
         xmlns:smil=\"urn:oasis:names:tc:opendocument:xmlns:smil-compatible:1.0\" \
         xmlns:anim=\"urn:oasis:names:tc:opendocument:xmlns:animation:1.0\" \
         xmlns:lantern=\"urn:lantern:deck:odp:1.0\" \
         office:version=\"1.2\"><office:automatic-styles>",
    );
    for entry in &styles.entries {
        xml.push_str(entry);
    }
    xml.push_str("</office:automatic-styles><office:body><office:presentation>");
    xml.push_str(&body);
    if !p.sections.is_empty() {
        // ODF has no presentation sections. Keep their names and slide references in an extension.
        xml.push_str("<lantern:sections>");
        for section in &p.sections {
            xml.push_str("<lantern:section lantern:name=\"");
            push_escaped(&section.name, &mut xml);
            xml.push_str("\">");
            for id in &section.slides {
                let _ = write!(xml, "<lantern:slide lantern:ref=\"Slide{}\"/>", id.0);
            }
            xml.push_str("</lantern:section>");
        }
        xml.push_str("</lantern:sections>");
    }
    xml.push_str("</office:presentation></office:body></office:document-content>");
    xml
}

fn write_slide(
    pres: &Presentation,
    slide: &Slide,
    idx: usize,
    media_paths: &HashMap<MediaId, (String, String)>,
    styles: &mut ExportStyles<'_>,
    out: &mut String,
) {
    let name = if slide.name.is_empty() { format!("Slide {}", idx + 1) } else { slide.name.clone() };
    let ctx = Ctx::for_slide(pres, slide);
    let background = ctx.as_ref()
        .filter(|ctx| slide.background.is_some() || ctx.layout.is_some_and(|layout| layout.background.is_some()))
        .map(|ctx| (ctx, Some(slide)));
    let show_master = resolve::show_master_shapes(slide, ctx.as_ref().and_then(|ctx| ctx.layout)).1;
    let dp_style = styles.add_page_style(slide.transition.as_ref(), background, show_master);
    out.push_str("<draw:page draw:name=\"");
    push_escaped(&name, out);
    let _ = write!(out, "\" xml:id=\"Slide{}\"", slide.id.0);
    if slide.hidden {
        out.push_str(" presentation:visibility=\"hidden\"");
    }
    if let Some((master, layout)) = pres.master_for(slide) {
        let _ = write!(out, " draw:master-page-name=\"Master{}\"", master.id.0);
        if let Some(layout) = layout {
            let _ = write!(out, " presentation:presentation-page-layout-name=\"Layout{}\"", layout.id.0);
        }
    } else {
        out.push_str(" draw:master-page-name=\"Default\"");
    }
    if let Some(st) = dp_style {
        out.push_str(" draw:style-name=\"");
        out.push_str(&st);
        out.push('"');
    }
    out.push('>');
    styles.shape_ids.clear();
    for sh in &slide.shapes {
        write_shape(sh, ctx.as_ref(), media_paths, styles, out);
    }
    timing::write_animations(slide.id, &slide.animations, &styles.shape_ids, out);
    if slide.has_notes_slide || !slide.notes.paragraphs.is_empty() {
        out.push_str("<presentation:notes><draw:frame svg:x=\"36pt\" svg:y=\"360pt\" svg:width=\"540pt\" svg:height=\"240pt\"><draw:text-box>");
        write_text_body(&slide.notes, styles, out);
        out.push_str("</draw:text-box></draw:frame></presentation:notes>");
    }
    out.push_str("</draw:page>");
}

fn write_solid_fill(out: &mut String, Rgba { r, g, b, a, .. }: Rgba) {
    let _ = write!(
        out,
        " draw:fill=\"solid\" draw:fill-color=\"#{r:02x}{g:02x}{b:02x}\" draw:opacity=\"{}%\"",
        f64::from(a) * 100.0 / 255.0
    );
}

fn write_geometry(xfrm: Xfrm, out: &mut String) {
    let _ = write!(out,
        " svg:x=\"{:.2}pt\" svg:y=\"{:.2}pt\" svg:width=\"{:.2}pt\" svg:height=\"{:.2}pt\"",
        xfrm.x,
        xfrm.y,
        xfrm.w.max(1.0),
        xfrm.h.max(1.0)
    );
}

fn write_placeholder_attrs(ph: &Placeholder, class_attr: &str, out: &mut String) {
    // ODF combines some placeholder types and has no equivalent to the model's matching index.
    let _ = write!(out, " {class_attr}=\"{}\" lantern:placeholder-kind=\"{}\" lantern:placeholder-index=\"{}\"",
        presentation_class(ph.kind), ph.kind.xml(), ph.idx);
    if ph.vertical {
        out.push_str(" lantern:vertical=\"true\"");
    }
}

fn write_shape(
    sh: &Shape,
    ctx: Option<&Ctx<'_>>,
    media_paths: &HashMap<MediaId, (String, String)>,
    styles: &mut ExportStyles<'_>,
    out: &mut String,
) {
    if let ShapeKind::Group { children, .. } = &sh.kind {
        for child in children {
            write_shape(child, ctx, media_paths, styles, out);
        }
        return;
    }
    match &sh.kind {
        ShapeKind::Picture { fill } if !media_paths.contains_key(&fill.media) => return,
        ShapeKind::Shape | ShapeKind::Picture { .. } | ShapeKind::Table(_) | ShapeKind::Chart(_) => {}
        _ if sh.text.is_none() => return,
        _ => {}
    }
    styles.shape_ids.insert(sh.id);
    let mut attrs = format!(" xml:id=\"Shape{}\"", sh.id.0);
    let xfrm = ctx.map_or_else(|| sh.xfrm.unwrap_or_default(), |ctx| resolve::xfrm(ctx, sh));
    write_geometry(xfrm, &mut attrs);
    let name = styles.add_graphic_style(sh, ctx);
    let _ = write!(attrs, " draw:style-name=\"{name}\"");
    if !sh.name.is_empty() {
        attrs.push_str(" draw:name=\"");
        push_escaped(&sh.name, &mut attrs);
        attrs.push('"');
    }
    if let Some(ph) = &sh.ph {
        write_placeholder_attrs(ph, "presentation:class", &mut attrs);
        if sh.xfrm.is_some() && ctx.is_some_and(|ctx| matches!(ctx.owner, resolve::Owner::Slide)) {
            attrs.push_str(" presentation:user-transformed=\"true\"");
        }
        if ctx.is_some_and(|ctx| matches!(ctx.owner, resolve::Owner::Master))
            || matches!(sh.kind, ShapeKind::Shape) && sh.text.as_ref().is_none_or(TextBody::is_empty)
        {
            attrs.push_str(" presentation:placeholder=\"true\"");
        }
    }
    match &sh.kind {
        ShapeKind::Picture { fill } => {
            if let Some((href, _)) = media_paths.get(&fill.media) {
                out.push_str("<draw:frame");
                out.push_str(&attrs);
                out.push_str("><draw:image xlink:href=\"");
                push_escaped(href, out);
                out.push_str("\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/></draw:frame>");
            }
        }
        ShapeKind::Table(tbl) => {
            out.push_str("<draw:frame");
            out.push_str(&attrs);
            out.push('>');
            write_table(tbl, styles, out);
            out.push_str("</draw:frame>");
        }
        ShapeKind::Chart(chart) => {
            styles.charts.push(crate::chart::write_chart(chart, xfrm.w.max(1.0), xfrm.h.max(1.0)));
            let index = styles.charts.len();
            let _ = write!(out, "<draw:frame{attrs}><draw:object xlink:href=\"./Object{index}\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/></draw:frame>");
        }
        ShapeKind::Shape => {
            if sh.text_box || sh.ph.is_some() {
                out.push_str("<draw:frame");
                out.push_str(&attrs);
                out.push_str("><draw:text-box>");
                if let Some(tb) = &sh.text {
                    write_text_body(tb, styles, out);
                }
                out.push_str("</draw:text-box></draw:frame>");
            } else {
                let tag = match &sh.geom {
                    Geom::Preset { name, .. } if name == "ellipse" => "draw:ellipse",
                    _ => "draw:rect",
                };
                out.push('<');
                out.push_str(tag);
                out.push_str(&attrs);
                out.push('>');
                if let Some(tb) = &sh.text {
                    write_text_body(tb, styles, out);
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
        _ => {
            if let Some(tb) = &sh.text {
                out.push_str("<draw:frame");
                out.push_str(&attrs);
                out.push_str("><draw:text-box>");
                write_text_body(tb, styles, out);
                out.push_str("</draw:text-box></draw:frame>");
            }
        }
    }
}

fn write_table(tbl: &Table, styles: &mut ExportStyles<'_>, out: &mut String) {
    out.push_str("<table:table>");
    for _ in &tbl.cols {
        out.push_str("<table:table-column/>");
    }
    for row in &tbl.rows {
        out.push_str("<table:table-row>");
        for cell in &row.cells {
            if cell.is_covered() {
                out.push_str("<table:covered-table-cell/>");
                continue;
            }
            out.push_str("<table:table-cell");
            if cell.grid_span > 1 {
                out.push_str(&format!(" table:number-columns-spanned=\"{}\"", cell.grid_span));
            }
            if cell.row_span > 1 {
                out.push_str(&format!(" table:number-rows-spanned=\"{}\"", cell.row_span));
            }
            out.push('>');
            write_text_body(&cell.text, styles, out);
            out.push_str("</table:table-cell>");
        }
        out.push_str("</table:table-row>");
    }
    out.push_str("</table:table>");
}

fn write_text_body(tb: &TextBody, styles: &mut ExportStyles<'_>, out: &mut String) {
    for para in &tb.paragraphs {
        let is_list = para.props.bullet.is_some();
        if is_list {
            out.push_str("<text:list><text:list-item>");
        }
        write_paragraph(para, styles, out);
        if is_list {
            out.push_str("</text:list-item></text:list>");
        }
    }
}

fn write_paragraph(para: &Paragraph, styles: &mut ExportStyles<'_>, out: &mut String) {
    let p_style = styles.add_para_style(para.props.align);
    out.push_str("<text:p");
    if let Some(st) = p_style {
        out.push_str(" text:style-name=\"");
        out.push_str(&st);
        out.push('"');
    }
    out.push('>');
    for run in &para.runs {
        if matches!(run.kind, RunKind::Break) {
            out.push_str("<text:line-break/>");
            continue;
        }
        let href = run.props.link.as_ref().and_then(|l| match &l.action {
            Action::Url { url } if !url.is_empty() => Some(url.as_str()),
            _ => None,
        });
        if let Some(url) = href {
            out.push_str("<text:a xlink:href=\"");
            push_escaped(url, out);
            out.push_str("\" xlink:type=\"simple\">");
        }
        let t_style = styles.add_text_style(&run.props);
        if let Some(st) = t_style {
            out.push_str("<text:span text:style-name=\"");
            out.push_str(&st);
            out.push_str("\">");
            push_escaped(&run.text, out);
            out.push_str("</text:span>");
        } else {
            push_escaped(&run.text, out);
        }
        if href.is_some() {
            out.push_str("</text:a>");
        }
    }
    out.push_str("</text:p>");
}

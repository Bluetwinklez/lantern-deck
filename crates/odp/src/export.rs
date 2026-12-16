//! OpenDocument Presentation (`.odp`) 1.2/1.3 exporter.

use std::collections::HashMap;
use std::io::{Cursor, Write};

use lantern_deck_model::style::ColorBase;
use lantern_deck_model::table::Table;
use lantern_deck_model::text::{Action, Align, Paragraph, RunKind, RunProps, TextBody};
use lantern_deck_model::{Fill, Geom, MediaId, Presentation, Shape, ShapeKind, Slide};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::xml::push_escaped;
use crate::{MIMETYPE, OdpError};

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

    let styles_xml = build_styles_xml(p);
    let meta_xml = build_meta_xml(p);
    let content_xml = build_content_xml(p, &media_paths);
    let manifest_xml = build_manifest_xml(&media_paths);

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

fn build_manifest_xml(media_paths: &HashMap<MediaId, (String, String)>) -> String {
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

fn build_styles_xml(p: &Presentation) -> String {
    let w = p.slide_size.width;
    let h = p.slide_size.height;
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <office:document-styles xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" office:version=\"1.2\">\
         <office:automatic-styles>\
         <style:page-layout style:name=\"PM1\">\
         <style:page-layout-properties fo:page-width=\"{w:.2}pt\" fo:page-height=\"{h:.2}pt\" style:print-orientation=\"landscape\"/>\
         </style:page-layout>\
         </office:automatic-styles>\
         <office:master-styles>\
         <style:master-page style:name=\"Default\" style:page-layout-name=\"PM1\"/>\
         </office:master-styles>\
         </office:document-styles>"
    )
}

struct ExportStyles {
    entries: Vec<String>,
    counter: usize,
}

impl ExportStyles {
    fn new() -> Self {
        Self { entries: Vec::new(), counter: 0 }
    }

    fn next_name(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}{}", self.counter)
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

    fn add_page_transition(&mut self, kind: &str, dur_ms: u32) -> Option<String> {
        let smil = match kind {
            "none" | "" => return None,
            "fade" => "fade",
            "push" => "pushWipe",
            "wipe" => "barWipe",
            "split" => "barnDoorWipe",
            "dissolve" => "dissolve",
            "clock" => "clockWipe",
            "checker" => "checkerBoardWipe",
            "blinds" => "blindsWipe",
            _ => "fade",
        };
        let name = self.next_name("dp");
        let dur_s = (dur_ms as f64 / 1000.0).max(0.1);
        self.entries.push(format!(
            "<style:style style:name=\"{name}\" style:family=\"drawing-page\">\
             <style:drawing-page-properties smil:type=\"{smil}\" smil:dur=\"{dur_s:.2}s\"/>\
             </style:style>"
        ));
        Some(name)
    }
}

fn build_content_xml(p: &Presentation, media_paths: &HashMap<MediaId, (String, String)>) -> String {
    let mut styles = ExportStyles::new();
    let mut body = String::new();
    for (idx, slide) in p.slides.iter().enumerate() {
        write_slide(slide, idx, media_paths, &mut styles, &mut body);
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
         office:version=\"1.2\"><office:automatic-styles>",
    );
    for entry in &styles.entries {
        xml.push_str(entry);
    }
    xml.push_str("</office:automatic-styles><office:body><office:presentation>");
    xml.push_str(&body);
    xml.push_str("</office:presentation></office:body></office:document-content>");
    xml
}

fn write_slide(
    slide: &Slide,
    idx: usize,
    media_paths: &HashMap<MediaId, (String, String)>,
    styles: &mut ExportStyles,
    out: &mut String,
) {
    let name = if slide.name.is_empty() { format!("Slide {}", idx + 1) } else { slide.name.clone() };
    let dp_style = slide.transition.as_ref().and_then(|t| styles.add_page_transition(&t.kind, t.duration_ms));
    out.push_str("<draw:page draw:name=\"");
    push_escaped(&name, out);
    out.push_str("\" draw:master-page-name=\"Default\"");
    if let Some(st) = dp_style {
        out.push_str(" draw:style-name=\"");
        out.push_str(&st);
        out.push('"');
    }
    out.push('>');
    for sh in &slide.shapes {
        write_shape(sh, media_paths, styles, out);
    }
    if slide.has_notes_slide || !slide.notes.paragraphs.is_empty() {
        out.push_str("<presentation:notes><draw:frame svg:x=\"36pt\" svg:y=\"360pt\" svg:width=\"540pt\" svg:height=\"240pt\"><draw:text-box>");
        write_text_body(&slide.notes, styles, out);
        out.push_str("</draw:text-box></draw:frame></presentation:notes>");
    }
    out.push_str("</draw:page>");
}

fn write_shape(
    sh: &Shape,
    media_paths: &HashMap<MediaId, (String, String)>,
    styles: &mut ExportStyles,
    out: &mut String,
) {
    let xfrm = sh.xfrm.unwrap_or_default();
    let geom_attrs = format!(
        " svg:x=\"{:.2}pt\" svg:y=\"{:.2}pt\" svg:width=\"{:.2}pt\" svg:height=\"{:.2}pt\"",
        xfrm.x,
        xfrm.y,
        xfrm.w.max(1.0),
        xfrm.h.max(1.0)
    );
    match &sh.kind {
        ShapeKind::Picture { fill } => {
            if let Some((href, _)) = media_paths.get(&fill.media) {
                out.push_str("<draw:frame");
                out.push_str(&geom_attrs);
                out.push_str("><draw:image xlink:href=\"");
                push_escaped(href, out);
                out.push_str("\" xlink:type=\"simple\" xlink:show=\"embed\" xlink:actuate=\"onLoad\"/></draw:frame>");
            }
        }
        ShapeKind::Table(tbl) => {
            out.push_str("<draw:frame");
            out.push_str(&geom_attrs);
            out.push('>');
            write_table(tbl, styles, out);
            out.push_str("</draw:frame>");
        }
        ShapeKind::Group { children, .. } => {
            for child in children {
                write_shape(child, media_paths, styles, out);
            }
        }
        ShapeKind::Shape => {
            if sh.text_box {
                out.push_str("<draw:frame");
                out.push_str(&geom_attrs);
                out.push_str("><draw:text-box>");
                if let Some(tb) = &sh.text {
                    write_text_body(tb, styles, out);
                }
                out.push_str("</draw:text-box></draw:frame>");
            } else {
                let tag = match &sh.geom {
                    Geom::Preset { name, .. } if name == "ellipse" => "draw:ellipse",
                    _ => "draw:custom-shape",
                };
                out.push('<');
                out.push_str(tag);
                out.push_str(&geom_attrs);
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
                out.push_str(&geom_attrs);
                out.push_str("><draw:text-box>");
                write_text_body(tb, styles, out);
                out.push_str("</draw:text-box></draw:frame>");
            }
        }
    }
}

fn write_table(tbl: &Table, styles: &mut ExportStyles, out: &mut String) {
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

fn write_text_body(tb: &TextBody, styles: &mut ExportStyles, out: &mut String) {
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

fn write_paragraph(para: &Paragraph, styles: &mut ExportStyles, out: &mut String) {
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

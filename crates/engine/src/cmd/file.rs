// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! File menu: new, open, save, export, close, properties.

use crate::i18n::{Message, tr, tr_format};
use std::collections::HashMap;
use std::sync::Arc;

use lantern_deck_media::MediaInfo;
use lantern_deck_model::{MediaId, MediaItem, Presentation, Shape, ShapeKind, defaults};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, base64_decode, base64_encode, bool_or, cmd, f64_or, has_doc, ok, opt_usize_param, str_param, usize_param};
use crate::{DocState, EngineError, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            noundo "file.new",
            "New Presentation",
            ["File"],
            Some("Cmd+N"),
            "{theme?: name, template?: starter name, size?: [w,h] pt, blank?: bool}",
            always,
            new
        ),
        cmd!(query "file.templates", "Starter Templates", [], None, "{} → [{name, summary, theme, slides}]", always, templates),
        cmd!(noundo "file.open", "Open…", ["File"], Some("Cmd+O"), "{path}", always, open),
        cmd!(
            noundo "file.adopt",
            "Open",
            [],
            None,
            "{path, token?} (a presentation the host read in the background and staged with Session::stage_loaded; without one, reads path like file.open)",
            always,
            adopt
        ),
        cmd!(noundo "file.openBytes", "Open Data", [], None, "{name, data: base64}", always, open_bytes),
        cmd!(noundo "file.save", "Save", ["File"], Some("Cmd+S"), "{path?, format?: ldeck|pptx|potx|ppsx|odp, overwrite?: bool, allowLossy?: bool}", has_doc, save),
        cmd!(noundo "file.saveAs", "Save As…", ["File"], Some("Cmd+Shift+S"), "{path, format?: ldeck|pptx|potx|ppsx|odp, allowLossy?: bool}", has_doc, save_as),
        cmd!(noundo "file.saveTemplate", "Save as Template…", ["File"], None, "{path}", has_doc, save_template),
        cmd!(query "file.saveBytes", "Save to Data", [], None, "{format?: ldeck|pptx} → {data: base64}", has_doc, save_bytes_cmd),
        cmd!(noundo "file.export", "Export…", ["File"], None, "{path, format?: png|jpeg|pptx|ldeck|outline|rtf|pdf|gif|mp4|mov (else by path), slide?: index, all?: bool, scale?: px per pt, layout?: slides|notes|handouts (pdf), perPage?: 1|2|3|4|6|9, paper?: letter|a4|legal|a3 (pdf), orientation?: portrait|landscape (pdf), dpi?, slides?: [index]|range (\"1-3,5\"), includeHidden?, textLayer?, frame?, transparentBackground?: bool (png: leave the slide background out), width?: px 16-3840|small|medium|large|extraLarge (gif, mp4, mov), secondsPerSlide?: 0.1-600 (gif, mp4, mov fallback; 5), loop?: bool (gif; true: forever), animateTransitions?: bool (gif, mp4, mov), useSlideTimings?: bool (gif, mp4, mov)} → {path, bytes} or {files} (png, jpeg); gif adds frames, width, height, secondsPerSlide", has_doc, export),
        cmd!(
            query "file.info",
            "Info",
            ["File"],
            None,
            "{} → {title, path, format, dirty, slides, hiddenSlides, sections, bytes?, properties}",
            has_doc,
            info
        ),
        cmd!(query "file.render", "Render Slide", [], None, "{slide?: index, scale?, edit?: bool, transparentBackground?: bool} → {png: base64, width, height}", has_doc, render),
        cmd!(
            query "slide.colorAt",
            "Color At",
            [],
            None,
            "{slide?: index, x, y (slide units), scale?: px per unit (2)} → {color: \"RRGGBB\", alpha: 0..255, x, y}: the colour drawn at a point of the slide (the Eyedropper)",
            has_doc,
            color_at
        ),
        cmd!(noundo "file.close", "Close", ["File"], Some("Cmd+W"), "{}", has_doc, close),
        cmd!(
            "file.properties",
            crate::i18n::undo_labels::Label::FileProperties.english(),
            ["File"],
            None,
            "{title?, subject?, author?, keywords?, comments?, category?, company?} → properties",
            has_doc,
            properties
        ),
        cmd!(noundo "file.recovery.save", "Save AutoRecover Information", [], None, "{} → {written}", has_doc, recovery_save),
        cmd!(query "file.recovery.list", "Recovered Presentations", [], None, "{} → [{uid, path, title, saved}]", always, recovery_list),
        cmd!(noundo "file.recovery.open", "Open Recovered Presentations", [], None, "{} → {opened: [document index]}", always, recovery_open),
        cmd!(noundo "file.recovery.discard", "Discard Recovered Presentations", [], None, "{uid?: one entry (else the open presentations only)}", always, recovery_discard),
        cmd!(noundo "file.revert", "Revert", [], None, "{}", has_doc, revert),
        cmd!(noundo "window.next", "Next Window", ["Window"], Some("Cmd+`"), "{index?}", has_doc, next_window),
    ]
}

fn theme_named(name: &str) -> Option<lantern_deck_model::Theme> {
    lantern_deck_model::theme::builtin_themes().into_iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

fn slide_size(p: &Value) -> lantern_deck_geom::Size {
    p.get("size")
        .and_then(Value::as_array)
        .and_then(|a| Some(lantern_deck_geom::Size::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?)))
        .filter(|s| s.width >= 1.0 && s.height >= 1.0 && s.width < 5000.0 && s.height < 5000.0)
        .unwrap_or(defaults::WIDE)
}

fn templates(_s: &mut Session, _p: &Value) -> Result<Value> {
    Ok(json!({
        "templates": crate::templates::starters().iter().map(|t| json!({
            "name": t.name,
            "summary": t.summary,
            "theme": t.theme,
            "slides": t.slides.len(),
        })).collect::<Vec<_>>(),
    }))
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let template = str_param(p, "template").filter(|t| !t.is_empty());
    let theme_name = str_param(p, "theme").filter(|t| !t.is_empty());
    if template.is_some() && theme_name.is_some() {
        return Err(bad("file.new", tr(Message::PassThemeOrTemplateNotBoth)));
    }
    if template.is_some() && bool_or(p, "blank", false) {
        return Err(bad("file.new", tr(Message::ATemplateIsNotABlankPresentation)));
    }
    let size = slide_size(p);
    let (doc, template_name) = if let Some(name) = template {
        let doc = crate::templates::build(name, size)?;
        let chosen = crate::templates::find(name).map(|t| t.name);
        (doc, chosen)
    } else {
        let theme = theme_name.and_then(theme_named).unwrap_or_default();
        (defaults::blank_presentation(size, theme, !bool_or(p, "blank", false)), None)
    };
    let slides = doc.slides.len();
    let title = s.next_untitled();
    let i = s.add_document(DocState::new(doc, None, title));
    let mut out = json!({"document": i, "slides": slides});
    if let Some(name) = template_name {
        out["template"] = json!(name);
    }
    Ok(out)
}

/// Recognise and read presentation bytes (native, PPTX).
pub fn open_presentation(name: &str, bytes: &[u8]) -> Result<Presentation> {
    open_checked(name, bytes).map(|(p, _)| p)
}

/// What a file lost on opening.
#[derive(Debug, Default, Clone)]
pub struct Damage {
    /// Pictures and media a native file had lost or damaged.
    pub media: Vec<String>,
    /// Slides a `.pptx` lists but that couldn't be read, so they are not in the presentation.
    pub slides: Vec<String>,
    /// Content a `.pptx` had that was cut to fit a limit; the file still opened.
    pub warnings: Vec<String>,
}

impl Damage {
    pub fn is_empty(&self) -> bool {
        self.media.is_empty() && self.slides.is_empty() && self.warnings.is_empty()
    }
}

/// [`open_presentation`], plus what the file had lost or damaged.
pub fn open_checked(name: &str, bytes: &[u8]) -> Result<(Presentation, Damage)> {
    open_checked_cancellable(name, bytes, &|| false)
}

pub(crate) fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        Err(EngineError::Other(std::io::Error::from(std::io::ErrorKind::Interrupted).to_string()))
    } else {
        Ok(())
    }
}

fn open_checked_cancellable(name: &str, bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<(Presentation, Damage)> {
    check_cancelled(cancelled)?;
    if lantern_deck_format::sniff(bytes) {
        let (p, media) = lantern_deck_format::load_checked_cancellable(bytes, cancelled).map_err(|e| EngineError::Other(format!("{name}: {e}")))?;
        return Ok((p, Damage { media, ..Default::default() }));
    }
    let (p, slides, warnings) = open_other(name, bytes, cancelled)?;
    check_cancelled(cancelled)?;
    Ok((p, Damage { slides, warnings, ..Default::default() }))
}

fn open_other(name: &str, bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<(Presentation, Vec<String>, Vec<String>)> {
    if lantern_deck_pptx::sniff(bytes) {
        let (mut p, lost_slides, warnings) = lantern_deck_pptx::import_report_cancellable(bytes, cancelled).map_err(|e| EngineError::Other(format!("{name}: {e}")))?;
        lantern_deck_format::repair(&mut p);
        probe_clips(&mut p, cancelled)?;
        return Ok((p, lost_slides, warnings));
    }
    if lantern_deck_pptx::is_encrypted(bytes) {
        return Err(EngineError::Other(tr_format(Message::PasswordProtectedPresentation, &[&name])));
    }
    if lantern_deck_odp::sniff(bytes) {
        let mut p = lantern_deck_odp::import_cancellable(bytes, cancelled).map_err(|e| EngineError::Other(format!("{name}: {e}")))?;
        lantern_deck_format::repair(&mut p);
        return Ok((p, vec![], vec![]));
    }
    if lantern_deck_ppt::sniff(bytes) {
        let (mut p, lost) = lantern_deck_ppt::import_checked_cancellable(bytes, cancelled).map_err(|e| match e {
            lantern_deck_ppt::PptError::Encrypted => {
                EngineError::Other(tr_format(Message::PasswordProtectedPresentation, &[&name]))
            }
            other => EngineError::Other(format!("{name}: {other}")),
        })?;
        lantern_deck_format::repair(&mut p);
        return Ok((p, lost, vec![]));
    }
    let lower = name.to_ascii_lowercase();
    let rtf = lantern_deck_format::rtf::sniff_rtf(bytes);
    if rtf || lower.ends_with(".txt") || lower.ends_with(".md") {
        let text = String::from_utf8_lossy(bytes);
        let mut p = defaults::blank_presentation(defaults::WIDE, Default::default(), false);
        if rtf {
            lantern_deck_format::rtf::rtf_to_slides(&mut p, &text);
        } else if lower.ends_with(".md") {
            lantern_deck_format::markdown_to_slides(&mut p, &text);
        } else {
            lantern_deck_format::outline_to_slides(&mut p, &text);
        }
        if p.slides.is_empty() {
            p = defaults::new_presentation(None);
        }
        return Ok((p, vec![], vec![]));
    }
    Err(EngineError::Other(tr_format(Message::UnreadablePresentation, &[&name])))
}

/// Fill in each audio and video clip's length and picture size from its bytes: a `.pptx` doesn't
/// store them. Headers only, so opening never decodes a whole audio file.
fn probe_clips(p: &mut Presentation, cancelled: &dyn Fn() -> bool) -> Result<()> {
    fn rec(shapes: &mut [Shape], media: &[MediaItem], probed: &mut HashMap<MediaId, Option<MediaInfo>>, depth: usize) {
        if depth > 64 {
            return;
        }
        for s in shapes {
            if let ShapeKind::Media(m) = &mut s.kind
                && (m.duration_ms == 0 || m.width == 0 && m.height == 0)
                && let Some(info) = probed
                    .entry(m.media)
                    .or_insert_with(|| media.iter().find(|i| i.id == m.media).and_then(|i| lantern_deck_media::probe_headers(&i.data).ok()))
            {
                if m.duration_ms == 0 {
                    m.duration_ms = info.duration_ms.min(u32::MAX as u64) as u32;
                }
                if m.width == 0
                    && m.height == 0
                    && let Some(v) = &info.video
                {
                    (m.width, m.height) = (v.width, v.height);
                }
            }
            if let Some(children) = s.children_mut() {
                rec(children, media, probed, depth + 1);
            }
        }
    }
    let mut probed = HashMap::new();
    // Just read, so no slide is shared yet and `make_mut` doesn't copy.
    for slide in &mut p.slides {
        check_cancelled(cancelled)?;
        rec(&mut Arc::make_mut(slide).shapes, &p.media, &mut probed, 0);
    }
    Ok(())
}

/// An outline file's text: RTF is read into the tab-indented outline, anything else as UTF-8.
pub fn outline_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    if lantern_deck_format::rtf::sniff_rtf(bytes) { lantern_deck_format::rtf::rtf_to_outline(&text) } else { text.into_owned() }
}

pub fn add_opened(s: &mut Session, name: &str, path: Option<String>, p: Presentation) -> usize {
    add_opened_with_fonts(s, name, path, p, None)
}

fn add_opened_with_fonts(s: &mut Session, name: &str, path: Option<String>, p: Presentation, used_fonts: Option<Vec<String>>) -> usize {
    let title = std::path::Path::new(name).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    crate::fonts::install_embedded_fonts(&p);
    let missing_fonts = match used_fonts {
        Some(used) => crate::fonts::missing_from_used(used),
        None => crate::fonts::missing_fonts(&p),
    };
    let mut st = DocState::new(p, path, title);
    st.missing_fonts = missing_fonts;
    s.add_document(st)
}

/// A presentation read from disk, not yet added to a session: [`read_presentation_file`] needs no
/// session, so a host can run it on a background thread, hand the result to
/// [`Session::stage_loaded`] and add it with `file.adopt`.
#[derive(Debug)]
pub struct LoadedFile {
    pub path: String,
    pub doc: Presentation,
    /// An editable presentation file (saving goes back to it); an outline import has no file to save to.
    pub native: bool,
    /// What the file had lost or damaged.
    pub damaged: Damage,
}

/// Read and parse the presentation at `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_presentation_file(path: &str) -> Result<LoadedFile> {
    read_presentation_file_cancellable(path, &|| false)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_presentation_file_cancellable(path: &str, cancelled: &dyn Fn() -> bool) -> Result<LoadedFile> {
    check_cancelled(cancelled)?;
    let bytes = crate::io::read_file_cancellable(path, crate::io::MAX_FILE_SIZE, cancelled).map_err(EngineError::Other)?;
    loaded_file_cancellable(path, &bytes, cancelled)
}

/// Parse `bytes` as the presentation file `path`, as [`read_presentation_file`] does after
/// reading it. The web host bridge uses it for a file its page sent, which then saves back to
/// that name like a file opened on the desktop.
pub fn loaded_file(path: &str, bytes: &[u8]) -> Result<LoadedFile> {
    loaded_file_cancellable(path, bytes, &|| false)
}

fn loaded_file_cancellable(path: &str, bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<LoadedFile> {
    let (doc, damaged) = open_checked_cancellable(path, bytes, cancelled)?;
    let native = lantern_deck_format::sniff(bytes) || lantern_deck_pptx::sniff(bytes)
        || (writable_format_for_path(path) == Some("odp") && lantern_deck_odp::sniff(bytes));
    Ok(LoadedFile { path: path.to_string(), doc, native, damaged })
}

/// Add a loaded presentation as the active document: the shared end of `file.open` and
/// `file.adopt`. A damaged file opens as an untitled repaired copy, so Save can't overwrite the
/// original with the empty media.
fn adopt_loaded(s: &mut Session, f: LoadedFile, used_fonts: Option<Vec<String>>) -> Result<Value> {
    let LoadedFile { path, doc, native, damaged } = f;
    let keep_path = native && damaged.is_empty();
    let i = add_opened_with_fonts(s, &path, keep_path.then(|| path.clone()), doc, used_fonts);
    report_damage(s, &damaged)?;
    let st = s.doc()?;
    Ok(json!({
        "document": i, "slides": st.doc.slides.len(), "missingFonts": st.missing_fonts,
        "damagedMedia": damaged.media, "lostSlides": damaged.slides, "importWarnings": damaged.warnings,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn open(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.open", tr(Message::MissingPath)))?;
    adopt_loaded(s, read_presentation_file(path)?, None)
}

/// `file.adopt {path, token?}`: add the presentation a host read in the background and staged
/// with [`Session::stage_loaded`]. Without that staged file (a replayed journal, a stale token)
/// it reads `path` like `file.open`, so the journal entry stays replayable.
fn adopt(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.adopt", tr(Message::MissingPath)))?;
    let staged = p.get("token").and_then(Value::as_u64).and_then(|t| s.take_loaded(t)).filter(|(f, _)| f.path == path);
    match staged {
        Some((f, used_fonts)) => adopt_loaded(s, f, used_fonts),
        #[cfg(not(target_arch = "wasm32"))]
        None => adopt_loaded(s, read_presentation_file(path)?, None),
        #[cfg(target_arch = "wasm32")]
        None => Err(bad("file.adopt", tr_format(Message::ValueWasNotLoaded, &[&path]))),
    }
}
#[cfg(target_arch = "wasm32")]
fn open(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other(tr(Message::UseFileOpenBytesInTheBrowser).into()))
}

/// Apply a parsed byte import through the command guard. Keep the original bytes in the
/// journal for replay, but move their encoded value in after adoption to avoid a UI-thread copy.
pub fn adopt_snapshot_bytes(s: &mut Session, file: LoadedFile, used_fonts: Vec<String>, original: Value) -> Result<Value> {
    let name = file.path.clone();
    let token = s.stage_loaded_with_fonts(file, Some(used_fonts));
    let result = s.execute("file.openBytes", &json!({"name": name, "token": token}))?;
    if let Some((id, params)) = s.journal.last_mut() && id == "file.openBytes" {
        *params = original;
    }
    Ok(result)
}

fn open_bytes(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").unwrap_or("Presentation");
    let staged = p.get("token").and_then(Value::as_u64).and_then(|t| s.take_loaded(t)).filter(|(f, _)| f.path == name);
    let (doc, damaged, used_fonts) = match staged {
        Some((f, used_fonts)) => (f.doc, f.damaged, used_fonts),
        None => {
            let data = str_param(p, "data").and_then(base64_decode).ok_or_else(|| bad("file.openBytes", tr(Message::MissingOrInvalidBase64Data)))?;
            let (doc, damaged) = open_checked(name, &data)?;
            (doc, damaged, None)
        }
    };
    let i = add_opened_with_fonts(s, name, None, doc, used_fonts);
    report_damage(s, &damaged)?;
    Ok(
        json!({"document": i, "missingFonts": s.doc()?.missing_fonts, "damagedMedia": damaged.media, "lostSlides": damaged.slides, "importWarnings": damaged.warnings}),
    )
}

/// Tell the user which pictures, media and slides a damaged file lost, and mark the copy repaired.
fn report_damage(s: &mut Session, damaged: &Damage) -> Result<()> {
    if damaged.is_empty() {
        return Ok(());
    }
    let st = s.doc_mut()?;
    st.title = format!("{} (Repaired)", st.title);
    let mut text = String::new();
    let n = damaged.media.len();
    if n > 0 {
        text = format!(
            "{n} picture{} or media file{} in this presentation couldn't be read and {} empty. ",
            if n == 1 { "" } else { "s" },
            if n == 1 { "" } else { "s" },
            if n == 1 { "is" } else { "are" },
        );
    }
    let n = damaged.slides.len();
    if n > 0 {
        text.push_str(&format!(
            "{n} slide{} in this file couldn't be read and {} left out. ",
            if n == 1 { "" } else { "s" },
            if n == 1 { "was" } else { "were" },
        ));
    }
    for w in &damaged.warnings {
        text.push_str(w);
        text.push_str(". ");
    }
    text.push_str("It was opened as a repaired copy; save it under a new name to keep the original file.");
    s.ui_requests.push(crate::UiRequest::Message { text });
    Ok(())
}

/// Encode the presentation in `format` (`ldeck`, `pptx`, `potx`, `ppsx`, `odp`, `outline`, `pdf`, `gif`).
pub fn save_bytes(doc: &Presentation, format: &str) -> Result<Vec<u8>> {
    match format {
        f @ ("pptx" | "potx" | "ppsx") => lantern_deck_pptx::export_as(doc, f).map_err(|e| EngineError::Other(e.to_string())),
        "odp" => lantern_deck_odp::export(doc).map_err(|e| EngineError::Other(e.to_string())),
        "outline" | "txt" => Ok(lantern_deck_format::slides_to_outline(doc).into_bytes()),
        "rtf" => Ok(lantern_deck_format::rtf::slides_to_rtf(doc).into_bytes()),
        "pdf" => lantern_deck_pdf::export(doc, &Default::default()).map_err(|e| EngineError::Other(e.to_string())),
        "gif" => gif_bytes(doc, &Value::Null),
        "png" | "jpeg" | "jpg" => Err(EngineError::Other(tr(Message::SavingAPresentationAsASingleImageIsnt).into())),
        f if native_output_format(f) => lantern_deck_format::save(doc).map_err(|e| EngineError::Other(e.to_string())),
        other => Err(EngineError::Other(tr_format(Message::UnknownFormat, &[&other]))),
    }
}

/// Paper sizes for notes and handouts, for the UI's Print page.
pub use lantern_deck_pdf::{PAPERS, paper_size};

/// PDF options from command params: `{layout: slides|notes|handouts, perPage, dpi, slides,
/// includeHidden, textLayer, frame, paper: letter|a4|legal|a3, orientation: portrait|landscape}` for a presentation of `count` slides. `slides` is a list of
/// 0-based indices or a range as typed in PowerPoint's Print page (`"1-3, 5"`, 1-based).
pub fn pdf_options(p: &Value, count: usize) -> Result<lantern_deck_pdf::PdfOptions> {
    let mut o = lantern_deck_pdf::PdfOptions { layout: lantern_deck_pdf::PageLayout::Slides, ..Default::default() };
    o.layout = match str_param(p, "layout").unwrap_or("slides") {
        "notes" => lantern_deck_pdf::PageLayout::Notes,
        "handouts" => {
            let per_page = opt_usize_param(p, "perPage", "file.export")?.unwrap_or(6);
            if ![1, 2, 3, 4, 6, 9].contains(&per_page) {
                return Err(bad("file.export", tr_format(Message::PerPageValueIsntOneOf, &[&per_page])));
            }
            lantern_deck_pdf::PageLayout::Handouts { per_page: per_page as u8 }
        }
        _ => lantern_deck_pdf::PageLayout::Slides,
    };
    o.dpi = f64_or(p, "dpi", o.dpi).clamp(36.0, 600.0);
    o.slides = match p.get("slides") {
        Some(Value::Array(a)) => Some(a.iter().filter_map(|v| v.as_u64().map(|x| x as usize)).filter(|i| *i < count).collect()),
        Some(Value::String(text)) if !text.trim().is_empty() => Some(parse_slide_range(text, count)?),
        _ => None,
    };
    o.include_hidden = bool_or(p, "includeHidden", false);
    o.text_layer = bool_or(p, "textLayer", true);
    o.frame_slides = bool_or(p, "frame", true);
    let landscape = match str_param(p, "orientation").unwrap_or("portrait") {
        "portrait" => false,
        "landscape" => true,
        other => return Err(bad("file.export", tr_format(Message::OrientationValueIsntPortraitOrLandscape, &[&other]))),
    };
    let paper = str_param(p, "paper").unwrap_or("letter");
    o.paper = lantern_deck_pdf::paper_size(paper, landscape).ok_or_else(|| {
        let ids: Vec<&str> = lantern_deck_pdf::PAPERS.iter().map(|p| p.0).collect();
        bad("file.export", tr_format(Message::PaperValueIsntOneOfValue, &[&paper, &ids.join(", ")]))
    })?;
    Ok(o)
}

/// A slide range as typed in the Print page's Slides box (`"1-3, 5"`; 1-based, either separator
/// `,` or `;`, ranges either way round) → 0-based indices in order, without repeats. Numbers past
/// the last slide or a range that isn't numbers is an error, as in PowerPoint.
pub fn parse_slide_range(text: &str, count: usize) -> Result<Vec<usize>> {
    let invalid = || bad("file.export", tr_format(Message::ValueIsntAValidSlideRangeUseNumbers, &[&text]));
    let mut out: Vec<usize> = vec![];
    let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for part in text.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (part, part),
        };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        if !digits(a) || !digits(b) {
            return Err(invalid());
        }
        let (a, b) = (a.parse::<usize>().map_err(|_| invalid())?, b.parse::<usize>().map_err(|_| invalid())?);
        let (lo, hi) = (a.min(b), a.max(b));
        if lo == 0 || hi > count {
            return Err(bad("file.export", tr_format(Message::ThePresentationHasValueSlidesValueIsOutside, &[&count, &part])));
        }
        for i in lo - 1..hi {
            if seen.insert(i) {
                out.push(i);
            }
        }
    }
    if out.is_empty() {
        return Err(invalid());
    }
    Ok(out)
}

/// PDF bytes for `doc` with [`pdf_options`] from `p`.
pub fn pdf_bytes(doc: &Presentation, p: &Value) -> Result<Vec<u8>> {
    lantern_deck_pdf::export(doc, &pdf_options(p, doc.slides.len())?).map_err(|e| EngineError::Other(e.to_string()))
}

/// The output extensions [`format_for_path`] maps to a writer of that format.
pub const WRITABLE_EXTENSIONS: &[&str] = &["ldeck", "pptx", "potx", "ppsx", "odp", "pdf", "png", "jpg", "jpeg", "gif", "txt", "md", "rtf"];

/// The format a file named `path` is written in, or `None` when its extension names no format
/// Lantern Deck writes (`.svg`, no extension …): [`format_for_path`] would save
/// those as native `.ldeck` bytes under the wrong name.
pub fn writable_format_for_path(path: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    WRITABLE_EXTENSIONS.contains(&ext.as_str()).then(|| format_for_path(path))
}

/// Animated GIF bytes for `doc` with the options in `p` (see [`crate::gif_export::GifOptions::from_params`]).
pub fn gif_bytes(doc: &Presentation, p: &Value) -> Result<Vec<u8>> {
    Ok(crate::gif_export::encode(doc, &crate::gif_export::GifOptions::from_params(p)?)?.bytes)
}

/// Video is an export format only. Keep video extensions out of the presentation save formats.
pub fn movie_format_for_path(path: &str) -> Option<&'static str> {
    match std::path::Path::new(path).extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("mp4") => Some("mp4"),
        Some(e) if e.eq_ignore_ascii_case("mov") => Some("mov"),
        _ => None,
    }
}

pub fn format_for_path(path: &str) -> &'static str {
    let l = path.to_ascii_lowercase();
    if l.ends_with(".pptx") {
        "pptx"
    } else if l.ends_with(".potx") {
        "potx"
    } else if l.ends_with(".ppsx") {
        "ppsx"
    } else if l.ends_with(".odp") {
        "odp"
    } else if l.ends_with(".png") {
        "png"
    } else if l.ends_with(".jpg") || l.ends_with(".jpeg") {
        "jpeg"
    } else if l.ends_with(".pdf") {
        "pdf"
    } else if l.ends_with(".gif") {
        "gif"
    } else if l.ends_with(".txt") || l.ends_with(".md") {
        "outline"
    } else if l.ends_with(".rtf") {
        "rtf"
    } else {
        lantern_deck_format::EXTENSION
    }
}

/// The active presentation is saved as it is now: no unsaved changes, and `path` (when given)
/// becomes its file. `file.save` calls it after writing; the web host bridge calls it once the
/// page has the bytes.
pub fn mark_saved(s: &mut Session, path: Option<String>) -> Result<()> {
    let st = s.doc_mut()?;
    st.saved_doc = st.doc.clone();
    if path.is_some() {
        st.path = path;
    }
    st.revision += 1;
    let uid = st.uid;
    s.discard_recovery(Some(uid));
    Ok(())
}

/// Complete a background save. When the document is still at the captured `revision` it is marked
/// saved and `true` is returned. When it changed while the file was being written, the file is
/// the document's all the same (a Save As to a new name, or a legacy file moved to its `.ldeck`
/// name, must not leave the document pointing at the old name): its path becomes `path`, it stays
/// unsaved, and `false` is returned.
pub fn finish_snapshot_save(s: &mut Session, uid: u64, revision: u64, path: String, id: &str, params: Value) -> bool {
    let Some(st) = s.active_or_inactive_mut(uid) else { return false };
    if st.revision != revision {
        st.path = Some(path);
        return false;
    }
    st.saved_doc = st.doc.clone();
    st.path = Some(path);
    st.revision += 1;
    s.discard_recovery(Some(uid));
    s.record_command(id, params);
    true
}

/// Record a successful background export for command replay.
pub fn finish_snapshot_export(s: &mut Session, params: Value) {
    s.record_command("file.export", params);
}

/// Record a template copy without changing the document's save state.
pub fn finish_snapshot_template(s: &mut Session, params: Value) {
    s.record_command("file.saveTemplate", params);
}

/// Report the first successful re-save to a document's own Open XML path.
/// Call before rebinding the document to the destination.
pub fn open_xml_resave_warning(s: &mut Session, uid: u64, path: &str) -> Option<&'static str> {
    if !matches!(writable_format_for_path(path), Some("pptx" | "potx" | "ppsx")) {
        return None;
    }
    let st = s.active_or_inactive_mut(uid)?;
    if st.path.as_deref() != Some(path) || st.warned_open_xml_resave {
        return None;
    }
    st.warned_open_xml_resave = true;
    Some(tr(Message::OpenXmlResaveWarning))
}

#[cfg(test)]
fn write_file(path: &str, bytes: &[u8]) -> Result<()> {
    write_cancellable(path, bytes, &|| false)
}

fn write_cancellable(path: &str, bytes: &[u8], cancelled: &dyn Fn() -> bool) -> Result<()> {
    crate::io::write_file_cancellable(path, bytes, true, cancelled).map_err(EngineError::Other)
}

/// The new native name of a path with a legacy extension.
pub fn migrated_native_path(path: &str) -> Option<String> {
    lantern_deck_format::has_legacy_extension(path)
        .then(|| std::path::Path::new(path).with_extension(lantern_deck_format::EXTENSION).to_string_lossy().into_owned())
}

/// Write native bytes. A plain Save of a file with a legacy name (`migrate`) goes to its `.ldeck`
/// sibling: a new file is published without replacing anything, and when the sibling exists the
/// save is refused unless `overwrite` says to replace it. An explicit path is honoured as given.
fn write_native_file(path: &str, bytes: &[u8], migrate: bool, overwrite: bool, cancelled: &dyn Fn() -> bool) -> Result<Value> {
    if migrate && let Some(new_path) = migrated_native_path(path) {
        crate::file_access::check_write(path).map_err(EngineError::Other)?;
        if std::path::Path::new(&new_path).exists() {
            if !overwrite {
                return Err(EngineError::Other(tr_format(Message::ValueAlreadyExistsSaveAgainToReplaceIt, &[&new_path])));
            }
            write_cancellable(&new_path, bytes, cancelled)?;
        } else {
            crate::io::write_file_cancellable(&new_path, bytes, false, cancelled)
                .map_err(|e| EngineError::Other(tr_format(Message::CouldntSaveAsValueChooseADestinationWith, &[&new_path, &e])))?;
        }
        return Ok(json!({"path": new_path, "bytes": bytes.len()}));
    }
    write_cancellable(path, bytes, cancelled)?;
    Ok(json!({"path": path, "bytes": bytes.len()}))
}

fn native_output_format(format: &str) -> bool {
    matches!(format, "ldeck" | "deckcraft" | "slidecraft" | "lantern-deck")
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").map(String::from).or_else(|| s.active().and_then(|d| d.path.clone()));
    let Some(path) = path else {
        s.ui_requests.push(crate::UiRequest::PickFile { purpose: "saveAs".into() });
        return Ok(json!({"needsPath": true}));
    };
    let st = s.doc()?;
    let uid = st.uid;
    let mut result = save_snapshot(&st.doc, &path, p)?;
    let saved = result.get("path").and_then(Value::as_str).unwrap_or(&path).to_owned();
    if let Some(warning) = open_xml_resave_warning(s, uid, &saved) {
        result["warning"] = json!(warning);
    }
    mark_saved(s, Some(saved))?;
    Ok(result)
}

/// The presentation format `file.save` / `file.saveAs` write to `path`.
/// PDF, markdown, RTF, GIF and images go through `file.export`, which leaves the document's
/// path and unsaved state alone. An unknown
/// `format`, or one that disagrees with the extension, is an error rather than bytes under a wrong name.
pub fn save_format_for(path: &str, format: Option<&str>) -> Result<&'static str> {
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let from_path = match ext.as_str() {
        "pptx" => Some("pptx"),
        "potx" => Some("potx"),
        "ppsx" => Some("ppsx"),
        "odp" => Some("odp"),
        "ldeck" | "deckcraft" | "slidecraft" => Some("ldeck"),
        "" => None,
        other => {
            return Err(bad(
                "file.save",
                tr_format(Message::UseExportToWriteValueFilesSaveSupports, &[&other]),
            ));
        }
    };
    let from_format = match format {
        None => None,
        Some("ldeck" | "deckcraft" | "slidecraft" | "lantern-deck") => Some("ldeck"),
        Some("pptx") => Some("pptx"),
        Some("potx") => Some("potx"),
        Some("ppsx") => Some("ppsx"),
        Some("odp") => Some("odp"),
        Some(other) => {
            return Err(bad("file.save", tr_format(Message::UnknownSaveFormatValueLdeckPptxPotxPpsx, &[&other])));
        }
    };
    match (from_path, from_format) {
        (Some(a), Some(b)) if a != b => Err(bad("file.save", tr_format(Message::TheFileNameSaysValueButTheFormat, &[&a, &b]))),
        (Some(a), _) | (None, Some(a)) => Ok(a),
        (None, None) => Ok("ldeck"),
    }
}

pub use lantern_deck_odp::SAVE_LOSSES as ODP_SAVE_LOSSES;

/// Check and encode a presentation save, including saves handled by a document host.
pub fn confirmed_save_bytes(doc: &Presentation, format: &str, allow_lossy: bool) -> Result<Vec<u8>> {
    if format == "odp" && !allow_lossy {
        return Err(bad("file.save", tr_format(Message::ODPMaySimplifyOrOmitTheFeaturesBelow, &[&ODP_SAVE_LOSSES.join("\n- ")])));
    }
    save_bytes(doc, format)
}

/// Encode and write a captured presentation using the same writer as `file.save`.
pub fn save_snapshot(doc: &Presentation, path: &str, p: &Value) -> Result<Value> {
    save_snapshot_cancellable(doc, path, p, &|| false)
}

pub fn save_snapshot_cancellable(doc: &Presentation, path: &str, p: &Value, cancelled: &dyn Fn() -> bool) -> Result<Value> {
    check_cancelled(cancelled)?;
    let format = save_format_for(path, str_param(p, "format"))?;
    let bytes = confirmed_save_bytes(doc, format, bool_or(p, "allowLossy", false))?;
    check_cancelled(cancelled)?;
    if native_output_format(format) {
        return write_native_file(path, &bytes, str_param(p, "path").is_none(), bool_or(p, "overwrite", false), cancelled);
    }
    write_cancellable(path, &bytes, cancelled)?;
    let mut result = json!({"path": path, "bytes": bytes.len()});
    if format == "odp" {
        result["possibleLosses"] = json!(ODP_SAVE_LOSSES);
    }
    Ok(result)
}

fn save_as(s: &mut Session, p: &Value) -> Result<Value> {
    if str_param(p, "path").is_none() {
        s.ui_requests.push(crate::UiRequest::PickFile { purpose: "saveAs".into() });
        return Ok(json!({"needsPath": true}));
    }
    save(s, p)
}

/// Write an Open XML template copy of the captured presentation.
pub fn save_template_snapshot(doc: &Presentation, path: &str) -> Result<Value> {
    save_snapshot(doc, path, &json!({"format": "potx"}))
}

fn save_template(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(path) = str_param(p, "path") else {
        s.ui_requests.push(crate::UiRequest::PickFile { purpose: "saveTemplate".into() });
        return Ok(json!({"needsPath": true}));
    };
    save_template_snapshot(&s.doc()?.doc, path)
}

fn save_bytes_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let format = str_param(p, "format").unwrap_or(lantern_deck_format::EXTENSION);
    let bytes = save_bytes(&s.doc()?.doc, format)?;
    Ok(json!({"data": base64_encode(&bytes), "bytes": bytes.len()}))
}

/// `scale` for rendering `doc`'s slides to an image: within 0.01–16, and small enough that the
/// slide fits the renderer's largest picture ([`lantern_deck_render::MAX_SIDE`]). Past that the
/// renderer clips, so a 4× export of a 4032 pt slide came out cropped to its first 16,000 pixels.
pub fn image_scale(doc: &Presentation, scale: f64) -> f64 {
    let scale = if scale.is_finite() { scale.clamp(0.01, 16.0) } else { 1.0 };
    let longest = doc.slide_size.width.max(doc.slide_size.height).max(1.0);
    scale.min(f64::from(lantern_deck_render::MAX_SIDE) / longest)
}

/// Render slide `index` (current when absent) to PNG bytes.
pub fn render_png(doc: &Presentation, index: usize, scale: f64, edit: bool) -> (Vec<u8>, u32, u32) {
    render_png_with(doc, index, scale, edit, false)
}

/// [`render_png`]; `transparent` leaves the slide background out (#784).
pub fn render_png_with(doc: &Presentation, index: usize, scale: f64, edit: bool, transparent: bool) -> (Vec<u8>, u32, u32) {
    let scale = image_scale(doc, scale);
    let opts = lantern_deck_render::RenderOpts { scale, edit, transparent_background: transparent, ..Default::default() };
    let img = lantern_deck_render::render_slide(doc, index, &opts);
    (img.to_png_at(lantern_deck_render::dpi_for_scale(scale)), img.width, img.height)
}

fn finite_scale(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(0.01, 16.0) } else { 1.0 }
}

fn picture_bytes(img: &lantern_deck_render::Image, format: &str, scale: f64) -> Vec<u8> {
    let dpi = lantern_deck_render::dpi_for_scale(scale);
    if format == "png" { img.to_png_at(dpi) } else { img.to_jpeg_at(92, Some(dpi)) }
}

fn render(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let i = opt_usize_param(p, "slide", "file.render")?.unwrap_or(st.selection.slide);
    if i >= st.doc.slides.len() {
        return Err(bad("file.render", tr_format(Message::NoSlideAtIndex, &[&i])));
    }
    let (png, w, h) = render_png_with(&st.doc, i, f64_or(p, "scale", 1.0), bool_or(p, "edit", false), bool_or(p, "transparentBackground", false));
    Ok(json!({"png": base64_encode(&png), "width": w, "height": h}))
}

/// The colour the slide is drawn with at one point: what the Eyedropper takes.
fn color_at(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let i = opt_usize_param(p, "slide", "slide.colorAt")?.unwrap_or(st.selection.slide);
    if i >= st.doc.slides.len() {
        return Err(bad("slide.colorAt", tr_format(Message::NoSlideAtIndex, &[&i])));
    }
    let coord = |key: &str| {
        p.get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad("slide.colorAt", tr_format(Message::ValueANumberInSlideUnitsIsRequired, &[&key])))
    };
    let (x, y) = (coord("x")?, coord("y")?);
    let scale = f64_or(p, "scale", 2.0).clamp(0.01, 16.0);
    let img = lantern_deck_render::render_slide(&st.doc, i, &lantern_deck_render::RenderOpts { scale, ..Default::default() });
    let (px, py) = (x * scale, y * scale);
    let inside = px >= 0.0 && py >= 0.0 && px < f64::from(img.width) && py < f64::from(img.height);
    let [r, g, b, a] =
        img.straight_at(px as u32, py as u32).filter(|_| inside).ok_or_else(|| bad("slide.colorAt", tr(Message::ThePointIsOutsideTheSlide)))?;
    Ok(json!({"color": format!("{r:02X}{g:02X}{b:02X}"), "alpha": a, "x": x, "y": y}))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    export_controlled(s, p, None)
}

pub(crate) fn export_controlled(s: &mut Session, p: &Value, control: Option<&mut lantern_deck_pdf::ExportControl<'_>>) -> Result<Value> {
    let st = s.doc()?;
    export_snapshot_inner(&st.doc, st.selection.slide, p, control, &|| false)
}

/// Export a captured presentation, including the slide selected when export was requested.
pub fn export_snapshot(doc: &Presentation, current: usize, p: &Value) -> Result<Value> {
    export_snapshot_inner(doc, current, p, None, &|| false)
}

pub fn export_snapshot_cancellable(doc: &Presentation, current: usize, p: &Value, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<Value> {
    let mut progress = |_, _| {};
    let mut control = lantern_deck_pdf::ExportControl {
        is_cancelled: cancelled,
        progress: &mut progress,
        max_workers: lantern_deck_pdf::ExportControl::available_workers(),
    };
    export_snapshot_inner(doc, current, p, Some(&mut control), cancelled)
}

fn export_snapshot_inner(
    doc: &Presentation,
    current: usize,
    p: &Value,
    control: Option<&mut lantern_deck_pdf::ExportControl<'_>>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value> {
    check_cancelled(cancelled)?;
    let path = str_param(p, "path").ok_or_else(|| bad("file.export", tr(Message::MissingPath)))?.to_string();
    let format = str_param(p, "format").or_else(|| movie_format_for_path(&path)).unwrap_or_else(|| format_for_path(&path));
    let scale = finite_scale(f64_or(p, "scale", 2.0));
    let transparent = bool_or(p, "transparentBackground", false);
    if transparent && format != "png" {
        return Err(bad("file.export", tr_format(Message::ATransparentBackgroundIsForPNGExportNot, &[&format])));
    }
    match format {
        "png" | "jpeg" | "jpg" => {
            let slides: Vec<usize> = match opt_usize_param(p, "slide", "file.export")? {
                Some(i) => vec![i],
                None if bool_or(p, "all", false) => (0..doc.slides.len()).collect(),
                None => vec![current],
            };
            // Every slide checked before any file is written, so a bad index leaves nothing behind.
            if let Some(i) = slides.iter().find(|i| **i >= doc.slides.len()) {
                return Err(bad("file.export", tr_format(Message::NoSlideAtIndex, &[&i])));
            }
            let scale = image_scale(doc, scale);
            let mut written = vec![];
            for (k, i) in slides.iter().enumerate() {
                check_cancelled(cancelled)?;
                let img = lantern_deck_render::render_slide(
                    doc,
                    *i,
                    &lantern_deck_render::RenderOpts { scale, transparent_background: transparent, ..Default::default() },
                );
                let bytes = picture_bytes(&img, format, scale);
                let out = if slides.len() == 1 {
                    path.clone()
                } else {
                    let pth = std::path::Path::new(&path);
                    let stem = pth.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "Slide".into());
                    let ext = pth.extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format.to_owned());
                    pth.with_file_name(format!("{stem}{}.{ext}", k + 1)).to_string_lossy().to_string()
                };
                check_cancelled(cancelled)?;
                // Say which slides made it when one can't be written (disk full part-way).
                write_cancellable(&out, &bytes, cancelled)
                    .map_err(|e| if written.is_empty() { e } else { EngineError::Other(tr_format(Message::ValueSlidesValueWereWritten, &[&e, &k])) })?;
                written.push(out);
            }
            Ok(json!({"files": written}))
        }
        "pdf" => {
            let pdf_cancelled = control.as_ref().map(|control| control.is_cancelled);
            let bytes = match control {
                Some(control) => {
                    let opts = pdf_options(p, doc.slides.len())?;
                    lantern_deck_pdf::export_with_control(doc, &opts, control).map_err(|e| EngineError::Other(e.to_string()))?
                }
                None => pdf_bytes(doc, p)?,
            };
            let is_cancelled = || cancelled() || pdf_cancelled.is_some_and(|check| check());
            write_cancellable(&path, &bytes, &is_cancelled).map_err(|error| {
                if is_cancelled() {
                    EngineError::Other(lantern_deck_pdf::PdfError::Cancelled.to_string())
                } else {
                    error
                }
            })?;
            Ok(json!({"path": path, "bytes": bytes.len()}))
        }
        "gif" => {
            // `slides` may be a range, as for PDF ("1-3,5").
            let mut gp = p.clone();
            if let Some(text) = p.get("slides").and_then(Value::as_str) {
                gp["slides"] = json!(parse_slide_range(text, doc.slides.len())?);
            }
            let out = crate::gif_export::encode_cancellable(doc, &crate::gif_export::GifOptions::from_params(&gp)?, cancelled)?;
            check_cancelled(cancelled)?;
            write_cancellable(&path, &out.bytes, cancelled)?;
            Ok(json!({
                "path": path,
                "bytes": out.bytes.len(),
                "frames": out.frames,
                "width": out.width,
                "height": out.height,
                "secondsPerSlide": f64::from(out.delay_cs) / 100.0,
            }))
        }
        #[cfg(not(target_arch = "wasm32"))]
        "mp4" | "mov" => {
            let mut options = p.clone();
            if let Some(text) = p.get("slides").and_then(Value::as_str) {
                options["slides"] = json!(parse_slide_range(text, doc.slides.len())?);
            }
            let bytes = crate::video_export::encode(doc, &options, format == "mov", cancelled)?;
            check_cancelled(cancelled)?;
            write_cancellable(&path, &bytes, cancelled)?;
            Ok(json!({"path": path, "bytes": bytes.len()}))
        }
        format if native_output_format(format) => {
            let bytes = save_bytes(doc, format)?;
            check_cancelled(cancelled)?;
            write_native_file(&path, &bytes, false, false, cancelled)
        }
        "pptx" | "potx" | "ppsx" | "odp" | "outline" | "txt" | "rtf" => {
            let bytes = save_bytes(doc, format)?;
            check_cancelled(cancelled)?;
            write_cancellable(&path, &bytes, cancelled)?;
            Ok(json!({"path": path, "bytes": bytes.len()}))
        }
        other => Err(bad("file.export", tr_format(Message::UnknownFormat, &[&other]))),
    }
}

/// File › Info: what the Info page shows about the active presentation.
fn info(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.doc()?;
    let doc = &st.doc;
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = st.path.as_deref().and_then(crate::io::file_len);
    #[cfg(target_arch = "wasm32")]
    let bytes: Option<u64> = None;
    Ok(json!({
        "title": st.title(),
        "path": st.path,
        "format": st.path.as_deref().map(format_for_path),
        "dirty": st.is_dirty(),
        "slides": doc.slides.len(),
        "hiddenSlides": doc.slides.iter().filter(|sl| sl.hidden).count(),
        "sections": doc.sections.len(),
        "bytes": bytes,
        "properties": serde_json::to_value(&doc.props).unwrap_or_default(),
    }))
}

fn close(s: &mut Session, _p: &Value) -> Result<Value> {
    if let Some(i) = s.active_index() {
        s.close_document(i);
    }
    ok()
}

fn properties(s: &mut Session, p: &Value) -> Result<Value> {
    let fields = ["title", "subject", "author", "keywords", "comments", "category", "company"];
    if fields.iter().any(|f| p.get(*f).is_some()) {
        s.edit(|doc, _| {
            let pr = &mut doc.props;
            for f in fields {
                if let Some(v) = str_param(p, f) {
                    let slot = match f {
                        "title" => &mut pr.title,
                        "subject" => &mut pr.subject,
                        "author" => &mut pr.author,
                        "keywords" => &mut pr.keywords,
                        "comments" => &mut pr.comments,
                        "category" => &mut pr.category,
                        _ => &mut pr.company,
                    };
                    *slot = v.to_string();
                }
            }
            Ok(())
        })?;
    }
    Ok(serde_json::to_value(&s.doc()?.doc.props).unwrap_or_default())
}

fn revert(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.doc_mut()?;
    st.doc = st.saved_doc.clone();
    st.history = crate::History { limit: st.history.limit, ..Default::default() };
    st.revision += 1;
    ok()
}

fn next_window(s: &mut Session, p: &Value) -> Result<Value> {
    let n = s.documents().len();
    if n == 0 {
        return ok();
    }
    let i = usize_param(p, "index").unwrap_or_else(|| (s.active_index().unwrap_or(0) + 1) % n);
    s.set_active(i.min(n - 1));
    ok()
}

fn recovery_dir(s: &Session) -> Result<std::path::PathBuf> {
    s.recovery_dir.clone().ok_or_else(|| EngineError::Other(tr(Message::NoRecoveryFolderIsSet).into()))
}

fn recovery_save(s: &mut Session, _p: &Value) -> Result<Value> {
    let dir = recovery_dir(s)?;
    Ok(json!({"written": crate::recovery::save(s, &dir)?}))
}

fn recovery_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let dir = recovery_dir(s)?;
    Ok(Value::Array(
        crate::recovery::list(&dir)
            .into_iter()
            .map(|(uid, mut m)| {
                if let Some(o) = m.as_object_mut() {
                    o.insert("uid".into(), json!(uid));
                }
                m
            })
            .collect(),
    ))
}

fn recovery_open(s: &mut Session, _p: &Value) -> Result<Value> {
    let dir = recovery_dir(s)?;
    Ok(json!({"opened": crate::recovery::open(s, &dir)?}))
}

fn recovery_discard(s: &mut Session, p: &Value) -> Result<Value> {
    recovery_dir(s)?;
    match p.get("uid").and_then(Value::as_u64) {
        Some(uid) => s.discard_recovery(Some(uid)),
        None => s.discard_session_recovery(),
    }
    ok()
}

#[cfg(test)]
#[path = "color_at_tests.rs"]
mod color_at_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::json;

    use super::{export_snapshot_cancellable, parse_slide_range, read_presentation_file, write_file};
    use crate::Session;
    use crate::i18n::{Message, tr};

    #[test]
    fn broad_and_repeated_slide_ranges_expand_once() {
        // 200 copies of a 100,000-slide range: each index once, in order, without a scan per index.
        let text = vec!["1-100000"; 200].join(",");
        let v = parse_slide_range(&text, 100_000).unwrap();
        assert_eq!(v.len(), 100_000);
        assert!(v.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(parse_slide_range("3, 1-3, 2", 3).unwrap(), vec![2, 0, 1]);
    }

    #[test]
    fn slide_range_rejects_plus_sign() {
        assert!(parse_slide_range("+2", 3).is_err());
        assert!(parse_slide_range("+1-+3", 3).is_err());
        assert_eq!(parse_slide_range("1-3", 3).unwrap(), vec![0, 1, 2]);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lantern-deck-write-file-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cancelled_movie_export_does_not_publish() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = scratch("cancel-movie");
        let path = dir.join("movie.mp4");
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        session.execute("transition.set", &json!({"index": 1, "kind": "fade", "duration": 400})).unwrap();
        let doc = &session.doc().unwrap().doc;
        let checks = AtomicUsize::new(0);
        let params = json!({"path": path, "width": 64, "secondsPerSlide": 1.0});
        let result = export_snapshot_cancellable(doc, 0, &params, &|| checks.fetch_add(1, Ordering::Relaxed) >= 4);
        assert!(result.is_err());
        assert!(checks.load(Ordering::Relaxed) >= 5, "cancellation was checked during the export");
        assert!(!path.exists());
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn template_copy_keeps_the_document_path_and_unsaved_changes() {
        let dir = scratch("template-copy");
        let native = dir.join("slides.ldeck");
        let template = dir.join("slides.POTX");
        let mut session = Session::with_new();
        session.execute("file.saveAs", &json!({"path": native})).unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        let revision = session.active().unwrap().revision;
        assert!(session.execute("file.saveTemplate", &json!({"path": dir.join("wrong.ldeck")})).is_err());
        assert!(!dir.join("wrong.ldeck").exists());
        session.execute("file.saveTemplate", &json!({"path": template})).unwrap();
        let active = session.active().unwrap();
        assert_eq!(active.path.as_deref(), native.to_str());
        assert_eq!(active.revision, revision);
        assert!(active.is_dirty());
        let mut package = zip::ZipArchive::new(std::fs::File::open(&template).unwrap()).unwrap();
        let types = std::io::read_to_string(package.by_name("[Content_Types].xml").unwrap()).unwrap();
        assert!(types.contains("presentationml.template.main+xml"));
        drop(package);
        let saved = read_presentation_file(template.to_str().unwrap()).unwrap();
        assert_eq!(saved.doc.slides.len(), active.doc.slides.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pptx_resave_warns_once_per_open_document() {
        let dir = scratch("pptx-resave");
        let path = dir.join("slides.PPTX");
        let mut session = Session::with_new();
        let first = session.execute("file.saveAs", &json!({"path": path})).unwrap();
        assert!(first.get("warning").is_none());
        session.execute("file.close", &json!({})).unwrap();
        for _ in 0..2 {
            session.execute("file.open", &json!({"path": path})).unwrap();
            session.execute("slide.new", &json!({})).unwrap();
            let saved = session.execute("file.save", &json!({})).unwrap();
            assert_eq!(saved["warning"], tr(Message::OpenXmlResaveWarning));
            assert!(!session.active().unwrap().is_dirty());
            let saved_again = session.execute("file.save", &json!({})).unwrap();
            assert!(saved_again.get("warning").is_none());
            session.execute("file.close", &json!({})).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_file_does_not_touch_a_predictable_saving_sibling() {
        let dir = scratch("sibling");
        let dest = dir.join("deck.deckcraft");
        let dest_str = dest.to_str().unwrap();
        std::fs::write(&dest, b"old").unwrap();
        std::fs::write(dir.join("deck.deckcraft.saving"), b"precious").unwrap();
        write_file(dest_str, b"new").unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("deck.deckcraft.saving")).unwrap(), b"precious");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 2, "no temporary file may be left behind: {names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_file_failed_rename_keeps_destination_and_cleans_up() {
        let dir = scratch("failed");
        let dest = dir.join("target");
        std::fs::create_dir(&dest).unwrap();
        assert!(write_file(dest.to_str().unwrap(), b"new").is_err());
        assert!(dest.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_migrates_a_legacy_presentation_without_replacing_either_file() {
        let legacy = include_bytes!("../../../format/tests/golden/deck.deckcraft");
        let dir = scratch("native-migration");
        let old = dir.join("talk.DECKCRAFT");
        let new = dir.join("talk.ldeck");
        let old_path = old.to_str().unwrap();
        let new_path = new.to_str().unwrap();
        std::fs::write(&old, legacy).unwrap();
        let mut session = Session::new();
        session.execute("file.open", &json!({"path": old_path})).unwrap();
        let slide_count = session.doc().unwrap().doc.slides.len();
        session.execute("slide.new", &json!({})).unwrap();

        std::fs::write(&new, b"existing presentation").unwrap();
        assert!(session.execute("file.save", &json!({})).is_err());
        assert!(session.active().unwrap().is_dirty());
        assert_eq!(session.active().unwrap().path.as_deref(), Some(old_path));
        assert_eq!(std::fs::read(&new).unwrap(), b"existing presentation");
        std::fs::remove_file(&new).unwrap();

        let result = session.execute("file.save", &json!({})).unwrap();
        assert_eq!(result["path"], new_path);
        assert_eq!(session.active().unwrap().path.as_deref(), Some(new_path));
        assert_eq!(std::fs::read(&old).unwrap().as_slice(), legacy);
        let bytes = std::fs::read(&new).unwrap();
        assert!(bytes.windows(b"application/x-lantern-deck".len()).take(200).any(|w| w == b"application/x-lantern-deck"));
        let reopened = read_presentation_file(new_path).unwrap();
        assert!(reopened.damaged.is_empty());
        assert_eq!(reopened.doc.slides.len(), slide_count + 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_a_legacy_file_again_replaces_its_sibling_only_when_asked() {
        let legacy = include_bytes!("../../../format/tests/golden/deck.deckcraft");
        let dir = scratch("legacy-twice");
        let old = dir.join("old.deckcraft");
        let new = dir.join("old.ldeck");
        let (old_path, new_path) = (old.to_str().unwrap(), new.to_str().unwrap());
        std::fs::write(&old, legacy).unwrap();
        let mut session = Session::new();
        session.execute("file.open", &json!({"path": old_path})).unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        // The first save migrates; reopening the old file from Recent and saving again meets the sibling.
        assert_eq!(session.execute("file.save", &json!({})).unwrap()["path"], new_path);
        let migrated = std::fs::read(&new).unwrap();
        session.execute("file.close", &json!({})).unwrap();
        session.execute("file.open", &json!({"path": old_path})).unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        let refused = session.execute("file.save", &json!({})).unwrap_err().to_string();
        assert!(refused.contains("already exists"), "{refused}");
        assert!(session.active().unwrap().is_dirty());
        assert_eq!(session.active().unwrap().path.as_deref(), Some(old_path));
        assert_eq!(std::fs::read(&new).unwrap(), migrated, "nothing was replaced");
        // Told to replace it, the save goes through and the document now lives at the new name.
        let result = session.execute("file.save", &json!({"overwrite": true})).unwrap();
        assert_eq!(result["path"], new_path);
        assert_ne!(std::fs::read(&new).unwrap(), migrated);
        assert!(!session.active().unwrap().is_dirty());
        assert_eq!(session.active().unwrap().path.as_deref(), Some(new_path));
        assert_eq!(std::fs::read(&old).unwrap().as_slice(), legacy, "the legacy file is never touched");
        let reopened = read_presentation_file(new_path).unwrap();
        assert_eq!(reopened.doc.slides.len(), session.active().unwrap().doc.slides.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_explicit_legacy_save_as_is_written_where_it_was_asked() {
        let dir = scratch("legacy-save-as");
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        let other = dir.join("other.deckcraft");
        let result = session.execute("file.saveAs", &json!({"path": other.to_str().unwrap()})).unwrap();
        assert_eq!(result["path"], other.to_str().unwrap());
        assert!(other.exists() && !dir.join("other.ldeck").exists());
        // Even when the .ldeck sibling exists, an explicit name is the one written.
        std::fs::write(dir.join("other.ldeck"), b"sibling").unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        session.execute("file.saveAs", &json!({"path": other.to_str().unwrap()})).unwrap();
        assert_eq!(std::fs::read(dir.join("other.ldeck")).unwrap(), b"sibling");
        assert!(read_presentation_file(other.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod snapshot_save_tests {
    use super::*;

    #[test]
    fn save_completion_marks_saved_only_for_the_matching_revision_but_always_moves_the_path() {
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        let st = session.active().unwrap();
        let (uid, revision) = (st.uid, st.revision);
        session.execute("slide.new", &json!({})).unwrap();
        assert!(!finish_snapshot_save(&mut session, uid, revision, "older.deckcraft".into(), "file.saveAs", json!({})));
        let st = session.active().unwrap();
        assert!(st.is_dirty());
        // The file was written, so the document points at it, but it stays unsaved: the next Save finds it.
        assert_eq!(st.path.as_deref(), Some("older.deckcraft"));

        let current = st.revision;
        session.execute("file.new", &json!({})).unwrap();
        let other = session.active().unwrap().uid;
        assert!(finish_snapshot_save(&mut session, uid, current, "current.deckcraft".into(), "file.saveAs", json!({})));
        assert_eq!(session.active().unwrap().uid, other);
        let saved = session.documents().iter().find(|st| st.uid == uid).unwrap();
        assert_eq!(saved.path.as_deref(), Some("current.deckcraft"));
        assert!(!saved.is_dirty());
    }

    #[test]
    fn odp_round_trips_through_save_bytes_and_open_checked() {
        let mut session = Session::with_new();
        assert!(session.execute("insert.textBox", &json!({"text": "ODP Engine Test"})).is_ok());
        let doc = session.active().unwrap().doc.clone();
        assert_eq!(writable_format_for_path("deck.odp"), Some("odp"));
        let bytes = save_bytes(&doc, "odp").unwrap();
        let (reopened, damage) = open_checked("deck.odp", &bytes).unwrap();
        assert!(damage.is_empty());
        assert_eq!(reopened.slides.len(), 1);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn odp_save_as_reports_losses_and_reopens_at_the_saved_path() {
        let dir = std::env::temp_dir().join(format!("lantern-deck-save-odp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("presentation.ODP");
        let name = path.to_str().unwrap();
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        let refusal = session.execute("file.saveAs", &json!({"path": name})).unwrap_err().to_string();
        assert!(ODP_SAVE_LOSSES.iter().all(|loss| refusal.contains(*loss)));
        assert!(!path.exists());
        assert!(session.doc().unwrap().is_dirty());
        let result = session.execute("file.saveAs", &json!({"path": name, "allowLossy": true})).unwrap();
        assert_eq!(result["possibleLosses"], json!(ODP_SAVE_LOSSES));
        assert!(!session.doc().unwrap().is_dirty());
        assert_eq!(session.doc().unwrap().path.as_deref(), Some(name));
        let mut reopened = Session::new();
        reopened.execute("file.open", &json!({"path": name})).unwrap();
        assert_eq!(reopened.doc().unwrap().path.as_deref(), Some(name));
        assert_eq!(reopened.doc().unwrap().doc.slides.len(), 2);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}

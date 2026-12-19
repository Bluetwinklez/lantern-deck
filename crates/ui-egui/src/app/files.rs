// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use std::fmt::Write as _;
use std::path::{Component, Path, Prefix};

use crate::i18n::{Message, tr, tr_format};
use super::{
    FilePlace, FilePurpose, FileTarget, InboxEvent, LocatedPlace, PendingFile, RECENT_MAX, SlideApp, Target, UiRequest, Value, ViewMode, dialogs,
    json, media,
};

/// Make a file URL while preserving the path's separators, drive or UNC authority.
pub(crate) fn file_url(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    // Browsers normalize ".." lexically, which can change the target past a symlink.
    let path = if path.components().any(|part| part == Component::ParentDir) { path.canonicalize().ok()? } else { path };
    let mut url = String::from("file://");
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                    url.push('/');
                    url.push(char::from(drive));
                    url.push(':');
                }
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                    encode_url_segment(&mut url, server.as_encoded_bytes());
                    url.push('/');
                    encode_url_segment(&mut url, share.as_encoded_bytes());
                }
                _ => return None,
            },
            Component::RootDir => url.push('/'),
            Component::Normal(segment) => {
                if !url.ends_with('/') {
                    url.push('/');
                }
                encode_url_segment(&mut url, segment.as_encoded_bytes());
            }
            Component::CurDir | Component::ParentDir => return None,
        }
    }
    Some(url)
}

fn encode_url_segment(url: &mut String, bytes: &[u8]) {
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
}

#[derive(Default)]
pub(crate) struct PrintPreviews(Vec<std::path::PathBuf>);

impl PrintPreviews {
    fn create(&mut self, title: &str) -> std::io::Result<std::path::PathBuf> {
        self.create_in(&std::env::temp_dir(), title)
    }

    fn create_in(&mut self, base: &std::path::Path, title: &str) -> std::io::Result<std::path::PathBuf> {
        let dir = create_private_print_dir(base)?;
        self.0.push(dir.clone());
        let safe: String = title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
        Ok(dir.join(format!("{safe} (print).pdf")))
    }

    pub(super) fn discard(&mut self, path: &std::path::Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir_all(dir);
            self.0.retain(|owned| owned != dir);
        }
    }

    pub(crate) fn cleanup(&mut self) {
        for dir in self.0.drain(..) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl Drop for PrintPreviews {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn create_private_print_dir(base: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    for _ in 0..128 {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("lantern-deck-print-{}-{id}", std::process::id()));
        #[cfg(unix)]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(not(unix))]
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "could not allocate a unique print preview directory"))
}

fn purpose_of(purpose: &str) -> FilePurpose {
    match purpose {
        "open" => FilePurpose::Open,
        "picture" => FilePurpose::Picture,
        "audio" => FilePurpose::Audio,
        "video" => FilePurpose::Video,
        _ => FilePurpose::Infer,
    }
}

pub(super) fn save_picker_extension(format: &str) -> &'static str {
    match format {
        "pptx" => "pptx",
        "potx" => "potx",
        "ppsx" => "ppsx",
        "odp" => "odp",
        _ => "ldeck",
    }
}

fn is_presentation_name(lower: &str) -> bool {
    lower.ends_with(".ldeck")
        || lower.ends_with(".deckcraft")
        || lower.ends_with(".slidecraft")
        || lower.ends_with(".pptx")
        || lower.ends_with(".potx")
        || lower.ends_with(".ppsx")
        || lower.ends_with(".ppt")
        || lower.ends_with(".pot")
        || lower.ends_with(".pps")
        || lower.ends_with(".odp")
}

/// File → Open keeps the requested operation: a presentation opens, an outline becomes slides.
fn open_command(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if is_presentation_name(&lower) {
        Some("file.openBytes")
    } else if lower.ends_with(".txt") || lower.ends_with(".md") || lower.ends_with(".rtf") {
        Some("slide.fromOutline")
    } else {
        None
    }
}

/// A drop has no requested operation, so the name and bytes decide: a presentation opens,
/// then a recognised picture, sound or video is inserted, then an outline becomes slides.
fn infer_command(name: &str, bytes: &[u8]) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if is_presentation_name(&lower) {
        return Some("file.openBytes");
    }
    let ct = lantern_deck_engine::cmd::insert::content_type(name, bytes);
    if ct.starts_with("image/") {
        Some("insert.picture")
    } else if ct.starts_with("audio/") {
        Some("insert.audio")
    } else if ct.starts_with("video/") {
        Some("insert.video")
    } else if lower.ends_with(".txt") || lower.ends_with(".md") || lower.ends_with(".rtf") {
        Some("slide.fromOutline")
    } else {
        None
    }
}

pub(super) fn command_for(purpose: FilePurpose, name: &str, bytes: &[u8]) -> Result<&'static str, String> {
    let cmd = match purpose {
        FilePurpose::Picture => Some("insert.picture"),
        FilePurpose::Audio => Some("insert.audio"),
        FilePurpose::Video => Some("insert.video"),
        FilePurpose::ChangePicture => lantern_deck_engine::cmd::insert::content_type(name, bytes).starts_with("image/").then_some("picture.change"),
        FilePurpose::Open => open_command(name),
        FilePurpose::Infer => infer_command(name, bytes),
    };
    cmd.ok_or_else(|| format!("{name}: Lantern Deck can't open this kind of file"))
}

fn picked_file_params(path: &str, bytes: &[u8]) -> Value {
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    json!({"name": name, "data": lantern_deck_engine::cmd::base64_encode(bytes)})
}

impl SlideApp {
    /// Does this recent path exist on disk? Probed once per path per session and only on
    /// desktop (the web build has no file system to ask): a stat on a dead network share can
    /// block for seconds, so it must not repeat on every frame. A stale answer is harmless —
    /// opening still tries and reports, and a successful open re-probes.
    pub fn recent_exists(&mut self, path: &str) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            true
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(ok) = self.recent_checked.get(path) {
                return *ok;
            }
            // A stat on a dead network location (UNC share, URL) can block for the OS timeout,
            // so remote-looking paths are never probed: they stay unmarked and are judged when
            // opened. A disconnected mapped drive would still stall once — accepted.
            if path.starts_with("\\\\") || path.contains("://") {
                return true;
            }
            let ok = std::path::Path::new(path).is_file();
            self.record_recent_probe(path.to_string(), ok);
            ok
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn record_recent_probe(&mut self, path: String, exists: bool) {
        if self.recent_checked.len() > 64 {
            let live: std::collections::HashSet<&String> = self.ui.recent.iter().collect();
            self.recent_checked.retain(|p, _| live.contains(p));
        }
        self.recent_checked.insert(path, exists);
    }

    /// Drop a path from the Recent list (its file is gone or the user asked for it).
    pub fn forget_recent(&mut self, path: &str) {
        self.ui.recent.retain(|p| p != path);
        self.recent_checked.remove(path);
        self.invalidate_recent_probe(path);
    }

    /// File › Close and Ctrl+W: closes the active presentation, asking first when it has unsaved
    /// changes (Save, Don't Save, Cancel), as PowerPoint does.
    pub fn close_presentation(&mut self) {
        match self.session.active() {
            None => {}
            Some(d) if d.is_dirty() => {
                let mut dialog = dialogs::Dialog::new("close");
                dialog.fields.insert("uid".into(), d.uid.to_string());
                self.dialog = Some(dialog);
            }
            Some(_) => {
                let _ = self.run("file.close", json!({}));
            }
        }
    }

    /// The file name a save or export suggests: the presentation's title with `ext`.
    fn suggested_name(&self, ext: &str) -> String {
        let name = self.session.active().map(|d| d.title()).unwrap_or_else(|| "Presentation".into());
        format!("{name}.{ext}")
    }

    /// Exports the active presentation as `fmt` (`pdf`, `png`, `pngAll`, `jpeg`, `jpegAll`, `pptx`,
    /// `lantern-deck`, `outline`) through `file.export`: the save picker on the desktop, a download
    /// on the web. `extra` adds `file.export` params (the PDF's layout, slides…). The
    /// presentation keeps its own file. Returns whether export was queued, written or handed over.
    pub fn export_as(&mut self, fmt: &str, extra: Value) -> bool {
        let Some(slide) = self.session.active().map(|d| d.selection.slide) else { return false };
        let (ext, format, all) = match fmt {
            "pdf" => ("pdf", "pdf", false),
            "png" => ("png", "png", false),
            "pngAll" => ("png", "png", true),
            "jpeg" | "jpg" => ("jpg", "jpeg", false),
            "jpegAll" => ("jpg", "jpeg", true),
            "pptx" => ("pptx", "pptx", false),
            "odp" => ("odp", "odp", false),
            "outline" | "txt" => ("txt", "outline", false),
            "rtf" => ("rtf", "rtf", false),
            "ldeck" | "deckcraft" | "slidecraft" | "lantern-deck" => ("ldeck", "ldeck", false),
            "gif" => ("gif", "gif", false),
            #[cfg(not(target_arch = "wasm32"))]
            "mp4" => ("mp4", "mp4", false),
            #[cfg(not(target_arch = "wasm32"))]
            "mov" => ("mov", "mov", false),
            other => {
                self.set_status(tr_format(Message::LanternDeckCantExport, &[&other]));
                return false;
            }
        };
        let suggested = self.suggested_name(ext);
        if let Some(pick) = self.services.pick_save.as_mut() {
            let Some(path) = pick(&suggested) else { return false };
            let mut params = json!({"path": path, "format": format, "all": all});
            if let (Some(o), Some(x)) = (params.as_object_mut(), extra.as_object()) {
                o.extend(x.clone());
            }
            if self.background_enabled() {
                return self.begin_file_write("file.export", params, super::background::AfterSave::Stay, None).is_ok();
            }
            return match self.run("file.export", params) {
                Ok(result) => {
                    let saved = result.get("path").and_then(Value::as_str).unwrap_or(&path);
                    self.set_status(tr_format(Message::Exported, &[&saved]));
                    true
                }
                Err(_) => false,
            };
        }
        let Some(doc) = self.session.active().map(|d| d.doc.clone()) else { return false };
        let bytes = match format {
            "png" | "jpeg" => {
                // Every slide for "all slides", one download each, named like the desktop export (#64).
                let name = self.session.active().map(|d| d.title()).unwrap_or_else(|| "Presentation".into());
                let mut any = false;
                let transparent = extra.get("transparentBackground").and_then(Value::as_bool).unwrap_or(false);
                for (file, bytes) in web_image_files(&doc, slide, all, &name, ext, transparent) {
                    any = self.download(&file, Ok(bytes)) || any;
                }
                return any;
            }
            "pdf" => lantern_deck_engine::cmd::file::pdf_bytes(&doc, &extra),
            "gif" => lantern_deck_engine::cmd::file::gif_bytes(&doc, &extra),
            other => lantern_deck_engine::cmd::file::save_bytes(&doc, other),
        };
        self.download(&suggested, bytes)
    }

    /// Hands `bytes` to the browser as a download (web); false (with the reason in the status
    /// bar) when there are no bytes or no way to download.
    fn download(&mut self, name: &str, bytes: lantern_deck_engine::Result<Vec<u8>>) -> bool {
        match (bytes, self.services.download.as_mut()) {
            (Ok(b), Some(dl)) => {
                dl(name, &b);
                true
            }
            (Err(e), _) => {
                self.set_status(e.to_string());
                false
            }
            (Ok(_), None) => {
                self.set_status(tr(Message::SavingACopyNeedsAFilePickerWhich));
                false
            }
        }
    }

    /// File › Print: Lantern Deck prints through a PDF. On the desktop the PDF (with the Print page's
    /// layout, slides and options) is written to the temporary folder and opened in the system's
    /// PDF viewer, which has the printers; on the web it downloads.
    pub fn print_pdf(&mut self, params: Value) -> bool {
        let Some((title, doc)) = self.session.active().map(|d| (d.title(), d.doc.clone())) else { return false };
        let mut params = if params.is_object() { params } else { json!({}) };
        if self.services.pick_save.is_none() {
            // Web: the browser hands the PDF to the user.
            let bytes = lantern_deck_engine::cmd::file::pdf_bytes(&doc, &params);
            return self.download(&format!("{title}.pdf"), bytes);
        }
        let preview_path = match self.print_previews.create(&title) {
            Ok(path) => path,
            Err(e) => {
                self.set_status(tr_format(Message::CouldntCreateAPrivatePrintPreview, &[&e]));
                return false;
            }
        };
        if let Some(o) = params.as_object_mut() {
            o.insert("path".into(), json!(preview_path.to_string_lossy()));
            o.insert("format".into(), json!("pdf"));
        }
        if self.background_enabled() {
            return self.begin_file_write("file.export", params, super::background::AfterSave::Stay, Some(preview_path)).is_ok();
        }
        match self.run("file.export", params) {
            Ok(_) => self.open_print_preview(&preview_path),
            Err(_) => {
                self.print_previews.discard(&preview_path);
                false
            }
        }
    }

    pub(crate) fn open_file_path(&mut self, path: &Path) -> bool {
        let Some(url) = file_url(path) else {
            log::warn!("Could not convert a local path to a file URL");
            return false;
        };
        self.open_url(&url);
        true
    }

    pub(super) fn open_print_preview(&mut self, path: &Path) -> bool {
        if self.open_file_path(path) {
            self.set_status(tr(Message::OpenedThePresentationAsAPDFToPrint));
            true
        } else {
            self.print_previews.discard(path);
            false
        }
    }

    pub(crate) fn pick_and_open(&mut self) {
        if let Some(pick) = self.services.pick_open.as_mut() {
            if let Some(path) = pick("open") {
                self.open_path_in_background(&path);
            }
        } else if self.services.open_async.is_some() {
            let id = self.begin_external_file("open");
            if let Some(f) = self.services.open_async.as_mut() {
                f("open", id);
            }
        }
    }

    pub fn open_path(&mut self, path: &str) -> Result<(), String> {
        let _language = crate::i18n::LanguageScope::enter(self.language());
        self.session.execute("file.open", &json!({"path": path})).map_err(|e| e.to_string())?;
        self.note_recent(path);
        Ok(())
    }

    /// Files the system hands over (the command line, a double-click through the file
    /// association), opened in order. When the last one is a PowerPoint Show (`.ppsx`, or the
    /// 97-2003 `.pps`), its slide show starts at once from where Play from Start begins, as
    /// PowerPoint does; anything else opens for editing, and File › Open opens a `.ppsx` for
    /// editing too. Returns the files that couldn't be opened, with the reason.
    pub fn open_from_system(&mut self, paths: &[String]) -> Vec<(String, String)> {
        let mut failed = Vec::new();
        let mut last = None;
        for p in paths {
            match self.open_path(p) {
                Ok(()) => last = Some(p),
                Err(e) => failed.push((p.clone(), e)),
            }
        }
        if last.is_some_and(|p| {
            let p = p.to_ascii_lowercase();
            p.ends_with(".ppsx") || p.ends_with(".pps")
        }) {
            self.start_show(self.show_start_index(), false);
        }
        failed
    }

    /// A presentation was opened from `path`: first in the recent list, shown in Normal view.
    pub(crate) fn note_recent(&mut self, path: &str) {
        self.status = None; // an older error (a missing file just before this one) must not linger
        self.recent_checked.remove(path);
        self.invalidate_recent_probe(path);
        self.ui.recent.retain(|p| p != path);
        self.ui.recent.insert(0, path.to_string());
        self.ui.recent.truncate(RECENT_MAX);
        self.ui.view = ViewMode::Normal;
    }

    /// Transitions › Sound › Other Sound…: pick an audio file for the selected slides.
    pub(crate) fn pick_transition_sound(&mut self) {
        if self.services.pick_open.is_some() {
            self.pick_and_insert("audio", "transition.sound");
        }
    }

    /// Home › New Slide › Reuse Slides…: pick a presentation and insert all its slides after the
    /// current one (desktop only: the browser picker opens what it picks as a document).
    pub(super) fn pick_and_reuse(&mut self, keep: bool) {
        let Some(pick) = self.services.pick_open.as_mut() else {
            self.set_status(tr(Message::ReuseSlidesNeedsTheDesktopApp).to_string());
            return;
        };
        let Some(path) = pick("open") else { return };
        #[cfg(not(target_arch = "wasm32"))]
        if self.services.worker_read.is_some() {
            self.read_picked_for_edit(path, move |app, path, bytes| {
                let source = picked_file_params(&path, &bytes);
                app.show_reuse_picker(path, keep, source);
            });
            return;
        }
        // Read the file once: the list shown and the slides inserted come from the same bytes, even
        // if the file changes while the dialog is open. Without a reader the path is used as is.
        let mut source = json!({});
        match self.services.read.as_ref().map(|r| r(&path)) {
            Some(Ok(bytes)) => {
                source = picked_file_params(&path, &bytes);
            }
            Some(Err(e)) => {
                self.set_status(e.to_string());
                return;
            }
            None => source["path"] = json!(path),
        }
        self.show_reuse_picker(path, keep, source);
    }

    fn show_reuse_picker(&mut self, path: String, keep: bool, source: Value) {
        // Offer the file's slides to choose from; all of them are ticked to begin with.
        match self.session.execute("slide.reuseList", &source) {
            Ok(list) => {
                let mut d = dialogs::Dialog::new("reuseSlides");
                d.params = json!({"path": path, "source": source, "keep": keep, "slides": list["slides"]});
                self.reuse_target = Some(self.capture_file_target());
                self.dialog = Some(d);
            }
            Err(e) => self.set_status(e.to_string()),
        }
    }

    /// Insert the slides `picked` (indices) of `source` (the `name` + `data`, or `path`, that
    /// `slide.reuseList` listed) after the slide that was current when the picker opened, in that
    /// presentation, even if another one is active now; if it is closed or the slide is gone,
    /// nothing is inserted. Returns whether they were inserted.
    pub fn reuse_slides(&mut self, source: &Value, keep: bool, picked: &[usize]) -> bool {
        let mut args = if source.is_object() { source.clone() } else { json!({}) };
        args["keepFormatting"] = json!(keep);
        args["slides"] = json!(picked);
        let result = match self.reuse_target {
            Some(target) if !self.viewing_target(&target) => self.execute_on_target(&target, "Reuse Slides", "slide.reuse", &args),
            _ => self.session.execute("slide.reuse", &args).map(|_| ()).map_err(|e| e.to_string()),
        };
        match result {
            Ok(()) => {
                self.reuse_target = None;
                self.set_status(tr_format(Message::InsertedSlides, &[&picked.len()]));
                true
            }
            Err(e) => {
                self.set_status(e);
                false
            }
        }
    }

    fn read_picked_for_edit(&mut self, path: String, complete: impl FnOnce(&mut Self, String, Vec<u8>) + 'static) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.services.worker_read.is_some() {
            let target = self.session.active().map(|d| (d.uid, d.revision, d.selection.clone()));
            self.start_picked_read(path, 128 << 20, move |app, path, bytes| {
                let active = app.session.active().map(|d| (d.uid, d.revision, &d.selection));
                if target.as_ref().map(|(uid, rev, selection)| (*uid, *rev, selection)) == active {
                    complete(app, path, bytes);
                } else {
                    app.set_status(tr_format(Message::WasSkippedBecauseItsPresentationChanged, &[&path]));
                }
            });
            return;
        }
        if let Some(read) = &self.services.read {
            match read(&path) {
                Ok(bytes) => complete(self, path, bytes),
                Err(e) => self.set_status(e),
            }
        }
    }

    pub(crate) fn pick_picture_fill(&mut self, command: &'static str) {
        if let Some(path) = self.services.pick_open.as_mut().and_then(|pick| pick("picture")) {
            self.read_picked_for_edit(path, move |app, _, bytes| {
                let _ = app.run(command, json!({"picture": lantern_deck_engine::cmd::base64_encode(&bytes)}));
            });
        }
    }

    pub(crate) fn pick_and_insert(&mut self, purpose: &str, cmd: &str) {
        self.pick_and_run(purpose, cmd, &json!({}));
    }

    /// Pick a file and run `cmd` with it (`name` + `data`, or `path`) added to `extra`.
    pub(super) fn pick_and_run(&mut self, purpose: &str, cmd: &str, extra: &Value) {
        if let Some(pick) = self.services.pick_open.as_mut() {
            if let Some(path) = pick(purpose) {
                let mut args = if extra.is_object() { extra.clone() } else { json!({}) };
                #[cfg(not(target_arch = "wasm32"))]
                if self.services.worker_read.is_some() {
                    let cmd = cmd.to_owned();
                    self.read_picked_for_edit(path, move |app, path, bytes| {
                        let mut source = picked_file_params(&path, &bytes);
                        args["name"] = source["name"].take();
                        args["data"] = source["data"].take();
                        if let Err(e) = app.session.execute(&cmd, &args) {
                            app.set_status(e.to_string());
                        }
                    });
                    return;
                }
                let r = match self.services.read.as_ref().map(|r| r(&path)) {
                    Some(Ok(bytes)) => {
                        let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        args["name"] = json!(name);
                        args["data"] = json!(lantern_deck_engine::cmd::base64_encode(&bytes));
                        self.session.execute(cmd, &args)
                    }
                    _ => {
                        args["path"] = json!(path);
                        self.session.execute(cmd, &args)
                    }
                };
                if let Err(e) = r {
                    self.set_status(e.to_string());
                }
            }
        } else if self.services.open_async.is_some() {
            let id = self.begin_external_file(purpose);
            // Change Picture: the picture that arrives replaces the selected one (#115).
            if cmd == "picture.change"
                && let Some(r) = self.pending_files.iter_mut().find(|r| r.id == id)
            {
                r.purpose = FilePurpose::ChangePicture;
            }
            if let Some(f) = self.services.open_async.as_mut() {
                f(purpose, id);
            }
        }
    }

    pub fn save_as_dialog(&mut self, format: &str) {
        if self.background_enabled() {
            self.choose_save_path(format, super::background::AfterSave::Stay);
            return;
        }
        self.save_as_now(format);
    }

    fn save_as_now(&mut self, format: &str) {
        let name = self.session.active().map(|d| d.title()).unwrap_or_else(|| "Presentation".into());
        let ext = save_picker_extension(format);
        let suggested = format!("{name}.{ext}");
        if let Some(pick) = self.services.pick_save.as_mut() {
            if let Some(path) = pick(&suggested) {
                let mut params = json!({"path": path});
                if ext == "potx" {
                    if let Ok(result) = self.run_immediate("file.saveTemplate", params)
                        && let Some(path) = result["path"].as_str()
                    {
                        self.set_status(tr_format(Message::SavedText, &[&path]));
                    }
                    return;
                } else if ext == "odp" {
                    params["format"] = json!(ext);
                }
                if !self.confirm_odp_save("file.saveAs", &params, super::background::AfterSave::Stay) {
                    self.save_as_path_now(params);
                }
            }
        } else if !self.confirm_odp_save("serviceSaveAs", &json!({"format": ext}), super::background::AfterSave::Stay) {
            self.save_as_to_service(ext, false);
        }
    }

    fn save_as_path_now(&mut self, params: Value) {
        match self.run_immediate("file.saveAs", params) {
            Ok(result) => {
                if let Some(saved) = result.get("path").and_then(Value::as_str) {
                    if result.get("warning").is_none() {
                        self.set_status(tr_format(Message::SavedText, &[&saved]));
                    }
                    self.ui.recent.retain(|p| p.as_str() != saved);
                    self.ui.recent.insert(0, saved.to_owned());
                }
            }
            Err(e) => self.set_status(e),
        }
    }

    fn save_as_to_service(&mut self, ext: &str, allow_lossy: bool) {
        if self.services.host_save.is_some() {
            let _ = self.save_to_host(Some(ext), allow_lossy);
        } else if let Some(dl) = self.services.download.as_mut()
            && let Some(d) = self.session.active()
        {
            match lantern_deck_engine::cmd::file::confirmed_save_bytes(&d.doc, ext, allow_lossy) {
                Ok(bytes) => dl(&format!("{}.{ext}", d.title()), &bytes),
                Err(e) => self.set_status(e.to_string()),
            }
        }
    }

    pub(super) fn confirm_odp_save(&mut self, id: &str, params: &Value, after: super::background::AfterSave) -> bool {
        let Some(doc) = self.session.active() else { return false };
        let path = params.get("path").and_then(Value::as_str)
            .or_else(|| if id == "file.save" { doc.path.as_deref() } else { None }).unwrap_or("");
        let format = params.get("format").and_then(Value::as_str);
        if params.get("allowLossy").and_then(Value::as_bool) == Some(true)
            || !matches!(lantern_deck_engine::cmd::file::save_format_for(path, format), Ok("odp"))
        {
            return false;
        }
        let mut dialog = dialogs::Dialog::new("odpSave");
        dialog.params = json!({"id": id, "uid": doc.uid, "originalPath": doc.path, "save": params});
        dialog.fields.insert("after".into(), after.name().into());
        self.dialog = Some(dialog);
        true
    }

    pub(crate) fn continue_odp_save(&mut self, dialog: &dialogs::Dialog, ctx: &egui::Context) {
        use super::background::AfterSave;
        let uid = dialog.params.get("uid").and_then(Value::as_u64);
        let path = dialog.params.get("originalPath").and_then(Value::as_str);
        if !self.session.active().is_some_and(|doc| Some(doc.uid) == uid && doc.path.as_deref() == path) {
            return;
        }
        let id = dialog.params.get("id").and_then(Value::as_str).unwrap_or_default();
        let after = AfterSave::from_name(dialog.fields.get("after").map(String::as_str).unwrap_or_default());
        let mut params = dialog.params.get("save").cloned().unwrap_or_default();
        params["allowLossy"] = json!(true);
        match id {
            "serviceSaveAs" => self.save_as_to_service("odp", true),
            "file.save" | "file.saveAs" if self.background_enabled() => {
                let _ = self.begin_file_write(id, params, after, None);
            }
            "file.saveAs" => self.save_as_path_now(params),
            "file.save" => {
                if let Ok(result) = self.run_immediate(id, params) {
                    match after {
                        AfterSave::Stay => {
                            if let Some(path) = result.get("path").and_then(Value::as_str) {
                                self.set_status(tr_format(Message::SavedText, &[&path]));
                            }
                        }
                        AfterSave::Close => { let _ = self.run_immediate("file.close", json!({})); }
                        AfterSave::Quit => {
                            if self.save_all() {
                                self.quit_confirmed = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            } else {
                                self.set_odp_save_after(AfterSave::Quit);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn set_odp_save_after(&mut self, after: super::background::AfterSave) {
        if let Some(dialog) = self.dialog.as_mut().filter(|d| d.id == "odpSave") {
            dialog.fields.insert("after".into(), after.name().into());
        }
    }

    /// Save every presentation with unsaved changes (asking for a location where needed).
    /// Returns false if one wasn't saved (cancelled or failed).
    pub fn save_all(&mut self) -> bool {
        if self.file_write_pending() {
            return false;
        }
        let dirty: Vec<usize> = self.session.documents().iter().enumerate().filter(|(_, d)| d.is_dirty()).map(|(i, _)| i).collect();
        for i in dirty {
            self.session.set_active(i);
            self.save_now();
            if self.session.documents().get(i).is_some_and(|d| d.is_dirty()) {
                return false;
            }
        }
        true
    }

    pub fn save(&mut self) {
        if self.background_enabled() {
            self.begin_save(super::background::AfterSave::Stay);
            return;
        }
        self.save_now();
    }

    fn save_now(&mut self) {
        self.save_now_with(false);
    }

    /// The `.ldeck` file a legacy-named presentation's Save would move to, when that file exists
    /// already: replacing it is the user's call.
    pub(super) fn legacy_save_conflict(&self) -> Option<String> {
        let path = self.session.active()?.path.as_deref()?;
        let target = lantern_deck_engine::cmd::file::migrated_native_path(path)?;
        std::path::Path::new(&target).exists().then_some(target)
    }

    /// Ask whether to replace `target` (the Save Conflict dialog); the answer carries on with `after`.
    pub(super) fn ask_save_conflict(&mut self, target: &str, after: super::background::AfterSave) {
        let mut dialog = dialogs::Dialog::new("saveConflict");
        dialog.params = json!({"path": target});
        dialog.fields.insert("after".into(), after.name().into());
        self.dialog = Some(dialog);
    }

    /// Save over the `.ldeck` file next to a legacy-named presentation, after the user said to.
    pub(crate) fn save_replacing_sibling(&mut self, after: super::background::AfterSave) {
        if self.background_enabled() {
            let _ = self.begin_file_write("file.save", json!({"overwrite": true}), after, None);
        } else {
            self.save_now_with(true);
        }
    }

    fn save_now_with(&mut self, overwrite: bool) {
        let params = json!({"overwrite": overwrite});
        if self.confirm_odp_save("file.save", &params, super::background::AfterSave::Stay) {
            return;
        }
        if self.services.host_save.is_some() {
            let _ = self.save_to_host(None, false);
            return;
        }
        if !overwrite && let Some(target) = self.legacy_save_conflict() {
            self.ask_save_conflict(&target, super::background::AfterSave::Stay);
            return;
        }
        if let Some(path) = self.session.active().and_then(|d| d.path.clone()) {
            match self.session.execute("file.save", &params) {
                Ok(result) => {
                    if let Some(warning) = result.get("warning").and_then(Value::as_str) {
                        self.set_status(warning);
                    } else if let Some(saved) = result.get("path").and_then(Value::as_str).filter(|saved| *saved != path.as_str()) {
                        // A legacy file saved under its new name: the new entry takes the old one's place.
                        self.forget_recent(&path);
                        self.recent_checked.remove(saved);
                        self.invalidate_recent_probe(saved);
                        self.ui.recent.retain(|p| p.as_str() != saved);
                        self.ui.recent.insert(0, saved.to_owned());
                        self.set_status(tr_format(Message::SavedText, &[&saved]));
                    } else {
                        self.set_status(tr(Message::Saved));
                    }
                }
                Err(e) => self.set_status(e.to_string()),
            }
        } else {
            self.save_as_now("ldeck");
        }
    }

    /// Saves to the page that keeps the files ([`Services::host_save`](crate::Services::host_save)).
    /// Save (`ext` `None`) writes the presentation's own file (the one the page sent, or the
    /// last one saved there) in that file's format. A presentation with a legacy name or no file
    /// of its own is sent as a new `.ldeck` file. Save As (`pptx`, `ldeck`, `odp`) sends a new file
    /// named after the presentation. A template (`potx`) is sent as a copy. Other successful
    /// saves make the new name the presentation's file. Returns the name, or why it
    /// wasn't saved (also shown in the status bar).
    pub(super) fn save_to_host(&mut self, ext: Option<&str>, allow_lossy: bool) -> Result<String, String> {
        use lantern_deck_engine::cmd::file::{confirmed_save_bytes, mark_saved, migrated_native_path, open_xml_resave_warning, save_format_for};
        let Some(d) = self.session.active() else { return Err("no presentation is open".into()) };
        let uid = d.uid;
        let template = ext == Some("potx");
        let own = d.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().to_string());
        let (name, save_as) = match (ext, own) {
            (None, Some(own)) => match migrated_native_path(&own) {
                Some(name) => (name, true),
                None => (own, false),
            },
            (ext, _) => (format!("{}.{}", d.title(), ext.unwrap_or("ldeck")), true),
        };
        let saved = save_format_for(&name, None).and_then(|format| confirmed_save_bytes(&d.doc, format, allow_lossy)).map_err(|e| e.to_string()).and_then(|bytes| {
            let host = self.services.host_save.as_mut().ok_or("no page to save to")?;
            host(&name, &bytes, save_as).map_err(|e| format!("Couldn't save {name}: {e}"))?;
            let warning = if template {
                None
            } else {
                let warning = open_xml_resave_warning(&mut self.session, uid, &name);
                mark_saved(&mut self.session, Some(name.clone())).map_err(|e| e.to_string())?;
                warning
            };
            Ok(warning)
        });
        match saved {
            Ok(warning) => {
                self.set_status(warning.map(str::to_owned).unwrap_or_else(|| tr_format(Message::SavedText, &[&name])));
                Ok(name)
            }
            Err(e) => {
                self.set_status(e.clone());
                Err(e)
            }
        }
    }

    /// A file the page that keeps the files sent (`?host=parent`), with the name it sent, if any.
    /// It opens as File › Open opens it on the desktop: a presentation as itself, an outline
    /// (.txt, .md, .rtf) as a new untitled presentation. The name is the presentation's file only
    /// when the page sent one with a presentation extension and the file is an intact
    /// presentation, so Save hands it back under that name and format; anything else (no name, an
    /// outline, a damaged file opened as a repaired copy) is untitled, and its first Save is a new
    /// file. The first presentation that opens takes the place of the empty one host mode started
    /// with ([`Self::start_for_host`]), if that one is still open, untitled and unchanged; later
    /// files open beside the others.
    pub fn open_from_host(&mut self, name: Option<&str>, bytes: &[u8]) {
        let blank = self.host_start.filter(|&uid| self.session.documents().iter().any(|d| d.uid == uid && d.path.is_none() && !d.is_dirty()));
        let before = self.session.documents().len();
        let shown = name.unwrap_or("Presentation");
        let named = name.is_some_and(|n| is_presentation_name(&n.to_ascii_lowercase()));
        let opened = lantern_deck_engine::cmd::file::loaded_file(shown, bytes).and_then(|mut f| {
            // `file.adopt` keeps the path only for a native file; a name the page didn't send
            // for a presentation must not become one.
            f.native &= named;
            let token = self.session.stage_loaded(f);
            self.session.execute("file.adopt", &json!({"path": shown, "token": token}))
        });
        if let Err(e) = opened {
            self.notify(e.to_string());
        }
        self.drain_requests();
        if self.session.documents().len() <= before {
            return;
        }
        self.host_start = None;
        if let Some(opened) = self.session.active().map(|d| d.uid)
            && let Some(i) = self.session.documents().iter().position(|d| Some(d.uid) == blank)
        {
            self.session.close_document(i);
            if let Some(i) = self.session.documents().iter().position(|d| d.uid == opened) {
                self.session.set_active(i);
            }
        }
    }

    /// Host mode (`?host=parent`) starts with an empty presentation instead of the sample, for
    /// the first file the page sends to take its place ([`Self::open_from_host`]).
    pub fn start_for_host(&mut self) -> Result<(), String> {
        self.run("file.new", json!({}))?;
        self.host_start = self.session.active().map(|d| d.uid);
        Ok(())
    }

    /// Act on requests commands left for the UI.
    pub(super) fn drain_requests(&mut self) {
        self.drain_requests_with_save_picker(false);
    }

    pub(super) fn drain_immediate_requests(&mut self) {
        self.drain_requests_with_save_picker(true);
    }

    fn drain_requests_with_save_picker(&mut self, immediate: bool) {
        for r in std::mem::take(&mut self.session.ui_requests) {
            match r {
                UiRequest::Dialog { id, params } => {
                    let mut d = dialogs::Dialog::new(&id);
                    d.params = params;
                    self.dialog = Some(d);
                }
                UiRequest::Pane { id } => self.ui.pane = Some(id),
                UiRequest::StartShow { from } => self.start_show(from, false),
                UiRequest::Message { text } => self.set_status(text),
                UiRequest::PickFile { purpose } => {
                    if purpose == "saveAs" || purpose == "saveTemplate" {
                        let format = if purpose == "saveTemplate" { "potx" } else { "ldeck" };
                        if immediate {
                            self.save_as_now(format);
                        } else {
                            self.save_as_dialog(format);
                        }
                    }
                }
                UiRequest::Media { action, shape, ms } => {
                    let owner = if self.show.is_some() { media::Owner::Show } else { media::Owner::Editor };
                    // The command resolved `shape` on the editor's slide, also while a show runs.
                    if let Some((uid, doc, slide)) = self.session.active().map(|d| (d.uid, d.doc.clone(), d.selection.slide)) {
                        self.media.request(uid, &doc, slide, &action, (shape, ms), owner);
                    }
                }
            }
        }
    }

    pub(crate) fn drain_inbox(&mut self) {
        let Some(inbox) = self.services.inbox.clone() else { return };
        let events = match inbox.lock() {
            Ok(mut v) => std::mem::take(&mut *v),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        for event in events {
            match event {
                InboxEvent::Cancelled { id } => self.pending_files.retain(|r| r.id != id),
                InboxEvent::File(file) => self.apply_external_file(file.id, &file.name, &file.bytes),
            }
        }
    }

    /// Remember the open presentation, the slide (or master/layout) and the operation for a
    /// file the host will read asynchronously. Returns the cancellation identity the host must
    /// echo on the [`InboxEvent`]. Call this when the pick or the drop starts, not when the
    /// bytes arrive.
    pub fn begin_external_file(&mut self, purpose: &str) -> u64 {
        let id = self.next_file_id;
        self.next_file_id = self.next_file_id.wrapping_add(1).max(1);
        self.pending_files.push(PendingFile { id, purpose: purpose_of(purpose), target: self.capture_file_target() });
        id
    }

    /// A dropped or picked file read synchronously: presentations open, media is inserted on
    /// the slide that is current now.
    pub fn open_or_insert_bytes(&mut self, name: &str, bytes: &[u8]) {
        let id = self.begin_external_file("drop");
        self.apply_external_file(id, name, bytes);
    }

    pub(super) fn capture_file_target(&self) -> FileTarget {
        let Some(d) = self.session.active() else { return FileTarget::Absent };
        let place = match d.selection.target {
            Target::Slides => match d.current_slide() {
                Some(s) => FilePlace::Slide(s.id),
                None => FilePlace::Unspecified,
            },
            Target::Master { master } => match d.doc.masters.get(master) {
                Some(m) => FilePlace::Master(m.id),
                None => FilePlace::Unspecified,
            },
            Target::Layout { master, layout } => match d.doc.masters.get(master) {
                Some(m) => match m.layouts.get(layout) {
                    Some(l) => FilePlace::Layout { master: m.id, layout: l.id },
                    None => FilePlace::Unspecified,
                },
                None => FilePlace::Unspecified,
            },
            t @ (Target::Handout | Target::NotesMaster) => FilePlace::NotesPage(t),
        };
        FileTarget::Document { doc: d.uid, place }
    }

    /// True when the user is still looking at the place this request captured.
    fn viewing_target(&self, target: &FileTarget) -> bool {
        let FileTarget::Document { doc, place } = target else { return false };
        let Some(d) = self.session.active() else { return false };
        if d.uid != *doc {
            return false;
        }
        match place {
            FilePlace::Slide(id) => d.selection.target == Target::Slides && d.current_slide().is_some_and(|s| s.id == *id),
            FilePlace::Master(id) => {
                matches!(d.selection.target, Target::Master { master } if d.doc.masters.get(master).is_some_and(|m| m.id == *id))
            }
            FilePlace::Layout { master, layout } => {
                matches!(d.selection.target, Target::Layout { master: mi, layout: li }
                    if d.doc.masters.get(mi).is_some_and(|m| m.id == *master && m.layouts.get(li).is_some_and(|l| l.id == *layout)))
            }
            FilePlace::NotesPage(t) => d.selection.target == *t,
            FilePlace::Unspecified => false,
        }
    }

    fn apply_external_file(&mut self, id: u64, name: &str, bytes: &[u8]) {
        let Some(pos) = self.pending_files.iter().position(|r| r.id == id) else { return };
        let req = self.pending_files.remove(pos);
        let cmd = match command_for(req.purpose, name, bytes) {
            Ok(cmd) => cmd,
            Err(e) => {
                self.set_status(e);
                return;
            }
        };
        self.apply_prepared_file(req, name, cmd, external_params(cmd, name, bytes));
    }

    pub(super) fn apply_prepared_file(&mut self, req: PendingFile, name: &str, cmd: &str, params: Value) {
        let result = if cmd == "file.openBytes" || self.viewing_target(&req.target) {
            self.session.execute(cmd, &params).map(|_| ()).map_err(|e| e.to_string())
        } else {
            self.execute_on_target(&req.target, name, cmd, &params)
        };
        match result {
            Err(e) if cmd == "file.openBytes" => self.notify(e),
            Err(e) => self.set_status(e),
            Ok(()) => {}
        }
        self.drain_requests();
    }

    /// Run `cmd` on the document and slide captured for the request, then put the view back
    /// if the user has since moved. A missing document or slide cancels the file.
    fn execute_on_target(&mut self, target: &FileTarget, name: &str, cmd: &str, params: &Value) -> Result<(), String> {
        let FileTarget::Document { doc, place } = target else {
            self.session.execute("file.new", &json!({})).map_err(|e| e.to_string())?;
            return self.session.execute(cmd, params).map(|_| ()).map_err(|e| e.to_string());
        };
        let Some(idx) = self.session.documents().iter().position(|d| d.uid == *doc) else {
            return Err(format!("{name} was not applied: the presentation it was chosen for is closed"));
        };
        let view = self.session.active_index();
        let saved = self.session.documents().get(idx).map(|d| d.selection.clone());
        self.session.set_active(idx);
        let located = match self.locate_place(place) {
            Ok(located) => located,
            Err(e) => {
                self.restore_file_view(view);
                return Err(format!("{name} was not applied: {e}"));
            }
        };
        if let Some(st) = self.session.active_mut() {
            st.selection.target = located.target;
            if let Some(slide) = located.slide {
                st.selection.slide = slide;
                st.selection.slides.clear();
            }
            st.selection.shapes.clear();
            st.selection.text = None;
            st.selection.cells = None;
        }
        let result = self.session.execute(cmd, params).map(|_| ()).map_err(|e| e.to_string());
        if view == Some(idx) {
            if let (Some(sel), Some(st)) = (saved, self.session.active_mut()) {
                st.selection = sel;
            }
        } else {
            self.restore_file_view(view);
        }
        result
    }

    fn restore_file_view(&mut self, view: Option<usize>) {
        if let Some(i) = view
            && i < self.session.documents().len()
        {
            self.session.set_active(i);
        }
    }

    fn locate_place(&self, place: &FilePlace) -> Result<LocatedPlace, String> {
        let d = self.session.doc().map_err(|e| e.to_string())?;
        match place {
            FilePlace::Slide(id) => {
                let slide = d.doc.slide_index(*id).ok_or_else(|| "the slide it was chosen for was deleted".to_string())?;
                Ok(LocatedPlace { target: Target::Slides, slide: Some(slide) })
            }
            FilePlace::Master(id) => {
                let master =
                    d.doc.masters.iter().position(|m| m.id == *id).ok_or_else(|| "the slide master it was chosen for was deleted".to_string())?;
                Ok(LocatedPlace { target: Target::Master { master }, slide: None })
            }
            FilePlace::Layout { master, layout } => {
                let mi =
                    d.doc.masters.iter().position(|m| m.id == *master).ok_or_else(|| "the slide master it was chosen for was deleted".to_string())?;
                let li = d
                    .doc
                    .masters
                    .get(mi)
                    .and_then(|m| m.layouts.iter().position(|l| l.id == *layout))
                    .ok_or_else(|| "the layout it was chosen for was deleted".to_string())?;
                Ok(LocatedPlace { target: Target::Layout { master: mi, layout: li }, slide: None })
            }
            FilePlace::NotesPage(t) => Ok(LocatedPlace { target: *t, slide: None }),
            FilePlace::Unspecified => Err("there was no slide to put it on".into()),
        }
    }
}

pub(super) fn external_params(cmd: &str, name: &str, bytes: &[u8]) -> Value {
    if cmd == "slide.fromOutline" {
        json!({"text": lantern_deck_engine::cmd::file::outline_text(bytes), "markdown": name.to_ascii_lowercase().ends_with(".md")})
    } else {
        json!({"name": name, "data": lantern_deck_engine::cmd::base64_encode(bytes)})
    }
}

/// Images for the browser download: the current slide, or every slide (named `<name>1.png`,
/// `<name>2.png`... like the native export) when `all`. `transparent` leaves the slide
/// background out (PNG only, #784).
pub(crate) fn web_image_files(
    doc: &lantern_deck_model::Presentation,
    current: usize,
    all: bool,
    name: &str,
    ext: &str,
    transparent: bool,
) -> Vec<(String, Vec<u8>)> {
    let slides: Vec<usize> = if all { (0..doc.slides.len()).collect() } else { vec![current] };
    let single = slides.len() == 1;
    let scale = 2.0;
    let dpi = lantern_deck_render::dpi_for_scale(scale);
    slides
        .into_iter()
        .enumerate()
        .map(|(k, i)| {
            let opts = lantern_deck_render::RenderOpts { scale, transparent_background: transparent && ext == "png", ..Default::default() };
            let img = lantern_deck_render::render_slide(doc, i, &opts);
            let bytes = if ext == "png" { img.to_png_at(dpi) } else { img.to_jpeg_at(92, Some(dpi)) };
            let file = if single { format!("{name}.{ext}") } else { format!("{name}{}.{ext}", k + 1) };
            (file, bytes)
        })
        .collect()
}

#[cfg(test)]
mod print_preview_tests {
    use super::{PrintPreviews, file_url};
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn file_url_encodes_hash_and_percent() {
        #[cfg(windows)]
        let (path, expected) = (r"C:\Decks\Plan #50%.pdf", "file:///C:/Decks/Plan%20%2350%25.pdf");
        #[cfg(not(windows))]
        let (path, expected) = ("/Decks/Plan #50%.pdf", "file:///Decks/Plan%20%2350%25.pdf");
        assert_eq!(file_url(Path::new(path)).as_deref(), Some(expected));
    }

    #[cfg(windows)]
    #[test]
    fn file_url_preserves_unc_authority() {
        let path = Path::new(r"\\server\Deck Share\Plan #50%.pdf");
        assert_eq!(file_url(path).as_deref(), Some("file://server/Deck%20Share/Plan%20%2350%25.pdf"));
    }

    #[test]
    fn same_title_gets_distinct_private_paths_and_drop_cleans_them() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let base = std::env::temp_dir().join(format!("lantern-deck-print-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let (first, second) = {
            let mut previews = PrintPreviews::default();
            let first = previews.create_in(&base, "Same title").unwrap();
            let second = previews.create_in(&base, "Same title").unwrap();
            assert_ne!(first, second);
            assert_eq!(first.file_name(), second.file_name());
            assert!(first.parent().is_some_and(|dir| dir.is_dir()));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(first.parent().unwrap()).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o700);
            }
            (first, second)
        };
        assert!(!first.parent().is_some_and(|dir| dir.exists()));
        assert!(!second.parent().is_some_and(|dir| dir.exists()));
        std::fs::remove_dir(base).unwrap();
    }

    #[test]
    fn explicit_cleanup_removes_previews() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let base = std::env::temp_dir().join(format!("lantern-deck-print-cleanup-test-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let mut previews = PrintPreviews::default();
        let path = previews.create_in(&base, "Explicit cleanup").unwrap();
        let dir = path.parent().unwrap().to_path_buf();

        previews.cleanup();

        assert!(!dir.exists());
        std::fs::remove_dir(base).unwrap();
    }
}

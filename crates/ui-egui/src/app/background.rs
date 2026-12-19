// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use crate::i18n::{Message, tr, tr_format};
use super::{SlideApp, Value, json};
use crate::control::{ControlResponse, response};
use lantern_deck_engine::cmd::file;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(crate) enum AfterSave {
    Stay,
    Close,
    Quit,
}

impl AfterSave {
    pub(crate) fn name(self) -> &'static str {
        match self {
            AfterSave::Stay => "stay",
            AfterSave::Close => "close",
            AfterSave::Quit => "quit",
        }
    }

    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "close" => AfterSave::Close,
            "quit" => AfterSave::Quit,
            _ => AfterSave::Stay,
        }
    }
}

struct WriteJob {
    cancel: crate::opening::JobCancel,
    rx: Receiver<Result<Value, String>>,
    uid: u64,
    revision: u64,
    id: String,
    path: String,
    params: Value,
    after: AfterSave,
    preview: Option<PathBuf>,
    reply: Option<Sender<ControlResponse>>,
}

#[derive(Default)]
pub(crate) struct Background {
    enabled: bool,
    write: Option<WriteJob>,
    write_generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    picked_read: Option<PickedRead>,
    #[cfg(not(target_arch = "wasm32"))]
    spelling_job: Option<(SpellingKey, Receiver<SpellingOutput>)>,
    #[cfg(not(target_arch = "wasm32"))]
    spelling_result: Option<(SpellingKey, SpellingOutput)>,
    close_after_write: bool,
    #[cfg(not(target_arch = "wasm32"))]
    startup: Option<Startup>,
    #[cfg(not(target_arch = "wasm32"))]
    system_batches: std::collections::VecDeque<SystemOpen>,
    #[cfg(not(target_arch = "wasm32"))]
    system_active: bool,
    #[cfg(not(target_arch = "wasm32"))]
    checkpoint: Option<Receiver<lantern_deck_engine::Result<usize>>>,
    #[cfg(not(target_arch = "wasm32"))]
    dropped: std::collections::VecDeque<QueuedDrop>,
    #[cfg(not(target_arch = "wasm32"))]
    drop_generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    drop_read: Option<DropRead>,
    #[cfg(not(target_arch = "wasm32"))]
    recent_probe: Option<RecentProbe>,
    #[cfg(not(target_arch = "wasm32"))]
    close_after_recovery: bool,
}

#[cfg(not(target_arch = "wasm32"))]
type SpellingKey = (u64, u64, u64, String);
#[cfg(not(target_arch = "wasm32"))]
type SpellingOutput = (Value, Value);

#[cfg(not(target_arch = "wasm32"))]
type ReadComplete = Box<dyn FnOnce(&mut SlideApp, String, Vec<u8>)>;

#[cfg(not(target_arch = "wasm32"))]
struct PickedRead {
    path: String,
    rx: Receiver<Result<Vec<u8>, String>>,
    complete: ReadComplete,
    _cancel: crate::opening::JobCancel,
}

#[cfg(not(target_arch = "wasm32"))]
struct Startup {
    recovery: Option<Receiver<Vec<lantern_deck_engine::DocState>>>,
    queued: bool,
    paths: Vec<String>,
    sample: bool,
    show: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct QueuedDrop {
    batch: u64,
    req: super::PendingFile,
    file: egui::DroppedFileHandle,
    revision: Option<u64>,
}

#[cfg(not(target_arch = "wasm32"))]
struct DropRead {
    batch: u64,
    req: super::PendingFile,
    name: String,
    revision: Option<u64>,
    rx: Receiver<Result<PreparedDrop, (String, bool)>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct PreparedDrop {
    cmd: &'static str,
    params: Value,
    open: Option<crate::opening::PreparedOpen>,
}

#[cfg(not(target_arch = "wasm32"))]
struct RecentProbe {
    path: String,
    accept: bool,
    rx: Receiver<bool>,
}

#[cfg(not(target_arch = "wasm32"))]
struct SystemOpen {
    paths: std::collections::VecDeque<String>,
    last_opened: Option<String>,
    auto_play: bool,
    play_from_start: bool,
}

impl SlideApp {
    /// Enable native editor jobs. Engine commands and embedded hosts retain immediate APIs.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn enable_background_work(&mut self) {
        self.background.enabled = true;
        self.textures.enable_background();
    }

    pub(crate) fn background_enabled(&self) -> bool {
        self.background.enabled
    }

    pub(crate) fn recent_exists_in_ui(&mut self, path: &str, ctx: &egui::Context) -> bool {
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
        #[cfg(not(target_arch = "wasm32"))]
        if self.background_enabled() {
            if let Some(exists) = self.recent_checked.get(path) {
                return *exists;
            }
            if !path.starts_with("\\\\") && !path.contains("://") {
                self.start_recent_probe(path, ctx);
            }
            // While probing, keep the recent item available to open.
            return true;
        }
        self.recent_exists(path)
    }

    pub(super) fn invalidate_recent_probe(&mut self, path: &str) {
        #[cfg(target_arch = "wasm32")]
        let _ = path;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(probe) = &mut self.background.recent_probe
            && probe.path == path
        {
            probe.accept = false;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn checkpoint_pending(&self) -> bool {
        self.background.checkpoint.is_some()
    }

    pub(crate) fn file_write_pending(&self) -> bool {
        self.background.write.is_some()
    }

    pub(super) fn file_write_identity(&self) -> Option<u64> {
        self.file_write_pending().then_some(self.background.write_generation)
    }

    pub(crate) fn hold_close_for_write(&mut self) -> bool {
        if !self.file_write_pending() {
            return false;
        }
        self.background.close_after_write = true;
        true
    }

    pub(crate) fn resume_write_close(&mut self, ctx: &egui::Context) {
        if !self.file_write_pending() && std::mem::take(&mut self.background.close_after_write) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(super) fn begin_file_write(&mut self, id: &str, params: Value, after: AfterSave, preview: Option<PathBuf>) -> Result<Value, String> {
        if matches!(id, "file.save" | "file.saveAs") && self.confirm_odp_save(id, &params, after) {
            return Ok(json!({"pending": true}));
        }
        // A legacy-named file whose `.ldeck` sibling exists: ask before replacing it.
        if id == "file.save"
            && params.get("path").is_none()
            && !params.get("overwrite").and_then(Value::as_bool).unwrap_or(false)
            && let Some(target) = self.legacy_save_conflict()
        {
            self.ask_save_conflict(&target, after);
            return Ok(json!({"conflict": target}));
        }
        let result = self.try_file_write(id, params, after, preview.clone(), None);
        if let Err(e) = &result {
            if let Some(path) = preview {
                self.print_previews.discard(&path);
            }
            self.set_status(e.clone());
        }
        result.map(|()| json!({"pending": true}))
    }

    /// Start a protocol write with the engine's overwrite policy. In particular, an existing
    /// legacy-save sibling is an error from the worker, without opening a confirmation dialog.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn begin_control_write(
        &mut self,
        id: &str,
        mut params: Value,
        reply: Sender<ControlResponse>,
    ) -> Result<Option<Value>, String> {
        if self.file_write_pending() {
            return Err("A file is still being written".into());
        }
        let (id, params) = if id == "file.save" && params.get("path").and_then(Value::as_str).is_none() {
            if self.services.host_save.is_some() && params.get("path").is_none() {
                return self.run_immediate(id, params).map(Some);
            }
            let st = self.session.doc().map_err(|e| e.to_string())?;
            if st.path.is_none() {
                if self.services.pick_save.is_none() && (self.services.host_save.is_some() || self.services.download.is_some()) {
                    return self.run_immediate(id, params).map(Some);
                }
                let format = file::save_format_for("", params.get("format").and_then(Value::as_str)).map_err(|e| e.to_string())?;
                let Some(path) = self.pick_save_path(format) else { return Ok(Some(json!({"needsPath": true}))) };
                if !params.is_object() {
                    params = json!({});
                }
                params["path"] = json!(path);
                ("file.saveAs", params)
            } else {
                (id, params)
            }
        } else {
            (id, params)
        };
        let result = self.try_file_write(id, params, AfterSave::Stay, None, Some(reply));
        if let Err(e) = &result {
            self.set_status(e.clone());
        }
        result.map(|()| None)
    }

    fn try_file_write(
        &mut self,
        id: &str,
        params: Value,
        after: AfterSave,
        preview: Option<PathBuf>,
        reply: Option<Sender<ControlResponse>>,
    ) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (id, params, after, preview, reply);
            Err("Background file writes are unavailable in this window".into())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.file_write_pending() {
                return Err("A file is still being written".into());
            }
            self.session.settle_composition();
            let st = self.session.doc().map_err(|e| e.to_string())?;
            let export = id == "file.export";
            let template = id == "file.saveTemplate";
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| if id == "file.save" { st.path.as_deref() } else { None })
                .ok_or("missing `path`")?
                .to_owned();
            let doc = st.doc.clone();
            let (uid, revision, slide) = (st.uid, st.revision, st.selection.slide);
            let worker_path = path.clone();
            let worker_params = params.clone();
            let (rx, cancel) = crate::opening::start_cancellable_job("lantern-deck-write", move |cancelled| {
                if export {
                    file::export_snapshot_cancellable(&doc, slide, &worker_params, cancelled)
                } else {
                    let params = if template { json!({"format": "potx"}) } else { worker_params };
                    file::save_snapshot_cancellable(&doc, &worker_path, &params, cancelled)
                }.map_err(|e| e.to_string())
            })
            .map_err(|e| format!("Couldn't start writing {path}: {e}"))?;
            self.background.write_generation = self.background.write_generation.wrapping_add(1);
            self.background.write = Some(WriteJob { rx, cancel, uid, revision, id: id.into(), path, params, after, preview, reply });
            Ok(())
        }
    }

    fn pick_save_path(&mut self, format: &str) -> Option<String> {
        let st = self.session.active()?;
        let ext = super::files::save_picker_extension(format);
        let name = format!("{}.{ext}", st.title());
        self.services.pick_save.as_mut().and_then(|pick| pick(&name))
    }

    pub(super) fn choose_save_path(&mut self, format: &str, after: AfterSave) {
        if let Some(path) = self.pick_save_path(format) {
            let mut params = json!({"path": path});
            if format == "odp" {
                params["format"] = json!("odp");
            }
            let id = if format == "potx" { "file.saveTemplate" } else { "file.saveAs" };
            let _ = self.begin_file_write(id, params, after, None);
        }
    }

    pub(super) fn begin_save(&mut self, after: AfterSave) {
        if self.session.active().is_some_and(|d| d.path.is_some()) {
            let _ = self.begin_file_write("file.save", json!({}), after, None);
        } else {
            self.choose_save_path("ldeck", after);
        }
    }

    pub(crate) fn begin_close_save(&mut self) {
        self.begin_save(AfterSave::Close);
    }

    pub(crate) fn begin_quit_save(&mut self, ctx: &egui::Context) {
        let dirty = self.session.documents().iter().position(|d| d.is_dirty());
        if let Some(index) = dirty {
            self.session.set_active(index);
            self.begin_save(AfterSave::Quit);
        } else {
            self.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(super) fn poll_file_work(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.background.write else { return };
        let mut result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(format!("Writing {} stopped unexpectedly", job.path)),
        };
        let Some(mut job) = self.background.write.take() else { return };
        if matches!(job.id.as_str(), "file.save" | "file.saveAs")
            && let Ok(value) = &mut result
            && let Some(warning) = file::open_xml_resave_warning(&mut self.session, job.uid, value["path"].as_str().unwrap_or(&job.path))
        {
            value["warning"] = json!(warning);
        }
        let reply = job.reply.take();
        self.finish_file_work(ctx, job, &result);
        if let Some(reply) = reply {
            let _ = reply.send(response(result));
        }
    }

    fn finish_file_work(&mut self, ctx: &egui::Context, job: WriteJob, result: &Result<Value, String>) {
        let result = match result {
            Ok(result) => result,
            Err(e) => {
                if let Some(preview) = job.preview {
                    self.print_previews.discard(&preview);
                }
                self.set_status(e.clone());
                return;
            }
        };
        let path = result.get("path").and_then(Value::as_str).unwrap_or(&job.path);
        if job.id == "file.saveTemplate" {
            file::finish_snapshot_template(&mut self.session, job.params);
            self.set_status(tr_format(Message::SavedText, &[&path]));
            return;
        }
        if job.id == "file.export" {
            if !self.session.documents().iter().any(|d| d.uid == job.uid && d.revision == job.revision) {
                if let Some(preview) = job.preview {
                    self.print_previews.discard(&preview);
                } else {
                    self.set_status(tr_format(Message::ExportedAnEarlierRevisionTo, &[&path]));
                }
                return;
            }
            file::finish_snapshot_export(&mut self.session, job.params);
            if let Some(preview) = job.preview {
                self.open_print_preview(&preview);
            } else {
                self.set_status(tr_format(Message::Exported, &[&path]));
            }
            return;
        }
        let finished = file::finish_snapshot_save(&mut self.session, job.uid, job.revision, path.to_owned(), &job.id, job.params);
        if job.id == "file.saveAs" || path != job.path {
            // A legacy file saved under its new name: the new entry takes the old one's place.
            if job.id == "file.save" && path != job.path {
                self.forget_recent(&job.path);
            }
            self.recent_checked.remove(path);
            self.invalidate_recent_probe(path);
            self.ui.recent.retain(|p| p.as_str() != path);
            self.ui.recent.insert(0, path.to_owned());
        }
        let warning = result.get("warning").and_then(Value::as_str);
        if !finished {
            let status = tr_format(Message::SavedAnEarlierRevisionTo, &[&path]);
            self.set_status(match warning {
                Some(warning) => format!("{status}. {warning}"),
                None => status,
            });
            return;
        }
        if let Some(warning) = warning {
            self.set_status(warning);
        } else if job.id == "file.save" && path == job.path {
            self.set_status(tr(Message::Saved));
        } else {
            self.set_status(tr_format(Message::SavedText, &[&path]));
        }
        match job.after {
            AfterSave::Stay => {}
            AfterSave::Close => {
                let index = self.session.documents().iter().position(|d| d.uid == job.uid);
                if let Some(index) = index {
                    let previous = self.session.active().map(|d| d.uid);
                    self.session.set_active(index);
                    let _ = self.run_immediate("file.close", json!({}));
                    let restore = self.session.documents().iter().position(|d| Some(d.uid) == previous);
                    if let Some(index) = restore {
                        self.session.set_active(index);
                    }
                }
            }
            AfterSave::Quit => self.begin_quit_save(ctx),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn start_picked_read(
        &mut self,
        path: String,
        limit: u64,
        complete: impl FnOnce(&mut SlideApp, String, Vec<u8>) + 'static,
    ) -> bool {
        if self.background.picked_read.is_some() {
            self.set_status(std::io::Error::from(std::io::ErrorKind::WouldBlock).to_string());
            return false;
        }
        let Some(read) = self.services.worker_read else { return false };
        let source = path.clone();
        match crate::opening::start_cancellable_job("lantern-deck-read", move |cancelled| read(&source, limit, cancelled)) {
            Ok((rx, cancel)) => {
                self.background.picked_read = Some(PickedRead { path, rx, complete: Box::new(complete), _cancel: cancel });
                true
            }
            Err(e) => {
                self.set_status(e.to_string());
                false
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn poll_picked_read(&mut self) {
        let Some(read) = &self.background.picked_read else { return };
        let result = match read.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).to_string()),
        };
        let Some(read) = self.background.picked_read.take() else { return };
        match result {
            Ok(bytes) => (read.complete)(self, read.path, bytes),
            Err(e) => self.set_status(e),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn background_spelling(&mut self, ctx: &egui::Context, ignored: &str) -> Option<(Value, Value)> {
        let doc = self.session.active()?;
        let key = (doc.uid, doc.revision, lantern_deck_engine::spell::user_generation(), ignored.to_owned());
        if let Some((started, rx)) = self.background.spelling_job.take() {
            match rx.try_recv() {
                Ok(result) if started == key => self.background.spelling_result = Some((started, result)),
                Err(TryRecvError::Empty) => self.background.spelling_job = Some((started, rx)),
                _ => {}
            }
        }
        if let Some((cached, result)) = &self.background.spelling_result
            && *cached == key
        {
            return Some(result.clone());
        }
        if self.background.spelling_job.is_none() {
            let snapshot = doc.doc.clone();
            let params = json!({"ignore": ignored.lines().filter(|line| !line.is_empty()).collect::<Vec<_>>()});
            let wake = ctx.clone();
            let viewport = ctx.viewport_id();
            let result = crate::opening::start_job_with_wake(
                "lantern-deck-spelling",
                move || {
                    use lantern_deck_engine::cmd::review;
                    (review::spelling_snapshot(&snapshot, &params), review::dictionary_info_snapshot(Some(&snapshot), &json!({})))
                },
                move || wake.request_repaint_of(viewport),
            );
            match result {
                Ok(rx) => self.background.spelling_job = Some((key, rx)),
                Err(_) => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        None
    }

    pub(super) fn wake_file_work(&self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.background.startup.is_some()
            || !self.background.system_batches.is_empty()
            || self.background.checkpoint.is_some()
            || self.background.drop_read.is_some()
            || self.background.picked_read.is_some()
            || !self.background.dropped.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.file_write_pending() || self.opening.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub(super) fn file_work_ui(&self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.background.startup.as_ref().is_some_and(|startup| startup.recovery.is_some()) {
            egui::Window::new("AutoRecover").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr(Message::LookingForUnsavedPresentations));
                });
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(read) = &self.background.drop_read {
            egui::Window::new("Import").collapsible(false).resizable(false).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr_format(Message::Reading, &[&read.name]));
                });
            });
        }
        let Some(job) = &self.background.write else { return };
        let action = if job.id == "file.export" { "Exporting" } else { "Saving" };
        let name = std::path::Path::new(&job.path).file_name().and_then(|s| s.to_str()).unwrap_or(&job.path);
        egui::Modal::new(egui::Id::unique("lantern-deck-write")).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{action} {name}…"));
            });
            if ui.add_enabled(!job.cancel.is_cancelled(), egui::Button::new(tr(Message::OdpCancel))).clicked()
                || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                || crate::framework::take_window_cancel(ctx)
            {
                job.cancel.cancel();
            }
        });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::{Services, Session};

    #[test]
    fn desktop_picker_passes_its_cap_to_the_worker() {
        fn read(path: &str, cap: u64, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
            assert_eq!(std::thread::current().name(), Some("lantern-deck-read"));
            assert_eq!((path, cap), ("picked.png", 32));
            assert!(!cancelled());
            Ok(b"picture".to_vec())
        }

        let services = Services { worker_read: Some(read), ..Default::default() };
        let mut app = SlideApp::new(Session::new(), services);
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(app.start_picked_read("picked.png".into(), 32, move |_, path, bytes| {
            tx.send((path, bytes)).unwrap();
        }));
        for _ in 0..500 {
            app.poll_picked_read();
            if app.background.picked_read.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(rx.try_recv().unwrap(), ("picked.png".to_owned(), b"picture".to_vec()));
    }

    #[test]
    fn control_save_preserves_the_selected_format_and_replies_after_completion() {
        use crate::control::{ControlRequest, Outcome, handle};

        let session = Session::with_new();
        let destination = std::env::temp_dir().join(format!("lantern-deck-control-{}.odp", session.active().unwrap().uid));
        let path = destination.to_str().unwrap().to_owned();
        let services = Services {
            pick_save: Some(Box::new(move |suggestion| {
                assert!(suggestion.ends_with(".odp"));
                Some(path.clone())
            })),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut app = SlideApp::new(session, services);
        let (request, reply) = ControlRequest::new("app.save", json!({"format": "odp", "allowLossy": true}));
        assert!(matches!(handle(&mut app, &ctx, &request), Outcome::Deferred));
        assert!(app.file_write_pending());
        assert!(matches!(reply.try_recv(), Err(TryRecvError::Empty)));
        for _ in 0..500 {
            app.poll_file_work(&ctx);
            if !app.file_write_pending() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let response = reply.try_recv().unwrap();
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["result"]["path"], destination.to_str().unwrap());
        assert_eq!(app.session.active().unwrap().path.as_deref(), destination.to_str());
        std::fs::remove_file(destination).unwrap();
    }

    #[test]
    fn background_template_picker_suggests_potx_and_saves_a_copy() {
        let mut session = Session::with_new();
        session.execute("slide.new", &json!({})).unwrap();
        let doc = session.active().unwrap();
        let revision = doc.revision;
        let destination = std::env::temp_dir().join(format!("lantern-deck-template-{}.potx", doc.uid));
        let path = destination.to_str().unwrap().to_owned();
        let services = Services {
            pick_save: Some(Box::new(move |suggestion| {
                assert!(suggestion.ends_with(".potx"));
                Some(path.clone())
            })),
            ..Default::default()
        };
        let mut app = SlideApp::new(session, services);
        app.enable_background_work();
        app.run("file.saveTemplate", json!({})).unwrap();
        let job = app.background.write.take().unwrap();
        let result = job.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(result.is_ok(), "{result:?}");
        app.finish_file_work(&egui::Context::default(), job, &result);
        let doc = app.session.active().unwrap();
        assert!(doc.path.is_none());
        assert_eq!(doc.revision, revision);
        assert!(doc.is_dirty());
        std::fs::remove_file(destination).unwrap();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl SlideApp {
    /// Defer recovery and command-line files until the native editor has painted.
    pub fn queue_native_startup(&mut self, paths: Vec<String>, sample: bool, show: bool) {
        if self.session.recovery_dir.is_some()
            && let Err(e) = self.session.enable_background_recovery()
        {
            self.set_status(tr_format(Message::CouldntStartAutoRecover, &[&e]));
        }
        self.background.startup = Some(Startup { recovery: None, queued: false, paths, sample, show });
    }

    /// Queue a batch delivered by the operating system. The reader and progress UI are shared
    /// with File → Open; only command-line launch uses the automatic PowerPoint Show behavior.
    pub fn queue_system_open(&mut self, paths: Vec<String>, auto_play: bool) {
        self.background.system_batches.push_back(SystemOpen { paths: paths.into(), last_opened: None, auto_play, play_from_start: false });
    }

    pub(super) fn poll_recent_probe(&mut self) {
        let Some(probe) = self.background.recent_probe.take() else { return };
        match probe.rx.try_recv() {
            Ok(exists) => {
                if probe.accept && self.ui.recent.contains(&probe.path) {
                    self.record_recent_probe(probe.path, exists);
                }
            }
            Err(TryRecvError::Empty) => self.background.recent_probe = Some(probe),
            Err(TryRecvError::Disconnected) if probe.accept && self.ui.recent.contains(&probe.path) => {
                self.record_recent_probe(probe.path, true);
            }
            Err(TryRecvError::Disconnected) => {}
        }
    }

    fn start_recent_probe(&mut self, path: &str, ctx: &egui::Context) {
        if self.background.recent_probe.is_some() {
            return;
        }
        let path_buf = std::path::PathBuf::from(path);
        let wake = ctx.clone();
        match crate::opening::start_job_with_wake("lantern-deck-recent", move || path_buf.is_file(), move || wake.request_repaint()) {
            Ok(rx) => self.background.recent_probe = Some(RecentProbe { path: path.into(), accept: true, rx }),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(_) => self.record_recent_probe(path.into(), true),
        }
    }

    pub(super) fn poll_native_startup(&mut self) {
        if let Some(mut startup) = self.background.startup.take() {
            if !self.fonts_ready {
                self.background.startup = Some(startup);
                return;
            }
            if !startup.queued && self.session.recovery_dir.is_some() {
                startup.queued = true;
                match self.session.queue_recovery_open() {
                    Ok(rx) => startup.recovery = Some(rx),
                    Err(e) => self.set_status(tr_format(Message::CouldntReadAutoRecoverInformation, &[&e])),
                }
            }
            if let Some(rx) = &startup.recovery {
                match rx.try_recv() {
                    Ok(recovered) => {
                        let n = lantern_deck_engine::recovery::adopt(&mut self.session, recovered).len();
                        if n > 0 {
                            self.set_status(tr_format(Message::RecoveredUnsavedPresentationFromTheLastSession, &[&n, &(if n == 1 { "" } else { "s" })]));
                        }
                    }
                    Err(TryRecvError::Empty) => {
                        self.background.startup = Some(startup);
                        return;
                    }
                    Err(TryRecvError::Disconnected) => self.set_status(tr(Message::ReadingAutoRecoverInformationStoppedUnexpectedly)),
                }
            }
            if startup.sample
                && let Err(e) = lantern_deck_engine::sample::open_sample(&mut self.session)
            {
                log::error!("sample: {e}");
            }
            self.background.system_batches.push_front(SystemOpen {
                paths: startup.paths.into(),
                last_opened: None,
                auto_play: true,
                play_from_start: startup.show,
            });
        }
        if self.opening.is_some() {
            return;
        }
        while let Some(batch) = self.background.system_batches.front_mut() {
            if let Some(path) = batch.paths.pop_front() {
                self.open_path_in_background(&path);
                self.background.system_active = self.opening.is_some();
                if self.background.system_active {
                    return;
                }
            } else if let Some(batch) = self.background.system_batches.pop_front() {
                let play_show = batch.auto_play
                    && batch.last_opened.is_some_and(|path| {
                        let name = path.to_ascii_lowercase();
                        name.ends_with(".ppsx") || name.ends_with(".pps")
                    });
                if play_show {
                    self.start_show(self.show_start_index(), false);
                }
                if batch.play_from_start {
                    self.start_show(0, false);
                }
            }
        }
    }

    pub(super) fn tick_recovery(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.background.checkpoint.take() {
            match rx.try_recv() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => self.set_status(tr_format(Message::CouldntSaveAutoRecoverInformation, &[&e])),
                Err(TryRecvError::Disconnected) => self.set_status(tr(Message::SavingAutoRecoverInformationStoppedUnexpectedly)),
                Err(TryRecvError::Empty) => self.background.checkpoint = Some(rx),
            }
        }
        if self.background.startup.is_some() || self.quit_confirmed || self.background.close_after_recovery {
            return;
        }
        let every = (self.session.prefs.recovery_minutes * 60.0).max(10.0);
        let now = super::monotonic_secs();
        if now - self.last_recovery > every && self.background.checkpoint.is_none() {
            self.last_recovery = now;
            if self.session.documents().iter().any(|d| d.is_dirty()) {
                match self.session.queue_recovery_checkpoint() {
                    Ok(rx) => self.background.checkpoint = Some(rx),
                    Err(e) => self.set_status(tr_format(Message::CouldntSaveAutoRecoverInformation, &[&e])),
                }
            }
        }
        if self.background.checkpoint.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.session.documents().iter().any(|d| d.is_dirty()) {
            ctx.request_repaint_after(Duration::from_secs_f64((every - (now - self.last_recovery)).clamp(0.5, every)));
        }
    }

    pub(crate) fn hold_close_for_recovery(&mut self, ctx: &egui::Context) -> bool {
        if !self.session.background_recovery_pending() {
            return false;
        }
        self.background.close_after_recovery = true;
        ctx.request_repaint_after(Duration::from_millis(100));
        true
    }

    pub(crate) fn resume_recovery_close(&mut self, ctx: &egui::Context) {
        if self.background.close_after_recovery && !self.hold_close_for_recovery(ctx) {
            self.background.close_after_recovery = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl SlideApp {
    pub(crate) fn system_path_finished(&mut self, path: String, opened: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        if std::mem::take(&mut self.background.system_active) {
            if let Some(batch) = self.background.system_batches.front_mut()
                && opened
            {
                batch.last_opened = Some(path);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (path, opened);
    }

    pub(crate) fn cancel_system_open(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if std::mem::take(&mut self.background.system_active) {
            self.background.system_batches.pop_front();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl SlideApp {
    pub(super) fn queue_drops(&mut self, files: Vec<egui::DroppedFileHandle>) {
        if files.is_empty() {
            return;
        }
        self.background.drop_generation = self.background.drop_generation.wrapping_add(1);
        let batch = self.background.drop_generation;
        let target = self.capture_file_target();
        let revision = self.session.active().map(|d| d.revision);
        for file in files {
            self.background.dropped.push_back(QueuedDrop {
                batch,
                req: super::PendingFile { id: 0, purpose: super::FilePurpose::Infer, target },
                file,
                revision,
            });
        }
    }

    fn update_drop_batch(&mut self, batch: u64) {
        let target = self.capture_file_target();
        let revision = self.session.active().map(|d| d.revision);
        for queued in self.background.dropped.iter_mut().filter(|queued| queued.batch == batch) {
            queued.req.target = target;
            queued.revision = revision;
        }
    }

    pub(super) fn poll_drop(&mut self) {
        if let Some(read) = self.background.drop_read.take() {
            match read.rx.try_recv() {
                Ok(Ok(prepared)) => {
                    if let Some(open) = prepared.open {
                        match file::adopt_snapshot_bytes(&mut self.session, open.file, open.used_fonts, prepared.params) {
                            Ok(_) => self.update_drop_batch(read.batch),
                            Err(e) => self.notify(e.to_string()),
                        }
                        self.drain_requests();
                    } else {
                        let valid = match read.req.target {
                            super::FileTarget::Absent => true,
                            super::FileTarget::Document { doc, .. } => {
                                self.session.documents().iter().any(|d| d.uid == doc && Some(d.revision) == read.revision)
                            }
                        };
                        if valid {
                            let target = read.req.target;
                            self.apply_prepared_file(read.req, &read.name, prepared.cmd, prepared.params);
                            // Files from the same drop may be inserted one after another. A
                            // revision produced by this drop itself does not invalidate them.
                            if let super::FileTarget::Document { doc, .. } = target
                                && let Some(st) = self.session.documents().iter().find(|d| d.uid == doc)
                            {
                                for queued in &mut self.background.dropped {
                                    if queued.batch == read.batch
                                        && matches!(queued.req.target, super::FileTarget::Document { doc: uid, .. } if uid == doc)
                                        && queued.revision == read.revision
                                    {
                                        queued.revision = Some(st.revision);
                                    }
                                }
                            } else if matches!(target, super::FileTarget::Absent) {
                                self.update_drop_batch(read.batch);
                            }
                        } else {
                            self.set_status(tr_format(Message::WasSkippedBecauseItsPresentationChanged, &[&read.name]));
                        }
                    }
                }
                Ok(Err((e, true))) => self.notify(e),
                Ok(Err((e, false))) => self.set_status(e),
                Err(TryRecvError::Empty) => {
                    self.background.drop_read = Some(read);
                    return;
                }
                Err(TryRecvError::Disconnected) => self.notify(format!("Reading {} stopped unexpectedly", read.name)),
            }
        }
        let Some(queued) = self.background.dropped.pop_front() else { return };
        let name = queued.file.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "dropped file".into());
        let worker_name = name.clone();
        let purpose = queued.req.purpose;
        let file = queued.file;
        match crate::opening::start_job("lantern-deck-drop", move || {
            let bytes = file.bytes().map_err(|e| (e, false))?;
            let cmd = super::files::command_for(purpose, &worker_name, &bytes).map_err(|e| (e, false))?;
            let open = if cmd == "file.openBytes" {
                let loaded = file::loaded_file(&worker_name, &bytes).map_err(|e| (e.to_string(), true))?;
                Some(crate::opening::PreparedOpen::new(loaded))
            } else {
                None
            };
            let params = super::files::external_params(cmd, &worker_name, &bytes);
            Ok(PreparedDrop { cmd, params, open })
        }) {
            Ok(rx) => self.background.drop_read = Some(DropRead { batch: queued.batch, req: queued.req, name, revision: queued.revision, rx }),
            Err(e) => self.notify(format!("Couldn't start reading {name}: {e}")),
        }
    }
}

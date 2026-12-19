// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Opening a presentation in the background (#350): reading and parsing a large PPTX no longer
//! freezes the window. A modal shows the file being opened and the time so far, and Cancel (or
//! Escape) gives the window back at once and signals the worker to stop.

use crate::i18n::{Message, tr, tr_format};
use crate::SlideApp;
use crate::control::{ControlResponse, response};
use lantern_deck_engine::cmd::file::LoadedFile;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
pub(crate) struct JobCancel(Arc<AtomicBool>);

impl JobCancel {
    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl Drop for JobCancel {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(not(target_arch = "wasm32"))]
const JOB_LIMIT: usize = 16;
#[cfg(not(target_arch = "wasm32"))]
static JOBS: AtomicUsize = AtomicUsize::new(0);

#[cfg(not(target_arch = "wasm32"))]
struct JobSlot(&'static AtomicUsize);

#[cfg(not(target_arch = "wasm32"))]
impl JobSlot {
    fn acquire(jobs: &'static AtomicUsize, limit: usize) -> std::io::Result<Self> {
        jobs.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < limit).then_some(n + 1))
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::WouldBlock))?;
        Ok(Self(jobs))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for JobSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_cancellable_job<T: Send + 'static>(
    name: &str,
    work: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> T + Send + 'static,
) -> std::io::Result<(Receiver<T>, JobCancel)> {
    let cancel = JobCancel::default();
    let flag = Arc::clone(&cancel.0);
    let rx = start_job(name, move || work(&|| flag.load(Ordering::Relaxed)))?;
    Ok((rx, cancel))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_job_with_wake<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
    wake: impl FnOnce() + Send + 'static,
) -> std::io::Result<Receiver<T>> {
    let slot = JobSlot::acquire(&JOBS, JOB_LIMIT)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let work = lantern_deck_engine::file_access::inherit_scope(work);
    let work = lantern_deck_engine::i18n::inherit_language(work);
    std::thread::Builder::new().name(name.into()).spawn(move || {
        let result = work();
        drop(slot);
        let _ = tx.send(result);
        wake();
    })?;
    Ok(rx)
}

/// Run a job with an owned input and return a receiver the UI can poll without waiting.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_job<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<Receiver<T>> {
    start_job_with_wake(name, work, || {})
}

/// A presentation being read on a background thread.
pub struct Opening {
    pub path: String,
    pub started_ms: f64,
    /// Monotonic identity of this attempt. Cancelling and reopening the same path must not match
    /// a click queued for the previous progress window's Cancel button.
    pub(crate) generation: u64,
    rx: Receiver<Result<PreparedOpen, String>>,
    cancel: JobCancel,
    reply: Option<Sender<ControlResponse>>,
}

pub(crate) struct PreparedOpen {
    pub(crate) file: LoadedFile,
    pub(crate) used_fonts: Vec<String>,
}

impl PreparedOpen {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn new(file: LoadedFile) -> Self {
        Self::prepare(file, &|| false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn with_cancel(file: LoadedFile, cancelled: &dyn Fn() -> bool) -> Result<Self, String> {
        let prepared = Self::prepare(file, cancelled);
        if cancelled() {
            return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).to_string());
        }
        Ok(prepared)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn prepare(file: LoadedFile, cancelled: &dyn Fn() -> bool) -> Self {
        let used_fonts = lantern_deck_engine::fonts::used_fonts(&file.doc);
        // Catalog lookups happen off the UI thread. Embedded faces are installed on adoption
        // so a cancelled file never changes the fonts used by the editor.
        let db = lantern_deck_fonts::FontDb::global();
        for family in used_fonts.iter().filter(|family| !family.starts_with('.')) {
            if cancelled() {
                break;
            }
            db.has_family(family);
        }
        Self { file, used_fonts }
    }
}

impl Opening {
    /// The file name shown in the window.
    pub fn name(&self) -> String {
        std::path::Path::new(&self.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.path.clone())
    }

    /// A progress window for identity tests; the receiver never yields a file.
    #[cfg(test)]
    pub(crate) fn for_test(path: &str) -> Self {
        let (_tx, rx) = std::sync::mpsc::channel();
        Opening { path: path.to_string(), started_ms: 0.0, generation: 0, rx, cancel: JobCancel::default(), reply: None }
    }
}

impl SlideApp {
    /// Open `path` without blocking the UI: the file is read on a thread and the progress window
    /// shows until it arrives. Without threads (the web build) it opens at once.
    pub fn open_path_in_background(&mut self, path: &str) {
        let _language = crate::i18n::LanguageScope::enter(self.language());
        #[cfg(target_arch = "wasm32")]
        {
            if let Err(e) = self.open_path(path) {
                self.notify(e);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = self.start_opening(path, None) {
            if self.opening.is_some() {
                self.set_status(e);
            } else {
                self.notify(e);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn start_opening(&mut self, path: &str, reply: Option<Sender<ControlResponse>>) -> Result<(), String> {
        if let Some(o) = &self.opening {
            return Err(format!("Still opening {}", o.name()));
        }
        let p = path.to_string();
        let (rx, cancel) = start_cancellable_job("lantern-deck-open", move |cancelled| {
            let file = lantern_deck_engine::cmd::file::read_presentation_file_cancellable(&p, cancelled).map_err(|e| e.to_string())?;
            PreparedOpen::with_cancel(file, cancelled)
        })
        .map_err(|e| format!("{path}: couldn't start opening the file: {e}"))?;
        self.opening_generation = self.opening_generation.wrapping_add(1).max(1);
        self.opening = Some(Opening { path: path.to_string(), started_ms: crate::now_ms(), generation: self.opening_generation, rx, cancel, reply });
        Ok(())
    }

    /// Stop waiting for the file being opened; the presentation stays as it is.
    pub fn cancel_opening(&mut self) {
        if let Some(o) = self.opening.take() {
            o.cancel.cancel();
            let message = format!("Stopped opening {}", o.name());
            self.set_status(message.clone());
            self.cancel_system_open();
            if let Some(reply) = o.reply {
                let _ = reply.send(response(Err(message)));
            }
        }
    }

    /// Take the background read's result when it has arrived.
    pub(crate) fn poll_opening(&mut self) {
        let Some(o) = &self.opening else { return };
        let r = match o.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(format!("{}: reading the file stopped unexpectedly", o.path)),
        };
        let Some(o) = self.opening.take() else { return };
        let result = r.and_then(|f| {
            // Into the session through the command path, like file.open: journaled and guarded.
            let token = self.session.stage_loaded_with_fonts(f.file, Some(f.used_fonts));
            self.session.execute("file.adopt", &serde_json::json!({"path": o.path, "token": token})).map(|_| ()).map_err(|e| e.to_string())
        });
        match &result {
            Ok(()) => self.note_recent(&o.path),
            // Over the start screen too, like a failed file.open (#346).
            Err(e) => self.notify(e.clone()),
        }
        self.system_path_finished(o.path, result.is_ok());
        if let Some(reply) = o.reply {
            let _ = reply.send(response(result.map(|()| serde_json::Value::Null)));
        }
    }

    /// The progress window over everything while a file opens.
    pub(crate) fn opening_ui(&mut self, ctx: &egui::Context) {
        let Some(o) = &self.opening else { return };
        let name = o.name();
        let secs = ((crate::now_ms() - o.started_ms) / 1000.0).max(0.0);
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("lantern-deck-opening")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(18.0));
                ui.label(tr_format(Message::Opening, &[&name]));
            });
            ui.add_space(6.0);
            ui.weak(format!("Reading the file: {secs:.0} s"));
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancel = ui.button(tr(Message::OdpCancel)).clicked();
            });
        });
        if cancel || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) || crate::framework::take_window_cancel(ctx) {
            self.cancel_opening();
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use lantern_deck_engine::Session;

    fn saved_deck(name: &str, slides: usize) -> String {
        let mut s = Session::with_new();
        for _ in 1..slides {
            s.execute("slide.new", &serde_json::json!({})).unwrap();
        }
        let path = std::env::temp_dir().join(format!("lantern-deck-opening-{}-{name}.ldeck", std::process::id()));
        let path = path.to_string_lossy().to_string();
        s.execute("file.saveAs", &serde_json::json!({"path": path})).unwrap();
        path
    }

    fn wait(app: &mut SlideApp) {
        for _ in 0..500 {
            app.poll_opening();
            if app.opening.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("opening did not finish");
    }

    #[test]
    fn a_cancelled_worker_holds_its_slot_until_it_exits() {
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        let slot = JobSlot::acquire(&ACTIVE, 1).unwrap();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (exit_tx, exit_rx) = std::sync::mpsc::channel();
        let (rx, cancel) = start_cancellable_job("test-cancel", move |cancelled| {
            ready_tx.send(()).unwrap();
            exit_rx.recv().unwrap();
            drop(slot);
            cancelled()
        }).unwrap();
        let timeout = std::time::Duration::from_secs(5);
        ready_rx.recv_timeout(timeout).unwrap();
        cancel.cancel();
        assert!(JobSlot::acquire(&ACTIVE, 1).is_err());
        exit_tx.send(()).unwrap();
        assert!(rx.recv_timeout(timeout).unwrap());
        assert!(JobSlot::acquire(&ACTIVE, 1).is_ok());
    }

    #[test]
    fn a_legacy_deck_opens_in_the_background() {
        let path = std::env::temp_dir().join(format!("lantern-deck-open-legacy-{}.deckcraft", std::process::id()));
        std::fs::write(&path, include_bytes!("../../format/tests/golden/deck.deckcraft")).unwrap();
        let mut app = SlideApp::new(Session::new(), crate::Services::default());
        app.open_path_in_background(path.to_str().unwrap());
        wait(&mut app);
        assert_eq!(app.session.active().unwrap().path.as_deref(), path.to_str());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn opens_in_the_background_and_adds_the_document() {
        let path = saved_deck("ok", 3);
        let mut app = SlideApp::new(Session::new(), crate::Services::default());
        app.open_path_in_background(&path);
        assert!(app.opening.is_some(), "the read runs on a thread");
        wait(&mut app);
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.active().unwrap().doc.slides.len(), 3);
        assert_eq!(app.ui.recent.first(), Some(&path));
        // It went in through the command path (journaled like file.open).
        assert_eq!(app.session.journal.last().map(|(id, _)| id.as_str()), Some("file.adopt"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn cancel_drops_the_result() {
        let path = saved_deck("cancel", 2);
        let mut app = SlideApp::new(Session::with_new(), crate::Services::default());
        app.open_path_in_background(&path);
        app.cancel_opening();
        assert!(app.opening.is_none());
        std::thread::sleep(std::time::Duration::from_millis(200));
        app.poll_opening();
        assert_eq!(app.session.documents().len(), 1, "nothing is added after Cancel");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn errors_are_shown_and_a_second_open_waits() {
        let mut app = SlideApp::new(Session::new(), crate::Services::default());
        app.open_path_in_background("/nonexistent/lantern-deck/missing.pptx");
        app.open_path_in_background("/nonexistent/lantern-deck/other.pptx");
        assert!(app.status.as_ref().is_some_and(|(m, _)| m.starts_with("Still opening missing.pptx")));
        wait(&mut app);
        assert!(app.session.documents().is_empty());
        assert!(app.toast.as_ref().is_some_and(|t| t.text.contains("missing.pptx")), "the reason is shown");
    }

    /// Opening a path displays progress; cancelling closes the progress window without opening the
    /// deck.
    #[test]
    fn the_progress_window_shows_and_cancel_closes_it() {
        use egui_kittest::kittest::Queryable;
        let mut app = SlideApp::new(Session::with_new(), crate::Services::default());
        // A read that never answers: the window stays until Cancel.
        let (_tx, rx) = std::sync::mpsc::channel();
        app.opening = Some(Opening { path: "/decks/Big deck.pptx".into(), started_ms: crate::now_ms(), generation: 1, rx, cancel: JobCancel::default(), reply: None });
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1000.0, 700.0))
            .build_ui_state(
                |ui, app: &mut SlideApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        harness.run_steps(3);
        harness.get_by_label("Opening Big deck.pptx…");
        harness.get_by_label("Cancel").click();
        harness.run_steps(2);
        assert!(harness.state().opening.is_none());
        assert_eq!(harness.state().session.documents().len(), 1);
    }

    /// A deck of `slides` slides saved as `file` (its extension picks the format).
    fn saved_as(file: &str, slides: usize) -> String {
        let mut s = Session::with_new();
        for _ in 1..slides {
            s.execute("slide.new", &serde_json::json!({})).unwrap();
        }
        let dir = std::env::temp_dir().join(format!("lantern-deck-opening-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file).to_string_lossy().to_string();
        s.execute("file.saveAs", &serde_json::json!({"path": path})).unwrap();
        path
    }

    /// #862: a PowerPoint Show handed over by the system (command line, double-click) starts its
    /// slide show at once, full screen and from the first slide; so does a 97-2003 `.pps`. The
    /// `.pps` is a real 97-2003 file (built by `crates/ppt`'s tests), not a `.pptx` under that name.
    #[test]
    fn a_ppsx_from_the_system_starts_the_show() {
        let legacy = std::env::temp_dir().join(format!("lantern-deck-opening-{}", std::process::id())).join("Old talk.pps");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, include_bytes!("../../ppt/tests/fixtures/old-talk.pps")).unwrap();
        for path in [saved_as("Talk.PPSX", 3), legacy.to_string_lossy().to_string()] {
            let mut app = SlideApp::new(Session::new(), crate::Services::default());
            assert!(app.open_from_system(std::slice::from_ref(&path)).is_empty());
            assert_eq!(app.session.documents().len(), 1);
            let show = app.show.as_ref().expect("the slide show started");
            assert_eq!(show.state.slide, 0);
            assert!(!show.reading, "full screen, not Reading View");
            std::fs::remove_file(&path).ok();
        }
    }

    /// #862: a `.pptx` from the system opens for editing, and so does a `.ppsx` followed by a
    /// `.pptx`: the show would otherwise play the deck opened last.
    #[test]
    fn a_pptx_from_the_system_opens_for_editing() {
        let pptx = saved_as("edit.pptx", 3);
        let ppsx = saved_as("first.ppsx", 2);
        let mut app = SlideApp::new(Session::new(), crate::Services::default());
        assert!(app.open_from_system(std::slice::from_ref(&pptx)).is_empty());
        assert!(app.show.is_none());
        assert!(app.open_from_system(&[ppsx.clone(), pptx.clone()]).is_empty());
        assert_eq!(app.session.documents().len(), 3);
        assert!(app.show.is_none(), "the last file is a .pptx");
        std::fs::remove_file(&pptx).ok();
        std::fs::remove_file(&ppsx).ok();
    }

    /// #862: File › Open opens a `.ppsx` for editing, as PowerPoint does.
    #[test]
    fn file_open_opens_a_ppsx_for_editing() {
        let path = saved_as("open.ppsx", 2);
        let mut app = SlideApp::new(Session::new(), crate::Services::default());
        app.open_path_in_background(&path);
        wait(&mut app);
        assert_eq!(app.session.active().unwrap().doc.slides.len(), 2);
        assert!(app.show.is_none());
        assert_eq!(app.ui.view, crate::ViewMode::Normal);
        std::fs::remove_file(&path).ok();
    }

    /// #862: Esc, or a click past the end screen, ends the `.ppsx` show and leaves the deck open in
    /// the editor (PowerPoint closes it instead).
    #[test]
    fn leaving_the_ppsx_show_keeps_the_deck_open() {
        let path = saved_as("leave.ppsx", 2);
        for leave in [egui::Key::Escape, egui::Key::ArrowRight] {
            let mut app = SlideApp::new(Session::new(), crate::Services::default());
            assert!(app.open_from_system(std::slice::from_ref(&path)).is_empty());
            let mut harness = egui_kittest::Harness::builder()
                .with_context_setup(crate::framework::install_headless)
                .with_size(egui::vec2(1000.0, 700.0))
                .build_ui_state(
                    |ui, app: &mut SlideApp| {
                        app.logic(ui.ctx());
                        app.ui(ui);
                    },
                    app,
                );
            harness.run_steps(3);
            assert!(harness.state().show.is_some(), "the show is running");
            if leave == egui::Key::ArrowRight {
                for _ in 0..2 {
                    harness.key_press(egui::Key::ArrowRight);
                    harness.run_steps(2);
                }
                assert!(harness.state().show.as_ref().is_some_and(|s| s.ended), "the end screen");
            }
            harness.key_press(leave);
            harness.run_steps(2);
            assert!(harness.state().show.is_none(), "{leave:?} ends the show");
            assert_eq!(harness.state().session.documents().len(), 1, "{leave:?}: the deck stays open");
            assert_eq!(harness.state().ui.view, crate::ViewMode::Normal);
        }
        std::fs::remove_file(&path).ok();
    }
}

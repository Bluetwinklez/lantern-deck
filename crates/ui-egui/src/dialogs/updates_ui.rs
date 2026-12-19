// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! One background check at start-up (and on demand from Help) for a newer release, the modal
//! prompt that offers to update and restart, and the result of a check, as lantern-update's dialogs
//! on the app's [`DialogHost`](lantern_ui::dialog::DialogHost). The flow itself is
//! `lantern_update::updater::Updater`.

use crate::i18n::{Message, tr};
use lantern_ui::dialog::DialogResult;
use lantern_update::stack_dialogs::{CheckChoice, UpdateCheckDialog};
use lantern_update::updater::{Action, Status, Updater};

use crate::SlideApp;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What Help > Check for Updates… answers in Nightly, which Lantern updates.
const NIGHTLY_UPDATES: Message = Message::NightlyUpdateNotice;

pub(crate) struct Runtime {
    updater: Updater,
    /// The desktop host allows the check at start; tests and the web build leave it off. It runs only
    /// when the user has also turned on `Prefs::update_check_at_start`.
    enabled: bool,
    check_requested: bool,
    /// The stable self-updater (its feed, cache and records under Stable's folders) is a stable
    /// service only. The launch identity is read once, when the UI state is built, so every entry
    /// point below agrees and no test can reselect the process-wide identity.
    stable_services: bool,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            updater: Updater::new(&crate::UPDATE_APP, VERSION),
            enabled: false,
            check_requested: false,
            stable_services: crate::os_window::stable_services_allowed(),
        }
    }
}

pub(crate) fn enable(app: &mut SlideApp) {
    app.updates_rt.enabled = true;
}

/// Help > Check for Updates…: runs a check and reports the outcome either way. Nightly has no
/// update check of its own (the Launcher owns the install) and never touches Stable's updater.
pub(crate) fn request_check(app: &mut SlideApp) -> Result<(), String> {
    if !app.updates_rt.stable_services {
        return Err(tr(NIGHTLY_UPDATES).into());
    }
    if !matches!(app.updates_rt.updater.status(), Status::Checking) {
        app.updates_rt.check_requested = true;
    }
    Ok(())
}

/// Starts the helper of an update that is ready, so that it installs once the process has exited.
/// Later calls do nothing; Nightly has no ready stable update to start.
pub(crate) fn start_pending_update(app: &mut SlideApp) {
    if app.updates_rt.stable_services {
        app.updates_rt.updater.start_pending_update();
    }
}

/// Whether the check at start runs: the host allows it (the desktop app) and the user turned it on
/// in Preferences. Neither alone is enough, so a fresh install makes no network request on its own.
pub(crate) fn checks_at_start(host_allows: bool, user_enabled: bool) -> bool {
    host_allows && user_enabled
}

pub(crate) fn tick(app: &mut SlideApp, ctx: &egui::Context) {
    // The check at start is the user's choice (Preferences); it is off until they turn it on.
    let at_start = app.session.prefs.update_check_at_start;
    let rt = &mut app.updates_rt;
    if !rt.stable_services {
        return;
    }
    if std::mem::take(&mut rt.check_requested) {
        rt.updater.check_now();
    } else if checks_at_start(rt.enabled, at_start) {
        rt.updater.check_at_start();
    }
    rt.updater.tick(ctx);
}

/// One pass of the update flow, before the dialog host runs (`SlideApp::ui`): answers the result
/// dialog closed in the last pass, drives the startup prompt, and keeps the result dialog open and
/// current while the updater has something to report.
pub(crate) fn show(app: &mut SlideApp, ctx: &egui::Context) {
    if !app.updates_rt.stable_services {
        return;
    }
    // An installation starts, and a ready update asks the app to close, only while nothing is unsaved.
    let clean = !app.session.documents().iter().any(|d| d.is_dirty());
    // Answered before the dialog is kept open below, so a dismissed result does not open again.
    if let Some(result) = app.framework_dialogs.take::<UpdateCheckDialog>() {
        answer(&mut app.updates_rt, ctx, result, clean);
    }
    match app.updates_rt.updater.run(&mut app.framework_dialogs, clean) {
        Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        // The app's close path asks about unsaved work; `on_exit` starts the restart helper.
        Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
    // The result dialog reports a requested check, and at the first start after an update what
    // that update came to (installed, or why it failed).
    let updater = &app.updates_rt.updater;
    let reports = !matches!(updater.status(), Status::Idle);
    let (status, installing, message) = (updater.status().clone(), updater.is_installing(), updater.status_message());
    let open = app.framework_dialogs.is_open::<UpdateCheckDialog>();
    if reports && !open {
        app.framework_dialogs.open(UpdateCheckDialog::new(VERSION));
    } else if !reports && open {
        app.framework_dialogs.cancel::<UpdateCheckDialog>(ctx);
    }
    if let Some(dialog) = app.framework_dialogs.get_mut::<UpdateCheckDialog>() {
        dialog.set_status(status);
        dialog.set_installing(installing);
        dialog.set_message(message);
    }
}

/// Acts on the result dialog's answer.
fn answer(rt: &mut Runtime, ctx: &egui::Context, result: DialogResult<CheckChoice>, clean: bool) {
    match result {
        DialogResult::Ok(CheckChoice::CheckNow | CheckChoice::CheckAgain) => rt.check_requested = true,
        // The next pass's `run` asks the window to close once nothing is unsaved.
        DialogResult::Ok(CheckChoice::RestartToUpdate) => rt.updater.restart_to_update(),
        DialogResult::Ok(CheckChoice::Update) => {
            rt.updater.request_install(clean);
        }
        DialogResult::Ok(CheckChoice::Download) => ctx.open_url(egui::OpenUrl::new_tab(crate::UPDATE_APP.releases_url())),
        // OK, Esc and the close box dismiss the outcome it showed.
        _ => rt.updater.dismiss_status(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};

    use super::*;

    /// A fresh install makes no network request by itself: the check at start needs the user's
    /// preference as well as the desktop host, and a manual check does not depend on either.
    #[test]
    fn the_check_at_start_is_off_until_the_user_turns_it_on() {
        let prefs = lantern_deck_engine::Prefs::default();
        assert!(!prefs.update_check_at_start);
        assert!(!checks_at_start(true, prefs.update_check_at_start));
        assert!(!checks_at_start(false, true));
        assert!(checks_at_start(true, true));
        // The preference is stored, and an older prefs file without it reads as off.
        let on = lantern_deck_engine::Prefs { update_check_at_start: true, ..Default::default() };
        let back: lantern_deck_engine::Prefs = serde_json::from_value(serde_json::to_value(&on).unwrap()).unwrap();
        assert!(back.update_check_at_start);
        let old: lantern_deck_engine::Prefs = serde_json::from_str(r#"{"author": "Ann"}"#).unwrap();
        assert!(!old.update_check_at_start);
        // Help ▸ Check for Updates still works with it off.
        let root = records_dir("manual");
        let paths = lantern_update::Paths::under(&root);
        let (mut app, _keep_check_pending) = app_with_records(&root, paths);
        assert!(!app.session.prefs.update_check_at_start);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut app, &ctx);
        assert_eq!(app.updates_rt.updater.status(), &Status::Idle);
        request_check(&mut app).unwrap();
        frame(&mut app, &ctx);
        assert_eq!(app.updates_rt.updater.status(), &Status::Checking);
        assert!(app.framework_dialogs.is_open::<UpdateCheckDialog>());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_offered_release_opens_the_prompt() {
        let mut app = SlideApp::new(lantern_deck_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        assert!(!app.updates_rt.updater.prompt_open());
        app.updates_rt.updater.offer(lantern_update::Release { tag: "v99.0.0".into(), ..Default::default() });
        // The offer reads on a thread whether this copy can install the release itself; a later
        // pass's tick opens the prompt.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.updates_rt.updater.prompt_open() && std::time::Instant::now() < deadline {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                tick(&mut app, ui.ctx());
                show(&mut app, ui.ctx());
                app.framework_dialogs.run(ui);
            })
            .textures_delta
            .clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(app.updates_rt.updater.prompt_open());
    }

    /// An app whose updater keeps its outcome records under `root`, reads no launcher choice and
    /// uses a local release source. Keep the check pending while the tests inspect the dialog.
    fn app_with_records(root: &std::path::Path, paths: lantern_update::Paths) -> (SlideApp, mpsc::Sender<()>) {
        let (keep_check_pending, check) = mpsc::channel::<()>();
        let check = Mutex::new(check);
        let mut app = SlideApp::new(lantern_deck_engine::Session::new(), crate::Services::default());
        app.updates_rt.updater = Updater::new(&crate::UPDATE_APP, VERSION)
            .with_paths(paths)
            .with_pins_path(root.join("pins.json"))
            .with_source(Arc::new(move || {
                let _ = check.lock().unwrap().recv();
                Ok(None)
            }));
        app.enable_update_checks();
        (app, keep_check_pending)
    }

    /// Nightly is updated by Lantern: the stable feed, its cache and its records (all
    /// under Stable's folders) stay untouched, and Help > Check for Updates… says so.
    #[test]
    fn a_nightly_launch_never_starts_the_stable_updater() {
        let mut app = SlideApp::new(lantern_deck_engine::Session::new(), crate::Services::default());
        assert!(app.updates_rt.stable_services, "the test binary is a stable launch");
        app.updates_rt.stable_services = false;
        assert_eq!(request_check(&mut app), Err(crate::i18n::english(NIGHTLY_UPDATES).to_string()));
        assert!(!app.updates_rt.check_requested, "a refused check must not be queued");
        start_pending_update(&mut app);
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            tick(&mut app, ui.ctx());
            show(&mut app, ui.ctx());
        })
        .textures_delta
        .clear();
        assert_eq!(app.updates_rt.updater.status(), &Status::Idle, "Nightly never drives the updater");
    }

    /// The identity is sampled when the UI state is built, so the answer cannot drift later.
    #[test]
    fn the_updater_reads_the_launch_identity_once() {
        assert_eq!(Runtime::default().stable_services, crate::os_window::stable_services_allowed());
        assert_eq!(crate::os_window::identity(), crate::os_window::LaunchIdentity::Stable);
    }

    fn records_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lantern-deck-updates-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn write_update_record(path: &std::path::Path, contents: &str) {
        use std::time::{Duration, SystemTime};

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
        // The updater discards records older than the running executable.
        let executable_modified = std::fs::metadata(std::env::current_exe().unwrap()).unwrap().modified().unwrap();
        let fresh = executable_modified.max(SystemTime::now()) + Duration::from_secs(2);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(fresh).unwrap();
    }

    fn frame(app: &mut SlideApp, ctx: &egui::Context) {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            tick(app, ui.ctx());
            show(app, ui.ctx());
            app.framework_dialogs.run(ui);
        })
        .textures_delta
        .clear();
    }

    fn wait_for_update_report(app: &mut SlideApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            frame(app, ctx);
            if matches!(app.updates_rt.updater.status(), Status::Updated(_) | Status::InstallFailed(_)) {
                assert!(app.framework_dialogs.is_open::<UpdateCheckDialog>());
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no update report: {:?}", app.updates_rt.updater.status());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The first start after an update reports it; OK dismisses the report.
    #[test]
    fn the_start_after_an_update_reports_it_until_dismissed() {
        let root = records_dir("installed");
        let paths = lantern_update::Paths::under(&root);
        write_update_record(&paths.data.join("self-update-done.txt"), VERSION);
        let (mut app, _keep_check_pending) = app_with_records(&root, paths);
        app.session.prefs.update_check_at_start = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        wait_for_update_report(&mut app, &ctx);
        assert!(matches!(app.updates_rt.updater.status(), Status::Updated(_)), "{:?}", app.updates_rt.updater.status());
        frame(&mut app, &ctx);
        assert!(app.framework_dialogs.is_open::<UpdateCheckDialog>());
        answer(&mut app.updates_rt, &ctx, DialogResult::Ok(CheckChoice::Close), true);
        assert_eq!(app.updates_rt.updater.status(), &Status::Idle);
        frame(&mut app, &ctx);
        assert!(!app.framework_dialogs.is_open::<UpdateCheckDialog>());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The first start after a failed update says why; Check Again asks for a new check.
    #[test]
    fn the_start_after_a_failed_update_reports_why_and_offers_a_new_check() {
        let root = records_dir("failed");
        let paths = lantern_update::Paths::under(&root);
        write_update_record(&paths.logs().join("self-update-error.txt"), "the disk is full");
        let (mut app, _keep_check_pending) = app_with_records(&root, paths);
        app.session.prefs.update_check_at_start = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        wait_for_update_report(&mut app, &ctx);
        assert_eq!(app.updates_rt.updater.status(), &Status::InstallFailed("the disk is full".into()));
        answer(&mut app.updates_rt, &ctx, DialogResult::Ok(CheckChoice::CheckAgain), true);
        assert!(app.updates_rt.check_requested);
        let _ = std::fs::remove_dir_all(&root);
    }
}

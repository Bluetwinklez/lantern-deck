// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Lantern Deck desktop app.
//!
//! Usage: `lantern-deck [--control <port>] [--sample] [--show] [files…]`
//! If the last file is an Open XML slide show (`.ppsx`), it starts automatically.
//! `lantern-deck --help` prints the flags and exits. `lantern-deck --version` prints the version and exits.
//!
//! `--control <port>` (or `LANTERN_DECK_CONTROL_PORT`) starts a localhost JSON-lines control server
//! when `LANTERN_DECK_CONTROL_TOKEN` contains the session token. Send it in the first request's
//! `token` field on every connection.
//! See `lantern_deck_ui_egui::control` for the methods.
//!
//! `log` records go to standard error and `<settings dir>/logs/lantern-deck.log` (`RUST_LOG` sets the
//! levels); see [`logging`].
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod app_dirs;
#[cfg(target_os = "macos")]
mod apple_events;
mod audio;
#[cfg(test)]
mod build_channel;
mod build_flavor;
mod control_server;
#[cfg(all(unix, not(target_os = "macos")))]
mod display;
#[cfg(any(target_os = "windows", test))]
mod graphics;
mod launch_profile;
mod logging;
mod nightly_session;
#[cfg(not(target_arch = "wasm32"))]
mod pasteboard;
mod process_identity;
mod profile_root;
mod system_language;
mod system_accessibility;

use lantern_deck_engine::Session;
use lantern_deck_ui_egui::{FileDialogFilter, Services, SlideApp};

struct App {
    slides: SlideApp,
    last_window_title: String,
    /// Files opened from Finder and quit requests (see `apple_events`).
    #[cfg(target_os = "macos")]
    apple_events: fmv_macos_events::Inbox,
}

impl App {
    fn sync_window_title(&mut self, ctx: &egui::Context) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        let app_name = lantern_deck_ui_egui::os_window::name_for(lantern_deck_ui_egui::os_window::identity());
        let title = self.slides.window_title(app_name);
        if title != self.last_window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_window_title = title;
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        apple_events::poll(&self.apple_events, &mut self.slides, ctx);
        self.slides.logic(ctx);
        self.sync_window_title(ctx);
        self.slides.close_path(ctx);
    }
    /// Forward native raw input to the wrapped application once per frame, then hand the framework
    /// runtime this frame's root values.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.slides.raw_input_hook(ctx, raw);
        self.slides.before_input(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        lantern_deck_ui_egui::framework::before_ui(ui.ctx(), &*frame);
        self.slides.ui(ui);
        self.sync_window_title(ui.ctx());
    }
    fn on_exit(&mut self) {
        // The one exit path macOS has: run the hook exactly once (the Nightly session record).
        if let Some(hook) = self.slides.services.at_exit.take() {
            hook();
        }
        save_prefs(&self.slides);
        // A normal quit: drop this instance's recovery lock file (it only names this process).
        lantern_deck_engine::recovery::release_all();
        // The window is closing for good: a ready update's helper starts now and installs it once
        // the process has exited.
        self.slides.start_pending_update();
        // macOS (#279): end the process here, before eframe tears the window down. AccessKit's
        // macOS adapter subclasses the window's content view and restores its class on teardown;
        // AppKit's Touch Bar support observes that view (KVO), so in the next display cycle
        // `-[_NSTouchBarFinderObservation invalidate]` throws "not registered" and the quit ends
        // in a crash report. eframe calls `on_exit` on every way of quitting (⌘Q, the close
        // button, `app.quit`), once the unsaved-changes prompt has let the window close, and
        // nothing after it is needed: the preferences are saved and the log file is unbuffered.
        // `on_exit` only runs once the app exists, never on a failed start. Same as Lantern Grid #117.
        #[cfg(target_os = "macos")]
        self.slides.cleanup_print_previews();
        #[cfg(target_os = "macos")]
        std::process::exit(0);
    }
}

fn load_prefs(app: &mut SlideApp) {
    if std::env::var_os("LANTERN_DECK_NO_PREFS").is_some() {
        return;
    }
    let Some(dir) = app_dirs::config_dir() else { return };
    let (ui, prefs) = lantern_deck_ui_egui::settings::load(&dir);
    if let Some(ui) = ui {
        app.ui = ui;
    }
    if let Some(prefs) = prefs {
        app.session.prefs = prefs;
    }
}

fn save_prefs(app: &SlideApp) {
    if std::env::var_os("LANTERN_DECK_NO_PREFS").is_some() {
        return;
    }
    if let Some(dir) = app_dirs::config_dir() {
        lantern_deck_ui_egui::settings::save(&dir, &app.ui, &app.session.prefs);
    }
}

/// The desktop services. `native_wayland`: the window is a Wayland client (not Xwayland).
fn services(native_wayland: bool) -> Services {
    // On native Wayland, egui-winit owns the clipboard through winit's data device, which carries
    // text and PNG but no HTML. `pasteboard` (arboard, built for X11 only) would put a copy on the
    // Xwayland selection instead and skip egui's Wayland claim, so Ctrl+V would read something
    // else. There, text goes through egui and pictures arrive as `PasteImage` events.
    let pasteboard = !native_wayland;
    Services {
        pick_open: Some(Box::new(|purpose: &str| {
            let d = rfd::FileDialog::new();
            let d = match purpose {
                "picture" => d.add_filter(FileDialogFilter::Pictures.label(), &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "svg"]),
                "audio" => d.add_filter(
                    FileDialogFilter::Audio.label(),
                    &["wav", "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "aif", "aiff", "aifc", "caf", "wma", "weba", "mka"],
                ),
                "video" => d.add_filter(FileDialogFilter::Video.label(), &["mp4", "m4v", "mov", "webm", "mkv", "wmv"]),
                "theme" => d
                    .add_filter(FileDialogFilter::ThemesAndPresentations.label(), &["thmx", "pptx", "potx", "ppsx"])
                    .add_filter(FileDialogFilter::ThemeFiles.label(), &["thmx"]),
                _ => d
                    .add_filter(FileDialogFilter::Presentations.label(), &["ldeck", "deckcraft", "slidecraft", "pptx", "potx", "ppsx", "ppt", "pot", "pps", "odp"])
                    .add_filter(FileDialogFilter::LanternDeck.label(), &["ldeck", "deckcraft", "slidecraft"])
                    .add_filter(FileDialogFilter::OpenXml.label(), &["pptx", "potx", "ppsx"])
                    .add_filter(FileDialogFilter::Binary.label(), &["ppt", "pot", "pps"])
                    .add_filter(FileDialogFilter::OpenDocument.label(), &["odp"])
                    .add_filter(FileDialogFilter::Outline.label(), &["txt", "md"]),
            };
            d.pick_file().map(|p| p.to_string_lossy().to_string())
        })),
        pick_save: Some(Box::new(|name: &str| {
            let dialog = rfd::FileDialog::new().set_file_name(name);
            let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
            // The app selects the format before opening the native dialog. Give the dialog
            // one presentation extension so its filter and the fallback use that same format.
            let filter = match ext.as_str() {
                "ldeck" => Some(FileDialogFilter::LanternDeck),
                "pptx" | "potx" | "ppsx" => Some(FileDialogFilter::OpenXml),
                "odp" => Some(FileDialogFilter::OpenDocument),
                _ => None,
            };
            let Some(filter) = filter else {
                return dialog.save_file().map(|path| path.to_string_lossy().into_owned());
            };
            dialog.add_filter(filter.label(), &[ext.as_str()]).save_file().map(|mut path| {
                if path.extension().is_none_or(|ext| ext.is_empty()) {
                    path.set_extension(&ext);
                }
                path.to_string_lossy().into_owned()
            })
        })),
        worker_read: Some(lantern_deck_engine::io::read_file_cancellable),
        write: Some(Box::new(lantern_deck_engine::io::write_file)),
        clipboard_image: pasteboard.then(|| Box::new(pasteboard::image_png) as Box<dyn FnMut() -> Option<Vec<u8>>>),
        clipboard_html: pasteboard.then(|| Box::new(pasteboard::html) as Box<dyn FnMut() -> Option<String>>),
        clipboard_set_html: pasteboard.then(|| Box::new(pasteboard::set_html) as Box<dyn FnMut(&str, &str) -> bool>),
        // Media is mixed and clocked by the output device; `LANTERN_DECK_NO_AUDIO` plays silently.
        audio_out: std::env::var_os("LANTERN_DECK_NO_AUDIO")
            .is_none()
            .then(|| Box::new(audio::CpalOut::default()) as Box<dyn lantern_deck_media::AudioOut>),
        ..Default::default()
    }
}

fn show_displays(window: &winit::window::Window) -> Vec<lantern_deck_ui_egui::show::Display> {
    let primary = window.primary_monitor();
    let mut seen = std::collections::BTreeSet::new();
    window
        .available_monitors()
        .enumerate()
        .filter(|(_, monitor)| seen.insert(monitor.clone()))
        .map(|(index, monitor)| lantern_deck_ui_egui::show::Display {
            index,
            name: monitor.name(),
            primary: primary.as_ref() == Some(&monitor),
        })
        .collect()
}

const USAGE: &str = "\
Usage: lantern-deck [--control PORT] [--sample] [--show] [FILE...]

  --control PORT  JSON control server on 127.0.0.1:PORT (requires LANTERN_DECK_CONTROL_TOKEN)
  --sample        open the sample presentation
  --show          start the slide show
  --help, -h      print this help and exit
  --version, -V   print the version and exit

If the last file is an Open XML slide show (.ppsx), it starts automatically.
";

enum Startup {
    Help,
    Version,
    Run { control_port: Option<u16>, files: Vec<String>, sample: bool, show: bool },
}

/// `--help` and `--version` leave before the window and the log file.
fn startup(mut control_port: Option<u16>, args: impl IntoIterator<Item = String>) -> Startup {
    let mut files = Vec::new();
    let mut sample = false;
    let mut show = false;
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            // The Nightly Launcher form: everything after the delimiter is a file.
            "--" => {
                files.extend(args.by_ref());
                break;
            }
            "--control" => control_port = args.next().and_then(|p| p.parse().ok()),
            "--sample" => sample = true,
            "--show" => show = true,
            "--version" | "-V" => return Startup::Version,
            "--help" | "-h" => return Startup::Help,
            // The process serial number older macOS adds when Finder launches the app.
            a if a.starts_with("-psn_") => {}
            _ => files.push(a),
        }
    }
    Startup::Run { control_port, files, sample, show }
}

fn app_icon() -> Option<egui::IconData> {
    // The window icon follows the compiled channel, so a Nightly window is not the stable icon.
    #[cfg(lantern_deck_nightly_v1)]
    let png: &[u8] = include_bytes!("../../../assets/app-icon/lantern-deck-nightly.png");
    #[cfg(not(lantern_deck_nightly_v1))]
    let png: &[u8] = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/io.github.bluetwinklez.lantern-deck.png");
    eframe::icon_data::from_png_bytes(png).map_err(|e| log::warn!("app icon: {e}")).ok()
}

/// Select the immutable launch profile before any startup service or side effect.
fn prepare_launch() -> Option<Vec<std::ffi::OsString>> {
    // The trusted Launcher protocol is decided before logger/crash/update/font/prefs access.
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    // Plain `--version`, or the Launcher's `--launch-profile nightly-v1 --profile-root <dir>
    // --version`: answered before root validation, process identity, IPC or any window.
    if build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1 && (build_flavor::version_query(&argv) || launch_profile::version_query(&argv))
    {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "Lantern Deck {}", build_flavor::version(build_flavor::COMPILED, lantern_deck_ui_egui::flavor::version()));
        return None;
    }
    let early = launch_profile::parse(argv)
        .and_then(|launch| {
            build_flavor::require_profile(build_flavor::COMPILED, &launch.profile)?;
            initialize_nightly_process_identity().map_err(|error| error.to_string())?;
            Ok(launch)
        })
        .and_then(|launch| {
            launch_profile::prepare(launch, |root| {
                launch_profile::validate_root(root, |key| std::env::var_os(key), std::env::current_exe().ok().as_deref())
            })
        })
        .unwrap_or_else(|error| {
            report_launch_profile_error(&error);
            std::process::exit(2)
        });
    let identity = if early.profile.is_nightly() {
        lantern_deck_ui_egui::os_window::LaunchIdentity::NightlyV1
    } else {
        lantern_deck_ui_egui::os_window::LaunchIdentity::Stable
    };
    if let Err(error) = launch_profile::install(early.profile).and_then(|()| lantern_deck_ui_egui::os_window::select_identity(identity)) {
        report_launch_profile_error(&error);
        std::process::exit(2);
    }

    Some(early.args)
}

fn initialize_nightly_process_identity() -> Result<(), process_identity::IdentityError> {
    process_identity::initialize(
        build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1,
        lantern_deck_ui_egui::os_window::id_for(lantern_deck_ui_egui::os_window::LaunchIdentity::NightlyV1),
    )
}

/// Whether a refusal may also open a native message box. Standard error always carries the reason;
/// this only adds a box where one renders without the app's event loop. Never on macOS: rfd's alert
/// there needs the AppKit run loop this start has not reached, so a refused nightly launch hung in
/// an invisible modal instead of exiting (Lantern Grid Mac smoke, 2026-11-26).
fn refusal_dialog(flavor: build_flavor::BuildFlavor, desktop_session: bool, macos: bool) -> bool {
    build_flavor::needs_native_error(flavor, desktop_session) && !macos
}

fn report_launch_profile_error(error: &str) {
    eprintln!("Lantern Deck launch profile: {error}");
    let desktop_session = cfg!(windows)
        || cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())));
    if refusal_dialog(build_flavor::COMPILED, desktop_session, cfg!(target_os = "macos")) {
        if let Err(error) = initialize_nightly_process_identity() {
            eprintln!("Lantern Deck launch profile: {error}");
            return;
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let _ = rfd::MessageDialog::new()
            .set_title("Lantern Deck Nightly")
            .set_description(error)
            .set_level(rfd::MessageLevel::Error)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// Install logging, parse startup arguments and environment, launch the native app, and
/// propagate an eframe startup failure.
fn main() -> eframe::Result {
    let Some(arguments) = prepare_launch() else { return Ok(()) };
    let nightly = launch_profile::current().is_nightly();
    // Nightly session health: the record names this window's owner and survives an abnormal end.
    let (watch, session_unavailable) = nightly_session::Session::begin_with_health(
        launch_profile::current().root(),
        lantern_deck_ui_egui::flavor::version(),
        option_env!("LANTERN_DECK_BUILD_SHA"),
    )
    .unwrap_or_else(|error| {
        eprintln!("Lantern Deck Nightly session state: {error}");
        (None, false)
    });
    let previous_unclean = watch.as_ref().is_some_and(nightly_session::Session::previous_unclean);
    let session: nightly_session::Shared = std::sync::Arc::new(std::sync::Mutex::new(watch));
    let notice_shown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let exit_session = session.clone();
    let exit_notice = notice_shown.clone();
    // First, so every start-up record (and the engine's panic hook, installed with the first
    // Session) is captured; see `logging`.
    let logger = logging::install();
    // Nightly is managed by Lantern: no stable self-update helper runs in it.
    if !nightly
        && let Some(done) = lantern_update::self_update::finish(&lantern_deck_ui_egui::UPDATE_APP, &std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        if let Err(e) = done {
            eprintln!("Lantern Deck update helper failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let (control_port, files, sample, show) = match startup(
        if nightly { None } else { std::env::var("LANTERN_DECK_CONTROL_PORT").ok().and_then(|p| p.parse().ok()) },
        arguments.into_iter().map(|a| a.to_string_lossy().into_owned()),
    ) {
        Startup::Help => {
            print!("{USAGE}");
            return Ok(());
        }
        Startup::Version => {
            println!("lantern-deck {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Startup::Run { control_port, files, sample, show } => (control_port, files, sample, show),
    };
    log::info!("Lantern Deck {} ({} {})", lantern_deck_ui_egui::flavor::version(), std::env::consts::OS, std::env::consts::ARCH);

    // The log file lives under the settings directory; opened after the arguments, so `--help` and
    // `--version` leave no file behind. Records logged until now are written to it first.
    if let Some(logger) = logger {
        match app_dirs::config_dir().map(|d| logger.attach_dir(&d.join(logging::LOG_DIR))) {
            Some(Ok(path)) => log::info!("log file {}", path.display()),
            Some(Err(e)) => log::warn!("no log file: {e}"),
            None => {
                logger.stderr_only();
                log::warn!("no log file: no settings directory (HOME, XDG_CONFIG_HOME or APPDATA is not set)");
            }
        }
    }
    let app_name = lantern_deck_ui_egui::os_window::name_for(lantern_deck_ui_egui::os_window::identity());
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(app_name)
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([900.0, 560.0])
            .with_drag_and_drop(true)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    options.viewport = options.viewport.with_app_id(lantern_deck_ui_egui::os_window::app_id());
    if let Some(icon) = app_icon() {
        options.viewport = options.viewport.with_icon(icon);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    let x11 = match display::choose_from_env() {
        display::Choice::X11 => true,
        display::Choice::Default => false,
        display::Choice::None => {
            // winit's own error says little to someone who started Lantern Deck from a console.
            log::error!("no display: DISPLAY and WAYLAND_DISPLAY are not set");
            eprintln!("Lantern Deck needs a graphical session: neither DISPLAY nor WAYLAND_DISPLAY is set.");
            false
        }
    };
    // `Default` lets winit choose, and winit takes Wayland whenever `WAYLAND_DISPLAY` is set.
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let x11 = false;
    #[cfg(all(unix, not(target_os = "macos")))]
    let native_wayland = !x11 && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|w| !w.is_empty());
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let native_wayland = false;
    #[cfg(all(unix, not(target_os = "macos")))]
    if x11 {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    // Before eframe creates the wgpu instance: default Windows to DirectX 12 with FXC (see graphics.rs).
    #[cfg(target_os = "windows")]
    graphics::configure(&mut options, eframe::wgpu::Backends::from_env(), eframe::wgpu::Dx12Compiler::from_env());
    // Registered before the event loop starts, so it catches the Finder event that launched us as
    // well as later ones. Lives until the event loop returns; the app creator only borrows it.
    #[cfg(target_os = "macos")]
    let apple_events = apple_events::AppleEvents::install();
    #[cfg(target_os = "macos")]
    let apple_events = &apple_events;
    let creator_notice = notice_shown.clone();
    let mut services = services(native_wayland);
    // The Nightly session record is finished exactly once, on the clean exit path macOS has.
    services.at_exit = Some(Box::new(move || {
        nightly_session::finish_once(&exit_session, exit_notice.load(std::sync::atomic::Ordering::Relaxed));
    }));
    let result = eframe::run_native(
        app_name,
        options,
        Box::new(move |cc| {
            lantern_deck_ui_egui::framework::install(&cc.egui_ctx, x11)?;
            lantern_deck_ui_egui::install_ime_pass_hooks(&cc.egui_ctx);
            let mut app = SlideApp::new(Session::new(), services);
            app.enable_background_work();
            if let Some(window) = cc.winit_window().cloned() {
                app.services.show_displays = Some(Box::new(move || show_displays(&window)));
            }
            load_prefs(&mut app);
            app.set_system_languages(system_language::preferred_languages());
            let (high_contrast, reduced_motion) = system_accessibility::preferences();
            app.set_system_accessibility(high_contrast, reduced_motion);
            if !nightly {
                // Nightly is managed by Lantern: no self-update prompt or stable feed.
                app.enable_update_checks();
            }
            if std::env::var_os("LANTERN_DECK_NO_RECOVERY").is_none() {
                app.session.recovery_dir = app_dirs::recovery_dir();
            }
            if let Some(dictionary) = app_dirs::user_dictionary() {
                lantern_deck_engine::spell::set_user_dictionary_path(dictionary);
            }
            if session_unavailable {
                app.set_status("Another Lantern Deck Nightly window owns this profile: its session health is unavailable here.");
            } else if previous_unclean {
                app.set_status("Lantern Deck Nightly closed unexpectedly last time.");
                creator_notice.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            app.integrated_titlebar = cfg!(target_os = "macos");
            if let Some(port) = control_port {
                let rx = control_server::start(port, cc.egui_ctx.clone());
                app = app.with_control(rx);
            }
            app.queue_native_startup(files, sample, show);
            Ok(Box::new(App {
                slides: app,
                last_window_title: app_name.to_owned(),
                #[cfg(target_os = "macos")]
                apple_events: apple_events.connect(&cc.egui_ctx),
            }))
        }),
    );
    // The exit hook normally finished it already; this covers a start that never created a window.
    nightly_session::finish_once(&session, notice_shown.load(std::sync::atomic::Ordering::Relaxed));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_title_follows_the_active_document() -> lantern_deck_engine::Result<()> {
        let app_name = lantern_deck_ui_egui::os_window::name_for(lantern_deck_ui_egui::os_window::identity());
        let mut app = App {
            slides: SlideApp::new(Session::new(), Services::default()),
            last_window_title: app_name.to_owned(),
            #[cfg(target_os = "macos")]
            apple_events: fmv_macos_events::Inbox::default(),
        };
        let ctx = egui::Context::default();
        let titles = |app: &mut App| -> Vec<String> {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| app.sync_window_title(ui.ctx()));
            let titles = output
                .viewport_output
                .values()
                .flat_map(|viewport| &viewport.commands)
                .filter_map(|command| match command {
                    egui::ViewportCommand::Title(title) => Some(title.clone()),
                    _ => None,
                })
                .collect();
            output.textures_delta.clear();
            titles
        };
        assert!(titles(&mut app).is_empty());

        let params = serde_json::Value::Null;
        app.slides.session.execute("file.new", &params)?;
        assert_eq!(titles(&mut app), [format!("Presentation1 — {app_name}")]);
        app.slides.session.doc_mut()?.path = Some("examples/Sample {1}.deckcraft".into());
        assert_eq!(titles(&mut app), [format!("Sample {{1}} — {app_name}")]);
        assert!(titles(&mut app).is_empty());

        app.slides.session.execute("file.new", &params)?;
        app.slides.session.doc_mut()?.path = Some("other/Quarterly review.ldeck".into());
        app.slides.ui.interface_language = lantern_deck_ui_egui::LanguagePreference::Ukrainian;
        assert_eq!(titles(&mut app), [format!("Quarterly review — {app_name}")]);
        app.slides.session.set_active(0);
        assert_eq!(titles(&mut app), [format!("Sample {{1}} — {app_name}")]);

        app.slides.session.execute("file.close", &params)?;
        app.slides.session.execute("file.close", &params)?;
        assert_eq!(titles(&mut app), [app_name.to_owned()]);
        Ok(())
    }

    /// #279: on macOS the process ends inside `on_exit`, before eframe would tear the window down.
    /// The check runs in a child (this test binary again), since on macOS it ends the process.
    #[test]
    fn on_exit_ends_the_process_on_macos() {
        if std::env::var_os("LANTERN_DECK_TEST_ON_EXIT").is_some() {
            let mut app = App {
                slides: SlideApp::new(Session::new(), Services::default()),
                last_window_title: String::new(),
                #[cfg(target_os = "macos")]
                apple_events: fmv_macos_events::Inbox::default(),
            };
            println!("calling on_exit");
            eframe::App::on_exit(&mut app);
            println!("on_exit returned");
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::on_exit_ends_the_process_on_macos", "--nocapture"])
            .env("LANTERN_DECK_TEST_ON_EXIT", "1")
            .env("LANTERN_DECK_NO_PREFS", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}");
        assert!(stdout.contains("calling on_exit"), "the child didn't run the test: {stdout}");
        assert_eq!(stdout.contains("on_exit returned"), !cfg!(target_os = "macos"), "{stdout}");
    }

    /// The egui 0.37 migration (#1350) left `clipboard` out of eframe's features. egui then
    /// simulated a clipboard inside the app: nothing pasted from other apps, and Ctrl+C/Ctrl+V
    /// lost text that went out as HTML. Keep the OS clipboard on.
    #[test]
    fn eframe_uses_the_os_clipboard() {
        let manifest = include_str!("../Cargo.toml");
        let eframe = manifest.lines().find(|l| l.starts_with("eframe = ")).unwrap_or_default();
        assert!(eframe.contains("\"clipboard\""), "eframe must enable the OS clipboard: {eframe}");
    }

    /// On native Wayland, the X11-only pasteboard would bypass egui's Wayland clipboard; elsewhere
    /// it carries HTML and pictures beside egui's text.
    #[test]
    fn the_pasteboard_stays_off_native_wayland() {
        let s = services(true);
        assert!(s.clipboard_html.is_none() && s.clipboard_set_html.is_none() && s.clipboard_image.is_none());
        let s = services(false);
        assert!(s.clipboard_html.is_some() && s.clipboard_set_html.is_some() && s.clipboard_image.is_some());
    }

    #[test]
    fn help_uses_neutral_format_names() {
        for word in USAGE.split(|c: char| !c.is_ascii_alphabetic()) {
            assert!(!["powerpoint", "office"].iter().any(|banned| word.eq_ignore_ascii_case(banned)), "{USAGE}");
        }
        assert!(USAGE.contains("Open XML slide show (.ppsx)"));
    }

    #[test]
    fn help_exits_instead_of_opening_a_file() {
        assert!(matches!(startup(None, ["--help".to_string()]), Startup::Help));
        assert!(matches!(startup(None, ["-h".to_string()]), Startup::Help));
        assert!(matches!(startup(None, ["talk.pptx".to_string(), "--help".to_string()]), Startup::Help));
        assert!(matches!(startup(None, ["--version".to_string()]), Startup::Version));
        let launch = startup(Some(9), ["--sample".to_string(), "--control".to_string(), "4242".to_string(), "talk.pptx".to_string()]);
        assert!(matches!(launch, Startup::Run { .. }));
        if let Startup::Run { control_port, files, sample, show } = launch {
            assert_eq!(control_port, Some(4242));
            assert_eq!(files, ["talk.pptx".to_string()]);
            assert!(sample);
            assert!(!show);
        }
    }

    /// The delimiter is the Nightly Launcher's file list, never a file name of its own.
    #[test]
    fn the_delimiter_ends_the_flags_and_leaves_only_files() {
        let launch = startup(None, ["--", "--control", "deck.pptx"].map(str::to_string));
        assert!(matches!(launch, Startup::Run { control_port: None, .. }));
        if let Startup::Run { files, .. } = launch {
            assert_eq!(files, ["--control".to_string(), "deck.pptx".to_string()]);
        }
    }

    /// The desktop crate's build script and the UI crate's read the same channel switch.
    #[test]
    fn both_crates_agree_on_the_compiled_channel() {
        assert_eq!(build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1, lantern_deck_ui_egui::flavor::is_nightly());
        assert_eq!(lantern_deck_ui_egui::os_window::name_for(lantern_deck_ui_egui::os_window::LaunchIdentity::NightlyV1), "Lantern Deck Nightly");
    }

    /// The exit hook (the Nightly session record) runs once, on the one exit path macOS has.
    /// The check runs in a child with `LANTERN_DECK_NO_PREFS=1`: `on_exit` saves the preferences
    /// otherwise, and this test never loads the ones already on the machine. Not on macOS
    /// itself: there `on_exit` ends the process, which is the behaviour the test above checks.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn leaving_runs_the_exit_hook_once() {
        if std::env::var_os("LANTERN_DECK_TEST_EXIT_HOOK").is_some() {
            let runs = std::rc::Rc::new(std::cell::Cell::new(0));
            let counted = runs.clone();
            let services = Services { at_exit: Some(Box::new(move || counted.set(counted.get() + 1))), ..Default::default() };
            let mut app = App { slides: SlideApp::new(Session::new(), services), last_window_title: String::new() };
            eframe::App::on_exit(&mut app);
            assert_eq!(runs.get(), 1);
            eframe::App::on_exit(&mut app);
            assert_eq!(runs.get(), 1, "a second exit must not run the hook again");
            println!("exit hook ran once");
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::leaving_runs_the_exit_hook_once", "--nocapture"])
            .env("LANTERN_DECK_TEST_EXIT_HOOK", "1")
            .env("LANTERN_DECK_NO_PREFS", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}");
        assert!(stdout.contains("exit hook ran once"), "the child didn't run the test: {stdout}");
    }

    #[test]
    fn finder_process_serial_number_is_not_a_file() {
        let launch = startup(None, ["-psn_0_1234567".to_string(), "talk.pptx".to_string()]);
        assert!(matches!(launch, Startup::Run { .. }));
        if let Startup::Run { files, .. } = launch {
            assert_eq!(files, ["talk.pptx".to_string()]);
        }
    }

    /// The `<string>` values of every `<array>` that follows a `<key>{key}</key>` line.
    fn plist_strings(plist: &str, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut in_array = false;
        for line in plist.lines() {
            let line = line.trim();
            if line == format!("<key>{key}</key>") {
                in_array = true;
                continue;
            }
            if in_array {
                for part in line.split("<string>").skip(1) {
                    if let Some((s, _)) = part.split_once("</string>") {
                        out.push(s.to_string());
                    }
                }
                if line.ends_with("</array>") {
                    in_array = false;
                }
            }
        }
        out
    }

    /// Every desktop offers the same file types: macOS (`CFBundleTypeExtensions` and the native
    /// type's extension in `Info.plist.in`), Windows (`SupportedTypes` in `lantern-deck.wxs`) and
    /// Linux (`MimeType` in the desktop file). A format added to one installer must reach the
    /// others, and each must be one Finder, Explorer or the file manager can hand to Lantern Deck.
    #[test]
    fn every_desktop_offers_the_same_file_types() {
        let plist = include_str!("../../../packaging/macos/Info.plist.in");
        let wxs = include_str!("../../../packaging/windows/lantern-deck.wxs");
        let desktop = include_str!("../../../packaging/linux/io.github.bluetwinklez.lantern-deck.desktop");

        let mut mac = plist_strings(plist, "CFBundleTypeExtensions");
        // The native type is declared by its UTI; its extension is in the exported type.
        mac.extend(
            plist_strings(plist, "public.filename-extension").into_iter().filter(|e| matches!(e.as_str(), "ldeck" | "deckcraft" | "slidecraft")),
        );
        mac.sort();
        mac.dedup();
        for ext in ["pptx", "ldeck", "deckcraft", "slidecraft"] {
            assert!(mac.iter().any(|e| e == ext), "Info.plist.in: missing {ext} in {mac:?}");
        }
        // Every document type names a content type too, so "Change All" in Finder's Get Info works.
        let names = plist.matches("<key>CFBundleTypeName</key>").count();
        let content_types = plist.matches("<key>LSItemContentTypes</key>").count();
        assert!(names > 0 && names == content_types, "{names} document types, {content_types} with LSItemContentTypes");

        let mut win: Vec<String> = wxs
            .lines()
            .filter(|l| l.contains("SupportedTypes\" Name=\"."))
            .filter_map(|l| l.split("Name=\".").nth(1)?.split('"').next().map(str::to_string))
            .collect();
        win.sort();

        // One MIME type covers all three PowerPoint 97-2003 extensions.
        let mime_exts = |m: &str| -> Option<&[&str]> {
            Some(match m {
                "application/x-lantern-deck" => &["ldeck", "deckcraft", "slidecraft"],
                "application/vnd.openxmlformats-officedocument.presentationml.presentation" => &["pptx"],
                "application/vnd.openxmlformats-officedocument.presentationml.template" => &["potx"],
                "application/vnd.openxmlformats-officedocument.presentationml.slideshow" => &["ppsx"],
                "application/vnd.ms-powerpoint" => &["ppt", "pot", "pps"],
                _ => return None,
            })
        };
        let mut linux: Vec<String> = desktop
            .lines()
            .find_map(|l| l.strip_prefix("MimeType="))
            .unwrap_or_default()
            .split(';')
            .filter(|m| !m.is_empty())
            // An unknown MIME type shows up in the diff.
            .flat_map(|m| mime_exts(m).map_or_else(|| vec![m.to_string()], |e| e.iter().map(|x| x.to_string()).collect()))
            .collect();
        linux.sort();

        assert_eq!(mac, win, "macOS and Windows offer different file types");
        assert_eq!(mac, linux, "macOS and Linux offer different file types");
    }

    /// #1114: a shortcut that names an MSI `<Icon>` shows a blank icon once an update deletes the
    /// cached copy of it, and a taskbar pin (a copy of the shortcut) is never repaired. Shortcuts
    /// take the icon embedded in `lantern-deck.exe`; only `ARPPRODUCTICON` uses the MSI `<Icon>`.
    #[test]
    fn windows_shortcuts_use_the_icon_embedded_in_the_exe() {
        let wxs = include_str!("../../../packaging/windows/lantern-deck.wxs");
        let shortcuts: Vec<&str> = wxs.split("<Shortcut").skip(1).filter_map(|s| s.split("/>").next()).collect();
        assert!(!shortcuts.is_empty(), "lantern-deck.wxs has no shortcut");
        for shortcut in shortcuts {
            assert!(!shortcut.contains("Icon="), "a shortcut names an MSI <Icon>:{shortcut}");
        }
        assert!(wxs.contains("<Property Id=\"ARPPRODUCTICON\""), "Apps and features keeps its icon");
    }

    /// The shortcuts take the exe's own icon, and `package.ps1 -SkipBuild` packages an existing
    /// exe without `LANTERN_DECK_REQUIRE_WINRES`, so the script has to refuse one with no icon.
    #[test]
    fn the_windows_package_script_rejects_an_exe_without_an_icon() {
        let script = include_str!("../../../packaging/windows/package.ps1");
        assert!(script.contains("ExtractIconEx"), "package.ps1 does not count the exe's icons");
        assert!(script.contains("has no embedded icon"), "package.ps1 does not reject an iconless exe");
    }
}

#[cfg(test)]
mod refusal_dialog_tests {
    use super::refusal_dialog;
    use crate::build_flavor::BuildFlavor;

    #[test]
    fn a_refusal_never_blocks_on_a_modal_before_the_event_loop_on_macos() {
        assert!(refusal_dialog(BuildFlavor::NightlyV1, true, false), "a desktop refusal still shows the box where one renders");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, true, true), "macOS has no run loop yet: the modal would hang");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, false, false), "a headless session has no box");
        assert!(!refusal_dialog(BuildFlavor::Stable, true, false), "only a nightly refusal explains itself in a box");
    }
}

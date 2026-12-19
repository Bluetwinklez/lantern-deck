// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Headless Lantern Deck. `lantern-deck-cli help` explains each subcommand (`help.rs`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod automation_args;

mod help;

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use lantern_deck_engine::Session;
use serde_json::{Value, json};

static STDOUT_CLOSED: AtomicBool = AtomicBool::new(false);

macro_rules! outln {
    ($($arg:tt)*) => {{
        if !STDOUT_CLOSED.load(Ordering::Relaxed) && let Err(e) = stdout_line(format_args!($($arg)*)) {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                STDOUT_CLOSED.store(true, Ordering::Relaxed);
            } else {
                eprintln!("lantern-deck-cli: can't write to stdout: {e}");
                std::process::exit(1);
            }
        }
    }};
}

fn stdout_line(args: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    use std::io::Write as _;
    #[cfg(unix)]
    let mut stdout = {
        use std::os::fd::AsFd as _;
        std::fs::File::from(std::io::stdout().as_fd().try_clone_to_owned()?)
    };
    #[cfg(not(unix))]
    let mut stdout = std::io::stdout();
    stdout.write_all(format!("{args}\n").as_bytes())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // nightly-v1 is a desktop-only launcher protocol. Never let GUI profile arguments fall through
    // to stable CLI/MCP directory discovery.
    if args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--launch-profile" || arg == "--profile-root" || arg.starts_with("--launch-profile=") || arg.starts_with("--profile-root="))
    {
        eprintln!("nightly-v1 is supported only by the Lantern Deck desktop launcher protocol");
        return ExitCode::from(2);
    }
    let rest = args.get(1..).unwrap_or(&[]);
    let asks_help = rest.iter().any(|a| a == "--help" || a == "-h");
    if let Some(page) = args.first().filter(|_| asks_help).and_then(|n| help::page(n)) {
        outln!("{page}");
        return ExitCode::SUCCESS;
    }
    if matches!(args.first().map(String::as_str), Some("commands" | "describe" | "links" | "version" | "--version" | "-V"))
        && let Some(flag) = rest.iter().find(|arg| arg.starts_with('-'))
    {
        return report(Err(format!("unknown option `{flag}`")));
    }
    match args.first().map(String::as_str) {
        Some("help" | "--help" | "-h") => match rest.first() {
            None => {
                outln!("{}", help::overview());
                ExitCode::SUCCESS
            }
            Some(name) => match help::page(name) {
                Some(page) => {
                    outln!("{page}");
                    ExitCode::SUCCESS
                }
                None => unknown(name),
            },
        },
        Some("--version" | "-V" | "version") => {
            outln!("lantern-deck-cli {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("info") => report(info(rest)),
        Some("bench") => report(bench(rest)),
        Some("render") => report(render(rest)),
        Some("render-transition") => report(render_transition(rest)),
        Some("convert") => report(convert(rest)),
        Some("run") => report(run(rest)),
        Some("commands") => {
            let f = rest.first().map(|x| x.to_lowercase());
            for c in lantern_deck_engine::command_specs()
                .iter()
                .filter(|c| f.as_ref().is_none_or(|f| c.id.to_lowercase().contains(f.as_str()) || c.label.to_lowercase().contains(f.as_str())))
            {
                match c.params.strip_prefix("{}") {
                    Some(answer) => outln!("{} — {}{answer}", c.id, c.label),
                    None => outln!("{} — {}: {}", c.id, c.label, c.params),
                }
            }
            ExitCode::SUCCESS
        }
        Some("describe") => report(describe(rest.first().map(String::as_str))),
        Some("app") => report(app(rest)),
        Some("mcp") => report(mcp(rest)),
        Some("links") => {
            use lantern_deck_engine::links::{APP_PAGE, DISCORD, GITHUB, WEBSITE};
            outln!("Discord   {DISCORD}\nWebsite   {WEBSITE}\nApp page  {APP_PAGE}\nGitHub    {GITHUB}");
            ExitCode::SUCCESS
        }
        Some(other) => unknown(other),
        None => usage(),
    }
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

/// The help page of subcommand `name`, else the overview.
fn help_page(name: &str) -> String {
    help::page(name).unwrap_or_else(help::overview)
}

fn unknown(sub: &str) -> ExitCode {
    eprintln!("lantern-deck-cli: unknown subcommand `{sub}`\n");
    usage()
}

fn usage() -> ExitCode {
    eprintln!("{}", help::overview());
    eprintln!("\nSupport: {}  ·  {}", lantern_deck_engine::links::DISCORD, lantern_deck_engine::links::APP_PAGE);
    ExitCode::FAILURE
}

fn report(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lantern-deck-cli: {e}");
            ExitCode::FAILURE
        }
    }
}

fn open(s: &mut Session, input: Option<&str>, sample: bool) -> Result<(), String> {
    if sample {
        return lantern_deck_engine::sample::open_sample(s).map_err(|e| e.to_string());
    }
    match input {
        Some(p) => {
            let opened = s.execute("file.open", &json!({"path": p})).map_err(|e| e.to_string())?;
            warn_if_damaged(p, &opened);
            Ok(())
        }
        None => s.execute("file.new", &json!({})).map(|_| ()).map_err(|e| e.to_string()),
    }
}

/// Say on stderr what a file lost on opening, so a saved copy doesn't silently miss it (#203).
fn warn_if_damaged(path: &str, opened: &serde_json::Value) {
    let count = |key: &str| opened.get(key).and_then(|v| v.as_array()).map_or(0, |a| a.len());
    let (slides, media) = (count("lostSlides"), count("damagedMedia"));
    if slides > 0 {
        eprintln!("lantern-deck-cli: warning: {path}: {slides} slide{} couldn't be read and left out", if slides == 1 { "" } else { "s" });
    }
    for w in opened.get("importWarnings").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|w| w.as_str()) {
        eprintln!("lantern-deck-cli: warning: {path}: {w}");
    }
    if media > 0 {
        eprintln!("lantern-deck-cli: warning: {path}: {media} picture or media file{} couldn't be read", if media == 1 { "" } else { "s" });
    }
}

/// Median and slowest of `runs` timings of `f`, in milliseconds.
fn time_ms(runs: usize, mut f: impl FnMut() -> Result<(), String>) -> Result<(f64, f64), String> {
    let mut ms = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        let t = std::time::Instant::now();
        f()?;
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(summarize_ms(ms))
}

/// Summarize one population of measurements; each maximum must come from that population.
fn summarize_ms(mut ms: Vec<f64>) -> (f64, f64) {
    ms.sort_by(f64::total_cmp);
    (ms.get(ms.len() / 2).copied().unwrap_or(0.0), ms.last().copied().unwrap_or(0.0))
}

/// Peak resident memory of this process in MiB (Linux `VmHWM`); `None` elsewhere.
fn peak_rss_mib() -> Option<f64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: f64 = s.lines().find_map(|l| l.strip_prefix("VmHWM:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb / 1024.0)
}

/// The performance baseline (docs/gaps.md "No baseline"): how long a deck takes to open, to
/// render each slide, to save and to export, and the peak memory, as JSON or a table.
fn bench(args: &[String]) -> Result<(), String> {
    use lantern_deck_engine::cmd::file::{open_presentation, save_bytes};
    let mut input = None;
    let mut sample = false;
    let mut runs = 5usize;
    let mut as_json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--sample" => sample = true,
            "--json" => as_json = true,
            "--runs" => {
                runs = it.next().and_then(|v| v.parse().ok()).filter(|n| (1..=1000).contains(n)).ok_or("--runs needs a number from 1 to 1000")?
            }
            f if !f.starts_with('-') && input.is_none() => input = Some(f.to_string()),
            o => return Err(format!("bench: unknown argument `{o}`")),
        }
    }
    if input.is_none() && !sample {
        return Err("bench needs a FILE or --sample".into());
    }
    let mut s = Session::new();
    let (name, bytes) = match &input {
        Some(p) => (p.clone(), std::fs::read(p).map_err(|e| format!("{p}: {e}"))?),
        None => {
            open(&mut s, None, true)?;
            let doc = &s.doc().map_err(|e| e.to_string())?.doc;
            ("sample.ldeck".to_string(), save_bytes(doc, "lantern-deck").map_err(|e| e.to_string())?)
        }
    };
    let e = |x: lantern_deck_engine::EngineError| x.to_string();
    let doc = open_presentation(&name, &bytes).map_err(e)?;
    let slides = doc.slides.len();
    let open = time_ms(runs, || open_presentation(&name, &bytes).map(|_| ()).map_err(e))?;
    let opts = lantern_deck_engine::render::RenderOpts { scale: 1.0, ..Default::default() };
    let mut per_slide = vec![];
    for i in 0..slides {
        per_slide.push(time_ms(runs, || {
            lantern_deck_engine::render::render_slide(&doc, i, &opts);
            Ok(())
        })?);
    }
    let pptx = save_bytes(&doc, "pptx").map_err(e)?;
    let mut steps = vec![
        ("open", open),
        ("save .ldeck", time_ms(runs, || save_bytes(&doc, "lantern-deck").map(|_| ()).map_err(e))?),
        ("save .pptx", time_ms(runs, || save_bytes(&doc, "pptx").map(|_| ()).map_err(e))?),
        ("open .pptx", time_ms(runs, || open_presentation("bench.pptx", &pptx).map(|_| ()).map_err(e))?),
        ("export .pdf", time_ms(runs, || save_bytes(&doc, "pdf").map(|_| ()).map_err(e))?),
    ];
    let render_all = time_ms(runs, || {
        for i in 0..slides {
            lantern_deck_engine::render::render_slide(&doc, i, &opts);
        }
        Ok(())
    })?;
    steps.insert(1, ("render all slides (1×)", render_all));
    let peak = peak_rss_mib();
    if as_json {
        let v = json!({
            "file": name,
            "bytes": bytes.len(),
            "slides": slides,
            "runs": runs,
            "steps": steps.iter().map(|(k, (m, x))| json!({"step": k, "medianMs": m, "maxMs": x})).collect::<Vec<_>>(),
            "renderMsPerSlide": per_slide.iter().map(|m| m.0).collect::<Vec<_>>(),
            "peakRssMiB": peak,
        });
        outln!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        outln!("{name}: {slides} slides, {} KiB, median of {runs} runs", bytes.len() / 1024);
        for (k, (m, x)) in &steps {
            outln!("  {k:<24} {m:>9.1} ms   (slowest {x:.1} ms)");
        }
        if let Some((i, m)) = per_slide.iter().enumerate().max_by(|a, b| a.1.0.total_cmp(&b.1.0)) {
            outln!("  slowest slide            {:>9.1} ms   (slide {})", m.0, i + 1);
        }
        if let Some(p) = peak {
            outln!("  peak memory              {p:>9.1} MiB");
        }
    }
    Ok(())
}

fn info(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|a| is_help(a)) {
        outln!("{}", help_page("info"));
        return Ok(());
    }
    if let Some(flag) = args.iter().find(|arg| arg.starts_with('-')) {
        return Err(format!("unknown option `{flag}`"));
    }
    let path = match args {
        [path] => path,
        [] => return Err("info needs a FILE".into()),
        [_, extra, ..] => return Err(format!("info: unexpected argument `{extra}`")),
    };
    let mut s = Session::new();
    open(&mut s, Some(path), false)?;
    let v = s.execute("document.inspect", &json!({})).map_err(|e| e.to_string())?;
    outln!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(())
}

fn render(args: &[String]) -> Result<(), String> {
    let mut input = None;
    let mut sample = false;
    let mut slide: Option<usize> = None;
    let mut all = false;
    let mut scale: f64 = 2.0;
    let mut edit = false;
    let mut transparent = false;
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--sample" => sample = true,
            "--transparent" => transparent = true,
            "--slide" => slide = Some(it.next().and_then(|v| v.parse().ok()).ok_or("--slide needs a number")?),
            "--all" => all = true,
            "--edit" => edit = true,
            "--scale" => scale = it.next().and_then(|v| v.parse().ok()).ok_or("--scale needs a number")?,
            "--help" | "-h" => {
                outln!("{}", help_page("render"));
                return Ok(());
            }
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other
                if input.is_none()
                    && !sample
                    && !other.starts_with("--")
                    && out.is_none()
                    && !(other.ends_with(".png") || other.ends_with(".jpg"))
                    || (input.is_none() && !sample && std::path::Path::new(other).is_file()) =>
            {
                input = Some(other.to_string())
            }
            other => out = Some(other.to_string()),
        }
    }
    let out = out.ok_or("render needs an output path")?;
    if !scale.is_finite() {
        return Err("--scale needs a finite number".into());
    }
    let mut s = Session::new();
    open(&mut s, input.as_deref(), sample)?;
    let st = s.doc().map_err(|e| e.to_string())?;
    let n = st.doc.slides.len();
    let list = slide_indices(n, all, slide)?;
    if all {
        std::fs::create_dir_all(&out).map_err(|e| format!("{out}: {e}"))?;
    }
    for i in list {
        let (png, w, h) = lantern_deck_engine::cmd::file::render_png_with(&st.doc, i, scale, edit, transparent);
        let path = if all { format!("{out}/slide-{:02}.png", i + 1) } else { out.clone() };
        if all {
            lantern_deck_engine::io::write_file_new(&path, &png)?;
        } else {
            lantern_deck_engine::io::write_file(&path, &png)?;
        }
        outln!("{path} ({w}×{h})");
    }
    Ok(())
}

/// Slides `--slide` asks for. `N` is a 0-based index, the same one `slide.go` uses.
/// `--all` still names files from 1 (`slide-01.png`), which is PowerPoint's slide number.
fn slide_indices(n: usize, all: bool, slide: Option<usize>) -> Result<Vec<usize>, String> {
    if all {
        return Ok((0..n).collect());
    }
    let i = slide.unwrap_or(0);
    if i >= n {
        return Err(missing_slide(i, n));
    }
    Ok(vec![i])
}

fn missing_slide(i: usize, n: usize) -> String {
    match n {
        0 => format!("no slide index {i} (this deck has no slides)"),
        1 => format!("no slide index {i} (this deck has 1 slide, index 0, which --all names slide-01.png)"),
        n => {
            let last = n - 1;
            format!(
                "no slide index {i} (this deck has {n} slides, numbered 0 through {last}; --all names them slide-01.png through slide-{n:02}.png)"
            )
        }
    }
}

/// Frames of slide N's transition (0-based N; from slide N-1, or black for the first slide) at
/// the given progress values. With several values, OUT gets `-t<value>` before its extension.
fn render_transition(args: &[String]) -> Result<(), String> {
    use lantern_deck_engine::render;
    let mut input = None;
    let mut slide: Option<usize> = None;
    let mut ts: Vec<f64> = Vec::new();
    let mut width: Option<f64> = None;
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--slide" => slide = Some(it.next().and_then(|v| v.parse().ok()).ok_or("--slide needs a number")?),
            "--t" => {
                let v = it.next().ok_or("--t needs a value")?;
                for x in v.split(',') {
                    let t: f64 = x.trim().parse().map_err(|_| format!("bad --t value `{x}`"))?;
                    if !t.is_finite() {
                        return Err(format!("bad --t value `{x}`"));
                    }
                    ts.push(t);
                }
            }
            "--width" => {
                width = Some(it.next().and_then(|v| v.parse().ok()).filter(|w: &f64| w.is_finite() && *w >= 1.0).ok_or("--width needs pixels")?)
            }
            other if other.starts_with('-') => return Err(format!("unknown option `{other}`")),
            other if input.is_none() => input = Some(other.to_string()),
            other => out = Some(other.to_string()),
        }
    }
    let input = input.ok_or("render-transition needs a FILE")?;
    let out = out.ok_or("render-transition needs an output path")?;
    let i = slide.ok_or("render-transition needs --slide N")?;
    if ts.is_empty() {
        return Err("render-transition needs --t".into());
    }
    let paths = frame_paths(&out, &ts)?;
    let mut s = Session::new();
    open(&mut s, Some(&input), false)?;
    let st = s.doc().map_err(|e| e.to_string())?;
    let doc = &st.doc;
    let n = doc.slides.len();
    let Some(sl) = doc.slides.get(i) else { return Err(format!("no slide {i} (the deck has {n})")) };
    let sw = doc.slide_size.width.max(1.0);
    let sh = doc.slide_size.height.max(1.0);
    let opts = render::RenderOpts { scale: transition_scale(sw, sh, width), ..Default::default() };
    let tr = sl.transition.clone().unwrap_or_default();
    // Render both slides once and composite every frame from them (morph re-renders per frame).
    let prev = i.checked_sub(1);
    let cached = (tr.kind != "morph").then(|| {
        let parts = render::uses_slide_parts(&tr.kind, &tr.option).then(|| render::SlideParts::render(doc, prev, i, &opts));
        (prev.map(|p| render::render_slide(doc, p, &opts)), render::render_slide(doc, i, &opts), parts)
    });
    let aspect = sw / sh;
    for (t, path) in ts.iter().zip(&paths) {
        let img = match &cached {
            Some((old, new, parts)) => {
                render::composite_transition(old.as_ref(), new, parts.as_ref(), &render::transition_frame(&tr.kind, &tr.option, *t, aspect))
            }
            None => render::render_transition(doc, i, *t, &opts),
        };
        lantern_deck_engine::io::write_file(path, &img.to_png_at(render::dpi_for_scale(opts.scale)))?;
        outln!("{path} ({}×{}) {} {} t={t}", img.width, img.height, tr.kind, tr.option);
    }
    Ok(())
}

fn transition_scale(slide_width: f64, slide_height: f64, width: Option<f64>) -> f64 {
    let max = f64::from(lantern_deck_engine::render::MAX_SIDE);
    let width = width.unwrap_or(slide_width * 2.0).clamp(1.0, max);
    (width / slide_width).min(max / slide_height)
}

/// Output path of each frame. A single frame goes to OUT; several get `-t<value>` (three decimals)
/// before the extension. Values that round to the same name would overwrite each other, so that is an error.
fn frame_paths(out: &str, ts: &[f64]) -> Result<Vec<String>, String> {
    if ts.len() == 1 {
        return Ok(vec![out.to_string()]);
    }
    let p = std::path::Path::new(out);
    let stem = p.file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("frame");
    let mut paths: Vec<String> = Vec::with_capacity(ts.len());
    for t in ts {
        let path = p.with_file_name(format!("{stem}-t{t:.3}.png")).to_string_lossy().into_owned();
        if paths.contains(&path) {
            return Err(format!("--t values round to the same three decimals: more than one frame would be written to {path}"));
        }
        paths.push(path);
    }
    Ok(paths)
}

fn convert(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|a| is_help(a)) {
        outln!("{}", help_page("convert"));
        return Ok(());
    }
    if let Some(flag) = args.iter().take(2).find(|arg| arg.starts_with('-')) {
        return Err(format!("unknown option `{flag}`"));
    }
    let [input, out, options @ ..] = args else { return Err("convert needs IN and OUT".into()) };
    let cancel_file = match options {
        [] => None,
        [flag, path] if flag == "--pdf-cancel-file" => Some(option_value(Some(path), "--pdf-cancel-file needs a path")?),
        [flag, _, extra, ..] if flag == "--pdf-cancel-file" => return Err(format!("unknown option `{extra}`")),
        [flag] if flag == "--pdf-cancel-file" => return Err("--pdf-cancel-file needs a path".into()),
        [flag, ..] => return Err(format!("unknown option `{flag}`")),
    };
    let fmt = output_format(out)?;
    let mut s = Session::new();
    open(&mut s, Some(input), false)?;
    let r = if matches!(fmt, "png" | "jpeg") {
        s.execute("file.export", &json!({"path": out, "slide": 0}))
    } else if fmt == "gif" {
        s.execute("file.export", &json!({"path": out}))
    } else {
        write_output(&mut s, out, fmt, cancel_file)
    };
    r.map_err(|e| e.to_string())?;
    outln!("{out}");
    Ok(())
}

/// The format `convert`, `run --save` and `run --export` write to `path`, or an error naming the
/// supported extensions when `path`'s extension isn't one (rather than native bytes under that name).
fn output_format(path: &str) -> Result<&'static str, String> {
    use lantern_deck_engine::cmd::file::{WRITABLE_EXTENSIONS, writable_format_for_path};
    writable_format_for_path(path).ok_or_else(|| {
        let supported = WRITABLE_EXTENSIONS.join(", .");
        match std::path::Path::new(path).extension().filter(|ext| !ext.is_empty()) {
            Some(ext) => format!("{path}: unsupported output format .{} (supported: .{supported})", ext.to_string_lossy()),
            None => format!("{path}: unsupported output format. Add an extension such as .ldeck (supported: .{supported})"),
        }
    })
}

/// Write the open presentation to `path`: Save for the presentation formats (the document's path
/// moves to the file), Export for everything else (lossy, so the document's path and unsaved
/// state stay as they were).
fn write_output(s: &mut Session, path: &str, format: &str, cancel_file: Option<&str>) -> lantern_deck_engine::Result<Value> {
    if format == "odp" {
        use lantern_deck_engine::cmd::file::ODP_SAVE_LOSSES;
        eprintln!("ODP may simplify or omit the features below.\n- {}", ODP_SAVE_LOSSES.join("\n- "));
        s.execute("file.saveAs", &json!({"path": path, "allowLossy": true}))
    } else if matches!(format, "ldeck" | "pptx" | "potx" | "ppsx") {
        s.execute("file.saveAs", &json!({"path": path}))
    } else {
        export_with_progress(s, &json!({"path": path}), cancel_file)
    }
}

fn export_with_progress(s: &mut Session, params: &Value, cancel_file: Option<&str>) -> lantern_deck_engine::Result<Value> {
    use lantern_deck_engine::pdf::ExportControl;
    use std::io::Write as _;

    s.execute_export(
        params,
        &mut ExportControl {
            is_cancelled: &|| cancel_file.is_some_and(|path| std::path::Path::new(path).exists()),
            progress: &mut |done, total| {
                let _ = writeln!(std::io::stderr().lock(), "PDF export: {done}/{total} slides rendered");
            },
            max_workers: ExportControl::available_workers(),
        },
    )
}

enum CommandSource {
    Inline(String),
    File(String),
}

const MAX_COMMAND_FILE_LINE_BYTES: usize = 16 * 1024 * 1024;

fn read_command_file_line(reader: &mut impl std::io::BufRead, line: &mut Vec<u8>) -> std::io::Result<bool> {
    line.clear();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(!line.is_empty());
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.unwrap_or(available.len());
        line.len().checked_add(count).filter(|length| *length <= MAX_COMMAND_FILE_LINE_BYTES).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, format!("command line exceeds {MAX_COMMAND_FILE_LINE_BYTES} byte limit"))
        })?;
        line.extend_from_slice(&available[..count]);
        reader.consume(count + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(true);
        }
    }
}

/// The same command syntax and execution path for --cmd and each command-file line.
fn run_command(s: &mut Session, command: &str, print: bool, cancel_file: Option<&str>) -> Result<(), String> {
    let (id, params) = match command.split_once('=') {
        Some((id, j)) => (id, serde_json::from_str::<Value>(j).map_err(|e| format!("{id}: bad JSON: {e}"))?),
        None => (command, json!({})),
    };
    let r = if id == "file.export" { export_with_progress(s, &params, cancel_file) } else { s.execute(id, &params) }.map_err(|e| e.to_string())?;
    if print {
        outln!("{id} → {r}");
    }
    Ok(())
}

fn run_command_file(s: &mut Session, path: &str, print: bool, cancel_file: Option<&str>) -> Result<(), String> {
    use std::io::BufReader;

    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut bytes = Vec::new();
    let mut line_number = 0usize;
    loop {
        line_number = line_number.checked_add(1).ok_or_else(|| format!("{path}: too many lines"))?;
        if !read_command_file_line(&mut reader, &mut bytes).map_err(|e| format!("{path}:{line_number}: {e}"))? {
            break;
        }
        let line = std::str::from_utf8(&bytes).map_err(|e| format!("{path}:{line_number}: invalid UTF-8: {e}"))?;
        let line = if line_number == 1 { line.trim_start_matches('\u{feff}') } else { line };
        let command = line.trim();
        if command.is_empty() || command.starts_with('#') {
            continue;
        }
        run_command(s, command, print, cancel_file).map_err(|e| format!("{path}:{line_number}: {e}"))?;
    }
    Ok(())
}

fn option_value<'a>(value: Option<&'a String>, missing: &'static str) -> Result<&'a str, String> {
    let value = value.ok_or(missing)?;
    if value.starts_with("--") {
        return Err(format!("{missing}; got option `{value}`"));
    }
    Ok(value)
}

fn run(args: &[String]) -> Result<(), String> {
    let mut input = None;
    let mut sample = false;
    let mut cmds = vec![];
    let mut save = None;
    let mut export = None;
    let mut export_params = json!({});
    let mut print = false;
    let mut cancel_file = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--in" => input = Some(option_value(it.next(), "--in needs a file")?.to_owned()),
            "--sample" => sample = true,
            "--cmd" => cmds.push(CommandSource::Inline(option_value(it.next(), "--cmd needs COMMAND[=PARAMS]")?.to_owned())),
            "--cmd-file" => cmds.push(CommandSource::File(option_value(it.next(), "--cmd-file needs a file")?.to_owned())),
            "--save" => save = Some(option_value(it.next(), "--save needs a path")?.to_owned()),
            "--export" => export = Some(option_value(it.next(), "--export needs a path")?.to_owned()),
            "--pdf-cancel-file" => cancel_file = Some(option_value(it.next(), "--pdf-cancel-file needs a path")?),
            "--export-params" => {
                let j = it.next().ok_or("--export-params needs a JSON object")?;
                export_params = serde_json::from_str::<Value>(j).map_err(|e| format!("--export-params: bad JSON: {e}"))?;
                if !export_params.is_object() {
                    return Err("--export-params must be a JSON object".into());
                }
            }
            "--print" => print = true,
            "--help" | "-h" => {
                outln!("{}", help_page("run"));
                return Ok(());
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    if let Some(p) = export.as_deref()
        && export_params.get("format").and_then(Value::as_str).is_none()
        && lantern_deck_engine::cmd::file::movie_format_for_path(p).is_none()
    {
        output_format(p)?;
    }
    let save_format = save.as_deref().map(output_format).transpose()?;
    let mut s = Session::new();
    open(&mut s, input.as_deref(), sample)?;
    for source in cmds {
        match source {
            CommandSource::Inline(command) => run_command(&mut s, &command, print, cancel_file)?,
            CommandSource::File(path) => run_command_file(&mut s, &path, print, cancel_file)?,
        }
    }
    if let (Some(p), Some(format)) = (save, save_format) {
        write_output(&mut s, &p, format, cancel_file).map_err(|e| e.to_string())?;
    }
    if let Some(p) = export {
        export_params["path"] = json!(p);
        export_with_progress(&mut s, &export_params, cancel_file).map_err(|e| e.to_string())?;
    } else if export_params != json!({}) {
        return Err("--export-params needs --export OUT".into());
    }
    Ok(())
}

fn describe(id: Option<&str>) -> Result<(), String> {
    if id.is_some_and(is_help) {
        outln!("{}", help_page("describe"));
        return Ok(());
    }
    let id = id.ok_or("describe needs a command id")?;
    let c = lantern_deck_engine::find_command(id).ok_or_else(|| lantern_deck_engine::EngineError::UnknownCommand(id.into()).to_string())?;
    let mut head = format!("{}: {}", c.id, c.label);
    if !c.menu.is_empty() {
        head.push_str(&format!(", in {}", c.menu.join(" ▸ ")));
    }
    if let Some(k) = c.shortcut {
        head.push_str(&format!(", shortcut {k}"));
    }
    outln!("{head}.\n");
    let (args, answer) = c.params.split_once('→').unwrap_or((c.params, ""));
    let parsed = lantern_deck_engine::cmd::parse_params(c.params);
    match &parsed {
        Err(_) => outln!("Parameters: {}", args.trim()),
        Ok(params) if params.is_empty() => outln!("Takes no parameters."),
        Ok(params) => print_params(params),
    }
    let params = parsed.unwrap_or_default();
    if let Some(acts) = c.acts_on() {
        outln!("{acts}");
    }
    let remark = remark(args);
    if !remark.is_empty() {
        outln!("Note: {remark}");
    }
    if !answer.trim().is_empty() {
        outln!("Answers with {}.", answer.trim());
    }
    let bare = params.is_empty() || params.iter().any(|p| params.iter().filter(|q| q.object == p.object).all(|q| q.optional));
    let call = if bare { c.id.to_string() } else { format!("'{}={{…}}'", c.id) };
    outln!("\nRun it with: lantern-deck-cli run --cmd {call}");
    Ok(())
}

fn print_params(params: &[lantern_deck_engine::cmd::Param]) {
    let name = |p: &lantern_deck_engine::cmd::Param| {
        let or = if p.or { "or " } else { "" };
        let optional = if p.optional { ", optional" } else { "" };
        format!("{or}{}{optional}", p.name)
    };
    let width = params.iter().map(|p| name(p).chars().count()).max().unwrap_or_default();
    let sets = params.iter().map(|p| p.object).max().unwrap_or_default() > 0;
    outln!("Parameters:");
    for (k, p) in params.iter().enumerate() {
        if sets && params.get(k.wrapping_sub(1)).is_none_or(|before| before.object != p.object) {
            outln!("  {}", if p.object == 0 { "either:" } else { "or:" });
        }
        let indent = if sets { "    " } else { "  " };
        outln!("{}", format!("{indent}{:<width$}  {}", name(p), p.about).trim_end());
    }
}

fn remark(args: &str) -> &str {
    let after = args.rfind('}').and_then(|i| args.get(i + 1..)).unwrap_or_default().trim().trim_start_matches('—').trim();
    after.strip_prefix('(').and_then(|n| n.strip_suffix(')')).unwrap_or(after)
}

fn app(args: &[String]) -> Result<(), String> {
    use lantern_deck_mcp::{Backend, Remote, control_addr};
    let mut port = lantern_deck_mcp::DEFAULT_PORT.to_string();
    let mut method: Option<String> = None;
    let mut rest = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => port = it.next().cloned().ok_or("--port needs a value")?,
            "--method" => method = Some(it.next().cloned().ok_or("--method needs a name")?),
            "--help" | "-h" => {
                outln!("{}", help_page("app"));
                return Ok(());
            }
            other if other.starts_with('-') && serde_json::from_str::<Value>(other).is_err() => return Err(format!("unknown option `{other}`")),
            other => rest.push(other.to_string()),
        }
    }
    let token = std::env::var("LANTERN_DECK_CONTROL_TOKEN").map_err(|_| "set LANTERN_DECK_CONTROL_TOKEN to the app session token")?;
    let mut r = Remote::connect(&control_addr(&port), token)
        .map_err(|e| format!("can't connect to the Lantern Deck app on port {port}: {e}; start it with `lantern-deck --control {port}`"))?;
    let parse = |s: Option<&String>| -> Result<Value, String> {
        s.map(|j| serde_json::from_str(j).map_err(|e| format!("bad JSON: {e}"))).transpose().map(|v| v.unwrap_or(json!({})))
    };
    let v = match method {
        Some(m) => r.call(&m, parse(rest.first())?)?,
        None => {
            let id = rest.first().ok_or("app needs a COMMAND or --method")?;
            r.call("engine.execute", json!({"command": id, "params": parse(rest.get(1))?}))?
        }
    };
    outln!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    Ok(())
}

fn mcp(args: &[String]) -> Result<(), String> {
    use lantern_deck_engine::file_access::{self, AutomationRoots};
    use lantern_deck_mcp::{Backend, Headless, Remote, Server, control_addr};
    let mut connect: Option<String> = None;
    let mut sample = false;
    let mut unconfined = false;
    let mut roots_args = automation_args::AutomationArgs::new(None, None);
    let mut it = args.iter().cloned();
    while let Some(a) = it.next() {
        if roots_args.consume(&a, &mut it)? {
            continue;
        }
        match a.as_str() {
            "--connect" => connect = Some(it.next().ok_or("--connect needs a port or host:port")?),
            "--sample" => sample = true,
            "--unconfined" | "--unrestricted" => unconfined = true,
            "--help" | "-h" => {
                outln!("{}", help_page("mcp"));
                return Ok(());
            }
            other => return Err(format!("unknown mcp option `{other}`")),
        }
    }
    let explicit_roots = !roots_args.read_roots.is_empty() || !roots_args.write_roots.is_empty();
    if explicit_roots && (unconfined || connect.is_some()) {
        return Err("--automation-read-root and --automation-write-root conflict with --connect, --unconfined and --unrestricted".into());
    }
    if connect.is_some() && !unconfined {
        return Err("--connect requires --unconfined because file access is handled by the desktop app".into());
    }
    if !explicit_roots && !unconfined {
        let cwd = std::env::current_dir().map_err(|e| format!("cannot determine the working directory for MCP file access: {e}"))?;
        roots_args.read_roots.push(cwd.clone());
        roots_args.write_roots.push(cwd);
    }
    let roots = AutomationRoots::new(&roots_args.read_roots, &roots_args.write_roots)?;
    let backend: Box<dyn Backend> = match connect {
        Some(c) => {
            let token = std::env::var("LANTERN_DECK_CONTROL_TOKEN").map_err(|_| "set LANTERN_DECK_CONTROL_TOKEN to the app session token")?;
            Box::new(Remote::connect(&control_addr(&c), token).map_err(|e| format!("can't connect to the app at {c}: {e}"))?)
        }
        None => {
            let mut h = Headless::new();
            // `--sample` is the operator's own choice, made before the roots come into force.
            if sample {
                lantern_deck_engine::sample::open_sample(&mut h.session).map_err(|e| e.to_string())?;
            }
            if let Some(roots) = roots {
                // Every thread of this process, not only the server's: nothing reaches past the roots.
                file_access::confine_process(roots.clone());
                let show = |roots: Vec<String>| if roots.is_empty() { "none".to_string() } else { roots.join(", ") };
                eprintln!(
                    "lantern-deck-cli: files confined: read roots {}, write roots {}",
                    show(roots.read_roots().map(|r| r.display().to_string()).collect()),
                    show(roots.write_roots().map(|r| r.display().to_string()).collect())
                );
                h = h.with_automation_roots(Some(roots));
            }
            Box::new(h)
        }
    };
    let mut server = Server::new(backend);
    let stdin = std::io::stdin();
    server.serve(stdin.lock(), std::io::stdout()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn render_all_keeps_existing_output() {
        let dir = std::env::temp_dir().join(format!("lantern-deck-render-existing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let slide = dir.join("slide-01.png");
        std::fs::write(&slide, b"existing").unwrap();
        assert!(render(&args(&["--sample", "--all", "--scale", "0.01", dir.to_str().unwrap()])).is_err());
        assert_eq!(std::fs::read(&slide).unwrap(), b"existing");
        std::fs::remove_file(slide).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn render_transition_limits_portrait_and_landscape_dimensions() {
        let max = f64::from(lantern_deck_engine::render::MAX_SIDE);
        assert_eq!(transition_scale(100.0, 50.0, Some(f64::MAX)), max / 100.0);
        assert_eq!(transition_scale(50.0, 100.0, Some(f64::MAX)), max / 100.0);
        assert_eq!(transition_scale(100.0, 50.0, None), 2.0);
        for width in ["NaN", "0.5"] {
            assert!(render_transition(&args(&["--width", width])).unwrap_err().contains("--width"));
        }
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn timing_summary_keeps_median_and_max_from_one_population() {
        let slide_medians = [8.99, 16.565];
        let whole_deck = summarize_ms(vec![17.0, 18.0, 16.0]);
        assert_eq!(whole_deck, (17.0, 18.0));
        assert!(whole_deck.1 >= whole_deck.0);
        assert!(slide_medians.iter().sum::<f64>() > whole_deck.1, "fixture must expose summing independent slide medians");
        assert_eq!(summarize_ms(vec![]), (0.0, 0.0));
    }

    #[test]
    fn render_help_prints_usage_and_writes_nothing() {
        assert!(render(&args(&["--help"])).is_ok());
        assert!(render(&args(&["-h"])).is_ok());
        assert!(!std::path::Path::new("--help").exists());
    }

    #[test]
    fn render_rejects_unknown_flag() {
        let err = render(&args(&["--sample", "--scael", "2", "out.png"])).unwrap_err();
        assert_eq!(err, "unknown option `--scael`");
        assert!(!std::path::Path::new("--scael").exists());
    }

    #[test]
    fn other_subcommands_accept_help() {
        assert!(info(&args(&["--help"])).is_ok());
        assert!(convert(&args(&["-h"])).is_ok());
        assert!(run(&args(&["--help"])).is_ok());
        assert!(describe(Some("--help")).is_ok());
        assert!(mcp(&args(&["-h"])).is_ok());
    }

    #[test]
    fn render_refuses_an_unknown_option_instead_of_writing_it_as_a_file() {
        let out = std::env::temp_dir().join("lantern-deck-cli-unknown-option.png");
        let _ = std::fs::remove_file(&out);
        for flag in ["--bogus", "-x"] {
            let args: Vec<String> = ["--sample", flag, &out.to_string_lossy()].iter().map(|a| a.to_string()).collect();
            let e = render(&args).unwrap_err();
            assert!(e.contains(&format!("unknown option `{flag}`")), "{flag}: {e}");
            assert!(!out.exists(), "{flag}: rendered anyway");
        }
    }

    #[test]
    fn export_does_not_consume_an_option_as_the_cancel_file() {
        let run_error = run(&args(&["--pdf-cancel-file", "--bogus"])).unwrap_err();
        let convert_error = convert(&args(&["in.ldeck", "out.pdf", "--pdf-cancel-file", "--bogus"])).unwrap_err();
        for error in [run_error, convert_error] {
            assert!(error.contains("--pdf-cancel-file needs a path") && error.contains("--bogus"), "{error}");
        }
    }

    /// `render --transparent` leaves the slide background out (#784): the corner is transparent.
    #[test]
    fn render_transparent_leaves_the_background_out() {
        let dir = std::env::temp_dir().join(format!("lantern-deck-cli-transparent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let alpha = |path: &std::path::Path| lantern_deck_engine::render::decode_image(&std::fs::read(path).unwrap()).unwrap().get_pixel(1, 1).0[3];
        let opaque = dir.join("opaque.png");
        render(&args(&["--sample", "--scale", "0.25", &opaque.to_string_lossy()])).unwrap();
        assert_eq!(alpha(&opaque), 255);
        let clear = dir.join("clear.png");
        render(&args(&["--sample", "--transparent", "--scale", "0.25", &clear.to_string_lossy()])).unwrap();
        assert_eq!(alpha(&clear), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `run --export OUT.gif --export-params JSON` and `convert IN OUT.gif` write animated GIFs.
    #[test]
    fn exports_an_animated_gif() {
        let dir = std::env::temp_dir().join(format!("lantern-deck-cli-gif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let gif = dir.join("sample.gif").to_string_lossy().to_string();
        let deck = dir.join("sample.ldeck").to_string_lossy().to_string();
        let params = r#"{"width": "small", "secondsPerSlide": 2, "loop": false, "slides": [0, 1]}"#;
        run(&args(&["--sample", "--save", &deck, "--export", &gif, "--export-params", params])).unwrap();
        let bytes = std::fs::read(&gif).unwrap();
        assert!(bytes.starts_with(b"GIF89a"));
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 640, "small = 640 px wide");
        assert!(!bytes.windows(11).any(|w| w == b"NETSCAPE2.0"), "play once: no loop block");

        let gif2 = dir.join("converted.gif").to_string_lossy().to_string();
        convert(&args(&[&deck, &gif2])).unwrap();
        let bytes = std::fs::read(&gif2).unwrap();
        assert!(bytes.starts_with(b"GIF89a") && bytes.windows(11).any(|w| w == b"NETSCAPE2.0"), "loops forever by default");

        // Bad options are errors, not panics.
        let bad = dir.join("bad.gif").to_string_lossy().to_string();
        assert!(run(&args(&["--sample", "--export", &bad, "--export-params", r#"{"width": 1e9}"#])).is_err());
        assert!(run(&args(&["--sample", "--export", &bad, "--export-params", "[1]"])).is_err());
        assert!(run(&args(&["--sample", "--export-params", "{}"])).is_ok());
        assert!(run(&args(&["--sample", "--export-params", r#"{"width": 64}"#])).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod slide_index_tests {
    use super::{missing_slide, slide_indices};

    #[test]
    fn slide_numbers_start_at_zero_and_files_at_one() {
        assert_eq!(slide_indices(8, false, None).ok().as_deref(), Some(&[0][..]));
        assert_eq!(slide_indices(8, false, Some(0)).ok().as_deref(), Some(&[0][..]));
        assert_eq!(slide_indices(8, false, Some(7)).ok().as_deref(), Some(&[7][..]));
        assert_eq!(slide_indices(8, true, None).ok().as_deref(), Some(&[0, 1, 2, 3, 4, 5, 6, 7][..]));
        let err = slide_indices(8, false, Some(8)).err().unwrap_or_default();
        assert!(!err.is_empty(), "index 8 was accepted");
        assert!(err.contains("numbered 0 through 7"), "{err}");
        assert!(err.contains("slide-01.png"), "{err}");
        assert!(err.contains("slide-08.png"), "{err}");
        assert!(missing_slide(0, 0).contains("no slides"));
        assert!(missing_slide(1, 1).contains("index 0"));
    }
}

#[cfg(test)]
mod frame_path_tests {
    use super::frame_paths;

    #[test]
    fn single_frame_uses_out_as_is() {
        assert_eq!(frame_paths("a/b.png", &[0.5]), Ok(vec!["a/b.png".to_string()]));
    }

    #[test]
    fn frames_get_distinct_names() {
        let paths = frame_paths("f.png", &[0.0, 0.25, 1.0]).unwrap_or_default();
        assert_eq!(paths, ["f-t0.000.png", "f-t0.250.png", "f-t1.000.png"]);
    }

    #[test]
    fn values_rounding_to_one_name_are_rejected() {
        assert!(frame_paths("f.png", &[0.1001, 0.1002]).is_err());
        assert!(frame_paths("f.png", &[0.5, 0.5]).is_err());
    }
}

//! Guard the production display surfaces without banning compatibility identifiers or notices.
use std::path::{Path, PathBuf};

const BANNED: &[&str] = &["SmartArt", "WordArt"];
const ALLOWED: &[&str] = &["SmartArt Design"];
const ROOTS: &[&str] = &["src", "../engine/src/cmd", "../engine/src/locales"];
const TEXT_CALLS: &[&str] = &[
    ".label(", ".heading(", ".button(", ".small_button(", ".menu_button(", ".link(", ".hint_text(", ".on_hover_text(",
    ".on_disabled_hover_text(", ".selected_text(", ".set_status(", "Label::new(", "Button::new(", "RichText::new(",
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn banned_display(text: &str) -> bool {
    if ALLOWED.contains(&text) {
        return false;
    }
    BANNED.iter().any(|banned| {
        text.match_indices(banned)
            .any(|(at, _)| !text[..at].chars().next_back().is_some_and(is_word) && !text[at + banned.len()..].chars().next().is_some_and(is_word))
    })
}

// Read ordinary and raw Rust string literals, ignoring comments. No compiler dependency is
// needed, so this guard can also run by itself when a full application build is unavailable.
#[allow(clippy::cognitive_complexity)] // This small test-only lexer keeps raw-string/comment state together.
fn located_literals(source: &str) -> Vec<(usize, String)> {
    let (offsets, chars): (Vec<usize>, Vec<char>) = source.char_indices().unzip();
    let mut out = Vec::new();
    let mut at = 0;
    let mut test_module = false;
    let mut test_depth = 0_usize;
    while at < chars.len() {
        if chars.get(at..at + 12) == Some(&['#', '[', 'c', 'f', 'g', '(', 't', 'e', 's', 't', ')', ']']) {
            at += 12;
            let rest: String = chars[at..].iter().collect();
            if rest.trim_start().starts_with("mod ") {
                test_module = true;
            }
        } else if chars.get(at..at + 2) == Some(&['/', '/']) {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
        } else if chars.get(at..at + 2) == Some(&['/', '*']) {
            at += 2;
            let mut depth = 1;
            while at < chars.len() && depth > 0 {
                if chars.get(at..at + 2) == Some(&['/', '*']) {
                    depth += 1;
                    at += 2;
                } else if chars.get(at..at + 2) == Some(&['*', '/']) {
                    depth -= 1;
                    at += 2;
                } else {
                    at += 1;
                }
            }
        } else if chars[at] == 'r' && matches!(chars.get(at + 1), Some('"' | '#')) {
            let start = at;
            at += 1;
            while chars.get(at) == Some(&'#') {
                at += 1;
            }
            let hashes = at - start - 1;
            if chars.get(at) != Some(&'"') {
                continue;
            }
            at += 1;
            let begin = at;
            while at < chars.len() {
                if chars[at] == '"' && (1..=hashes).all(|n| chars.get(at + n) == Some(&'#')) {
                    break;
                }
                at += 1;
            }
            if !test_module {
                out.push((offsets[start], chars[begin..at].iter().collect()));
            }
            at += 1 + hashes;
        } else if chars[at] == '"' {
            let start = offsets[at];
            at += 1;
            let mut text = String::new();
            while at < chars.len() {
                let c = chars[at];
                at += 1;
                if c == '"' {
                    break;
                }
                if c == '\\' && at < chars.len() {
                    let escaped = chars[at];
                    at += 1;
                    match escaped {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => text.push('\r'),
                        '0' => text.push('\0'),
                        '\n' | '\r' => {
                            while chars.get(at).is_some_and(|c| c.is_whitespace()) {
                                at += 1;
                            }
                        }
                        other => text.push(other),
                    }
                } else {
                    text.push(c);
                }
            }
            if !test_module {
                out.push((start, text));
            }
        } else if chars[at] == '\'' && chars.get(at + 1) == Some(&'\\') {
            // Skip the escape and its payload, including hexadecimal/Unicode escapes.
            at += 3;
            while at < chars.len() && chars[at] != '\'' {
                at += 1;
            }
            at += 1;
        } else if chars[at] == '\'' && chars.get(at + 2) == Some(&'\'') {
            at += 3; // A character literal such as '"', not the start of a string.
        } else {
            if test_module {
                match chars[at] {
                    '{' => test_depth += 1,
                    '}' => {
                        test_depth = test_depth.saturating_sub(1);
                        if test_depth == 0 {
                            test_module = false;
                        }
                    }
                    ';' if test_depth == 0 => test_module = false,
                    _ => {}
                }
            }
            at += 1;
        }
    }
    out
}

fn literals(source: &str) -> Vec<String> {
    located_literals(source).into_iter().map(|(_, text)| text).collect()
}

fn check_tree(path: &Path, failures: &mut Vec<String>, violates: fn(&Path, &str, &str) -> bool) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("source directory") {
            let path = entry.expect("source entry").path();
            if path.file_name().is_some_and(|name| name == "tests") {
                continue;
            }
            check_tree(&path, failures, violates);
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        let name = path.file_name().expect("source filename").to_string_lossy();
        if name == "tests.rs" || name.ends_with("_tests.rs") {
            return;
        }
        let source = std::fs::read_to_string(path).expect("UTF-8 Rust source");
        // Skip only inline test modules, not later production following test-only imports.
        for (offset, text) in located_literals(&source) {
            let prefix = &source[..offset];
            if violates(path, prefix, &text) {
                let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
                failures.push(format!("{}:{line}: {text:?}", path.display()));
            }
        }
    }
}

#[test]
fn production_display_names_stay_neutral() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    for root in ROOTS {
        let root = base.join(root);
        assert!(root.exists(), "missing display source: {}", root.display());
        check_tree(&root, &mut failures, |_, _, text| banned_display(text));
    }
    assert!(failures.is_empty(), "Banned display names:\n{}", failures.join("\n"));
}

fn catalog_copy(prefix: &str, literal: &str) -> bool {
    // Ignore format fields so a number, glyph, or identifier interpolated on its own
    // is not mistaken for prose. Check direct text arguments even for lowercase words.
    let mut parts = literal.split('{');
    let mut outside_fields = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        outside_fields.push_str(part.split_once('}').map_or(part, |(_, tail)| tail));
    }
    let text = outside_fields.trim();
    text.chars().any(char::is_alphabetic)
        && (text.chars().next().is_some_and(char::is_uppercase)
            || text.starts_with('(')
            || text.chars().any(char::is_whitespace)
            || TEXT_CALLS.iter().any(|call| prefix.trim_end().ends_with(call)))
}

fn catalog_exception(path: &Path, literal: &str) -> bool {
    const EXCEPTIONS: &[(&str, &[&str])] = &[
        // Stable built-in theme and font family names.
        ("backstage/files.rs", &["Lantern Deck"]),
        ("dialogs/photo_album.rs", &["Lantern Deck", "Harbor", "Ember", "Meadow", "Nocturne", "Paper", "Coral Reef", "Slate"]),
        ("dialogs/theme_fonts.rs", &["Inter"]),
        // Numbering samples and equation source syntax.
        ("dialogs/body.rs", &["I. II. III.", "i. ii. iii.", "A. B. C.", "a) b) c)", "a. b. c."]),
        ("dialogs/equation.rs", &[r"\sum_{i=1}^{n} x_i", r"\int_{a}^{b} f(x)\,dx", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"]),
        // Build variables and dialog state fields.
        ("dialogs/about.rs", &["LANTERN_DECK_BUILD_SHA", "LANTERN_DECK_BUILD_DATE"]),
        ("dialogs/credits.rs", &["OUT_DIR"]),
        ("dialogs/updates_ui.rs", &["CARGO_PKG_VERSION"]),
        ("dialogs/slide_size.rs", &["{key}Pt"]),
        ("dialogs/size_position.rs", &["{key}Pt"]),
        ("dialogs.rs", &["{key}Pt"]),
        // Ribbon tab keys are shared with saved state and the control channel.
        ("ribbon.rs", &[
            "Home", "Insert", "Draw", "Design", "Transitions", "Animations", "Slide Show", "Record", "Review", "View",
            "Shape Format", "Picture Format", "Table Design", "Layout", "Chart Design", "Playback", "Slide Master",
            "Handout Master", "Notes Master", "SmartArt Design",
            "Cmd+", "Shift+", "Alt+", "Ctrl+",
        ]),
        ("ribbon/picture_format.rs", &["Picture Format"]),
        ("ribbon/animations.rs", &["In", "Out"]),
        ("ribbon/qat.rs", &["Value::is_null", "Alt+{}"]),
        ("ribbon/title_bar.rs", &["Lantern Deck"]),
        ("ribbon/design.rs", &["Aa"]),
        ("ribbon/galleries.rs", &["Abc"]),
        ("ribbon/home.rs", &["I. II. III.", "i. ii. iii.", "A. B. C.", "a) b) c)", "a. b. c."]),
        // Diagnostic logs and persistent widget IDs.
        ("panels/designer.rs", &["cannot start Design Ideas worker: {err}", "Design Ideas worker disconnected"]),
        ("panels/format_shape.rs", &["{key}W", "{key}H"]),
        // Proofing language names are endonyms.
        ("canvas/squiggles.rs", &[
            "English (United States)", "English (United Kingdom)", "English (Australia)", "English (Canada)",
            "Español (España)", "Español (México)", "Français (France)", "Français (Canada)", "Deutsch (Deutschland)",
            "Deutsch (Schweiz)", "Italiano", "Nederlands", "Português (Brasil)", "Português (Portugal)", "Polski", "Svenska",
            "Dansk", "Norsk bokmål", "Suomi", "Čeština", "Українська", "Русский", "Беларуская", "Српски (ћирилица)",
            "Srpski (latinica)", "Türkçe", "Ελληνικά",
        ]),
    ];
    EXCEPTIONS.iter().any(|(file, literals)| path.ends_with(file) && literals.contains(&literal))
}

fn check_catalog_roots(roots: &[&str]) {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut failures = Vec::new();
    for &root in roots {
        let path = base.join(root);
        assert!(path.exists(), "missing i18n source: {}", path.display());
        check_tree(&path, &mut failures, |path, prefix, literal| {
            catalog_copy(prefix, literal) && !catalog_exception(path, literal)
        });
    }
    failures.sort();
    assert!(failures.is_empty(), "Move display strings to the message catalog:\n{}", failures.join("\n"));
}

#[test]
fn dialogs_and_backstage_use_catalog_for_display_copy() {
    check_catalog_roots(&["dialogs.rs", "dialogs", "backstage.rs", "backstage"]);
}

#[test]
fn ribbon_panels_and_canvas_use_catalog_for_display_copy() {
    check_catalog_roots(&["ribbon.rs", "ribbon", "panels.rs", "panels", "canvas.rs", "canvas"]);
}

fn before_format(prefix: &str) -> &str {
    let prefix = prefix.trim_end();
    prefix.strip_suffix("format!(").map_or(prefix, str::trim_end)
}

fn direct_display_copy(prefix: &str, literal: &str) -> bool {
    let call = before_format(prefix);
    TEXT_CALLS.iter().any(|suffix| call.ends_with(suffix))
        && catalog_copy(call, literal)
        && !matches!(literal, "A+" | "A-" | "A−" | "RRGGBB" | "{w} pt")
}

fn second_argument(prefix: &str, call: &str) -> bool {
    let Some((_, first)) = prefix.rsplit_once(call) else { return false };
    let Some(first) = first.trim_end().strip_suffix(',') else { return false };
    let first = first.trim();
    first.strip_prefix('"').and_then(|s| s.strip_suffix('"')).is_some_and(|s| !s.contains('"'))
        || (!first.is_empty() && first.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'&' | b':')))
}

fn engine_catalog_copy(prefix: &str, literal: &str) -> bool {
    let call = before_format(prefix);
    (second_argument(call, "bad(")
        || second_argument(call, "cmd!(")
        || call.ends_with("EngineError::Other(")
        || call.ends_with("Err(")
        || call.ends_with(".begin(")
        || call.ends_with(".commit_named(")
        || call.ends_with("HistoryEntry { label:"))
        && literal.chars().any(char::is_alphabetic)
        && !matches!(literal, "{path}: {e}" | "{name}: {e}" | "{name}: {other}" | "{}: {e}")
}

#[test]
fn whole_crate_uses_catalog_for_display_copy() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    check_tree(&base.join("src"), &mut failures, |path, prefix, literal| {
        direct_display_copy(prefix, literal) && !catalog_exception(path, literal)
    });
    check_tree(&base.join("../engine/src"), &mut failures, |_, prefix, literal| engine_catalog_copy(prefix, literal));
    check_tree(&base.join("../../apps/lantern-deck/src"), &mut failures, |_, prefix, _| {
        prefix.trim_end().ends_with(".add_filter(")
    });
    failures.sort();
    assert!(failures.is_empty(), "Move display strings to the message catalog:\n{}", failures.join("\n"));
}

#[test]
fn catalog_guard_flags_plain_and_formatted_copy() {
    assert!(catalog_copy("ui.label(", "hello"));
    assert!(catalog_copy("ui.menu_button(", "layout"));
    assert!(catalog_copy("format!(", "{name} could not be opened"));
    assert!(catalog_copy("", "Remove from Recent"));
    assert!(!catalog_copy("", "file.openBytes"));
    assert!(!catalog_copy("format!(", "{count:.2}%"));
    assert!(direct_display_copy("app.set_status(\n    format!(\n", "Could not read {name}"));
    assert!(engine_catalog_copy("bad(\n    CMD,\n    format!(\n", "Missing {key}"));
    assert!(engine_catalog_copy("cmd!(\n    \"edit.delete\",\n    ", "Delete"));
    assert!(!engine_catalog_copy("cmd!(query \"slide.list\", ", "Slides"));
    assert!(!engine_catalog_copy("cmd!(\"edit.delete\", ", "123"));
}

#[test]
fn guard_distinguishes_labels_from_identifiers_and_comments() {
    for name in BANNED {
        assert!(banned_display(name), "{name}");
    }
    for name in ALLOWED {
        assert!(!banned_display(name), "{name}");
    }
    assert!(!banned_display("filter.cameraRaw"));
    assert!(!banned_display("tool.guidedUpright"));
    assert!(!banned_display("insert.smartArt"));
    assert_eq!(literals("// \"ignored\"\n/* \"ignored\" */ \"label\""), ["label"]);
    assert_eq!(literals("r#\"raw label\"#"), ["raw label"]);
}

#[test]
fn guard_scans_production_after_test_only_items() {
    let source = r###"#[cfg(test)] mod tests { let _ = "ignored"; }
        #[cfg(test)] use fixtures::Helper;
        fn production() { let _ = r#"live label"#; }
    "###;
    assert_eq!(literals(source), ["live label"]);
    assert_eq!(literals("#[cfg(test)] mod tests; fn live() { let _ = \"live label\"; }"), ["live label"]);
}

#[test]
fn guard_skips_escaped_character_literals() {
    assert_eq!(literals(r#"let q = '\"'; "label""#), ["label"]);
    assert_eq!(literals(r#"let q = '\''; "label""#), ["label"]);
    assert_eq!(literals(r#"let q = '\\'; "label""#), ["label"]);
    assert_eq!(literals(r#"let q = '\u{22}'; "label""#), ["label"]);
}

#[test]
fn guard_decodes_whitespace_escapes() {
    assert_eq!(literals(r#""one\ntwo\tthree\rfour\0""#), ["one\ntwo\tthree\rfour\0"]);
    assert_eq!(literals("\"joined\\\n   label\""), ["joinedlabel"]);
    for name in BANNED {
        let source = format!("\"\\t{name}\\n\"");
        assert!(literals(&source).iter().any(|label| banned_display(label)));
    }
}

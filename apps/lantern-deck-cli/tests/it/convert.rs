// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! `lantern-deck-cli convert` writes the format OUT's extension names, or fails without writing.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli(args: &[&Path]) -> Output {
    Command::new(crate::lantern_deck_cli()).args(args).output().unwrap()
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lantern-deck-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn convert_reads_legacy_deck_and_writes_lantern_deck() {
    let dir = temp_dir("convert-legacy-deck");
    let original = include_bytes!("../../../../crates/format/tests/golden/deck.deckcraft");
    let input = dir.join("talk.deckcraft");
    let target = dir.join("talk.ldeck");
    std::fs::write(&input, original).unwrap();
    let result = cli(&[Path::new("convert"), &input, &target]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let saved = std::fs::read(&target).unwrap();
    assert!(saved.windows(b"application/x-lantern-deck".len()).take(200).any(|w| w == b"application/x-lantern-deck"));
    let result = cli(&[Path::new("info"), &target]);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(std::fs::read(&input).unwrap().as_slice(), original);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pdf_cli_reports_progress_and_honours_cancel_file() {
    let dir = temp_dir("pdf-cancel");
    let target = dir.join("out.pdf");
    let result = Command::new(crate::lantern_deck_cli())
        .args(["run", "--export-params", r#"{"dpi":48}"#, "--export"])
        .arg(&target)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("0/1 slides rendered") && stderr.contains("1/1 slides rendered"), "{stderr}");
    let original = std::fs::read(&target).unwrap();
    assert!(original.starts_with(b"%PDF-"));

    let input = dir.join("talk.deckcraft");
    std::fs::write(&input, include_bytes!("../../../../crates/format/tests/golden/deck.deckcraft")).unwrap();
    let flag = dir.join("cancel");
    std::fs::write(&flag, b"").unwrap();
    let result = cli(&[Path::new("convert"), &input, &target, Path::new("--pdf-cancel-file"), &flag]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("PDF export cancelled"));
    assert_eq!(std::fs::read(&target).unwrap(), original);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn convert_rejects_output_formats_it_cannot_write() {
    let dir = temp_dir("convert-unsupported");
    let input = dir.join("in.pptx");
    let out = Command::new(crate::lantern_deck_cli()).args(["run", "--sample", "--export"]).arg(&input).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    for name in ["out.bmp", "out.svg", "out.outline", "out"] {
        let target = dir.join(name);
        let out = cli(&[Path::new("convert"), &input, &target]);
        assert!(!out.status.success(), "{name}: convert should fail");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("unsupported output format") && err.contains(".pptx"), "{name}: {err}");
        assert!(!target.exists(), "{name}: nothing is written");
    }

    let target = dir.join("out.ldeck");
    let out = cli(&[Path::new("convert"), &input, &target]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::read(&target).unwrap().starts_with(b"PK\x03\x04"));

    let target = dir.join("out.odp");
    let out = cli(&[Path::new("convert"), &input, &target]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::read(&target).unwrap().starts_with(b"PK\x03\x04"));

    let target = dir.join("out.txt");
    let out = cli(&[Path::new("convert"), &input, &target]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!std::fs::read(&target).unwrap().starts_with(b"PK"), "an outline is text, not a zip");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_rejects_unsupported_save_and_export_paths_before_running() {
    let dir = temp_dir("run-unsupported");
    for flag in ["--save", "--export"] {
        let target = dir.join("deck.svg");
        let out = Command::new(crate::lantern_deck_cli()).args(["run", "--sample", flag]).arg(&target).output().unwrap();
        assert!(!out.status.success(), "{flag}: run should fail");
        assert!(String::from_utf8_lossy(&out.stderr).contains("unsupported output format .svg"), "{flag}");
        assert!(!target.exists(), "{flag}: nothing is written");
    }
    let target = dir.join("deck.output");
    let out = Command::new(crate::lantern_deck_cli())
        .args(["run", "--export-params", r#"{"format":"pdf","dpi":48}"#, "--export"])
        .arg(&target)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::read(&target).unwrap().starts_with(b"%PDF-"));
    let _ = std::fs::remove_dir_all(&dir);
}

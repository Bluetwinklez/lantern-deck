// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Save on a presentation opened from a legacy-named file whose `.ldeck` sibling already exists:
//! the app asks before replacing it, and the Recent entry follows the file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;

use super::{Services, SlideApp};
use crate::Session;
use crate::app::background::AfterSave;

#[test]
fn saving_a_legacy_file_over_its_sibling_asks_first_and_then_replaces_it() {
    let dir = std::env::temp_dir().join(format!("lantern-deck-legacy-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("talk.deckcraft");
    let new = dir.join("talk.ldeck");
    let (old_path, new_path) = (old.to_str().unwrap().to_owned(), new.to_str().unwrap().to_owned());
    std::fs::write(&old, include_bytes!("../../format/tests/golden/deck.deckcraft")).unwrap();
    std::fs::write(&new, b"an existing file").unwrap();

    let mut app = SlideApp::new(Session::new(), Services::default());
    app.open_path(&old_path).unwrap();
    assert!(app.ui.recent.contains(&old_path));
    app.session.execute("slide.new", &json!({})).unwrap();

    // Save asks instead of failing or replacing: the sibling and the document are untouched.
    app.save();
    assert_eq!(app.dialog.as_ref().map(|d| d.id.as_str()), Some("saveConflict"));
    assert_eq!(std::fs::read(&new).unwrap(), b"an existing file");
    assert!(app.session.active().unwrap().is_dirty());
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(old_path.as_str()));

    // Replace: the file is written, the document moves to it, and Recent follows.
    app.dialog = None;
    app.save_replacing_sibling(AfterSave::Stay);
    assert_ne!(std::fs::read(&new).unwrap(), b"an existing file");
    assert!(!app.session.active().unwrap().is_dirty());
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some(new_path.as_str()));
    assert!(app.ui.recent.contains(&new_path));
    assert!(!app.ui.recent.contains(&old_path), "the legacy entry is replaced: {:?}", app.ui.recent);

    // The next Save is an ordinary one.
    app.session.execute("slide.new", &json!({})).unwrap();
    app.save();
    assert!(app.dialog.is_none());
    assert!(!app.session.active().unwrap().is_dirty());
    let _ = std::fs::remove_dir_all(&dir);
}

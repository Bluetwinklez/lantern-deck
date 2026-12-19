// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! Interface fonts for text in any script (#101). The interface faces (Inter, BIZ UDPGothic,
//! Noto Sans Arabic and egui's own) leave Hangul, Simplified Chinese, Thai, Devanagari… without
//! glyphs, so a Korean file name, title, speaker note or comment would be drawn as boxes. For each
//! character on screen that they lack, a face that has it is borrowed from the font database (the
//! lantern-fonts faces, then installed fonts such as Malgun Gothic, Apple SD Gothic Neo or Noto
//! Sans CJK) and added after the interface faces. Nothing is bundled for it: on the web, where
//! there are no installed fonts, only the embedded faces are used.
//!
//! Ported from Lantern Word's IME composition and window-caption fallback (#565, #840), widened from
//! the composition and caption to every text the interface draws from the presentation.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use lantern_deck_engine::DocState;
use lantern_deck_fonts::{FontDb, FontFace};
use lantern_deck_model::{Comment, Presentation, ShapeKind, Slide, text::TextBody, walk};

/// Faces larger than this are left out (egui keeps a copy of each face it is given). Large enough
/// for the stock macOS CJK collections the font database picks: `AppleSDGothicNeo.ttc` (about
/// 55 MB, the only Hangul face) and `PingFang.ttc` (about 78 MB, Simplified Chinese).
const MAX_FACE_BYTES: usize = 128 << 20;
/// Aggregate bytes of every borrowed UI face. `MAX_FACE_BYTES` alone bounded one face but left
/// `faces` unbounded; three full-size CJK collections are enough for the supported scripts.
const MAX_AGGREGATE_BYTES: usize = 3 * MAX_FACE_BYTES;

fn accepts_face(byte_len: usize, color: bool) -> bool {
    !color && byte_len <= MAX_FACE_BYTES
}

/// Accept a face only when checked addition stays within the aggregate interface-font byte
/// budget.
fn aggregate_accepts(total: usize, byte_len: usize) -> bool {
    total.checked_add(byte_len).is_some_and(|n| n <= MAX_AGGREGATE_BYTES)
}

/// Faces borrowed for the interface, and the characters already looked at.
#[derive(Default)]
pub struct UiFonts {
    /// Faces added after the interface fonts, in the order they were found.
    pub faces: Vec<Arc<FontFace>>,
    /// Characters already checked against the interface fonts or queued for fallback lookup.
    seen: HashSet<char>,
    pending: String,
    #[cfg(not(target_arch = "wasm32"))]
    lookup: Option<std::sync::mpsc::Receiver<Vec<Arc<FontFace>>>>,
    /// The presentation last looked through: (uid, revision).
    doc: Option<(u64, u64)>,
    /// Weak references keep slide addresses unique across revisions without retaining their text.
    slides: HashMap<usize, Weak<Slide>>,
    #[cfg(test)]
    slides_scanned: usize,
}

/// Characters worth a lookup: not ASCII, a space, a control or a private-use character.
fn wanted(c: char) -> bool {
    !(c.is_ascii() || c.is_whitespace() || c.is_control() || matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..))
}

/// The faces needed to draw `text`, beyond `have`: one for each character that `covered` says the
/// interface fonts can't draw, found with `lookup`, skipping characters already `seen`. Colour and
/// very large faces are skipped (egui draws neither well).
pub fn faces_for_text(
    text: &str,
    have: &[Arc<FontFace>],
    seen: &mut HashSet<char>,
    mut covered: impl FnMut(char) -> bool,
    lookup: impl Fn(char) -> Option<Arc<FontFace>>,
) -> Vec<Arc<FontFace>> {
    let mut out: Vec<Arc<FontFace>> = Vec::new();
    let mut total: usize = have.iter().map(|f| f.data().len()).sum();
    for c in text.chars().filter(|c| wanted(*c)) {
        if !seen.insert(c) || covered(c) || have.iter().chain(&out).any(|f| f.covers(c)) {
            continue;
        }
        let Some(f) = lookup(c) else { continue };
        if !accepts_face(f.data().len(), f.is_color()) || have.iter().chain(&out).any(|h| h.id() == f.id()) {
            continue;
        }
        let n = f.data().len();
        if aggregate_accepts(total, n) {
            total += n;
            out.push(f);
        } else {
            log::debug!("interface fallback face {} skipped: aggregate font budget", f.family);
        }
    }
    out
}

fn lookup_faces(text: &str, have: &[Arc<FontFace>]) -> Vec<Arc<FontFace>> {
    faces_for_text(text, have, &mut HashSet::new(), |_| false, |c| {
        FontDb::global().fallback_for_filtered(c, u32::MAX, |face| accepts_face(face.data().len(), face.is_color()))
    })
}

impl UiFonts {
    /// Queue characters in `text` that the installed interface fonts can't draw.
    pub fn note(&mut self, ctx: &egui::Context, text: &str) {
        if !text.chars().any(|c| wanted(c) && !self.seen.contains(&c)) {
            return;
        }
        let font = egui::FontId::proportional(13.0);
        ctx.fonts_mut(|fonts| {
            for c in text.chars().filter(|c| wanted(*c)) {
                if self.seen.insert(c) && !fonts.has_glyph(&font, c) {
                    self.pending.push(c);
                }
            }
        });
    }

    /// Scan document metadata and the slides replaced or added since the previous revision.
    pub fn note_doc(&mut self, ctx: &egui::Context, st: &DocState) {
        if self.doc == Some((st.uid, st.revision)) {
            return;
        }
        if self.doc.is_none_or(|(uid, _)| uid != st.uid) {
            self.slides.clear();
        }
        self.doc = Some((st.uid, st.revision));
        let mut text = st.title();
        let mut add = |s: &str| append_text(&mut text, s);
        doc_text(&st.doc, &mut add);
        let previous = std::mem::replace(&mut self.slides, HashMap::with_capacity(st.doc.slides.len()));
        #[cfg(test)]
        let slides_scanned = &mut self.slides_scanned;
        for slide in &st.doc.slides {
            let address = Arc::as_ptr(slide) as usize;
            self.slides.entry(address).or_insert_with(|| {
                if !previous.contains_key(&address) {
                    #[cfg(test)]
                    {
                        *slides_scanned += 1;
                    }
                    slide_text(slide, &mut add);
                }
                Arc::downgrade(slide)
            });
        }
        master_text(&st.doc, &mut add);
        self.note(ctx, &text);
    }

    /// Install completed faces on the UI thread and start the next queued batch.
    pub fn apply(&mut self, ctx: &egui::Context) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let new = self.poll_lookup();
        // Web builds have no worker threads or system fonts to scan.
        #[cfg(target_arch = "wasm32")]
        let new = if self.pending.is_empty() { Vec::new() } else { lookup_faces(&std::mem::take(&mut self.pending), &self.faces) };
        let changed = !new.is_empty();
        if changed {
            log::debug!("interface fallback fonts: {}", new.iter().map(|f| f.family.as_str()).collect::<Vec<_>>().join(", "));
            self.faces.extend(new);
            crate::theme::install_fonts_with(ctx, &self.faces);
            ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.start_lookup(ctx);
        changed
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_lookup(&mut self) -> Vec<Arc<FontFace>> {
        use std::sync::mpsc::TryRecvError;

        let Some(rx) = self.lookup.take() else { return Vec::new() };
        match rx.try_recv() {
            Ok(faces) => return faces,
            Err(TryRecvError::Empty) => self.lookup = Some(rx),
            Err(TryRecvError::Disconnected) => log::warn!("interface font lookup worker disconnected"),
        }
        Vec::new()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_lookup(&mut self, ctx: &egui::Context) {
        if self.lookup.is_some() || self.pending.is_empty() {
            return;
        }
        let text = self.pending.clone();
        let have = self.faces.clone();
        let wake_ctx = ctx.clone();
        let viewport = ctx.viewport_id();
        match crate::opening::start_job_with_wake(
            "interface-fonts",
            move || lookup_faces(&text, &have),
            move || wake_ctx.request_repaint_of(viewport),
        ) {
            Ok(rx) => {
                self.pending.clear();
                self.lookup = Some(rx);
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(err) => {
                self.pending.clear();
                log::warn!("cannot start interface font lookup worker: {err}");
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn lookup_pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.lookup.is_some() {
            return true;
        }
        !self.pending.is_empty()
    }
}

fn append_text(out: &mut String, text: &str) {
    if text.chars().any(wanted) {
        out.push('\n');
        out.push_str(text);
    }
}

fn doc_text(doc: &Presentation, add: &mut impl FnMut(&str)) {
    add(&doc.props.title);
    for sec in &doc.sections {
        add(&sec.name);
    }
}

fn master_text(doc: &Presentation, add: &mut impl FnMut(&str)) {
    for m in &doc.masters {
        add(&m.name);
        for l in &m.layouts {
            add(&l.name);
        }
    }
}

fn body_text(body: &TextBody, add: &mut impl FnMut(&str)) {
    for p in &body.paragraphs {
        for r in &p.runs {
            add(&r.text);
        }
    }
}

fn slide_text(slide: &Slide, add: &mut impl FnMut(&str)) {
    add(&slide.name);
    walk(&slide.shapes, &mut |sh, _| {
        add(&sh.name);
        add(&sh.title);
        add(&sh.descr);
        if let Some(t) = &sh.text {
            body_text(t, add);
        }
        if let ShapeKind::Table(table) = &sh.kind {
            for cell in table.rows.iter().flat_map(|row| &row.cells) {
                body_text(&cell.text, add);
            }
        }
    });
    body_text(&slide.notes, add);
    let mut stack: Vec<&Comment> = slide.comments.iter().collect();
    while let Some(c) = stack.pop() {
        add(&c.author);
        add(&c.text);
        stack.extend(c.replies.iter());
    }
}

/// The text of a presentation that the interface can show (not the slides' pictures of it).
pub fn ui_text(st: &DocState) -> String {
    let mut out = st.title();
    let mut add = |s: &str| append_text(&mut out, s);
    doc_text(&st.doc, &mut add);
    for slide in &st.doc.slides {
        slide_text(slide, &mut add);
    }
    master_text(&st.doc, &mut add);
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn face(family: &str) -> Arc<FontFace> {
        FontDb::global().face(family, "Regular")
    }

    /// The aggregate font budget accepts the exact cap and rejects overflow or over-budget
    /// additions.
    #[test]
    fn aggregate_font_budget_is_bounded_and_checked() {
        assert!(aggregate_accepts(0, MAX_FACE_BYTES), "the first face is accepted at the per-face limit");
        assert!(aggregate_accepts(2 * MAX_FACE_BYTES, MAX_FACE_BYTES), "three faces reach the aggregate limit");
        assert!(!aggregate_accepts(3 * MAX_FACE_BYTES, 1), "one byte over the aggregate limit is refused");
        assert!(!aggregate_accepts(usize::MAX, 1), "overflow is refused, not wrapped");
    }

    #[test]
    fn interface_face_policy_rejects_colour_and_oversize_faces() {
        assert!(accepts_face(MAX_FACE_BYTES, false), "the documented size boundary remains accepted");
        assert!(!accepts_face(MAX_FACE_BYTES + 1, false), "an oversized outline face is still rejected");
        assert!(!accepts_face(1, true), "even a small colour face is still rejected");
        assert!(!accepts_face(MAX_FACE_BYTES + 1, true));
    }

    /// One face for a whole string, looked up once per character, never for characters the
    /// interface already draws, and never twice.
    #[test]
    fn one_face_per_script_and_each_character_once() {
        let inter = face("Inter");
        let looked = std::cell::Cell::new(0);
        let lookup = |_: char| {
            looked.set(looked.get() + 1);
            Some(inter.clone())
        };
        let mut seen = HashSet::new();
        let got = faces_for_text("한국어 발표", &[], &mut seen, |_| false, lookup);
        assert_eq!(got.len(), 1, "one face, not one per character");
        // Inter doesn't cover Hangul, so every character was looked up once.
        assert_eq!(looked.get(), 5);
        assert!(faces_for_text("한국어 발표", &got, &mut seen, |_| false, lookup).is_empty(), "already seen");
        assert_eq!(looked.get(), 5);
        let mut seen = HashSet::new();
        assert!(faces_for_text("한국어", &[], &mut seen, |_| true, lookup).is_empty(), "the interface draws it");
        assert!(faces_for_text("abc  \n\t\u{E001}", &[], &mut HashSet::new(), |_| false, lookup).is_empty(), "ASCII, spaces, private use");
        assert!(faces_for_text("한", std::slice::from_ref(&inter), &mut HashSet::new(), |_| false, lookup).is_empty(), "already borrowed");
    }

    #[test]
    fn interface_text_of_a_presentation() {
        let mut s = lantern_deck_engine::Session::with_new();
        let title = s.doc().unwrap().current_slide().unwrap().shapes[0].id.0;
        s.execute("text.set", &serde_json::json!({"id": title, "text": "한국어 제목"})).unwrap();
        s.execute("slide.notes", &serde_json::json!({"text": "発表者ノート"})).unwrap();
        let t = ui_text(s.doc().unwrap());
        assert!(t.contains("한국어 제목") && t.contains("発表者ノート"), "{t}");
        assert!(t.starts_with(&s.doc().unwrap().title()));
    }

    #[test]
    fn note_doc_touches_only_changed_slides() {
        let mut session = lantern_deck_engine::Session::with_new();
        for _ in 0..2 {
            session.execute("slide.new", &serde_json::json!({})).unwrap();
        }
        let mut fonts = UiFonts::default();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let ctx = ui.ctx();
            let st = session.doc().unwrap();
            fonts.note_doc(ctx, st);
            assert_eq!(fonts.slides_scanned, 3);
            fonts.note_doc(ctx, st);
            assert_eq!(fonts.slides_scanned, 3);

            session.execute("slide.notes", &serde_json::json!({"text": "\u{D55C}"})).unwrap();
            fonts.note_doc(ctx, session.doc().unwrap());
            assert_eq!(fonts.slides_scanned, 4);
            assert!(fonts.seen.contains(&'\u{D55C}'));

            session.execute("slide.move", &serde_json::json!({"from": 0, "to": 2})).unwrap();
            fonts.note_doc(ctx, session.doc().unwrap());
            assert_eq!(fonts.slides_scanned, 4);

            session.execute("slide.delete", &serde_json::json!({"index": 1})).unwrap();
            fonts.note_doc(ctx, session.doc().unwrap());
            assert_eq!(fonts.slides_scanned, 4);

            session.execute("slide.new", &serde_json::json!({})).unwrap();
            fonts.note_doc(ctx, session.doc().unwrap());
            assert_eq!(fonts.slides_scanned, 5);
        });
        output.textures_delta.clear();
    }
}

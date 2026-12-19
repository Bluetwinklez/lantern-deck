//! Diagnostics and history text for engine commands. Headless callers default to English.

use std::cell::Cell;
use std::fmt::{Display, Write};

#[derive(Clone, Copy, Default)]
pub enum Language {
    #[default]
    English,
    Ukrainian,
}

thread_local! {
    static ACTIVE: Cell<Language> = const { Cell::new(Language::English) };
}

/// Select a language for this thread until the scope ends.
pub struct LanguageScope(Language);

impl LanguageScope {
    pub fn enter(language: Language) -> Self {
        Self(ACTIVE.replace(language))
    }
}

impl Drop for LanguageScope {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

/// Carry the current language to a worker that produces display text.
pub fn inherit_language<T>(work: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let language = ACTIVE.get();
    move || {
        let _scope = LanguageScope::enter(language);
        work()
    }
}

macro_rules! catalog {
    ($($key:ident => $english:literal $(, $ukrainian:literal)?;)*) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Message { $($key,)* }

        impl Message {
            pub(crate) const fn english(self) -> &'static str {
                match self { $(Self::$key => $english,)* }
            }

            fn ukrainian(self) -> &'static str {
                match self { $(Self::$key => catalog!(@uk $english $(, $ukrainian)?),)* }
            }
        }
    };
    (@uk $english:literal, $ukrainian:literal) => { $ukrainian };
    (@uk $english:literal) => { $english };
}

include!("locales/messages.rs");

#[path = "locales/undo.rs"]
pub(crate) mod undo_labels;

pub(crate) fn tr(message: Message) -> &'static str {
    match ACTIVE.get() {
        Language::English => message.english(),
        Language::Ukrainian => message.ukrainian(),
    }
}

/// Replace numbered fields without interpreting braces in any inserted value.
pub(crate) fn tr_format(message: Message, values: &[&dyn Display]) -> String {
    let mut parts = tr(message).split('{');
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if let Some((index, tail)) = part.split_once('}')
            && let Ok(index) = index.parse::<usize>()
            && let Some(value) = values.get(index)
        {
            // Writing to a String is infallible.
            let _ = write!(text, "{value}");
            text.push_str(tail);
        } else {
            text.push('{');
            text.push_str(part);
        }
    }
    text
}

pub(crate) fn disabled_reason(reason: &str) -> &str {
    const REASONS: &[Message] = &[
        Message::NoPresentationOpen, Message::NoSlides, Message::NothingSelected, Message::SelectTwo,
        Message::NoTextPoint, Message::SelectTextOrShape, Message::NothingToUndo, Message::NothingToRedo,
        Message::ShapeInGroup, Message::NotComparing, Message::OpenHandoutMaster, Message::OpenNotesMaster,
    ];
    REASONS.iter().find(|message| message.english() == reason).map_or(reason, |message| tr(*message))
}

pub(crate) fn history_label(label: &str) -> &str {
    const LABELS: &[Message] = &[
        Message::TypeText, Message::DeleteText, Message::Erase, Message::EditPoints, Message::Size,
        Message::Rotate, Message::AdjustShape, Message::AdjustDecorativeText, Message::Ink,
        Message::ColumnWidth, Message::RowHeight, Message::Duplicate, Message::Move, Message::Rotation,
    ];
    LABELS.iter().find(|message| message.english() == label)
        .map_or_else(|| undo_labels::localized(label, ACTIVE.get()), |message| tr(*message))
}

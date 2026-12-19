//! Labels for controls that use the application message catalog.

#[path = "locales/en.rs"]
mod en;
#[path = "locales/uk.rs"]
mod uk;

use std::cell::Cell;
use std::fmt::{Display, Write};

use serde::{Deserialize, Serialize};

pub(crate) use en::{Message, get as english, odp_save_losses};

/// The interface language saved with the other UI settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LanguagePreference {
    #[serde(rename = "en")]
    English,
    #[serde(rename = "uk")]
    Ukrainian,
    #[default]
    #[serde(rename = "system", other)]
    System,
}

impl LanguagePreference {
    pub(crate) fn label(self) -> &'static str {
        tr(match self {
            Self::English => Message::LanguageEnglish,
            Self::Ukrainian => Message::LanguageUkrainian,
            Self::System => Message::LanguageSystem,
        })
    }

    pub(crate) fn resolve(self, system: Language) -> Language {
        match self {
            Self::English => Language::English,
            Self::Ukrainian => Language::Ukrainian,
            Self::System => system,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Language {
    #[default]
    English,
    Ukrainian,
}

impl Language {
    pub(crate) fn detect(tags: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        tags.into_iter()
            .find_map(|tag| {
                let base = tag.as_ref().trim().split(['-', '_', '.', '@']).next()?;
                if base.eq_ignore_ascii_case("en") {
                    Some(Self::English)
                } else if base.eq_ignore_ascii_case("uk") {
                    Some(Self::Ukrainian)
                } else {
                    None
                }
            })
            .unwrap_or_default()
    }

    pub(crate) fn translate(self, message: Message) -> &'static str {
        match self {
            Self::English => english(message),
            Self::Ukrainian => uk::get(message).unwrap_or_else(|| english(message)),
        }
    }
}

thread_local! {
    static ACTIVE: Cell<Language> = const { Cell::new(Language::English) };
}

/// Bind catalog lookups to the current UI pass. Restore the caller's language even on early
/// returns, so another app or a test on the same thread starts with its own language.
pub(crate) struct LanguageScope {
    previous: Language,
    _engine: lantern_deck_engine::i18n::LanguageScope,
}

impl LanguageScope {
    pub(crate) fn enter(language: Language) -> Self {
        use lantern_deck_engine::i18n::{Language as EngineLanguage, LanguageScope as EngineScope};

        let engine_language = match language {
            Language::English => EngineLanguage::English,
            Language::Ukrainian => EngineLanguage::Ukrainian,
        };
        Self { previous: ACTIVE.replace(language), _engine: EngineScope::enter(engine_language) }
    }
}

impl Drop for LanguageScope {
    fn drop(&mut self) {
        ACTIVE.set(self.previous);
    }
}

pub(crate) fn tr(message: Message) -> &'static str {
    ACTIVE.get().translate(message)
}

/// Substitute numbered fields in catalog templates. Each translation can order them independently.
/// Inserted values are written directly, so braces in filenames and other user text stay literal.
pub(crate) fn tr_format(message: Message, values: &[&dyn Display]) -> String {
    let mut parts = tr(message).split('{');
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        if let Some((index, tail)) = part.split_once('}')
            && let Ok(index) = index.parse::<usize>()
            && let Some(value) = values.get(index)
        {
            write!(text, "{value}").expect("writing to a String cannot fail");
            text.push_str(tail);
        } else {
            text.push('{');
            text.push_str(part);
        }
    }
    text
}

/// Localized names for host-provided file pickers. The host retains the extension lists.
#[derive(Clone, Copy)]
pub enum FileDialogFilter {
    Pictures,
    Audio,
    Video,
    ThemesAndPresentations,
    ThemeFiles,
    Presentations,
    LanternDeck,
    OpenXml,
    Binary,
    Outline,
    OpenDocument,
}

impl FileDialogFilter {
    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Pictures => Message::Pictures,
            Self::Audio => Message::Audio,
            Self::Video => Message::Video,
            Self::ThemesAndPresentations => Message::FilterThemesAndPresentations,
            Self::ThemeFiles => Message::FilterThemeFiles,
            Self::Presentations => Message::Presentations,
            Self::LanternDeck => Message::FilterLanternDeck,
            Self::OpenXml => Message::FilterOpenXml,
            Self::Binary => Message::FilterBinary,
            Self::Outline => Message::Outline,
            Self::OpenDocument => Message::ExportOdp,
        })
    }
}

pub(crate) fn command_label(id: &str, english: &'static str) -> &'static str {
    match id {
        "edit.undo" => tr(Message::Undo),
        "edit.redo" => tr(Message::Redo),
        "show.monitor" => tr(Message::ShowMonitor),
        "show.swapDisplays" => tr(Message::SwapDisplays),
        _ => english,
    }
}

#[cfg(test)]
mod tests {
    use super::{FileDialogFilter, Language, LanguagePreference, LanguageScope, Message, tr, tr_format};
    use crate::{Services, SlideApp};
    use lantern_deck_engine::Session;
    use serde_json::json;

    #[test]
    fn switching_language_changes_tr_and_missing_key_falls_back_to_english() {
        let mut app = SlideApp::new(Session::new(), Services::default());
        {
            let _language = LanguageScope::enter(app.language());
            assert_eq!(tr(Message::ShowMonitor), "Slide Show Monitor");
        }
        app.ui.interface_language = LanguagePreference::Ukrainian;
        {
            let _language = LanguageScope::enter(app.language());
            assert_eq!(tr(Message::ShowMonitor), "Монітор показу слайдів");
            assert_eq!(tr(Message::Video720p), "720p");
        }
        assert_eq!(tr(Message::ShowMonitor), "Slide Show Monitor");
    }

    #[test]
    fn system_language_uses_the_first_supported_locale_unless_overridden() {
        let system = Language::detect(["de-DE", "UK_ua.UTF-8", "en-GB"]);
        assert_eq!(LanguagePreference::System.resolve(system), Language::Ukrainian);
        assert_eq!(LanguagePreference::English.resolve(system), Language::English);
        assert_eq!(Language::detect(["en-GB", "uk-UA"]), Language::English);
        assert_eq!(Language::detect(["fr-FR", "C.UTF-8"]), Language::English);
    }

    #[test]
    fn native_file_filters_follow_the_active_language() {
        assert_eq!(FileDialogFilter::Presentations.label(), "Presentations");
        assert_eq!(FileDialogFilter::OpenXml.label(), "Open XML presentations");
        {
            let _language = LanguageScope::enter(Language::Ukrainian);
            assert_eq!(FileDialogFilter::Presentations.label(), "Презентації");
            assert_eq!(FileDialogFilter::OpenXml.label(), "Презентації Open XML");
            assert_eq!(FileDialogFilter::LanternDeck.label(), "Lantern Deck");
        }
        assert_eq!(FileDialogFilter::OpenXml.label(), "Open XML presentations");
    }

    #[test]
    fn engine_errors_and_undo_results_follow_the_app_language() {
        let mut app = SlideApp::new(Session::with_new(), Services::default());
        app.run("slide.new", json!({})).unwrap();
        app.ui.interface_language = LanguagePreference::Ukrainian;

        let error = app.run("slide.go", json!({"index": 999})).unwrap_err();
        assert_eq!(error, "неприпустимі параметри команди `slide.go`: немає слайда 999");
        assert_eq!(app.run("edit.undo", json!({})).unwrap()["label"], "Новий слайд");

        app.ui.interface_language = LanguagePreference::English;
        assert_eq!(app.run("edit.redo", json!({})).unwrap()["label"], "New Slide");
    }

    #[test]
    fn dialog_and_backstage_copy_uses_the_active_language() {
        let path = "Deck {1}.ldeck";
        {
            let _language = LanguageScope::enter(Language::Ukrainian);
            assert_eq!(tr(Message::RemoveFromRecent), "Вилучити з нещодавніх");
            assert_eq!(tr(Message::ExportOpenXml), "Презентація Open XML (.pptx)");
            assert_eq!(tr_format(Message::CloseSavePrompt, &[&path]), "Зберегти зміни в «Deck {1}.ldeck»?");
        }
        assert_eq!(tr(Message::RemoveFromRecent), "Remove from Recent");
        assert_eq!(tr(Message::ExportOpenXml), "Open XML Presentation (.pptx)");
        assert_eq!(tr_format(Message::CloseSavePrompt, &[&path]), "Do you want to save the changes you made to “Deck {1}.ldeck”?");
    }
}

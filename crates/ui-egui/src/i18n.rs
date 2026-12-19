//! Labels for controls that use the application message catalog.

#[path = "locales/en.rs"]
mod en;

pub(crate) use en::{Message, odp_save_losses};

pub(crate) const fn tr(message: Message) -> &'static str {
    en::get(message)
}

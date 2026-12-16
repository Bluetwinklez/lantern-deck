//! English diagnostics for the movie export command.

pub(super) enum Message {
    VideoTooLarge,
    EncodingFailed,
    MissingAudio,
    TooMuchAudio,
}

pub(super) const fn tr(message: Message) -> &'static str {
    match message {
        Message::VideoTooLarge => "The video is too large. Choose a smaller size, shorter timings, or fewer slides.",
        Message::EncodingFailed => "Video encoding could not finish.",
        Message::MissingAudio => "An audio clip on the selected slides is missing its media.",
        Message::TooMuchAudio => "One slide has too much audio to mix for video export.",
    }
}

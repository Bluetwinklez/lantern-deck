#[derive(Clone, Copy)]
pub(crate) enum Message {
    ShowMonitor,
    Automatic,
    Primary,
    UnnamedDisplay,
    SwapDisplays,
    InvalidDisplay,
    SwapUnavailable,
}

pub(crate) const fn get(message: Message) -> &'static str {
    match message {
        Message::ShowMonitor => "Slide Show Monitor",
        Message::Automatic => "Automatic",
        Message::Primary => "Primary",
        Message::UnnamedDisplay => "Display",
        Message::SwapDisplays => "Swap Displays",
        Message::InvalidDisplay => "Choose an available display, Primary, or Automatic.",
        Message::SwapUnavailable => "Two displays are needed to swap the slide show and Presenter View.",
    }
}

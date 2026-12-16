#[derive(Clone, Debug)]
pub struct Display {
    /// Index in the host's monitor enumeration, used by egui's monitor command.
    pub index: usize,
    pub name: Option<String>,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MonitorChoice {
    #[default]
    Automatic,
    Primary,
    Display(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placement {
    pub(super) audience: usize,
    pub(super) presenter: Option<usize>,
}

impl Placement {
    pub(super) fn swap(&mut self) -> bool {
        let Some(presenter) = self.presenter.as_mut() else { return false };
        std::mem::swap(&mut self.audience, presenter);
        true
    }
}

pub(super) fn place(displays: &[Display], choice: MonitorChoice, presenter: bool) -> Option<Placement> {
    let primary = displays.iter().find(|display| display.primary).or_else(|| displays.first())?.index;
    let secondary = displays.iter().find(|display| display.index != primary).map(|display| display.index);
    let automatic = if presenter { secondary.unwrap_or(primary) } else { primary };
    let audience = match choice {
        MonitorChoice::Automatic => automatic,
        MonitorChoice::Primary => primary,
        MonitorChoice::Display(index) if displays.iter().any(|display| display.index == index) => index,
        MonitorChoice::Display(_) => automatic,
    };
    let presenter = if !presenter {
        None
    } else if audience == primary {
        secondary
    } else {
        Some(primary)
    };
    Some(Placement { audience, presenter })
}

#[cfg(test)]
mod tests {
    use super::{Display, MonitorChoice, Placement, place};

    #[test]
    fn selects_and_swaps_real_monitor_indices() {
        let displays = [
            Display { index: 2, name: None, primary: false },
            Display { index: 4, name: None, primary: true },
            Display { index: 5, name: None, primary: false },
        ];
        let mut placement = place(&displays, MonitorChoice::Automatic, true);
        assert_eq!(placement, Some(Placement { audience: 2, presenter: Some(4) }));
        assert!(placement.as_mut().is_some_and(Placement::swap));
        assert_eq!(placement, place(&displays, MonitorChoice::Primary, true));
        assert_eq!(place(&displays, MonitorChoice::Display(5), true), Some(Placement { audience: 5, presenter: Some(4) }));
        assert_eq!(place(&displays, MonitorChoice::Display(99), true), place(&displays, MonitorChoice::Automatic, true));
        let mut single = place(&displays[..1], MonitorChoice::Automatic, true);
        assert!(!single.as_mut().is_some_and(Placement::swap));
        assert_eq!(single, Some(Placement { audience: 2, presenter: None }));
        assert_eq!(place(&[], MonitorChoice::Primary, true), None);
    }
}

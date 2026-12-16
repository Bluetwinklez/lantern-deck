// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
//! JJ3: `show.presenter` answers the setting and where presenter view appears.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;

use crate::{Services, SlideApp};
use lantern_deck_engine::Session;

#[test]
fn show_presenter_answers_on_and_window() {
    let mut app = SlideApp::new(Session::with_new(), Services::default());
    let v = app.run("show.presenter", json!({"on": true})).unwrap();
    assert_eq!(v, json!({"on": true, "window": true}));
    let v = app.run("show.presenter", json!({})).unwrap();
    assert_eq!(v["on"], false, "no `on` toggles: {v}");
    let doc = crate::UI_COMMANDS.iter().find(|c| c.0 == "show.presenter").unwrap().3;
    assert!(doc.contains("separate window"), "{doc}");
}

#[test]
fn presenter_view_needs_a_second_display() {
    // One display: the presenter window covered the show (or the show covered it) and the
    // hidden window stalled every frame.
    let presenter = |displays: Option<usize>, setting: bool| {
        let services = Services { displays: Some(Box::new(move || displays)), ..Default::default() };
        let mut app = SlideApp::new(Session::with_new(), services);
        app.ui.presenter_view = setting;
        app.start_show(0, false);
        app.show.as_ref().map(|s| s.presenter)
    };
    assert_eq!(presenter(Some(1), true), Some(false));
    assert_eq!(presenter(Some(2), true), Some(true));
    assert_eq!(presenter(None, true), Some(true), "a host that can't count displays keeps Presenter View");
    assert_eq!(presenter(Some(2), false), Some(false), "the setting still turns it off");
}

#[test]
fn monitor_command_checks_the_desktop_inventory() {
    let services = Services {
        show_displays: Some(Box::new(|| {
            vec![
                crate::show::Display { index: 0, name: None, primary: true },
                crate::show::Display { index: 2, name: None, primary: false },
            ]
        })),
        ..Default::default()
    };
    let mut app = SlideApp::new(Session::with_new(), services);
    assert!(app.run("show.monitor", json!({"target": 2})).is_ok());
    assert!(app.run("show.monitor", json!({"target": 1})).is_err());
    assert_eq!(app.show_monitor, crate::show::MonitorChoice::Display(2));
    app.start_show(0, false);
    assert!(app.run("show.swapDisplays", json!({})).is_ok());
    assert_eq!(app.show.as_ref().map(|show| show.state.slide), Some(0));
}

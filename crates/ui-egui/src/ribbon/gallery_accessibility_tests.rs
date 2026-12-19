use std::collections::BTreeMap;

use egui::accesskit::Role;
use egui_kittest::{Harness, kittest::{NodeT, Queryable}};
use lantern_deck_engine::Session;
use lantern_deck_model::{
    anim::{ANIMATIONS, AnimClass},
    theme::{builtin_color_schemes, builtin_themes, theme_variants},
};
use serde_json::json;

use super::{animations, design, galleries, home};
use crate::{Services, SlideApp};

fn harness(session: Session, draw: fn(&mut SlideApp, &mut egui::Ui)) -> Harness<'static, SlideApp> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            crate::framework::install_headless(ctx);
            crate::theme::install_fonts(ctx);
        })
        .with_size(egui::vec2(2000.0, 1200.0))
        .build_ui_state(move |ui, app| draw(app, ui), SlideApp::new(session, Services::default()));
    h.run_steps(3);
    h
}

fn button_names(h: &Harness<'_, SlideApp>) -> BTreeMap<String, usize> {
    name_counts(h.get_all_by_role(Role::Button).map(|node| node.accesskit_node().label().unwrap_or_default().to_owned()))
}

fn name_counts(names: impl IntoIterator<Item = String>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for name in names {
        *counts.entry(name).or_default() += 1;
    }
    counts
}

fn assert_added_buttons(h: &Harness<'_, SlideApp>, before: BTreeMap<String, usize>, expected: impl IntoIterator<Item = String>) {
    let after = button_names(h);
    for (name, count) in name_counts(expected) {
        assert!(!name.trim().is_empty(), "expected a nonempty tile name");
        assert_eq!(after.get(&name).copied().unwrap_or(0), before.get(&name).copied().unwrap_or(0) + count, "{name}");
    }
}

#[test]
fn every_clickable_home_gallery_tile_has_a_name() {
    use lantern_deck_engine::tools::FREEFORM_TOOLS;
    use lantern_deck_geom::preset::CATALOG;

    let session = Session::with_new();
    let labels = session.active().unwrap().doc.masters[0].layouts.iter().enumerate().map(|(i, layout)| {
        let name = layout.name.trim();
        if name.is_empty() { format!("Layout {}", i + 1) } else { name.to_owned() }
    }).collect::<Vec<_>>();
    let layouts = harness(session, |app, ui| home::layout_menu(app, ui, "slide.layout"));
    assert_eq!(button_names(&layouts), name_counts(labels));

    let shapes = harness(Session::with_new(), |_, ui| {
        let _ = galleries::shapes_gallery(ui);
    });
    let labels = CATALOG.iter().map(|preset| preset.label.to_owned()).chain(FREEFORM_TOOLS.iter().map(|(_, label)| (*label).to_owned()));
    assert_eq!(button_names(&shapes), name_counts(labels));

    let styles = harness(Session::with_new(), galleries::quick_styles);
    assert_eq!(button_names(&styles), name_counts((1..=42).map(|i| format!("Style {i}"))));
}

#[test]
fn every_clickable_animation_gallery_tile_has_a_name() {
    let mut session = Session::with_new();
    let id = session.execute("shape.insert", &json!({"preset": "rect", "rect": [80, 80, 200, 120]})).unwrap()["id"].as_u64().unwrap();
    session.execute("edit.select", &json!({"ids": [id]})).unwrap();

    let mut h = harness(session, animations::animations);
    let inline = ["Appear", "Fade", "Fly In", "Float In", "Split", "Wipe", "Zoom", "Pulse", "Spin", "Grow/Shrink", "Fade", "Fly Out", "Lines"];
    assert_added_buttons(&h, BTreeMap::new(), inline.map(str::to_owned));
    let before = button_names(&h);
    h.get_by_role_and_label(Role::Button, "More Animations").click();
    h.run_steps(3);
    assert_added_buttons(&h, before, ANIMATIONS.iter().filter(|a| a.2 != AnimClass::Media).map(|a| a.1.to_owned()));
}

#[test]
fn every_clickable_design_gallery_tile_has_a_name() {
    let session = Session::with_new();
    let theme = &session.active().unwrap().doc.masters[0].theme;
    let inline = builtin_themes().into_iter().map(|theme| theme.name).chain(theme_variants(theme).into_iter().map(|variant| variant.name));
    let mut h = harness(session, design::design);
    assert_added_buttons(&h, BTreeMap::new(), inline);

    let before = button_names(&h);
    h.get_by_role_and_label(Role::Button, "Colors").click();
    h.run_steps(3);
    assert_added_buttons(&h, before, builtin_color_schemes().into_iter().map(|scheme| scheme.name));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);

    let before = button_names(&h);
    h.get_by_role_and_label(Role::Button, "Background Styles").click();
    h.run_steps(3);
    assert_added_buttons(&h, before, (1..=12).map(|i| format!("Style {i}")));
}

use egui::Ui;
use serde_json::json;

use super::{Dialog, buttons};
use crate::i18n::{Message, tr};
use crate::{SlideApp, theme};

fn templates() -> [(&'static str, &'static str); 8] {
    [
        ("a/b", r"\frac{a}{b}"),
        ("√x", r"\sqrt{x}"),
        ("x²", r"x^{2}"),
        ("xᵢ", r"x_{i}"),
        ("∑", r"\sum_{i=1}^{n} x_i"),
        ("∫", r"\int_{a}^{b} f(x)\,dx"),
        (tr(Message::Matrix), r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"),
        ("±", r"\pm "),
    ]
}

pub(super) fn equation_dialog(app: &mut SlideApp, ui: &mut Ui, d: &mut Dialog) -> bool {
    ui.label(tr(Message::EquationPrompt));
    let mut v = d.get("eq", "");
    ui.add(egui::TextEdit::singleline(&mut v).hint_text(tr(Message::EquationHint)).desired_width(380.0).font(theme::font(15.0)));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(tr(Message::EquationTemplates));
        for (label, snippet) in templates() {
            if ui.small_button(label).clicked() {
                if !v.is_empty() && !v.ends_with(' ') {
                    v.push(' ');
                }
                v.push_str(snippet);
            }
        }
    });
    d.fields.insert("eq".into(), v.clone());
    let compiled = if v.trim().is_empty() { None } else { Some(lantern_deck_text::math::compile_latex(&v)) };
    ui.add_space(4.0);
    match &compiled {
        Some(Ok((_, linear))) => {
            ui.horizontal(|ui| {
                ui.label(tr(Message::EquationPreview));
                ui.label(egui::RichText::new(linear).size(15.0));
            });
        }
        Some(Err(err)) => {
            ui.colored_label(ui.visuals().error_fg_color, &err.message);
        }
        None => {}
    }
    let (ok, cancel) = buttons(ui, tr(Message::EquationInsert));
    if ok && matches!(compiled, Some(Ok(_))) {
        let _ = app.run("insert.equation", json!({"latex": v}));
    }
    (ok && matches!(compiled, Some(Ok(_)))) || cancel
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;
    use lantern_deck_engine::{Mods, Session};
    use lantern_deck_model::text::RunKind;

    use crate::{Services, SlideApp};

    #[test]
    fn alt_equals_opens_equation_dialog_and_inserts_math() {
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1200.0, 800.0))
            .build_ui_state(
                |ui, app: &mut SlideApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                SlideApp::new(Session::with_new(), Services::default()),
            );
        harness.run_steps(2);
        let consumed = crate::menus::ui_shortcut(harness.state_mut(), egui::Key::Equals, Mods { alt: true, ..Mods::default() });
        assert!(consumed);
        assert_eq!(harness.state().dialog.as_ref().map(|d| d.id.as_str()), Some("equation"));
        if let Some(d) = harness.state_mut().dialog.as_mut() {
            d.fields.insert("eq".into(), r"\frac{a}{b}".into());
        }
        harness.run_steps(3);
        // Through accessibility, like the other dialog tests: the wide, auto-sized window makes a pointer click
        // at the button's centre depend on layout settling.
        harness.get_by_label("Insert Equation").click_accesskit();
        harness.run_steps(3);
        assert!(harness.state().dialog.is_none());
        let has_math = harness.state().session.active().is_some_and(|st| {
            st.doc.slides[0].shapes.iter().any(|sh| {
                sh.text.as_ref().is_some_and(|tb| {
                    tb.paragraphs.iter().any(|p| p.runs.iter().any(|r| matches!(&r.kind, RunKind::Math { omml } if omml.contains("<m:f>"))))
                })
            })
        });
        assert!(has_math);
    }
}

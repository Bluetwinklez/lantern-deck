// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use super::arrange::arrange_menu;
use super::galleries::{cref_param, effects_menu, outline_menu, quick_styles, shapes_gallery, smartart_gallery};
use super::{
    Color32, CornerRadius, Icon, Rect, Sense, SlideApp, Stroke, Tokens, Ui, Value, big, big_button, big_button_ex, color_split, dropdown, enabled,
    fmt_state, group, icon_toggle, json, pos2, rows, run, scheme, small, small_button, small_button_ex, small_button_named, toggle, vec2, widgets,
};
use crate::i18n::{Message, tr, tr_format};

// ---------- Home ----------

fn clipboard_group(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        let (main, arrow) = big_button_ex(ui, Icon::Paste, tr(Message::Paste), enabled(app, "edit.paste"), true, false);
        if main.on_hover_text(tr(Message::PasteV)).clicked() {
            run(app, "edit.paste", json!({}));
        }
        if let Some(a) = arrow {
            egui::Popup::menu(&a).show(|ui| {
                if ui.button(tr(Message::Paste)).clicked() {
                    run(app, "edit.paste", json!({}));
                }
                if ui.button(tr(Message::PasteAndMatchFormatting)).clicked() {
                    run(app, "edit.pasteText", json!({}));
                }
                if ui.button(tr(Message::PasteSpecialMenu)).clicked() {
                    run(app, "app.pasteSpecial", json!({}));
                }
                if ui.button(tr(Message::PasteFormatting)).clicked() {
                    run(app, "format.painterApply", json!({}));
                }
            });
        }
        rows(ui, |ui| {
            small(app, ui, Icon::Cut, tr(Message::Cut), "edit.cut", json!({}));
            small(app, ui, Icon::Copy, tr(Message::Copy), "edit.copy", json!({}));
            let on = app.session.painter.is_some();
            let en = enabled(app, "format.painter");
            let r = small_button(ui, Icon::FormatPainter, tr(Message::Format), en, on).on_hover_text(tr(Message::FormatPainterDoubleClickToKeepItOn));
            if r.double_clicked() {
                run(app, "format.painter", json!({"sticky": true}));
            } else if r.clicked() {
                if on {
                    app.session.painter = None;
                } else {
                    run(app, "format.painter", json!({}));
                }
            }
        });
    });
}

pub(super) fn layout_menu(app: &mut SlideApp, ui: &mut Ui, cmd: &str) {
    let Some(st) = app.session.active() else { return };
    let doc = st.doc.clone();
    let revision = (st.uid, st.revision);
    let Some(master) = doc.masters.first() else { return };
    egui::Grid::new(("layouts", cmd)).spacing(vec2(6.0, 6.0)).show(ui, |ui| {
        for (k, layout) in master.layouts.iter().enumerate() {
            let resp = ui.vertical(|ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(96.0, 54.0), Sense::click());
                resp.widget_info(|| {
                    let name = layout.name.trim();
                    let label = if name.is_empty() { tr_format(Message::LayoutNumber, &[&(k + 1)]) } else { name.to_owned() };
                    egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), label)
                });
                if ui.clip_rect().intersects(rect) {
                    let li = master.layouts[..k].iter().position(|l| l.id == layout.id).unwrap_or(k);
                    let tex = app.textures.layout_thumb(ui.ctx(), &doc, revision, 0, Some(li), (192, 108));
                    let at = crate::textures::device_pixel_rect(rect, ui.ctx().pixels_per_point());
                    ui.painter().image(tex.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                let t = Tokens::get(ui.ctx());
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(if resp.hovered() { 2.0 } else { 1.0 }, if resp.hovered() { t.accent } else { t.border }),
                    egui::StrokeKind::Outside,
                );
                ui.add_sized(vec2(96.0, 14.0), egui::Label::new(egui::RichText::new(layout.name.as_str()).size(10.5)).truncate());
                resp
            });
            if resp.inner.clicked() {
                run(app, cmd, json!({"layout": layout.id.0}));
                ui.close();
            }
            if k % 4 == 3 {
                ui.end_row();
            }
        }
    });
}

/// Render the Home Slides group: New Slide, Layout, Reset, and Section controls.
fn slides_group(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        let (main, arrow) = big_button_ex(ui, Icon::NewSlide, tr(Message::NewSlideMultiline), enabled(app, "slide.new"), true, false);
        if main.on_hover_text(tr(Message::NewSlideN)).clicked() {
            run(app, "slide.new", json!({}));
        }
        if let Some(a) = arrow {
            egui::Popup::menu(&a).width(420.0).show(|ui| new_slide_menu(app, ui));
        }
        rows(ui, |ui| {
            let (main, arrow) = small_button_ex(ui, Icon::Layout, tr(Message::Layout), enabled(app, "slide.layout"), false, true);
            if let Some(arrow) = arrow {
                widgets::split_menu(&main, &arrow, |ui| layout_menu(app, ui, "slide.layout"));
            }
            small(app, ui, Icon::ResetSlide, tr(Message::Reset), "slide.reset", json!({}));
            let (main, arrow) = small_button_ex(ui, Icon::Section, tr(Message::Section), enabled(app, "section.add"), false, true);
            if let Some(arrow) = arrow {
                widgets::split_menu(&main, &arrow, |ui| section_menu(app, ui));
            }
        });
    });
}

/// The New Slide button's menu: layouts, duplication, outline import and slide reuse.
fn new_slide_menu(app: &mut SlideApp, ui: &mut Ui) {
    layout_menu(app, ui, "slide.new");
    ui.separator();
    if ui.button(tr(Message::DuplicateSelectedSlides)).clicked() {
        run(app, "slide.duplicate", json!({}));
    }
    if ui.button(tr(Message::SlidesFromOutlineMenu)).clicked() {
        app.dialog = Some(crate::dialogs::Dialog::new("outline"));
    }
    let desktop = app.services.pick_open.is_some();
    for (label, keep) in [(tr(Message::ReuseSlidesMenu), false), (tr(Message::ReuseSlidesKeepSourceFormatting), true)] {
        let r = ui.add_enabled(desktop, egui::Button::new(label));
        if r.clicked() {
            run(app, "app.reuseSlidesDialog", json!({"keepFormatting": keep}));
        }
        r.on_disabled_hover_text(tr(Message::ChoosingAPresentationToReuseNeedsTheDesktopApp));
    }
}

/// The Section split button's menu.
fn section_menu(app: &mut SlideApp, ui: &mut Ui) {
    if ui.button(tr(Message::AddSection)).clicked() {
        run(app, "section.add", json!({}));
    }
    if ui.button(tr(Message::RemoveAllSections)).clicked() {
        run(app, "section.removeAll", json!({}));
    }
}

pub fn font_families(app: &SlideApp) -> Vec<String> {
    let mut v = vec![];
    if let Some(m) = app.session.active().and_then(|d| d.doc.masters.first()) {
        v.push(m.theme.fonts.major.latin.clone());
        v.push(m.theme.fonts.minor.latin.clone());
    }
    v.extend(lantern_deck_fonts::FontDb::global().families());
    v.dedup();
    v
}

fn font_group(app: &mut SlideApp, ui: &mut Ui, st: &Value) {
    let en = enabled(app, "format.bold");
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let font = st.get("font").and_then(Value::as_str).unwrap_or("").to_string();
                let size = st.get("size").and_then(Value::as_f64);
                dropdown(ui, tr(Message::Font), &font, 150.0, en, |ui| {
                    let fams = font_families(app);
                    for (k, f) in fams.iter().enumerate() {
                        let label = if k == 0 && fams.len() >= 2 {
                            tr_format(Message::HeadingFontPreview, &[&f])
                        } else if k == 1 {
                            tr_format(Message::BodyFontPreview, &[&f])
                        } else {
                            f.clone()
                        };
                        if ui.button(egui::RichText::new(label)).clicked() {
                            run(app, "format.font", json!({"family": f}));
                            ui.close();
                        }
                        if k == 1 {
                            ui.separator();
                        }
                    }
                    ui.separator();
                    // Fonts installed while Lantern Deck runs (e.g. into ~/.local/share/fonts).
                    if ui.button(tr(Message::RescanInstalledFonts)).clicked() {
                        run(app, "font.rescan", json!({}));
                        ui.close();
                    }
                });
                let size_text = size.map(|s| widgets::fmt_num(s, "")).unwrap_or_default();
                dropdown(ui, tr(Message::FontSize), &size_text, 52.0, en, |ui| {
                    for s in lantern_deck_engine::cmd::format::SIZES.iter() {
                        if ui.button(widgets::fmt_num(*s, "")).clicked() {
                            run(app, "format.size", json!({"size": s}));
                            ui.close();
                        }
                    }
                });
                toggle(app, ui, Icon::FontGrow, tr(Message::IncreaseFontSize), "format.grow", false);
                toggle(app, ui, Icon::FontShrink, tr(Message::DecreaseFontSize), "format.shrink", false);
                toggle(app, ui, Icon::ClearFormatting, tr(Message::ClearAllFormatting), "format.clear", false);
            });
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                let b = |k: &str| st.get(k).and_then(Value::as_bool).unwrap_or(false);
                toggle(app, ui, Icon::Bold, tr(Message::Bold), "format.bold", b("bold"));
                toggle(app, ui, Icon::Italic, tr(Message::Italic), "format.italic", b("italic"));
                toggle(app, ui, Icon::Underline, tr(Message::Underline), "format.underline", b("underline"));
                toggle(app, ui, Icon::Strikethrough, tr(Message::Strikethrough), "format.strikethrough", b("strike"));
                toggle(app, ui, Icon::Superscript, tr(Message::Superscript), "format.superscript", b("superscript"));
                toggle(app, ui, Icon::Subscript, tr(Message::Subscript), "format.subscript", b("subscript"));
                let r = icon_toggle(ui, Icon::CharSpacing, tr(Message::CharacterSpacing), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for (label, pt) in [(tr(Message::VeryTightSpacing), -3.0), (tr(Message::Tight), -1.5), (tr(Message::Normal), 0.0), (tr(Message::Loose), 3.0), (tr(Message::VeryLooseSpacing), 6.0)] {
                        if ui.button(label).clicked() {
                            run(app, "format.spacing", json!({"pt": pt}));
                        }
                    }
                });
                let r = icon_toggle(ui, Icon::ChangeCase, tr(Message::ChangeCase), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for (label, mode) in [
                        (tr(Message::SentenceCase), "sentence"),
                        ("lowercase", "lower"),
                        (tr(Message::Uppercase), "upper"),
                        (tr(Message::CapitalizeEachWord), "title"),
                        (tr(Message::ToggleCase), "toggle"),
                    ] {
                        if ui.button(label).clicked() {
                            run(app, "format.case", json!({"mode": mode}));
                        }
                    }
                });
                let sc = scheme(app);
                let (m, a) = color_split(ui, Icon::Highlight, tr(Message::TextHighlightColor), Color32::from_rgb(255, 230, 0), en);
                if m.clicked() {
                    run(app, "format.highlight", json!({"color": "#FFFF00"}));
                }
                widgets::color_popup(&a).show(|ui| {
                    if let Some(c) = widgets::color_grid(ui, &sc, Some(tr(Message::NoColor))) {
                        run(app, "format.highlight", json!({"color": c.map(|c| serde_json::to_value(cref_param(&c)).unwrap_or_default())}));
                    }
                });
                let (m, a) = color_split(ui, Icon::FontColor, tr(Message::FontColor), Color32::from_rgb(0xD8, 0x3F, 0x3F), en);
                if m.clicked() {
                    run(app, "format.color", json!({"color": "#C00000"}));
                }
                widgets::color_popup(&a).show(|ui| {
                    if let Some(Some(c)) = widgets::color_grid(ui, &sc, None) {
                        run(app, "format.color", json!({"color": cref_param(&c)}));
                    }
                });
                if ui.add_enabled(en, egui::Button::new(tr(Message::FontMenu)).min_size(vec2(52.0, 22.0))).on_hover_text(tr(Message::Font)).clicked() {
                    run(app, "format.fontDialog", json!({}));
                }
            });
        });
    });
}

/// Render paragraph formatting controls using the current paragraph state.
fn paragraph_group(app: &mut SlideApp, ui: &mut Ui, st: &Value) {
    let en = enabled(app, "format.bullets");
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                let b = |k: &str| st.get(k).and_then(Value::as_bool).unwrap_or(false);
                let (m, a) = small_button_named(ui, Icon::Bullets, "", tr(Message::Bullets), en, b("bullets"), true);
                if m.on_hover_text(tr(Message::Bullets)).clicked() {
                    run(app, "format.bullets", json!({}));
                }
                if let Some(a) = a {
                    egui::Popup::menu(&a).show(|ui| {
                        if ui.button(tr(Message::None)).clicked() {
                            run(app, "format.bullets", json!({"on": false}));
                        }
                        for ch in ["•", "○", "■", "□", "◆", "➢", "✓", "–", "★"] {
                            if ui.button(egui::RichText::new(tr_format(Message::BulletSample, &[&ch])).size(14.0)).clicked() {
                                run(app, "format.bullets", json!({"on": true, "char": ch}));
                            }
                        }
                        ui.separator();
                        if ui.button(tr(Message::BulletsAndNumberingMenu)).clicked() {
                            let mut dlg = crate::dialogs::Dialog::new("bullets");
                            dlg.fields.insert("tab".into(), "bulleted".into());
                            app.dialog = Some(dlg);
                        }
                    });
                }
                let (m, a) = small_button_named(ui, Icon::Numbering, "", tr(Message::Numbering), en, b("numbering"), true);
                if m.on_hover_text(tr(Message::Numbering)).clicked() {
                    run(app, "format.numbering", json!({}));
                }
                if let Some(a) = a {
                    egui::Popup::menu(&a).show(|ui| {
                        if ui.button(tr(Message::None)).clicked() {
                            run(app, "format.numbering", json!({"on": false}));
                        }
                        for (label, sch) in [
                            ("1. 2. 3.", "arabicPeriod"),
                            ("1) 2) 3)", "arabicParenR"),
                            ("I. II. III.", "romanUcPeriod"),
                            ("i. ii. iii.", "romanLcPeriod"),
                            ("A. B. C.", "alphaUcPeriod"),
                            ("a) b) c)", "alphaLcParenR"),
                            ("a. b. c.", "alphaLcPeriod"),
                        ] {
                            if ui.button(label).clicked() {
                                run(app, "format.numbering", json!({"on": true, "scheme": sch}));
                            }
                        }
                        ui.separator();
                        if ui.button(tr(Message::BulletsAndNumberingMenu)).clicked() {
                            let mut dlg = crate::dialogs::Dialog::new("bullets");
                            dlg.fields.insert("tab".into(), "numbered".into());
                            app.dialog = Some(dlg);
                        }
                    });
                }
                toggle(app, ui, Icon::DecreaseIndent, tr(Message::DecreaseListLevel), "format.outdent", false);
                toggle(app, ui, Icon::IncreaseIndent, tr(Message::IncreaseListLevel), "format.indent", false);
                let r = icon_toggle(ui, Icon::LineSpacing, tr(Message::LineSpacingMenu), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for v in [1.0, 1.5, 2.0, 2.5, 3.0] {
                        if ui.button(format!("{v:.1}")).clicked() {
                            run(app, "format.lineSpacing", json!({"lines": v}));
                        }
                    }
                    if ui.button(tr(Message::LineSpacingOptions)).clicked() {
                        run(app, "format.paragraphDialog", json!({}));
                    }
                    if ui.button(tr(Message::OpenTabs)).clicked() {
                        app.dialog = Some(crate::dialogs::Dialog::new("tabs"));
                    }
                });
                let r = icon_toggle(ui, Icon::Columns, tr(Message::Columns), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for n in 1..=3 {
                        if ui.button(tr_format(if n == 1 { Message::OneTextColumn } else { Message::TextColumnCount }, &[&n])).clicked() {
                            run(app, "format.columns", json!({"count": n, "spacing": 18}));
                        }
                    }
                    if ui.button(tr(Message::MoreColumns)).clicked() {
                        run(app, "format.columns", json!({}));
                    }
                });
            });
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                let al = st.get("align").and_then(Value::as_str).unwrap_or("");
                toggle(app, ui, Icon::AlignLeft, tr(Message::AlignLeft), "format.alignLeft", al == "l");
                toggle(app, ui, Icon::AlignCenter, tr(Message::Center), "format.alignCenter", al == "ctr");
                toggle(app, ui, Icon::AlignRight, tr(Message::AlignRight), "format.alignRight", al == "r");
                toggle(app, ui, Icon::Justify, tr(Message::Justify), "format.justify", al == "just");
                let r = icon_toggle(ui, Icon::TextDirection, tr(Message::TextDirection), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for (l, d) in [
                        (tr(Message::Horizontal), "horizontal"),
                        (tr(Message::RotateAllText90), "rotate90"),
                        (tr(Message::RotateAllText270), "rotate270"),
                        (tr(Message::Stacked), "stacked"),
                    ] {
                        if ui.button(l).clicked() {
                            run(app, "format.direction", json!({"dir": d}));
                        }
                    }
                });
                let r = icon_toggle(ui, Icon::AlignText, tr(Message::AlignText), en, false);
                egui::Popup::menu(&r).show(|ui| {
                    for (l, a) in [(tr(Message::Top), "top"), (tr(Message::Middle), "middle"), (tr(Message::Bottom), "bottom")] {
                        if ui.button(l).clicked() {
                            run(app, "format.anchor", json!({"anchor": a}));
                        }
                    }
                });
                let r = icon_toggle(ui, Icon::SmartArt, tr(Message::ConvertToDiagram), enabled(app, "smartArt.fromText"), false);
                egui::Popup::menu(&r).show(|ui| smartart_gallery(app, ui, "smartArt.fromText", json!({}), "", ("", ""), None));
                if ui.add_enabled(en, egui::Button::new(tr(Message::ParagraphMenu)).min_size(vec2(88.0, 22.0))).on_hover_text(tr(Message::Paragraph)).clicked() {
                    run(app, "format.paragraphDialog", json!({}));
                }
            });
        });
    });
}

/// Render drawing controls for shapes, text, arrange, quick styles, fill, and outline.
fn drawing_group(app: &mut SlideApp, ui: &mut Ui) {
    group(ui, |ui| {
        let en = enabled(app, "shape.insert");
        let r = big_button(ui, Icon::Shapes, tr(Message::Shapes), en).on_hover_text(tr(Message::Shapes));
        egui::Popup::menu(&r).show(|ui| {
            if let Some(p) = shapes_gallery(ui) {
                app.session.set_tool(lantern_deck_engine::ToolKind::Shape { preset: p.to_string() });
            }
        });
        big(app, ui, Icon::TextBox, tr(Message::TextBox), "insert.textBox", json!({}));
        let sel = enabled(app, "shape.fill");
        let r = big_button(ui, Icon::Arrange, tr(Message::Arrange), sel);
        egui::Popup::menu(&r).show(|ui| arrange_menu(app, ui));
        let r = big_button(ui, Icon::QuickStyles, tr(Message::QuickStylesMultiline), sel);
        egui::Popup::menu(&r).width(330.0).show(|ui| quick_styles(app, ui));
        rows(ui, |ui| {
            let sc = scheme(app);
            let (m, a) = small_button_ex(ui, Icon::ShapeFill, tr(Message::ShapeFill), sel, false, true);
            if m.clicked() {
                let c = app.last_fill.clone();
                run(app, "shape.fill", json!({"color": c}));
            }
            if let Some(a) = a {
                widgets::color_popup(&a).show(|ui| {
                    if let Some(c) = widgets::color_grid(ui, &sc, Some(tr(Message::NoFill))) {
                        match c {
                            Some(c) => {
                                app.last_fill = cref_param(&c);
                                run(app, "shape.fill", json!({"color": cref_param(&c)}));
                            }
                            None => run(app, "shape.fill", json!({"none": true})),
                        }
                    }
                });
            }
            let (m, a) = small_button_ex(ui, Icon::ShapeOutline, tr(Message::ShapeOutline), sel, false, true);
            if m.clicked() {
                let c = app.last_outline.clone();
                run(app, "shape.line", json!({"color": c}));
            }
            if let Some(a) = a {
                widgets::color_popup(&a).show(|ui| outline_menu(app, ui, &sc));
            }
            let (main, arrow) = small_button_ex(ui, Icon::ShapeEffects, tr(Message::ShapeEffects), sel, false, true);
            if let Some(arrow) = arrow {
                widgets::split_menu(&main, &arrow, |ui| effects_menu(app, ui));
            }
        });
    });
}

pub(super) fn home(app: &mut SlideApp, ui: &mut Ui) {
    let st = fmt_state(app);
    clipboard_group(app, ui);
    slides_group(app, ui);
    font_group(app, ui, &st);
    paragraph_group(app, ui, &st);
    group(ui, |ui| {
        big(app, ui, Icon::Picture, tr(Message::Picture), "app.insertPictureDialog", json!({}));
    });
    drawing_group(app, ui);
    // Editing, as in PowerPoint: Find, Replace and Replace Fonts, then the Selection Pane.
    group(ui, |ui| {
        ui.vertical(|ui| {
            small(app, ui, Icon::Search, tr(Message::Find), "app.find", json!({}));
            small(app, ui, Icon::Spelling, tr(Message::Replace), "app.replace", json!({}));
            if small_button(ui, Icon::Fonts, tr(Message::ReplaceFonts), enabled(app, "font.replace"), false).clicked() {
                app.dialog = Some(crate::dialogs::Dialog::new("replaceFonts"));
            }
        });
        // Also under Arrange, but that is disabled until something is selected (#132).
        big(app, ui, Icon::SelectionPane, tr(Message::SelectionPaneMultiline), "view.pane", json!({"pane": "selection"}));
    });
    group(ui, |ui| {
        big(app, ui, Icon::DesignIdeas, tr(Message::DesignIdeasMultiline), "view.pane", json!({"pane": "designer"}));
    });
}

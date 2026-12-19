use egui::Ui;
use lantern_deck_model::{ShapeId, ShapeKind};
use serde_json::{Value, json};

use super::{Dialog, buttons};
use crate::SlideApp;
use crate::i18n::{Message, tr};

/// Parse tab-separated (TSV) or comma-separated (CSV) text into a rectangular grid of cells.
pub(super) fn parse_delimited_table(raw: &str) -> Vec<Vec<String>> {
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let sep = if lines.iter().any(|l| l.contains('\t')) { '\t' } else { ',' };
    let mut rows: Vec<Vec<String>> = lines.into_iter().map(|line| line.split(sep).map(|c| c.trim().to_string()).collect()).collect();
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(2);
    for row in &mut rows {
        row.resize(cols, String::new());
    }
    rows
}

fn selected_chart(app: &SlideApp) -> Option<(ShapeId, lantern_deck_model::chart::Chart)> {
    app.session.active().and_then(|s| {
        s.selected_shapes()
            .into_iter()
            .find_map(|x| if let ShapeKind::Chart(c) = &x.kind { Some((x.id, (**c).clone())) } else { None })
    })
}

fn seed_grid(c: &lantern_deck_model::chart::Chart) -> (Vec<Vec<String>>, Vec<bool>) {
    let header: Vec<String> = std::iter::once(String::new()).chain(c.series.iter().map(|s| s.name.clone())).collect();
    let mut grid = vec![header];
    for (i, cat) in c.categories.iter().enumerate() {
        let mut row = vec![cat.clone()];
        for s in &c.series {
            row.push(s.values.get(i).copied().flatten().map(|v| v.to_string()).unwrap_or_default());
        }
        grid.push(row);
    }
    let secondary: Vec<bool> = c.series.iter().map(|s| s.secondary_axis).collect();
    (grid, secondary)
}

pub(super) fn chart_data_dialog(app: &mut SlideApp, ui: &mut Ui, d: &mut Dialog) -> bool {
    let Some((id, c)) = selected_chart(app) else {
        ui.label(tr(Message::SelectAChartFirst));
        let (ok, cancel) = buttons(ui, tr(Message::Close));
        return ok || cancel;
    };
    let (mut grid, mut secondary) = match serde_json::from_value::<Vec<Vec<String>>>(d.params.get("grid").cloned().unwrap_or(Value::Null)) {
        Ok(g) => {
            let sec = serde_json::from_value::<Vec<bool>>(d.params.get("secondary").cloned().unwrap_or(Value::Null))
                .unwrap_or_else(|_| vec![false; g.first().map_or(0, |r| r.len().saturating_sub(1))]);
            (g, sec)
        }
        Err(_) => seed_grid(&c),
    };
    let series_count = grid.first().map_or(0, |r| r.len().saturating_sub(1));
    secondary.resize(series_count, false);

    egui::ScrollArea::both().max_height(280.0).show(ui, |ui| {
        egui::Grid::new("chartdata").striped(true).show(ui, |ui| {
            for row in &mut grid {
                for cell in row.iter_mut() {
                    ui.add(egui::TextEdit::singleline(cell).hint_text(tr(Message::ChartCell)).desired_width(74.0));
                }
                ui.end_row();
            }
            if !secondary.is_empty() {
                ui.label(tr(Message::ChartSecondaryAxis));
                for sec in &mut secondary {
                    ui.checkbox(sec, "");
                }
                ui.end_row();
            }
        });
    });

    ui.horizontal(|ui| {
        if ui.button(tr(Message::ChartAddRow)).clicked() {
            let n = grid.first().map(Vec::len).unwrap_or(2);
            grid.push(vec![String::new(); n]);
        }
        if ui.add_enabled(grid.len() > 2, egui::Button::new(tr(Message::ChartRemoveRow))).clicked() {
            grid.pop();
        }
        if ui.button(tr(Message::ChartAddSeries)).clicked() {
            for r in &mut grid {
                r.push(String::new());
            }
            secondary.push(false);
        }
        if ui.add_enabled(series_count > 1, egui::Button::new(tr(Message::ChartRemoveSeries))).clicked() {
            for r in &mut grid {
                r.pop();
            }
            secondary.pop();
        }
    });

    ui.add_space(4.0);
    let mut paste_buf = d.get("paste", "");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::multiline(&mut paste_buf).desired_rows(2).desired_width(240.0).hint_text(tr(Message::ChartPasteHint)));
        if ui.button(tr(Message::ChartApplyPaste)).clicked() {
            let parsed = parse_delimited_table(&paste_buf);
            if parsed.len() >= 2 {
                let n_series = parsed[0].len().saturating_sub(1);
                secondary.resize(n_series, false);
                grid = parsed;
                paste_buf.clear();
            }
        }
    });
    d.fields.insert("paste".into(), paste_buf);
    d.params = json!({"grid": grid, "secondary": secondary});

    let (ok, cancel) = buttons(ui, tr(Message::Ok));
    if ok {
        let names: Vec<String> = grid.first().map(|r| r.iter().skip(1).cloned().collect()).unwrap_or_default();
        let cats: Vec<String> = grid.iter().skip(1).map(|r| r.first().cloned().unwrap_or_default()).collect();
        let series: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(k, n)| {
                let vals: Vec<Option<f64>> = grid.iter().skip(1).map(|r| r.get(k + 1).and_then(|v| v.trim().parse::<f64>().ok())).collect();
                let sec = secondary.get(k).copied().unwrap_or(false);
                json!({"name": n, "values": vals, "secondaryAxis": sec})
            })
            .collect();
        let _ = app.run("chart.data", json!({"id": id.0, "categories": cats, "series": series}));
    }
    ok || cancel
}

#[cfg(test)]
mod tests {
    use super::parse_delimited_table;

    #[test]
    fn parses_tsv_and_pads_ragged_rows() {
        let g = parse_delimited_table("\tSales\tMargin\nQ1\t10\nQ2\t20\t0.4\n");
        assert_eq!(g.len(), 3);
        assert_eq!(g[0], vec!["", "Sales", "Margin"]);
        assert_eq!(g[1], vec!["Q1", "10", ""]);
        assert_eq!(g[2], vec!["Q2", "20", "0.4"]);
    }

    #[test]
    fn parses_csv_fallback() {
        let g = parse_delimited_table("Cat,Val\nA,1\nB,2");
        assert_eq!(g, vec![vec!["Cat", "Val"], vec!["A", "1"], vec!["B", "2"]]);
    }
}

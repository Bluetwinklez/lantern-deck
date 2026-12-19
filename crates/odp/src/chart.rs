//! Embedded ODF chart documents with a local data table.

use std::fmt::Write as _;

use lantern_deck_model::chart::{Chart, ChartType, Series};

use crate::xml::{XmlElem, parse_xml, push_escaped};
use crate::{MAX_XML_BYTES, OdpError};

pub(crate) const MIMETYPE: &str = "application/vnd.oasis.opendocument.chart";

fn chart_class(kind: ChartType) -> &'static str {
    match kind {
        ChartType::Line | ChartType::LineMarkers | ChartType::StackedLine => "chart:line",
        ChartType::Area | ChartType::StackedArea => "chart:area",
        ChartType::Pie => "chart:circle",
        ChartType::Doughnut => "chart:ring",
        ChartType::Radar | ChartType::FilledRadar => "chart:radar",
        _ => "chart:bar",
    }
}

// Zero-based spreadsheet column, including series past column Z.
fn column_name(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push(char::from(b'A' + (index % 26) as u8));
        if index < 26 {
            return chars.into_iter().rev().collect();
        }
        index = index / 26 - 1;
    }
}

fn write_label(text: &str, out: &mut String) {
    out.push_str("<table:table-cell office:value-type=\"string\"><text:p>");
    push_escaped(text, out);
    out.push_str("</text:p></table:table-cell>");
}

pub(crate) fn write_chart(chart: &Chart, width: f64, height: f64) -> Result<String, OdpError> {
    let class = chart_class(chart.kind);
    let vertical = matches!(chart.kind, ChartType::Bar | ChartType::StackedBar | ChartType::PercentBar);
    let stacked = matches!(chart.kind, ChartType::StackedBar | ChartType::StackedColumn | ChartType::StackedLine | ChartType::StackedArea);
    let percent = matches!(chart.kind, ChartType::PercentBar | ChartType::PercentColumn);
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:chart=\"urn:oasis:names:tc:opendocument:xmlns:chart:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
         xmlns:lantern=\"urn:lantern:deck:odp:1.0\" office:version=\"1.2\">\
         <office:automatic-styles><style:style style:name=\"plot\" style:family=\"chart\">\
         <style:chart-properties chart:vertical=\"{vertical}\" chart:stacked=\"{stacked}\" chart:percentage=\"{percent}\"/>\
         </style:style></office:automatic-styles><office:body><office:chart>\
         <chart:chart chart:class=\"{class}\" svg:width=\"{width}pt\" svg:height=\"{height}pt\" lantern:categories=\"{}\">",
        chart.categories.len()
    );
    if let Some(title) = &chart.title {
        out.push_str("<chart:title><text:p>");
        push_escaped(title, &mut out);
        out.push_str("</text:p></chart:title>");
    }
    out.push_str("<chart:plot-area chart:style-name=\"plot\" chart:data-source-has-labels=\"both\">");
    if !matches!(chart.kind, ChartType::Pie | ChartType::Doughnut) {
        out.push_str("<chart:axis chart:dimension=\"x\" chart:name=\"x\">");
        if !chart.categories.is_empty() {
            let _ = write!(out, "<chart:categories table:cell-range-address=\"local-table.A2:A{}\"/>", chart.categories.len() + 1);
        }
        out.push_str("</chart:axis><chart:axis chart:dimension=\"y\" chart:name=\"y\"/>");
    }
    for (index, series) in chart.series.iter().enumerate() {
        check_size(&out)?;
        let col = column_name(index + 1);
        let _ = write!(out, "<chart:series chart:label-cell-address=\"local-table.{col}1\" lantern:values=\"{}\"", series.values.len());
        if !series.values.is_empty() {
            let _ = write!(out, " chart:values-cell-range-address=\"local-table.{col}2:{col}{}\"", series.values.len() + 1);
        }
        out.push_str("/>");
    }
    let _ = write!(out, "</chart:plot-area><table:table table:name=\"local-table\">\
        <table:table-header-columns><table:table-column/></table:table-header-columns>\
        <table:table-column table:number-columns-repeated=\"{}\"/><table:table-header-rows><table:table-row><table:table-cell/>",
        chart.series.len().max(1));
    for series in &chart.series {
        check_size(&out)?;
        write_label(&series.name, &mut out);
    }
    out.push_str("</table:table-row></table:table-header-rows>");
    let rows = chart.series.iter().map(|s| s.values.len()).max().unwrap_or(0).max(chart.categories.len());
    for row in 0..rows {
        check_size(&out)?;
        out.push_str("<table:table-row>");
        write_label(chart.categories.get(row).map_or("", String::as_str), &mut out);
        for series in &chart.series {
            if let Some(value) = series.values.get(row).copied().flatten().filter(|v| v.is_finite()) {
                let _ = write!(out, "<table:table-cell office:value-type=\"float\" office:value=\"{value}\"/>");
            } else {
                out.push_str("<table:table-cell/>");
            }
        }
        out.push_str("</table:table-row>");
    }
    out.push_str("</table:table></chart:chart></office:chart></office:body></office:document-content>");
    check_size(&out)?;
    Ok(out)
}

fn check_size(xml: &str) -> Result<(), OdpError> {
    if xml.len() as u64 > MAX_XML_BYTES {
        return Err(OdpError::Invalid("embedded chart exceeds ODP XML size limit".into()));
    }
    Ok(())
}

pub(crate) fn read_chart(bytes: &[u8]) -> Option<Chart> {
    let root = parse_xml(bytes).ok()?;
    let chart = root.child("office:body")?.child("office:chart")?.child("chart:chart")?;
    let table = chart.child("table:table")?;
    let header = table.child("table:table-header-rows")?.child("table:table-row")?;
    let plot = chart.child("chart:plot-area")?;
    let options = root.child("office:automatic-styles").and_then(|styles| {
        let name = plot.attr("chart:style-name")?;
        styles.elems().find(|e| e.attr("style:name") == Some(name))?.child("style:chart-properties")
    });
    let enabled = |name| options.and_then(|e| e.attr(name)) == Some("true");
    let vertical = enabled("chart:vertical");
    let stacked = enabled("chart:stacked");
    let percent = enabled("chart:percentage");
    let kind = match chart.attr("chart:class")? {
        "chart:line" if stacked => ChartType::StackedLine,
        "chart:line" => ChartType::Line,
        "chart:area" if stacked => ChartType::StackedArea,
        "chart:area" => ChartType::Area,
        "chart:circle" => ChartType::Pie,
        "chart:ring" => ChartType::Doughnut,
        "chart:radar" => ChartType::Radar,
        "chart:bar" if vertical && percent => ChartType::PercentBar,
        "chart:bar" if percent => ChartType::PercentColumn,
        "chart:bar" if vertical && stacked => ChartType::StackedBar,
        "chart:bar" if stacked => ChartType::StackedColumn,
        "chart:bar" if vertical => ChartType::Bar,
        _ => ChartType::Column,
    };
    let mut series: Vec<_> = header.elems().skip(1)
        .map(|cell| Series { name: cell.text_deep(), ..Default::default() }).collect();
    let mut categories = Vec::new();
    for row in table.elems().filter(|e| e.name == "table:table-row") {
        let mut cells = row.elems();
        categories.push(cells.next().map_or_else(String::new, XmlElem::text_deep));
        for (s, cell) in series.iter_mut().zip(cells) {
            let value = cell.attr("office:value").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
            s.values.push(value);
        }
    }
    if let Some(count) = chart.attr("lantern:categories").and_then(|n| n.parse().ok()) {
        categories.truncate(count);
    }
    for (s, el) in series.iter_mut().zip(plot.elems().filter(|e| e.name == "chart:series")) {
        if let Some(count) = el.attr("lantern:values").and_then(|n| n.parse().ok()) {
            s.values.truncate(count);
        }
    }
    let title = chart.child("chart:title").map(XmlElem::text_deep);
    Some(Chart { kind, title, categories, series, ..Default::default() })
}

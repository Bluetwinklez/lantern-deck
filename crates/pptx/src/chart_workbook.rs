//! Workbook-preserving PPTX chart patcher.
//!
//! When an imported chart that carried an embedded `.xlsx` workbook in `Chart::kept.parts` is
//! edited (`Chart::raw` is `None`), `lantern-pptx` regenerates `ppt/charts/chartN.xml` from the
//! modelled data without re-attaching the workbook. This module patches `xl/worksheets/sheet1.xml`
//! inside the original `.xlsx` archive in-place (preserving styles, themes, and extra sheets) and
//! re-attaches the updated workbook to the exported `.pptx` chart part.

use std::collections::HashMap;

use lantern_deck_model::chart::Chart;
use lantern_deck_model::{Presentation, Shape, ShapeKind};

const XLSX_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const PACKAGE_REL_TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/package";
const CHART_REL_SUFFIX: &str = "/chart";
const EMBED_RID: &str = "rIdWorkbook";

/// Collect edited charts on a slide that have an embedded `.xlsx` workbook to preserve.
pub(crate) fn collect_edited_chart_workbooks(shapes: &[Shape]) -> Vec<&Chart> {
    let mut out = Vec::new();
    collect_recursive(shapes, &mut out);
    out
}

fn collect_recursive<'a>(shapes: &'a [Shape], out: &mut Vec<&'a Chart>) {
    for sh in shapes {
        match &sh.kind {
            ShapeKind::Chart(c) => {
                if c.raw.is_none() && find_xlsx_part(c).is_some() {
                    out.push(c.as_ref());
                }
            }
            ShapeKind::Group { children, .. } => collect_recursive(children, out),
            _ => {}
        }
    }
}

fn find_xlsx_part(c: &Chart) -> Option<&lantern_deck_model::chart::ChartPart> {
    c.kept.parts.iter().find(|p| p.name.to_ascii_lowercase().ends_with(".xlsx") && !p.bytes.is_empty())
}

/// Patch `xl/worksheets/sheet1.xml` inside an `.xlsx` archive with `chart`'s current categories
/// and series values, leaving all other workbook parts intact.
pub(crate) fn patch_xlsx_sheet1(xlsx_bytes: &[u8], chart: &Chart) -> Option<Vec<u8>> {
    let pkg = lantern_opc::Package::open(xlsx_bytes, &lantern_pptx::LIMITS).ok()?;
    let sheet_xml = build_sheet1_xml(chart);
    let mut replaced = false;
    let mut entries: Vec<(String, Vec<u8>)> = pkg
        .names()
        .filter_map(|name| {
            if name.eq_ignore_ascii_case("xl/worksheets/sheet1.xml") {
                replaced = true;
                Some((name.to_string(), sheet_xml.as_bytes().to_vec()))
            } else {
                pkg.get(name).map(|b| (name.to_string(), b.to_vec()))
            }
        })
        .collect();
    if !replaced {
        entries.push(("xl/worksheets/sheet1.xml".to_string(), sheet_xml.into_bytes()));
    }
    lantern_opc::zip_entries(&entries).ok()
}

fn build_sheet1_xml(chart: &Chart) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    // Header row (row 1): A1 empty, B1.. = series names.
    xml.push_str("<row r=\"1\">");
    for (si, s) in chart.series.iter().enumerate() {
        let cell_ref = format!("{}1", col_letters(si + 1));
        push_inline_str(&mut xml, &cell_ref, &s.name);
    }
    xml.push_str("</row>");
    // Data rows (row 2..): A = category, B.. = numeric values.
    let n_rows = chart.categories.len().max(chart.series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    for ri in 0..n_rows {
        let row_num = ri + 2;
        xml.push_str(&format!("<row r=\"{row_num}\">"));
        if let Some(cat) = chart.categories.get(ri) {
            push_inline_str(&mut xml, &format!("A{row_num}"), cat);
        }
        for (si, s) in chart.series.iter().enumerate() {
            if let Some(Some(val)) = s.values.get(ri)
                && val.is_finite()
            {
                let cell_ref = format!("{}{row_num}", col_letters(si + 1));
                xml.push_str(&format!("<c r=\"{cell_ref}\"><v>{val}</v></c>"));
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

fn push_inline_str(xml: &mut String, cell_ref: &str, text: &str) {
    xml.push_str("<c r=\"");
    xml.push_str(cell_ref);
    xml.push_str("\" t=\"inlineStr\"><is><t>");
    for ch in text.chars() {
        match ch {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            _ => xml.push(ch),
        }
    }
    xml.push_str("</t></is></c>");
}

fn col_letters(mut col: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Patch edited chart workbooks into an exported PPTX `Package` (`patches` + `added` parts).
pub(crate) fn patch_package_chart_workbooks(
    p: &Presentation,
    pkg: &lantern_opc::Package,
    slide_targets: &[Option<String>],
    patches: &mut HashMap<String, Vec<u8>>,
    added: &mut Vec<(String, Vec<u8>)>,
) {
    let mut wb_counter = 1usize;
    let mut any_added = false;
    for (slide_idx, slide) in p.slides.iter().enumerate() {
        let charts = collect_edited_chart_workbooks(&slide.shapes);
        if charts.is_empty() {
            continue;
        }
        let Some(Some(slide_path)) = slide_targets.get(slide_idx) else {
            continue;
        };
        let chart_paths = slide_chart_paths(pkg, slide_path);
        for (chart, chart_path) in charts.into_iter().zip(chart_paths) {
            let Some(part) = find_xlsx_part(chart) else { continue };
            let Some(patched_xlsx) = patch_xlsx_sheet1(&part.bytes, chart) else { continue };
            let embed_file = format!("chart_workbook_{wb_counter}.xlsx");
            wb_counter += 1;
            let embed_path = format!("ppt/embeddings/{embed_file}");
            added.push((embed_path, patched_xlsx));
            any_added = true;
            if let Some(chart_bytes) = pkg.get(&chart_path) {
                let updated_chart = inject_external_data(chart_bytes);
                patches.insert(chart_path.clone(), updated_chart);
            }
            let rels_path = rels_path_for(&chart_path);
            let rels_xml = patch_chart_rels(pkg.get(&rels_path), &format!("../embeddings/{embed_file}"));
            if pkg.get(&rels_path).is_some() {
                patches.insert(rels_path, rels_xml);
            } else {
                added.push((rels_path, rels_xml));
            }
        }
    }
    if any_added
        && let Some(ct_bytes) = pkg.get("[Content_Types].xml")
    {
        patches.insert("[Content_Types].xml".to_string(), ensure_xlsx_content_type(ct_bytes));
    }
}

fn slide_chart_paths(pkg: &lantern_opc::Package, slide_path: &str) -> Vec<String> {
    let rels_path = rels_path_for(slide_path);
    let Some(bytes) = pkg.get(&rels_path) else {
        return Vec::new();
    };
    let Ok(root) = lantern_drawingml::xmlx::parse(bytes) else {
        return Vec::new();
    };
    let base_dir = slide_path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut out = Vec::new();
    for rel in root.children(lantern_xml::Local("Relationship")) {
        let Some(ty) = rel.attr_local("Type") else { continue };
        let Some(target) = rel.attr_local("Target") else { continue };
        if ty.ends_with(CHART_REL_SUFFIX) {
            out.push(resolve_rel_target(base_dir, target));
        }
    }
    out
}

fn resolve_rel_target(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn rels_path_for(part_path: &str) -> String {
    match part_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part_path}.rels"),
    }
}

fn inject_external_data(chart_bytes: &[u8]) -> Vec<u8> {
    let Ok(xml) = std::str::from_utf8(chart_bytes) else {
        return chart_bytes.to_vec();
    };
    if xml.contains("externalData") {
        return chart_bytes.to_vec();
    }
    let tag = format!("<c:externalData r:id=\"{EMBED_RID}\"><c:autoUpdate val=\"0\"/></c:externalData>");
    if let Some(pos) = xml.rfind("</c:chartSpace>") {
        let mut out = String::with_capacity(xml.len() + tag.len());
        out.push_str(&xml[..pos]);
        out.push_str(&tag);
        out.push_str(&xml[pos..]);
        return out.into_bytes();
    }
    chart_bytes.to_vec()
}

fn patch_chart_rels(existing: Option<&[u8]>, target: &str) -> Vec<u8> {
    let rel_tag = format!("<Relationship Id=\"{EMBED_RID}\" Type=\"{PACKAGE_REL_TYPE}\" Target=\"{target}\"/>");
    if let Some(bytes) = existing
        && let Ok(xml) = std::str::from_utf8(bytes)
        && let Some(pos) = xml.rfind("</Relationships>")
    {
        let mut out = String::with_capacity(xml.len() + rel_tag.len());
        out.push_str(&xml[..pos]);
        out.push_str(&rel_tag);
        out.push_str(&xml[pos..]);
        return out.into_bytes();
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rel_tag}</Relationships>"
    )
    .into_bytes()
}

fn ensure_xlsx_content_type(ct_bytes: &[u8]) -> Vec<u8> {
    let Ok(xml) = std::str::from_utf8(ct_bytes) else {
        return ct_bytes.to_vec();
    };
    if xml.contains("Extension=\"xlsx\"") {
        return ct_bytes.to_vec();
    }
    let entry = format!("<Default Extension=\"xlsx\" ContentType=\"{XLSX_CONTENT_TYPE}\"/>");
    if let Some(pos) = xml.rfind("</Types>") {
        let mut out = String::with_capacity(xml.len() + entry.len());
        out.push_str(&xml[..pos]);
        out.push_str(&entry);
        out.push_str(&xml[pos..]);
        return out.into_bytes();
    }
    ct_bytes.to_vec()
}

#[cfg(test)]
mod tests {
    use lantern_deck_model::chart::{Chart, ChartKept, ChartPart, Series};
    use lantern_deck_model::{Presentation, Shape, ShapeId, ShapeKind};

    use super::patch_xlsx_sheet1;

    fn minimal_xlsx() -> Vec<u8> {
        let entries = vec![
            (
                "[Content_Types].xml".to_string(),
                b"<?xml version=\"1.0\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"></Types>".to_vec(),
            ),
            ("xl/worksheets/sheet1.xml".to_string(), b"<worksheet><sheetData/></worksheet>".to_vec()),
            ("xl/styles.xml".to_string(), b"<styleSheet/>".to_vec()),
        ];
        lantern_opc::zip_entries(&entries).unwrap_or_default()
    }

    #[test]
    fn patches_sheet1_while_preserving_other_xlsx_parts() {
        let orig = minimal_xlsx();
        let chart = Chart {
            categories: vec!["Q1".into(), "Q2".into()],
            series: vec![Series { name: "Sales".into(), values: vec![Some(12.5), Some(24.0)], ..Default::default() }],
            ..Default::default()
        };
        let patched = patch_xlsx_sheet1(&orig, &chart);
        assert!(patched.is_some());
        if let Some(bytes) = patched {
            let pkg = lantern_opc::Package::open(&bytes, &lantern_pptx::LIMITS).ok();
            assert!(pkg.is_some());
            if let Some(pkg) = pkg {
                assert!(pkg.get("xl/styles.xml").is_some());
                let sheet = pkg.get("xl/worksheets/sheet1.xml").and_then(|b| std::str::from_utf8(b).ok()).unwrap_or("");
                assert!(sheet.contains("Sales"));
                assert!(sheet.contains("Q1"));
                assert!(sheet.contains("12.5"));
                assert!(sheet.contains("24"));
            }
        }
    }

    #[test]
    fn exported_pptx_retains_patched_workbook_after_chart_edit() {
        let mut p = Presentation::default();
        let mut chart = Chart {
            categories: vec!["A".into(), "B".into()],
            series: vec![Series { name: "Rev".into(), values: vec![Some(100.0), Some(200.0)], secondary_axis: true, ..Default::default() }],
            raw: None,
            kept: ChartKept {
                rels: vec![],
                parts: vec![ChartPart {
                    name: "ppt/embeddings/Workbook1.xlsx".into(),
                    content_type: super::XLSX_CONTENT_TYPE.into(),
                    bytes: minimal_xlsx(),
                    native_entry: None,
                }],
            },
            ..Default::default()
        };
        chart.y2_min = Some(0.0);
        chart.y2_max = Some(500.0);
        let id = p.alloc_id();
        assert!(id.is_some(), "expected a shape ID in a fresh deck");
        let sh = Shape {
            id: ShapeId(id.unwrap_or_default()),
            xfrm: Some(lantern_deck_geom::Xfrm::new(40.0, 40.0, 400.0, 260.0)),
            kind: ShapeKind::Chart(Box::new(chart)),
            ..Default::default()
        };
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes.push(sh);
        let exported = crate::export(&p);
        assert!(exported.is_ok());
        if let Ok(bytes) = exported {
            let pkg = lantern_opc::Package::open(&bytes, &lantern_pptx::LIMITS).ok();
            assert!(pkg.is_some());
            if let Some(pkg) = pkg {
                let wb = pkg.names().find(|n| n.ends_with(".xlsx")).and_then(|n| pkg.get(n));
                assert!(wb.is_some(), "expected embedded .xlsx workbook in exported pptx");
                if let Some(wb_bytes) = wb {
                    let wb_pkg = lantern_opc::Package::open(wb_bytes, &lantern_pptx::LIMITS).ok();
                    let sheet = wb_pkg
                        .as_ref()
                        .and_then(|wp| wp.get("xl/worksheets/sheet1.xml"))
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .unwrap_or("");
                    assert!(sheet.contains("Rev"));
                    assert!(sheet.contains("100"));
                    assert!(sheet.contains("200"));
                }
            }
        }
    }
}

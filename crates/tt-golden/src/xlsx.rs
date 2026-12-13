//! An `.xlsx` workbook reduced to the shape of `tests/golden/expected/reports/excel/*.json`.
//!
//! A port of `xlsx_to_data` in `tests/golden/generate.py`, which is the reference: cells with
//! the styles that carry meaning, merges, column widths, sheet visibility, and charts.

use std::collections::HashMap;
use std::fmt;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};
use serde_json::{Map, Value, json};
use zip::ZipArchive;

const M: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

#[derive(Debug)]
pub struct XlsxError(String);

impl fmt::Display for XlsxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for XlsxError {}

type Result<T> = std::result::Result<T, XlsxError>;

fn err(message: impl fmt::Display) -> XlsxError {
    XlsxError(message.to_string())
}

pub fn xlsx_to_data(xlsx: &[u8]) -> Result<Value> {
    let mut package = Package {
        zip: ZipArchive::new(Cursor::new(xlsx)).map_err(err)?,
    };
    let shared = shared_strings(&mut package)?;
    let styles = Styles::parse(&package.part("xl/styles.xml")?)?;
    let workbook_rels = package.rels("xl/workbook.xml")?;
    let workbook = package.part("xl/workbook.xml")?;
    let workbook = Document::parse(&workbook).map_err(err)?;
    let mut sheets = Vec::new();
    for sheet in find_all(workbook.root_element(), &[(M, "sheets"), (M, "sheet")]) {
        let part = target(&workbook_rels, sheet)?;
        sheets.push(worksheet(&mut package, &part, sheet, &shared, &styles)?);
    }
    Ok(json!({ "sheets": sheets }))
}

struct Package<'x> {
    zip: ZipArchive<Cursor<&'x [u8]>>,
}

impl Package<'_> {
    fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    fn part(&mut self, name: &str) -> Result<String> {
        let mut text = String::new();
        self.zip
            .by_name(name)
            .map_err(|e| err(format!("{name}: {e}")))?
            .read_to_string(&mut text)
            .map_err(|e| err(format!("{name}: {e}")))?;
        Ok(text)
    }

    /// Relationship id to part name, from `<folder>/_rels/<name>.rels`.
    fn rels(&mut self, part: &str) -> Result<HashMap<String, String>> {
        let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
        let rels_part = format!("{folder}/_rels/{name}.rels");
        if !self.has(&rels_part) {
            return Ok(HashMap::new());
        }
        let text = self.part(&rels_part)?;
        let doc = Document::parse(&text).map_err(err)?;
        let rels = doc.root_element().children().filter(Node::is_element);
        Ok(rels
            .filter_map(|r| {
                Some((
                    r.attribute("Id")?.to_owned(),
                    normpath(folder, r.attribute("Target")?),
                ))
            })
            .collect())
    }
}

/// `posixpath.normpath(posixpath.join(folder, target))`, without a leading `/`.
fn normpath(folder: &str, target: &str) -> String {
    let joined = if target.starts_with('/') {
        target.to_owned()
    } else {
        format!("{folder}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn target(rels: &HashMap<String, String>, node: Node) -> Result<String> {
    let id = node
        .attribute((R, "id"))
        .ok_or_else(|| err("element without r:id"))?;
    rels.get(id)
        .cloned()
        .ok_or_else(|| err(format!("no relationship {id}")))
}

fn shared_strings(package: &mut Package) -> Result<Vec<String>> {
    if !package.has("xl/sharedStrings.xml") {
        return Ok(Vec::new());
    }
    let text = package.part("xl/sharedStrings.xml")?;
    let doc = Document::parse(&text).map_err(err)?;
    let items = doc.root_element().children().filter(Node::is_element);
    Ok(items
        .map(|si| {
            si.descendants()
                .filter(|n| is(*n, M, "t"))
                .map(|t| t.text().unwrap_or(""))
                .collect()
        })
        .collect())
}

struct Font {
    bold: bool,
    color: Option<String>,
    size: f64,
}

struct Xf {
    num_fmt: u32,
    font: usize,
    fill: usize,
    align: Option<String>,
}

struct Styles {
    num_formats: HashMap<u32, String>,
    fonts: Vec<Font>,
    fills: Vec<Option<String>>,
    xfs: Vec<Xf>,
}

impl Styles {
    fn parse(text: &str) -> Result<Styles> {
        let doc = Document::parse(text).map_err(err)?;
        let root = doc.root_element();
        let num_formats = find_all(root, &[(M, "numFmts"), (M, "numFmt")])
            .into_iter()
            .map(|n| {
                Ok((
                    parse_attr(n, "numFmtId")?,
                    n.attribute("formatCode").unwrap_or("").to_owned(),
                ))
            })
            .collect::<Result<_>>()?;
        let fonts = find_all(root, &[(M, "fonts"), (M, "font")])
            .into_iter()
            .map(|font| {
                let size = child(font, M, "sz").ok_or_else(|| err("font without sz"))?;
                Ok(Font {
                    bold: child(font, M, "b").is_some(),
                    color: child(font, M, "color")
                        .and_then(|c| c.attribute("rgb"))
                        .map(str::to_owned),
                    size: parse_attr(size, "val")?,
                })
            })
            .collect::<Result<_>>()?;
        let fills = find_all(root, &[(M, "fills"), (M, "fill")])
            .into_iter()
            .map(|fill| {
                find(fill, &[(M, "patternFill"), (M, "fgColor")])
                    .and_then(|fg| fg.attribute("rgb"))
                    .map(str::to_owned)
            })
            .collect();
        let xfs = find_all(root, &[(M, "cellXfs"), (M, "xf")])
            .into_iter()
            .map(|xf| {
                Ok(Xf {
                    num_fmt: parse_attr_or(xf, "numFmtId", 0)?,
                    font: parse_attr_or(xf, "fontId", 0)?,
                    fill: parse_attr_or(xf, "fillId", 0)?,
                    align: child(xf, M, "alignment")
                        .and_then(|a| a.attribute("horizontal"))
                        .filter(|h| !h.is_empty())
                        .map(str::to_owned),
                })
            })
            .collect::<Result<_>>()?;
        Ok(Styles {
            num_formats,
            fonts,
            fills,
            xfs,
        })
    }

    /// The style keys that differ from the defaults: General format, not bold, base font.
    fn style(&self, index: usize) -> Result<Map<String, Value>> {
        let xf = self
            .xfs
            .get(index)
            .ok_or_else(|| err(format!("no cell style {index}")))?;
        let font = self
            .fonts
            .get(xf.font)
            .ok_or_else(|| err(format!("no font {}", xf.font)))?;
        let fill = self
            .fills
            .get(xf.fill)
            .ok_or_else(|| err(format!("no fill {}", xf.fill)))?;
        let base = self.fonts.first().ok_or_else(|| err("no fonts"))?;
        let mut style = Map::new();
        let format = match (self.num_formats.get(&xf.num_fmt), xf.num_fmt) {
            (Some(code), _) => code.clone(),
            (None, 0) => "General".to_owned(),
            (None, id) => format!("builtin:{id}"),
        };
        if format != "General" {
            style.insert("num_format".into(), format.into());
        }
        if font.bold {
            style.insert("bold".into(), true.into());
        }
        if font.color.is_some() && font.color != base.color {
            style.insert("font_color".into(), font.color.clone().into());
        }
        if font.size != base.size {
            style.insert("font_size".into(), font.size.into());
        }
        if let Some(fill) = fill.as_ref().filter(|f| !f.is_empty()) {
            style.insert("fill".into(), fill.clone().into());
        }
        if let Some(align) = &xf.align {
            style.insert("align".into(), align.clone().into());
        }
        Ok(style)
    }
}

fn worksheet(
    package: &mut Package,
    part: &str,
    sheet: Node,
    shared: &[String],
    styles: &Styles,
) -> Result<Value> {
    let text = package.part(part)?;
    let doc = Document::parse(&text).map_err(err)?;
    let ws = doc.root_element();
    let mut cells = Map::new();
    for c in ws.descendants().filter(|n| is(*n, M, "c")) {
        let mut cell = Map::new();
        cell.insert("value".into(), cell_value(c, shared)?);
        cell.extend(styles.style(parse_attr_or(c, "s", 0)?)?);
        if let Some(formula) = child(c, M, "f") {
            cell.insert("formula".into(), formula.text().into());
        }
        let reference = c.attribute("r").ok_or_else(|| err("cell without r"))?;
        cells.insert(reference.to_owned(), Value::Object(cell));
    }
    let view = find(ws, &[(M, "sheetViews"), (M, "sheetView")]);
    let columns = find_all(ws, &[(M, "cols"), (M, "col")])
        .into_iter()
        .map(|col| {
            Ok(json!({
                "min": parse_attr::<i64>(col, "min")?,
                "max": parse_attr::<i64>(col, "max")?,
                "width": parse_attr::<f64>(col, "width")?,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    let merged: Vec<Value> = find_all(ws, &[(M, "mergeCells"), (M, "mergeCell")])
        .into_iter()
        .map(|m| m.attribute("ref").into())
        .collect();
    let mut charts = Vec::new();
    let sheet_rels = package.rels(part)?;
    for drawing in children(ws, M, "drawing") {
        let drawing_part = target(&sheet_rels, drawing)?;
        let drawing_rels = package.rels(&drawing_part)?;
        let text = package.part(&drawing_part)?;
        let doc = Document::parse(&text).map_err(err)?;
        for anchor in doc.root_element().children().filter(Node::is_element) {
            let from =
                child(anchor, XDR, "from").ok_or_else(|| err("drawing anchor without xdr:from"))?;
            let chart_ref =
                below(anchor, C, "chart").ok_or_else(|| err("drawing anchor without a chart"))?;
            let mut entry = Map::new();
            entry.insert(
                "anchor".into(),
                json!({"col": int_text(child(from, XDR, "col"))?, "row": int_text(child(from, XDR, "row"))?}),
            );
            entry.extend(chart(&package.part(&target(&drawing_rels, chart_ref)?)?)?);
            charts.push(Value::Object(entry));
        }
    }
    Ok(json!({
        "name": sheet.attribute("name"),
        "state": sheet.attribute("state").unwrap_or("visible"),
        "show_gridlines": view.is_none_or(|v| v.attribute("showGridLines").unwrap_or("1") != "0"),
        "columns": columns,
        "merged": merged,
        "cells": cells,
        "charts": charts,
    }))
}

fn cell_value(c: Node, shared: &[String]) -> Result<Value> {
    let Some(v) = child(c, M, "v") else {
        return Ok(Value::Null);
    };
    let text = v.text().unwrap_or("");
    Ok(match c.attribute("t").unwrap_or("n") {
        "s" => {
            let index: usize = text
                .trim()
                .parse()
                .map_err(|e| err(format!("shared string index {text:?}: {e}")))?;
            shared
                .get(index)
                .ok_or_else(|| err(format!("no shared string {index}")))?
                .clone()
                .into()
        }
        "b" => (text == "1").into(),
        "n" => text
            .trim()
            .parse::<f64>()
            .map_err(|e| err(format!("number {text:?}: {e}")))?
            .into(),
        _ => v.text().into(),
    })
}

fn chart(text: &str) -> Result<Map<String, Value>> {
    let doc = Document::parse(text).map_err(err)?;
    let root = doc.root_element();
    let title = find(root, &[(C, "chart"), (C, "title")]);
    let mut plots = Vec::new();
    let plot_area = find(root, &[(C, "chart"), (C, "plotArea")])
        .ok_or_else(|| err("chart without c:plotArea"))?;
    for plot in plot_area
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().ends_with("Chart"))
    {
        let series: Vec<Value> = children(plot, C, "ser")
            .map(|ser| {
                let fill = find(ser, &[(C, "spPr"), (A, "solidFill"), (A, "srgbClr")]);
                let point_fills: Map<String, Value> = children(ser, C, "dPt")
                    .filter_map(|point| {
                        let index = child(point, C, "idx")?.attribute("val")?;
                        let color = below(point, A, "srgbClr").and_then(|c| c.attribute("val"));
                        Some((index.to_owned(), color.into()))
                    })
                    .collect();
                json!({
                    "name": child(ser, C, "tx").and_then(text_of),
                    "categories": first_below(ser, (C, "cat"), (C, "f")).and_then(|f| f.text()),
                    "values": first_below(ser, (C, "val"), (C, "f")).and_then(|f| f.text()),
                    "fill": fill.and_then(|f| f.attribute("val")),
                    "point_fills": point_fills,
                })
            })
            .collect();
        plots.push(json!({
            "type": plot.tag_name().name(),
            "grouping": child(plot, C, "grouping").and_then(|g| g.attribute("val")),
            "series": series,
        }));
    }
    let mut out = Map::new();
    out.insert("title".into(), title.and_then(text_of).into());
    out.insert("plots".into(), plots.into());
    Ok(out)
}

/// The text of every `a:t` and `c:v` in `node`, joined, or `None` when empty.
fn text_of(node: Node) -> Option<String> {
    let text: String = node
        .descendants()
        .filter(|n| is(*n, A, "t") || is(*n, C, "v"))
        .map(|n| n.text().unwrap_or(""))
        .collect();
    (!text.is_empty()).then_some(text)
}

fn is(node: Node, ns: &str, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name && node.tag_name().namespace() == Some(ns)
}

fn child<'a, 'i>(node: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    children(node, ns, name).next()
}

fn children<'a, 'i>(
    node: Node<'a, 'i>,
    ns: &str,
    name: &str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| is(*n, ns, name))
}

/// ElementTree `iterfind("p/q")`: every element at the end of the child path.
fn find_all<'a, 'i>(node: Node<'a, 'i>, path: &[(&str, &str)]) -> Vec<Node<'a, 'i>> {
    path.iter().fold(vec![node], |nodes, (ns, name)| {
        nodes
            .into_iter()
            .flat_map(|n| children(n, ns, name))
            .collect()
    })
}

fn find<'a, 'i>(node: Node<'a, 'i>, path: &[(&str, &str)]) -> Option<Node<'a, 'i>> {
    find_all(node, path).into_iter().next()
}

/// ElementTree `find(".//x")`: the first matching element below `node`.
fn below<'a, 'i>(node: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    node.descendants().skip(1).find(|n| is(*n, ns, name))
}

/// ElementTree `find("p//x")`.
fn first_below<'a, 'i>(
    node: Node<'a, 'i>,
    parent: (&str, &str),
    target: (&str, &str),
) -> Option<Node<'a, 'i>> {
    children(node, parent.0, parent.1).find_map(|p| below(p, target.0, target.1))
}

fn parse_attr<T: std::str::FromStr>(node: Node, name: &str) -> Result<T>
where
    T::Err: fmt::Display,
{
    let text = node
        .attribute(name)
        .ok_or_else(|| err(format!("<{}> without {name}", node.tag_name().name())))?;
    text.trim()
        .parse()
        .map_err(|e| err(format!("{name}={text:?}: {e}")))
}

fn parse_attr_or<T: std::str::FromStr>(node: Node, name: &str, default: T) -> Result<T>
where
    T::Err: fmt::Display,
{
    match node.attribute(name) {
        Some(_) => parse_attr(node, name),
        None => Ok(default),
    }
}

fn int_text(node: Option<Node>) -> Result<i64> {
    let text = node
        .and_then(|n| n.text())
        .ok_or_else(|| err("anchor without col or row"))?;
    text.trim()
        .parse()
        .map_err(|e| err(format!("anchor {text:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::json_diff;
    use rust_xlsxwriter::{
        Chart, ChartFormat, ChartPoint, ChartSolidFill, ChartType, Format, FormatAlign, Formula,
        Workbook,
    };

    fn workbook() -> Vec<u8> {
        let mut book = Workbook::new();
        let data = book.add_worksheet().set_name("Data").unwrap();
        let header = Format::new()
            .set_bold()
            .set_font_color("#FFFFFF")
            .set_background_color("#4472C4");
        data.write_string_with_format(0, 0, "Task name", &header)
            .unwrap();
        let hours = Format::new()
            .set_num_format("0.0")
            .set_align(FormatAlign::Center);
        data.write_number_with_format(0, 1, 1.5, &hours).unwrap();
        data.write_boolean(0, 2, true).unwrap();
        data.write_formula(0, 3, Formula::new("=B1*2")).unwrap();
        data.write_string_with_format(1, 0, "Übergabe", &Format::new().set_font_size(9))
            .unwrap();
        data.merge_range(1, 1, 1, 3, "Merged", &Format::new().set_bold())
            .unwrap();
        data.set_column_width(0, 30).unwrap();
        data.set_screen_gridlines(false);

        let mut doughnut = Chart::new(ChartType::Doughnut);
        doughnut.title().set_name("Work Distribution");
        let mut green = ChartFormat::new();
        green.set_solid_fill(ChartSolidFill::new().set_color("#4CAF50"));
        doughnut
            .add_series()
            .set_name("Work")
            .set_categories("Hidden_Chart_Data!$A$2:$A$4")
            .set_values("Hidden_Chart_Data!$B$2:$B$4")
            .set_points(&[ChartPoint::new(), ChartPoint::new().set_format(&mut green)]);
        data.insert_chart(7, 1, &doughnut).unwrap();
        let mut bars = Chart::new(ChartType::BarStacked);
        let mut blue = ChartFormat::new();
        blue.set_solid_fill(ChartSolidFill::new().set_color("#4472C4"));
        bars.add_series()
            .set_categories("Hidden_Chart_Data!$A$2:$A$4")
            .set_values("Hidden_Chart_Data!$B$2:$B$4")
            .set_format(&mut blue);
        data.insert_chart(22, 1, &bars).unwrap();

        let hidden = book.add_worksheet().set_name("Hidden_Chart_Data").unwrap();
        hidden.set_hidden(true);
        for (row, (task, hours)) in [("Task", None), ("Dev", Some(4.0)), ("Review", Some(3.0))]
            .into_iter()
            .enumerate()
        {
            hidden.write_string(row as u32, 0, task).unwrap();
            if let Some(hours) = hours {
                hidden.write_number(row as u32, 1, hours).unwrap();
            }
        }
        book.save_to_buffer().unwrap()
    }

    #[test]
    fn reads_what_rust_xlsxwriter_wrote() {
        let expected = json!({"sheets": [
            {
                "name": "Data", "state": "visible", "show_gridlines": false,
                "columns": [{"min": 1, "max": 1, "width": 30.7109375}],
                "merged": ["B2:D2"],
                "cells": {
                    "A1": {"value": "Task name", "bold": true, "font_color": "FFFFFFFF", "fill": "FF4472C4"},
                    "B1": {"value": 1.5, "num_format": "0.0", "align": "center"},
                    "C1": {"value": true},
                    "D1": {"value": 0.0, "formula": "B1*2"},
                    "A2": {"value": "Übergabe", "font_size": 9.0},
                    "B2": {"value": "Merged", "bold": true},
                    "C2": {"value": null, "bold": true},
                    "D2": {"value": null, "bold": true},
                },
                "charts": [
                    {"anchor": {"col": 1, "row": 7}, "title": "Work Distribution", "plots": [
                        {"type": "doughnutChart", "grouping": null, "series": [{
                            "name": "Work",
                            "categories": "Hidden_Chart_Data!$A$2:$A$4",
                            "values": "Hidden_Chart_Data!$B$2:$B$4",
                            "fill": null,
                            "point_fills": {"1": "4CAF50"},
                        }]},
                    ]},
                    {"anchor": {"col": 1, "row": 22}, "title": null, "plots": [
                        {"type": "barChart", "grouping": "stacked", "series": [{
                            "name": null,
                            "categories": "Hidden_Chart_Data!$A$2:$A$4",
                            "values": "Hidden_Chart_Data!$B$2:$B$4",
                            "fill": "4472C4",
                            "point_fills": {},
                        }]},
                    ]},
                ],
            },
            {
                "name": "Hidden_Chart_Data", "state": "hidden", "show_gridlines": true,
                "columns": [], "merged": [], "charts": [],
                "cells": {
                    "A1": {"value": "Task"},
                    "A2": {"value": "Dev"}, "B2": {"value": 4.0},
                    "A3": {"value": "Review"}, "B3": {"value": 3.0},
                },
            },
        ]});
        let actual = xlsx_to_data(&workbook()).unwrap();
        let diff = json_diff(&expected, &actual);
        assert!(diff.is_empty(), "{}", diff.join("\n"));
    }

    #[test]
    fn rejects_bytes_that_are_not_a_workbook() {
        assert!(xlsx_to_data(b"not a zip").is_err());
    }

    #[test]
    fn relationship_targets_resolve_like_posixpath() {
        assert_eq!(
            normpath("xl", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            normpath("xl/drawings", "../charts/chart1.xml"),
            "xl/charts/chart1.xml"
        );
        assert_eq!(normpath("xl", "/xl/styles.xml"), "xl/styles.xml");
    }
}

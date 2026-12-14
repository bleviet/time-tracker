//! The Excel workbook: a Data sheet with the matrix, a Dashboard with two cards and two
//! charts, and the hidden sheet the charts read, as `ExcelReportService` laid them out.
//!
//! Every number derived from the hours is a formula over the Data sheet's hour cells, with
//! the value as its cached result, so a correction typed into the sheet updates the totals,
//! the overtime, the cards and the charts. The breaks and excluded tasks stay values: they
//! feed no total.

use chrono::Datelike;
use rust_xlsxwriter::utility::{cell_range, row_col_to_cell as cell};
use rust_xlsxwriter::{
    Chart, ChartDataLabel, ChartFormat, ChartLegendPosition, ChartPoint, ChartSolidFill, ChartType,
    ColNum, Format, FormatAlign, FormatBorder, Formula, RowNum, Workbook, Worksheet, XlsxError,
};

use super::config::TimeOffKind;
use super::model::{Day, ReportData, Row, SliceLabel};
use super::text::{excel_date, weekday_name};
use crate::i18n::{tr, tr_args};

const CHART_DATA: &str = "Hidden_Chart_Data";
const WORK_COLOR: &str = "#4472C4";
const VACATION_COLOR: &str = "#4CAF50";
const SICKNESS_COLOR: &str = "#C62828";

/// The workbook as `.xlsx` bytes.
pub fn excel(data: &ReportData) -> Result<Vec<u8>, XlsxError> {
    let mut workbook = Workbook::new();
    let (sheet, layout) = data_sheet(data)?;
    workbook.push_worksheet(sheet);
    let (dashboard, chart_data) = dashboard_sheets(data, &layout)?;
    workbook.push_worksheet(dashboard);
    workbook.push_worksheet(chart_data);
    workbook.save_to_buffer()
}

/// How a date column looks: holidays blue, weekends grey.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Normal,
    Weekend,
    Holiday,
}

impl Look {
    fn of(day: &Day) -> Look {
        if day.holiday.is_some() {
            Look::Holiday
        } else if day.is_weekend() {
            Look::Weekend
        } else {
            Look::Normal
        }
    }
}

fn bordered() -> Format {
    Format::new().set_border(FormatBorder::Thin)
}

fn filled(color: &str) -> Format {
    bordered().set_background_color(color)
}

/// One format per look of a date column, plus the one for the other columns.
struct ByLook {
    normal: Format,
    weekend: Format,
    holiday: Format,
}

impl ByLook {
    fn get(&self, look: Look) -> &Format {
        match look {
            Look::Normal => &self.normal,
            Look::Weekend => &self.weekend,
            Look::Holiday => &self.holiday,
        }
    }
}

struct DataFormats {
    header: ByLook,
    info_header: Format,
    info: ByLook,
    info_vacation: Format,
    info_sickness: Format,
    footer_header: Format,
    total: ByLook,
    target: ByLook,
    overtime: ByLook,
    hours: ByLook,
    empty: ByLook,
    text: Format,
}

impl DataFormats {
    fn new() -> DataFormats {
        let num = |f: Format| f.set_num_format("0.0");
        let footer = |color: &str, num_format: &str| ByLook {
            normal: filled(color).set_num_format(num_format),
            weekend: filled("#E0E0E0").set_num_format(num_format),
            holiday: filled("#BBDEFB").set_num_format(num_format),
        };
        let small = |color: &str| filled(color).set_font_size(9);
        DataFormats {
            header: ByLook {
                normal: filled("#4472C4").set_bold().set_font_color("#FFFFFF"),
                weekend: filled("#E0E0E0").set_bold().set_font_color("#333333"),
                holiday: filled("#1976D2").set_bold().set_font_color("#FFFFFF"),
            },
            info_header: filled("#E2EFDA").set_bold(),
            info: ByLook {
                normal: small("#E2EFDA"),
                weekend: small("#F5F5F5"),
                holiday: small("#BBDEFB"),
            },
            info_vacation: small("#C8E6C9"),
            info_sickness: small("#FFCDD2"),
            footer_header: filled("#FFF2CC").set_bold(),
            // A day without work shows no total, as before the totals were formulas.
            total: footer("#FFF2CC", "0.0;-0.0;;@"),
            target: footer("#DDEBF7", "0.0"),
            overtime: footer("#FCE4D6", "0.0"),
            hours: ByLook {
                normal: num(bordered()),
                weekend: num(filled("#F5F5F5")),
                holiday: num(filled("#BBDEFB")),
            },
            empty: ByLook {
                normal: bordered(),
                weekend: filled("#F5F5F5"),
                holiday: filled("#BBDEFB"),
            },
            text: bordered(),
        }
    }
}

fn hours(seconds: i64) -> f64 {
    seconds as f64 / 3600.0
}

fn col(index: usize) -> ColNum {
    ColNum::try_from(index).expect("fewer columns than Excel allows")
}

/// A formula with `result` cached, for readers that show values without calculating.
fn formula(
    sheet: &mut Worksheet,
    row: RowNum,
    column: ColNum,
    text: &str,
    result: impl ToString,
    format: Option<&Format>,
) -> Result<(), XlsxError> {
    let formula = Formula::new(text).set_result(result.to_string());
    match format {
        Some(format) => sheet.write_formula_with_format(row, column, formula, format)?,
        None => sheet.write_formula(row, column, formula)?,
    };
    Ok(())
}

/// Where the Data sheet put the cells the other sheets' formulas read.
struct Layout {
    /// The sheet row of each of `ReportData::counted`, in its order.
    counted: Vec<RowNum>,
    total_row: RowNum,
    target_row: RowNum,
    total_col: ColNum,
    /// The date columns, first to last.
    dates: (ColNum, ColNum),
}

impl Layout {
    /// The `Data!` reference of a cell.
    fn data(&self, row: RowNum, column: ColNum) -> String {
        format!("Data!{}", cell(row, column))
    }

    /// The sheet row of the time off of `kind`, if the month has any.
    fn time_off_row(&self, data: &ReportData, kind: TimeOffKind) -> Option<RowNum> {
        data.counted
            .iter()
            .zip(&self.counted)
            .find(|(row, _)| row.time_off == Some(kind))
            .map(|(_, &sheet_row)| sheet_row)
    }

    /// The first and last sheet rows of the counted rows that are (or are not) time off.
    fn span(&self, data: &ReportData, time_off: bool) -> Option<(RowNum, RowNum)> {
        let mut rows = data
            .counted
            .iter()
            .zip(&self.counted)
            .filter(|(row, _)| row.time_off.is_some() == time_off)
            .map(|(_, &sheet_row)| sheet_row);
        let first = rows.next()?;
        Some((first, rows.next_back().unwrap_or(first)))
    }
}

/// Text, or a blank cell with the format when the text is empty, as XlsxWriter's `write`.
fn text(
    sheet: &mut Worksheet,
    row: RowNum,
    column: usize,
    value: &str,
    format: &Format,
) -> Result<(), XlsxError> {
    if value.is_empty() {
        sheet.write_blank(row, col(column), format)?;
    } else {
        sheet.write_string_with_format(row, col(column), value, format)?;
    }
    Ok(())
}

fn data_sheet(data: &ReportData) -> Result<(Worksheet, Layout), XlsxError> {
    let lang = data.lang;
    let f = DataFormats::new();
    let mut sheet = Worksheet::new();
    sheet.set_name("Data")?;
    let cols = &data.columns;
    let first_date = cols.len() + 3;
    let dates = (col(first_date), col(first_date + data.days.len() - 1));
    let total_col = col(cols.len() + 2);
    let row_sum = |row: RowNum| format!("SUM({})", cell_range(row, dates.0, row, dates.1));
    let looks: Vec<Look> = data.days.iter().map(Look::of).collect();

    let mut headers: Vec<String> = vec![
        tr(lang, "report.col_task").to_owned(),
        tr(lang, "report.col_profile").to_owned(),
    ];
    headers.extend(cols.iter().cloned());
    headers.push(tr(lang, "report.col_total").to_owned());
    headers.extend(data.days.iter().map(|d| excel_date(d.date, lang)));
    let header_row = |sheet: &mut Worksheet, row: RowNum| -> Result<(), XlsxError> {
        for (i, title) in headers.iter().enumerate() {
            let look = i.checked_sub(first_date).map_or(Look::Normal, |d| looks[d]);
            text(sheet, row, i, title, f.header.get(look))?;
        }
        Ok(())
    };

    header_row(&mut sheet, 0)?;
    text(
        &mut sheet,
        1,
        0,
        tr(lang, "report.row_info"),
        &f.info_header,
    )?;
    for i in 1..first_date {
        text(&mut sheet, 1, i, "", &f.info.normal)?;
    }
    for (i, day) in data.days.iter().enumerate() {
        let format = match (looks[i], day.credited_status()) {
            (Look::Holiday, _) => &f.info.holiday,
            (_, Some(TimeOffKind::Sickness)) => &f.info_sickness,
            (_, Some(TimeOffKind::Vacation | TimeOffKind::Other)) => &f.info_vacation,
            (look, None) => f.info.get(look),
        };
        text(&mut sheet, 1, first_date + i, &day.info(lang), format)?;
    }

    // `counted` rows add up to the totals, so their Total column is a formula.
    let task_rows = |sheet: &mut Worksheet, mut row: RowNum, rows: &[Row], counted: bool| {
        for item in rows {
            row += 1;
            let (name, attributes) = match &item.profile {
                Some(p) => (p.name.as_str(), Some(&p.attributes)),
                None => ("", None),
            };
            text(sheet, row, 0, &item.tasks, &f.text)?;
            text(sheet, row, 1, name, &f.text)?;
            for (i, c) in cols.iter().enumerate() {
                let value = attributes.and_then(|a| a.get(c)).map_or("", String::as_str);
                text(sheet, row, 2 + i, value, &f.text)?;
            }
            let total = hours(item.total());
            if counted {
                formula(
                    sheet,
                    row,
                    total_col,
                    &row_sum(row),
                    total,
                    Some(&f.hours.normal),
                )?;
            } else {
                sheet.write_number_with_format(row, total_col, total, &f.hours.normal)?;
            }
            for (i, &seconds) in item.seconds.iter().enumerate() {
                if seconds > 0 {
                    sheet.write_number_with_format(
                        row,
                        col(first_date + i),
                        hours(seconds),
                        f.hours.get(looks[i]),
                    )?;
                } else {
                    sheet.write_blank(row, col(first_date + i), f.empty.get(looks[i]))?;
                }
            }
        }
        Ok::<RowNum, XlsxError>(row)
    };
    let last_counted = task_rows(&mut sheet, 1, &data.counted, true)?;
    let layout = Layout {
        counted: (2..=last_counted).collect(),
        total_row: last_counted + 2,
        target_row: last_counted + 3,
        total_col,
        dates,
    };
    let overtime_row = last_counted + 4;
    let work = layout.span(data, false);
    let time_off = layout.span(data, true);
    // Total Work: working time, and time off up to the target.
    let day_total = |column: ColNum| {
        let mut parts = Vec::new();
        if let Some((first, last)) = work {
            parts.push(format!("SUM({})", cell_range(first, column, last, column)));
        }
        if let Some((first, last)) = time_off {
            parts.push(format!(
                "MIN(SUM({}),{})",
                cell_range(first, column, last, column),
                cell(layout.target_row, column)
            ));
        }
        if parts.is_empty() {
            "0".to_owned()
        } else {
            parts.join("+")
        }
    };
    let overtime = |column: ColNum| {
        format!(
            "{}-{}",
            cell(layout.total_row, column),
            cell(layout.target_row, column)
        )
    };
    let footer = [
        (layout.total_row, "report.row_total", &f.total),
        (layout.target_row, "report.row_target", &f.target),
        (overtime_row, "report.row_overtime", &f.overtime),
    ];
    for (row, label, formats) in footer {
        text(&mut sheet, row, 0, tr(lang, label), &f.footer_header)?;
        for i in 1..cols.len() + 2 {
            sheet.write_blank(row, col(i), &formats.normal)?;
        }
        let mut sum = 0;
        for (i, day) in data.days.iter().enumerate() {
            let column = col(first_date + i);
            let format = formats.get(looks[i]);
            if row == layout.target_row {
                sum += day.target;
                sheet.write_number_with_format(row, column, hours(day.target), format)?;
            } else if row == layout.total_row {
                sum += day.total();
                let value = hours(day.total());
                formula(
                    &mut sheet,
                    row,
                    column,
                    &day_total(column),
                    value,
                    Some(format),
                )?;
            } else {
                sum += day.overtime();
                let value = hours(day.overtime());
                formula(
                    &mut sheet,
                    row,
                    column,
                    &overtime(column),
                    value,
                    Some(format),
                )?;
            }
        }
        formula(
            &mut sheet,
            row,
            total_col,
            &row_sum(row),
            hours(sum),
            Some(&formats.normal),
        )?;
    }
    let mut row = overtime_row;

    if !data.not_counted.is_empty() {
        row += 3;
        text(
            &mut sheet,
            row,
            0,
            tr(lang, "report.not_counted_title"),
            &f.header.normal,
        )?;
        row += 1;
        header_row(&mut sheet, row)?;
        task_rows(&mut sheet, row, &data.not_counted, false)?;
    }

    sheet.set_column_width(0, 30)?;
    // Python set the account columns as the range (2, 1 + n). With no columns xlsxwriter
    // swapped (2, 1) to (1, 2), which left the profile column 15 wide.
    sheet.set_column_width(1, if cols.is_empty() { 15 } else { 20 })?;
    for i in 0..cols.len() {
        sheet.set_column_width(col(2 + i), 15)?;
    }
    sheet.set_column_width(col(cols.len() + 2), 10)?;
    for i in 0..data.days.len() {
        sheet.set_column_width(col(first_date + i), 12)?;
    }
    Ok((sheet, layout))
}

fn dashboard_sheets(
    data: &ReportData,
    layout: &Layout,
) -> Result<(Worksheet, Worksheet), XlsxError> {
    let lang = data.lang;
    let mut sheet = Worksheet::new();
    sheet.set_name("Dashboard")?;
    sheet.set_screen_gridlines(false);
    for (column, width) in [
        (0, 2),
        (1, 16),
        (2, 16),
        (3, 4),
        (4, 16),
        (5, 16),
        (6, 4),
        (7, 20),
    ] {
        sheet.set_column_width(column, width)?;
    }
    sheet.set_row_height(1, 28)?;
    sheet.set_row_height(3, 22)?;
    sheet.set_row_height(4, 28)?;

    let title = Format::new()
        .set_bold()
        .set_font_size(20)
        .set_font_color("#203764");
    let card_header = Format::new()
        .set_bold()
        .set_font_color("#666666")
        .set_background_color("#F2F2F2")
        .set_align(FormatAlign::Center)
        .set_border(FormatBorder::Thin);
    let card_value = Format::new()
        .set_bold()
        .set_font_size(18)
        .set_font_color("#203764")
        .set_background_color("#FFFFFF")
        .set_align(FormatAlign::Center)
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0.0");
    let period = data.period.label();
    sheet.merge_range(
        1,
        1,
        1,
        7,
        &tr_args(lang, "report.dashboard.title", &[("period", &period)]),
        &title,
    )?;
    let total = hours(data.total());
    let worked_days = data.days.iter().filter(|d| d.total() > 0).count().max(1);
    let total_cell = cell(4, 1);
    let day_totals = format!(
        "Data!{}",
        cell_range(
            layout.total_row,
            layout.dates.0,
            layout.total_row,
            layout.dates.1
        )
    );
    let cards = [
        (
            1,
            "report.dashboard.total_hours",
            layout.data(layout.total_row, layout.total_col),
            total,
        ),
        (
            4,
            "report.dashboard.avg_hours_day",
            format!("{total_cell}/MAX(1,COUNTIF({day_totals},\">0\"))"),
            total / worked_days as f64,
        ),
    ];
    for (column, label, text, value) in cards {
        sheet.merge_range(3, column, 3, column + 1, tr(lang, label), &card_header)?;
        sheet.merge_range(4, column, 4, column + 1, "", &card_value)?;
        formula(&mut sheet, 4, column, &text, value, Some(&card_value))?;
    }

    let mut chart_data = Worksheet::new();
    chart_data.set_name(CHART_DATA)?;
    chart_data.set_hidden(true);
    let slices = slice_rows(&mut chart_data, data, layout)?;
    let days = day_rows(&mut chart_data, data, layout)?;

    if slices > 0 {
        let mut doughnut = Chart::new(ChartType::Doughnut);
        let points: Vec<ChartPoint> = data
            .slices
            .iter()
            .map(|slice| match slice.label {
                SliceLabel::TimeOff(TimeOffKind::Vacation) => solid_point(VACATION_COLOR),
                SliceLabel::TimeOff(TimeOffKind::Sickness) => solid_point(SICKNESS_COLOR),
                _ => ChartPoint::new(),
            })
            .collect();
        doughnut
            .add_series()
            .set_name(tr(lang, "report.dashboard.hours_by_category"))
            .set_categories((CHART_DATA, 1, 0, slices, 0))
            .set_values((CHART_DATA, 1, 1, slices, 1))
            .set_data_label(
                ChartDataLabel::new()
                    .show_category_name()
                    .show_value()
                    .set_separator('\n')
                    .set_num_format("0.00"),
            )
            .set_points(&points);
        doughnut
            .title()
            .set_name(tr(lang, "report.dashboard.work_distribution"));
        doughnut.set_style(10).set_width(624).set_height(374);
        sheet.insert_chart(7, 1, &doughnut)?;
    }

    let mut bars = Chart::new(ChartType::ColumnStacked);
    let mut series = vec![
        ("report.dashboard.legend.work", Some(WORK_COLOR)),
        ("report.dashboard.legend.vacation", Some(VACATION_COLOR)),
        ("report.dashboard.legend.sickness", Some(SICKNESS_COLOR)),
    ];
    if data.has_other_time_off() {
        series.push(("report.dashboard.legend.time_off", None));
    }
    for (i, (label, color)) in series.into_iter().enumerate() {
        let column = col(4 + i);
        let added = bars
            .add_series()
            .set_name(tr(lang, label))
            .set_categories((CHART_DATA, 1, 3, days, 3))
            .set_values((CHART_DATA, 1, column, days, column));
        if let Some(color) = color {
            added.set_format(
                ChartFormat::new().set_solid_fill(ChartSolidFill::new().set_color(color)),
            );
        }
    }
    bars.title()
        .set_name(tr(lang, "report.dashboard.daily_trend"));
    bars.legend().set_position(ChartLegendPosition::Bottom);
    bars.x_axis()
        .set_name(tr(lang, "report.dashboard.day_of_month"));
    bars.y_axis().set_name(tr(lang, "report.dashboard.hours"));
    bars.set_style(10).set_width(1152).set_height(403);
    sheet.insert_chart(27, 1, &bars)?;
    Ok((sheet, chart_data))
}

fn solid_point(color: &str) -> ChartPoint {
    ChartPoint::new()
        .set_format(ChartFormat::new().set_solid_fill(ChartSolidFill::new().set_color(color)))
}

/// Python's `round(hours, 2)`: half to even on the exact value, as Rust formats.
fn round2(seconds: i64) -> f64 {
    format!("{:.2}", hours(seconds)).parse().expect("a float")
}

/// The doughnut's rows: label with its share, and hours. Returns the last row.
fn slice_rows(
    sheet: &mut Worksheet,
    data: &ReportData,
    layout: &Layout,
) -> Result<RowNum, XlsxError> {
    let lang = data.lang;
    sheet.write_string(0, 0, tr(lang, "report.dashboard.category"))?;
    sheet.write_string(0, 1, tr(lang, "report.dashboard.hours"))?;
    let total: i64 = data.slices.iter().map(|s| s.seconds).sum();
    let hours_column = cell_range(1, 1, data.slices.len() as RowNum, 1);
    let mut row = 0;
    for slice in &data.slices {
        row += 1;
        let label = slice.label.text(lang);
        let share = slice.seconds as f64 / total as f64 * 100.0;
        let text = format!(
            "\"{} (\"&FIXED({}/SUM({hours_column})*100,2)&\"%)\"",
            label.replace('"', "\"\""),
            cell(row, 1)
        );
        formula(sheet, row, 0, &text, format!("{label} ({share:.2}%)"), None)?;
        let rows: Vec<String> = data
            .counted
            .iter()
            .zip(&layout.counted)
            .filter(|(r, _)| r.slice_label() == slice.label)
            .map(|(_, &sheet_row)| layout.data(sheet_row, layout.total_col))
            .collect();
        let text = format!("ROUND({},2)", rows.join("+"));
        formula(sheet, row, 1, &text, round2(slice.seconds), None)?;
    }
    Ok(row)
}

/// The bars' rows: day label, then work and credited time off. Returns the last row.
fn day_rows(
    sheet: &mut Worksheet,
    data: &ReportData,
    layout: &Layout,
) -> Result<RowNum, XlsxError> {
    let lang = data.lang;
    let mut kinds = vec![TimeOffKind::Vacation, TimeOffKind::Sickness];
    let mut legend = vec![
        "report.dashboard.day",
        "report.dashboard.legend.work",
        "report.dashboard.legend.vacation",
        "report.dashboard.legend.sickness",
    ];
    if data.has_other_time_off() {
        kinds.push(TimeOffKind::Other);
        legend.push("report.dashboard.legend.time_off");
    }
    for (i, key) in legend.into_iter().enumerate() {
        sheet.write_string(0, col(3 + i), tr(lang, key))?;
    }
    let work = layout.span(data, false);
    let mut row = 0;
    for (i, day) in data.days.iter().enumerate() {
        row += 1;
        let column = layout.dates.0 + col(i);
        let label = format!("{}\n{}", weekday_name(day.date, lang), day.date.day());
        sheet.write_string(row, 3, label)?;
        match work {
            Some((first, last)) => {
                let text = format!(
                    "ROUND(SUM(Data!{}),2)",
                    cell_range(first, column, last, column)
                );
                formula(sheet, row, 4, &text, round2(day.work), None)?;
            }
            None => {
                sheet.write_number(row, 4, 0.0)?;
            }
        }
        for (j, kind) in kinds.iter().enumerate() {
            let value = round2(day.credited.get(*kind));
            match credited(data, layout, *kind, column) {
                Some(text) => formula(sheet, row, col(5 + j), &text, value, None)?,
                None => {
                    sheet.write_number(row, col(5 + j), value)?;
                }
            }
        }
    }
    Ok(row)
}

/// The hours of `kind` that count on the day in `column`, sickness first, as the model
/// credits them: what the kinds up to `kind` fill of the target, less what the kinds before
/// it fill. `None` when the month has no row of `kind`.
fn credited(
    data: &ReportData,
    layout: &Layout,
    kind: TimeOffKind,
    column: ColNum,
) -> Option<String> {
    layout.time_off_row(data, kind)?;
    let target = layout.data(layout.target_row, column);
    let filled = |kinds: &[TimeOffKind]| {
        let cells: Vec<String> = kinds
            .iter()
            .filter_map(|k| layout.time_off_row(data, *k))
            .map(|row| layout.data(row, column))
            .collect();
        // SUM, because MIN skips an empty cell where SUM counts it as 0.
        (!cells.is_empty()).then(|| format!("MIN(SUM({}),{target})", cells.join(",")))
    };
    let position = TimeOffKind::ALL.iter().position(|k| *k == kind)?;
    let upto = filled(&TimeOffKind::ALL[..=position])?;
    Some(match filled(&TimeOffKind::ALL[..position]) {
        Some(before) => format!("ROUND({upto}-{before},2)"),
        None => format!("ROUND({upto},2)"),
    })
}

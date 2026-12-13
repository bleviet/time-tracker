//! The detailed CSV: one line per day part, as `detailed_csv_report.txt` laid it out, with
//! RFC 4180 quoting (quirk 17).

use csv::{QuoteStyle, WriterBuilder};

use super::model::ReportData;
use super::text::{hms, py_round_repr};

pub fn detailed_csv(data: &ReportData) -> String {
    let mut header = vec!["Accounting Profile".to_owned()];
    header.extend(data.columns.iter().cloned());
    header.extend(
        ["Task", "Start Date", "Duration", "Hours", "Notes"]
            .iter()
            .map(|s| (*s).to_owned()),
    );
    let hours_column = header.len() - 2;

    let mut out = write(QuoteStyle::Necessary, [header.clone()]);
    out.extend(write(
        QuoteStyle::Always,
        data.lines.iter().map(|line| {
            let (name, attributes) = match &line.profile {
                Some(p) => (p.name.clone(), Some(&p.attributes)),
                None => (String::new(), None),
            };
            let mut record = vec![name];
            record.extend(data.columns.iter().map(|c| {
                attributes
                    .and_then(|a| a.get(c))
                    .cloned()
                    .unwrap_or_default()
            }));
            record.extend([
                line.task.clone(),
                line.start.format("%Y-%m-%d %H:%M:%S").to_string(),
                hms(line.seconds),
                py_round_repr(line.seconds as f64 / 3600.0, 2),
                line.notes.clone(),
            ]);
            record
        }),
    ));
    let total: i64 = data.lines.iter().map(|l| l.seconds).sum();
    let mut total_row = vec![String::new(); header.len()];
    total_row[0] = "Total".to_owned();
    total_row[hours_column] = py_round_repr(total as f64 / 3600.0, 2);
    out.extend(write(QuoteStyle::Necessary, [total_row]));
    // The template ends without a newline.
    out.pop();
    String::from_utf8(out).expect("UTF-8 fields stay UTF-8")
}

fn write(style: QuoteStyle, records: impl IntoIterator<Item = Vec<String>>) -> Vec<u8> {
    let mut writer = WriterBuilder::new()
        .quote_style(style)
        .from_writer(Vec::new());
    for record in records {
        writer.write_record(&record).expect("writing to memory");
    }
    writer.into_inner().expect("writing to memory")
}

//! The matrix CSV: `;`-separated, `\n` line ends, no BOM, as `AccountingMatrixService` wrote it.

use super::model::{ReportData, Row};
use super::text::{matrix_date, py_repr, qlocale_hours};
use crate::i18n::tr;

pub fn matrix_csv(data: &ReportData) -> String {
    let lang = data.lang;
    let mut out = Lines::default();
    let num = |seconds: i64| qlocale_hours(seconds, lang);
    let num_if_any = |seconds: i64| {
        if seconds > 0 {
            num(seconds)
        } else {
            String::new()
        }
    };
    let cols = &data.columns;

    let mut header = vec![
        tr(lang, "report.col_task").to_owned(),
        tr(lang, "report.col_profile").to_owned(),
    ];
    header.extend(cols.iter().cloned());
    header.push(tr(lang, "report.col_total").to_owned());
    header.extend(data.days.iter().map(|d| matrix_date(d.date, lang)));
    out.record(&header);

    let mut info = vec![tr(lang, "report.row_info").to_owned()];
    info.resize(cols.len() + 3, String::new());
    info.extend(data.days.iter().map(|d| d.info(lang)));
    out.record(&info);

    let rows = |out: &mut Lines, rows: &[Row]| {
        for row in rows {
            let (name, attributes) = match &row.profile {
                Some(p) => (p.name.clone(), Some(&p.attributes)),
                None => (String::new(), None),
            };
            let mut record = vec![row.tasks.clone(), name];
            record.extend(cols.iter().map(|c| {
                attributes
                    .and_then(|a| a.get(c))
                    .cloned()
                    .unwrap_or_default()
            }));
            record.push(num(row.total()));
            record.extend(row.seconds.iter().map(|s| num_if_any(*s)));
            out.record(&record);
        }
    };
    rows(&mut out, &data.counted);

    let footer = |label: &str, total: i64, cells: Vec<String>| {
        let mut record = vec![tr(lang, label).to_owned()];
        record.resize(cols.len() + 2, String::new());
        record.push(num(total));
        record.extend(cells);
        record
    };
    out.blank();
    out.record(&footer(
        "report.row_total",
        data.total(),
        data.days.iter().map(|d| num_if_any(d.total())).collect(),
    ));
    out.record(&footer(
        "report.row_target",
        data.days.iter().map(|d| d.target).sum(),
        data.days.iter().map(|d| num(d.target)).collect(),
    ));
    out.record(&footer(
        "report.row_overtime",
        data.days.iter().map(|d| d.overtime()).sum(),
        data.days.iter().map(|d| num(d.overtime())).collect(),
    ));
    if let Some(limit) = data.daily_limit
        && data.days.iter().any(|d| d.over_limit)
    {
        let note = format!("> {}h!", py_repr(limit));
        let mut record = vec![tr(lang, "report.row_compliance").to_owned()];
        record.resize(cols.len() + 3, String::new());
        record.extend(data.days.iter().map(|d| {
            if d.over_limit {
                note.clone()
            } else {
                String::new()
            }
        }));
        out.record(&record);
    }

    if !data.not_counted.is_empty() {
        out.blank();
        out.blank();
        out.record(&[tr(lang, "report.not_counted_title").to_owned()]);
        out.blank();
        out.record(&header);
        rows(&mut out, &data.not_counted);
    }
    out.finish()
}

/// CSV records as Python's `csv.writer(delimiter=';', lineterminator='\n')` writes them:
/// a field is quoted only when it holds `;`, `"`, or a line break.
#[derive(Default)]
struct Lines(Vec<u8>);

impl Lines {
    fn record(&mut self, fields: &[String]) {
        let mut writer = csv::WriterBuilder::new()
            .delimiter(b';')
            .buffer_capacity(1024)
            .from_writer(&mut self.0);
        writer.write_record(fields).expect("writing to memory");
        writer.flush().expect("writing to memory");
    }

    /// `writer.writerow([])`: an empty line. The `csv` crate would write `""`.
    fn blank(&mut self) {
        self.0.push(b'\n');
    }

    fn finish(self) -> String {
        String::from_utf8(self.0).expect("UTF-8 fields stay UTF-8")
    }
}

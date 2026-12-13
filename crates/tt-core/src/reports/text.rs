//! Number and date text as the Python reports wrote it: Qt's `QLocale` for the matrix CSV,
//! Python's `round()` and `repr()` for the detailed CSV and the chart data.

use chrono::{Datelike, NaiveDate};

use crate::i18n::{Lang, tr};

/// Hours of `seconds` as `QLocale::toString(hours, 'f', 1)` writes them in `lang`: the exact
/// binary value rounded half away from zero, thousands grouped, and a minus sign kept when a
/// negative value rounds to zero (`-0.0`).
pub fn qlocale_hours(seconds: i64, lang: Lang) -> String {
    qlocale_fixed1(seconds as f64 / 3600.0, lang)
}

fn qlocale_fixed1(value: f64, lang: Lang) -> String {
    // Forty more digits than kept show the exact binary value of any number a report holds,
    // so the digit after the kept one decides the rounding, ties included.
    let exact = format!("{:.41}", value.abs());
    let (whole, fraction) = exact.split_once('.').expect("fixed-point text");
    let mut tenths: u128 = format!("{whole}{}", &fraction[..1])
        .parse()
        .expect("digits");
    if fraction.as_bytes()[1] >= b'5' {
        tenths += 1;
    }
    let (group, point) = match lang {
        Lang::En => (',', '.'),
        Lang::De => ('.', ','),
    };
    let whole = (tenths / 10).to_string();
    let mut out = String::with_capacity(whole.len() + whole.len() / 3 + 3);
    if value < 0.0 {
        out.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(group);
        }
        out.push(digit);
    }
    out.push(point);
    out.push(char::from(b'0' + (tenths % 10) as u8));
    out
}

/// Python's `repr(round(value, digits))`: rounded half to even on the exact binary value,
/// then the shortest text that reads back as the same float, with `.0` on whole numbers.
pub fn py_round_repr(value: f64, digits: usize) -> String {
    let rounded: f64 = format!("{value:.digits$}").parse().expect("a float");
    py_repr(rounded)
}

/// Python's `repr(float)` for the values a report holds (no exponent form).
pub fn py_repr(value: f64) -> String {
    let text = value.to_string();
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// `HH:MM:SS`, hours unbounded.
pub fn hms(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

const QT_DAYS: [[&str; 7]; 2] = [
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."],
];
const QT_MONTHS: [[&str; 12]; 2] = [
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.",
        "Dez.",
    ],
];

fn lang_index(lang: Lang) -> usize {
    match lang {
        Lang::En => 0,
        Lang::De => 1,
    }
}

/// A matrix column header: `QLocale` with `ddd, MMM dd, yy` (English) or `ddd, dd. MMM yy`
/// (German), from Qt 6.10's locale data.
pub fn matrix_date(date: NaiveDate, lang: Lang) -> String {
    let i = lang_index(lang);
    let day = QT_DAYS[i][date.weekday().num_days_from_monday() as usize];
    let month = QT_MONTHS[i][date.month0() as usize];
    let (dd, yy) = (date.day(), date.year().rem_euclid(100));
    match lang {
        Lang::En => format!("{day}, {month} {dd:02}, {yy:02}"),
        Lang::De => format!("{day}, {dd:02}. {month} {yy:02}"),
    }
}

const WEEKDAY_KEYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const MONTH_KEYS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// The short day name from the i18n tables (`weekday.short.*`).
pub fn weekday_name(date: NaiveDate, lang: Lang) -> String {
    let key = WEEKDAY_KEYS[date.weekday().num_days_from_monday() as usize];
    tr(lang, &format!("weekday.short.{key}")).to_owned()
}

/// An Excel column header: `%a, %d. %b` with names from the i18n tables (quirk 6).
pub fn excel_date(date: NaiveDate, lang: Lang) -> String {
    let key = format!("month.short.{}", MONTH_KEYS[date.month0() as usize]);
    let month = tr(lang, &key);
    format!("{}, {:02}. {month}", weekday_name(date, lang), date.day())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(hours: f64) -> i64 {
        (hours * 3600.0).round() as i64
    }

    #[test]
    fn qlocale_rounds_the_binary_value_half_away_from_zero() {
        // Expected text from PySide6 6.10.1 QLocale(English|German).toString(v, 'f', 1).
        let cases = [
            (9.25, "9.3", "9,3"),
            (0.25, "0.3", "0,3"),
            (0.35, "0.3", "0,3"),
            (0.05, "0.1", "0,1"),
            (0.15, "0.1", "0,1"),
            (-0.25, "-0.3", "-0,3"),
            (-0.04, "-0.0", "-0,0"),
            (-0.0, "0.0", "0,0"),
            (0.0, "0.0", "0,0"),
            (1234.5, "1,234.5", "1.234,5"),
            (-1234.56, "-1,234.6", "-1.234,6"),
            (1_234_567.25, "1,234,567.3", "1.234.567,3"),
            (999.95, "1,000.0", "1.000,0"),
            (7.45, "7.5", "7,5"),
            (2.675, "2.7", "2,7"),
        ];
        for (value, en, de) in cases {
            assert_eq!(qlocale_fixed1(value, Lang::En), en, "{value}");
            assert_eq!(qlocale_fixed1(value, Lang::De), de, "{value}");
        }
        assert_eq!(qlocale_hours(h(9.25), Lang::En), "9.3");
        assert_eq!(qlocale_hours(1260, Lang::En), "0.3"); // 0.35 h is below 0.35 in binary
        assert_eq!(qlocale_hours(-h(16.25), Lang::De), "-16,3");
    }

    #[test]
    fn python_round_and_repr() {
        // Expected text from CPython 3: repr(round(v, 2)).
        let cases = [
            (4.0, "4.0"),
            (0.125, "0.12"),
            (0.375, "0.38"),
            (13800.0 / 3600.0, "3.83"),
            (3540.0 / 3600.0, "0.98"),
            (194.833_333, "194.83"),
            (2.675, "2.67"),
            (-0.0, "-0.0"),
            (1e6, "1000000.0"),
        ];
        for (value, text) in cases {
            assert_eq!(py_round_repr(value, 2), text, "{value}");
        }
        assert_eq!(py_repr(9.5), "9.5");
        assert_eq!(py_repr(10.0), "10.0");
    }

    #[test]
    fn dates_in_both_languages() {
        let day = |text: &str| text.parse::<NaiveDate>().unwrap();
        // Expected text from PySide6 6.10.1 QLocale, and strftime under en_US.
        assert_eq!(matrix_date(day("2026-03-01"), Lang::En), "Sun, Mar 01, 26");
        assert_eq!(matrix_date(day("2026-03-01"), Lang::De), "So., 01. März 26");
        assert_eq!(
            matrix_date(day("2026-09-01"), Lang::De),
            "Di., 01. Sept. 26"
        );
        assert_eq!(matrix_date(day("2026-06-01"), Lang::De), "Mo., 01. Juni 26");
        assert_eq!(excel_date(day("2026-04-01"), Lang::En), "Wed, 01. Apr");
        assert_eq!(excel_date(day("2026-03-01"), Lang::De), "So, 01. Mär");
        assert_eq!(excel_date(day("2026-10-01"), Lang::De), "Do, 01. Okt");
        assert_eq!(hms(13_800), "03:50:00");
        assert_eq!(hms(360_061), "100:01:01");
    }
}

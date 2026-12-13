//! The monthly reports: the matrix CSV, the detailed CSV, and the Excel workbook.
//!
//! Each is written from one [`ReportData`], built by [`ReportData::build`] from the month's
//! entries cut into days by [`crate::days`], the calendar, the accounting profiles, and the
//! report configuration. The rules are in `tests/golden/DEVIATIONS.md` "Reports".
//!
//! ```text
//! let (from, to) = period.utc_range(zone);
//! let data = ReportData::build(&ReportInput { period, tasks, entries, .. });
//! let bytes = ReportKind::Excel.write(&data)?;
//! ```

mod config;
mod detailed;
mod excel;
mod matrix;
mod model;
mod period;
#[cfg(test)]
mod tests;
mod text;

pub use config::{ReportConfig, ReportOptions, TimeOffConfig, TimeOffDays, TimeOffKind};
pub use detailed::detailed_csv;
pub use excel::excel;
pub use matrix::matrix_csv;
pub use model::{
    Day, EntryLine, Profile, ReportData, ReportInput, Row, Slice, SliceLabel, TimeOff,
};
pub use period::{PeriodError, YearMonth};
pub use rust_xlsxwriter::XlsxError;

/// The three reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportKind {
    Matrix,
    Detailed,
    Excel,
}

impl ReportKind {
    pub const ALL: [ReportKind; 3] = [ReportKind::Matrix, ReportKind::Detailed, ReportKind::Excel];

    pub fn code(self) -> &'static str {
        match self {
            ReportKind::Matrix => "matrix",
            ReportKind::Detailed => "detailed",
            ReportKind::Excel => "excel",
        }
    }

    pub fn from_code(code: &str) -> Option<ReportKind> {
        ReportKind::ALL.into_iter().find(|kind| kind.code() == code)
    }

    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            ReportKind::Matrix | ReportKind::Detailed => "csv",
            ReportKind::Excel => "xlsx",
        }
    }

    /// The report's file content. CSV text is UTF-8 without a BOM.
    pub fn write(self, data: &ReportData) -> Result<Vec<u8>, XlsxError> {
        match self {
            ReportKind::Matrix => Ok(matrix_csv(data).into_bytes()),
            ReportKind::Detailed => Ok(detailed_csv(data).into_bytes()),
            ReportKind::Excel => excel(data),
        }
    }
}

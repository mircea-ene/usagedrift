//! Stored totals to one value per number, project and day.

use crate::detect;
use crate::model::{Counts, Day, Metric, Number, Row};

/// A project's day needs this many calls to count.
pub const MIN_CALLS: u64 = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub days: Vec<Day>,
    /// `input.series` is in the order of `Number::ALL`.
    pub input: detect::Input,
}

pub fn build(rows: &[Row]) -> Series {
    todo!()
}

/// The plain value, without the minimum number of calls.
pub fn value(metric: Metric, counts: &Counts) -> Option<f64> {
    todo!()
}

pub fn cells_by_setup(rows: &[Row], number: Number, days: &[Day]) -> Vec<detect::Cell> {
    todo!()
}

/// The plain average over all rows.
pub fn average(rows: &[Row], number: Number) -> Option<f64> {
    todo!()
}

//! Output as plain text.

use super::{Report, Warning};
use crate::model::Period;
use crate::versions::VersionRow;

pub fn report(r: &Report) -> String {
    todo!()
}

pub fn versions(period: Period, rows: &[VersionRow]) -> String {
    todo!()
}

/// An empty string without warnings.
pub fn warnings(w: &[Warning]) -> String {
    todo!()
}

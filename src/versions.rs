//! Averages per version.

use crate::model::{Counts, Data, Role};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VersionRow {
    pub role: Role,
    pub version: String,
    pub sessions: u64,
    pub counts: Counts,
}

pub fn table(data: &Data) -> Vec<VersionRow> {
    todo!()
}

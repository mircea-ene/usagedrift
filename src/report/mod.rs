//! Assembles the report.

use crate::context::{Aspect, Change, SameSetup};
use crate::detect::Settings;
use crate::model::{Data, Day, Number, Period};
use verdict::{Reason, Status};

pub mod json;
pub mod text;
pub mod verdict;

#[derive(Debug, Clone, PartialEq)]
pub struct Jump {
    pub since: Day,
    pub range: (Day, Day),
    /// A factor, or a difference for the share.
    pub size: f64,
    pub strength: f64,
    pub before: f64,
    pub after: f64,
    /// Its size is a factor or difference, like `size`.
    pub same_setup: SameSetup,
    pub changes: Vec<Change>,
    pub unchanged: Vec<Aspect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub number: Number,
    pub status: Status,
    pub reasons: Vec<Reason>,
    pub active_days: usize,
    pub judged_until: Option<Day>,
    pub jump: Option<Jump>,
}

/// Prompts per active day before and since a day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Work {
    pub since: Day,
    pub before: Option<f64>,
    pub after: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Warning {
    Unreadable {
        count: u64,
        total: u64,
        /// Version, field and count.
        details: Vec<(Option<String>, String, u64)>,
    },
    SharedIds(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub period: Period,
    pub active_days: usize,
    pub sessions: u64,
    pub calls: u64,
    pub items: Vec<Item>,
    pub work: Option<Work>,
    pub warnings: Vec<Warning>,
}

pub fn build(data: &Data, period: Period, shared_ids: u64, settings: &Settings) -> Report {
    todo!()
}

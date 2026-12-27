//! Status rules.

use crate::detect::Finding;
use crate::model::Metric;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    Confirmed,
    NotConfirmed,
    NoLargeChange,
    NotEnoughData,
}

/// Why a jump is not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    FewDays { have: usize },
    Chance,
    OneProject,
    Waves,
    Unreadable,
}

pub fn verdict(
    metric: Metric,
    finding: &Finding,
    too_many_unreadable: bool,
) -> (Status, Vec<Reason>) {
    todo!()
}

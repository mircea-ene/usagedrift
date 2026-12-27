//! Status rules.

use crate::detect::{Bounds, FULL_DAYS, Finding};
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
    let beats_chance = finding.candidate.is_some_and(|c| c.beats_chance);
    let reasons = reasons(finding, too_many_unreadable);

    if beats_chance && reasons.is_empty() {
        (Status::Confirmed, reasons)
    } else if beats_chance {
        (Status::NotConfirmed, reasons)
    } else if !too_many_unreadable && finding.bounds.is_some_and(|b| rules_out(metric, b)) {
        (Status::NoLargeChange, Vec::new())
    } else if finding.candidate.is_some_and(|c| is_large(metric, c.size)) {
        (Status::NotConfirmed, reasons)
    } else {
        (Status::NotEnoughData, Vec::new())
    }
}

/// The conditions of a confirmed jump that the finding fails.
fn reasons(finding: &Finding, too_many_unreadable: bool) -> Vec<Reason> {
    let candidate = finding.candidate;
    let few_days = finding.active_days < FULL_DAYS;
    [
        few_days.then_some(Reason::FewDays {
            have: finding.active_days,
        }),
        // The test is not meant for so few days.
        (!few_days && candidate.is_some_and(|c| !c.beats_chance)).then_some(Reason::Chance),
        candidate
            .is_some_and(|c| !c.two_groups)
            .then_some(Reason::OneProject),
        candidate
            .is_some_and(|c| !c.steady)
            .then_some(Reason::Waves),
        too_many_unreadable.then_some(Reason::Unreadable),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The share is a difference, every other number a logarithm of a factor.
fn rules_out(metric: Metric, bounds: Bounds) -> bool {
    match metric {
        Metric::HourShare => bounds.low > -0.25 && bounds.high < 0.25,
        _ => bounds.high < 2.0_f64.ln(),
    }
}

fn is_large(metric: Metric, size: f64) -> bool {
    let limit = match metric {
        Metric::HourShare => 0.10,
        _ => 1.25_f64.ln(),
    };
    size.abs() >= limit
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use super::*;
    use crate::detect::Candidate;

    const SHARE: Metric = Metric::HourShare;
    const WRITES: Metric = Metric::CacheWrites;

    /// Passes every condition.
    fn candidate(size: f64) -> Candidate {
        Candidate {
            first_after: 30,
            range: (28, 32),
            size,
            strength: 5.0,
            beats_chance: true,
            two_groups: true,
            steady: true,
        }
    }

    fn by_chance(size: f64) -> Candidate {
        Candidate {
            beats_chance: false,
            ..candidate(size)
        }
    }

    fn bounds(low: f64, high: f64) -> Bounds {
        Bounds {
            low,
            high,
            first_day: 9,
            last_day: 55,
        }
    }

    fn finding(candidate: Option<Candidate>, bounds: Option<Bounds>) -> Finding {
        Finding {
            active_days: FULL_DAYS,
            candidate,
            bounds,
        }
    }

    fn status(metric: Metric, finding: &Finding) -> Status {
        verdict(metric, finding, false).0
    }

    #[test]
    fn a_jump_that_passes_every_condition_is_confirmed() {
        let finding = finding(Some(candidate(LN_2)), None);
        assert_eq!(
            verdict(WRITES, &finding, false),
            (Status::Confirmed, vec![])
        );
    }

    #[test]
    fn a_drop_is_confirmed_like_a_rise() {
        let finding = finding(Some(candidate(-LN_2)), None);
        assert_eq!(status(WRITES, &finding), Status::Confirmed);
    }

    #[test]
    fn a_jump_beyond_chance_that_fails_another_condition_is_not_confirmed() {
        let one_project = Candidate {
            two_groups: false,
            ..candidate(LN_2)
        };
        let waves = Candidate {
            steady: false,
            ..candidate(LN_2)
        };
        for (candidate, reason) in [(one_project, Reason::OneProject), (waves, Reason::Waves)] {
            assert_eq!(
                verdict(WRITES, &finding(Some(candidate), None), false),
                (Status::NotConfirmed, vec![reason])
            );
        }
    }

    #[test]
    fn a_jump_beyond_chance_comes_before_a_ruled_out_rise() {
        let candidate = Candidate {
            two_groups: false,
            ..candidate(0.3)
        };
        let finding = finding(Some(candidate), Some(bounds(0.1, 0.5)));
        assert_eq!(status(WRITES, &finding), Status::NotConfirmed);
    }

    #[test]
    fn a_ruled_out_rise_is_no_large_change() {
        for candidate in [None, Some(by_chance(1.6_f64.ln()))] {
            let finding = finding(candidate, Some(bounds(-2.0, 0.69)));
            assert_eq!(
                verdict(WRITES, &finding, false),
                (Status::NoLargeChange, vec![])
            );
        }
    }

    #[test]
    fn a_rise_of_two_times_that_still_fits_is_not_ruled_out() {
        let finding = finding(None, Some(bounds(0.0, LN_2)));
        assert_eq!(status(WRITES, &finding), Status::NotEnoughData);
    }

    #[test]
    fn the_share_rules_out_25_points_in_both_directions() {
        for (low, high, expected) in [
            (-0.24, 0.24, Status::NoLargeChange),
            (-0.26, 0.1, Status::NotEnoughData),
            (-0.25, 0.1, Status::NotEnoughData),
            (-0.1, 0.25, Status::NotEnoughData),
        ] {
            let finding = finding(None, Some(bounds(low, high)));
            assert_eq!(status(SHARE, &finding), expected, "{low} {high}");
        }
    }

    #[test]
    fn a_large_enough_jump_by_chance_is_not_confirmed() {
        for (metric, size) in [
            (WRITES, 1.25_f64.ln()),
            (WRITES, -(1.25_f64.ln())),
            (SHARE, 0.10),
            (SHARE, -0.10),
        ] {
            assert_eq!(
                verdict(metric, &finding(Some(by_chance(size)), None), false),
                (Status::NotConfirmed, vec![Reason::Chance]),
                "{size}"
            );
        }
    }

    #[test]
    fn everything_else_is_not_enough_data() {
        for (metric, candidate) in [
            (WRITES, None),
            (WRITES, Some(by_chance(0.22))),
            (SHARE, Some(by_chance(0.09))),
        ] {
            assert_eq!(
                verdict(metric, &finding(candidate, None), false),
                (Status::NotEnoughData, vec![])
            );
        }
    }

    #[test]
    fn too_few_days_replace_chance_as_a_reason() {
        let finding = Finding {
            active_days: 59,
            ..finding(Some(by_chance(LN_2)), None)
        };
        assert_eq!(
            verdict(WRITES, &finding, false),
            (Status::NotConfirmed, vec![Reason::FewDays { have: 59 }])
        );
    }

    #[test]
    fn a_jump_beyond_chance_needs_60_active_days() {
        let finding = Finding {
            active_days: 59,
            ..finding(Some(candidate(LN_2)), None)
        };
        assert_eq!(
            verdict(WRITES, &finding, false),
            (Status::NotConfirmed, vec![Reason::FewDays { have: 59 }])
        );
    }

    #[test]
    fn reasons_keep_the_order_of_the_enum() {
        let candidate = Candidate {
            two_groups: false,
            steady: false,
            ..by_chance(LN_2)
        };
        assert_eq!(
            verdict(WRITES, &finding(Some(candidate), None), true).1,
            [
                Reason::Chance,
                Reason::OneProject,
                Reason::Waves,
                Reason::Unreadable
            ]
        );
    }

    #[test]
    fn too_many_unreadable_responses_block_every_verdict() {
        let confirmable = finding(Some(candidate(LN_2)), None);
        assert_eq!(
            verdict(WRITES, &confirmable, true),
            (Status::NotConfirmed, vec![Reason::Unreadable])
        );
        let ruled_out = finding(None, Some(bounds(0.0, 0.1)));
        assert_eq!(
            verdict(WRITES, &ruled_out, true),
            (Status::NotEnoughData, vec![])
        );
    }
}

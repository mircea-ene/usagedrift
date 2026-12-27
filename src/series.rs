//! Stored totals to one value per number, project and day.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::LN_2;

use crate::detect::{self, Limits};
use crate::model::{Counts, Day, Metric, Number, Row};

/// A project's day needs this many calls to count.
pub const MIN_CALLS: u64 = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub days: Vec<Day>,
    /// `input.series` is in the order of `Number::ALL`.
    pub input: detect::Input,
}

impl Series {
    /// The last active day of a number before the day with this position.
    pub fn last_active_day(&self, number: Number, before: usize) -> Option<Day> {
        let (_, cells) = Number::ALL
            .iter()
            .zip(&self.input.series)
            .find(|(other, _)| **other == number)?;
        let days = cells.iter().map(|cell| cell.day);
        let last = days.filter(|&day| day < before).max()?;
        Some(self.days[last])
    }
}

pub fn build(rows: &[Row]) -> Series {
    let values = Number::ALL.map(|number| daily(rows, number, |row| row.project));
    let days: Vec<Day> = values
        .iter()
        .flatten()
        .map(|&(day, ..)| day)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let series = values.iter().map(|values| cells(values, &days)).collect();
    Series {
        input: detect::Input {
            days: days.len(),
            series,
            limits: Number::ALL.map(|number| limits(number.metric)).to_vec(),
        },
        days,
    }
}

/// The changes that must be ruled out before the report says that a number did
/// not change much: a rise of 2 times, or 25 points in both directions for the share.
pub fn limits(metric: Metric) -> Limits {
    match metric {
        Metric::HourShare => Limits {
            low: -0.25,
            high: 0.25,
        },
        _ => Limits {
            low: f64::NEG_INFINITY,
            high: LN_2,
        },
    }
}

/// The plain value, without the minimum number of calls.
pub fn value(metric: Metric, counts: &Counts) -> Option<f64> {
    let (total, divisor) = match metric {
        Metric::CacheWrites => (counts.writes, counts.calls),
        Metric::CacheReads => (counts.reads, counts.calls),
        Metric::Output => (counts.output, counts.calls),
        Metric::CallsPerPrompt => (counts.calls, counts.prompts),
        Metric::HourShare => (counts.hour_writes, counts.writes),
    };
    (divisor > 0).then_some(total as f64 / divisor as f64)
}

pub fn cells_by_setup(rows: &[Row], number: Number, days: &[Day]) -> Vec<detect::Cell> {
    let values = daily(rows, number, |row| {
        (row.project, &row.setup.model, &row.setup.effort)
    });
    cells(&values, days)
}

/// The plain average over all rows.
pub fn average<'a>(rows: impl IntoIterator<Item = &'a Row>, number: Number) -> Option<f64> {
    let mut total = Counts::default();
    for row in rows {
        if row.id.role() == number.role {
            total += row.counts;
        }
    }
    value(number.metric, &total)
}

/// The value on the test scale for each day and group of one number.
fn daily<'a, K: Ord>(
    rows: &'a [Row],
    number: Number,
    group: impl Fn(&'a Row) -> K,
) -> Vec<(Day, usize, f64)> {
    // Taken from all rows, so that a group has the same position in every number.
    let groups: Vec<K> = rows
        .iter()
        .map(&group)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut totals: BTreeMap<(Day, usize), Counts> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.id.role() == number.role) {
        let position = groups.partition_point(|other| *other < group(row));
        *totals.entry((row.day, position)).or_default() += row.counts;
    }
    totals
        .into_iter()
        .filter(|(_, counts)| counts.calls >= MIN_CALLS)
        .filter_map(|((day, group), counts)| {
            let plain = value(number.metric, &counts)?;
            let y = match number.metric {
                Metric::CacheWrites | Metric::CacheReads | Metric::Output => plain.ln_1p(),
                Metric::CallsPerPrompt => plain.ln(),
                Metric::HourShare => plain,
            };
            Some((day, group, y))
        })
        .collect()
}

/// Days that are not in the sorted list are left out.
fn cells(values: &[(Day, usize, f64)], days: &[Day]) -> Vec<detect::Cell> {
    values
        .iter()
        .filter_map(|&(day, group, y)| {
            let day = days.binary_search(&day).ok()?;
            Some(detect::Cell { day, group, y })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{ConversationId, Role, Setup};

    const WRITES: Number = main(Metric::CacheWrites);

    const fn main(metric: Metric) -> Number {
        Number {
            role: Role::Main,
            metric,
        }
    }

    fn row(day: i8, project: i64, calls: u64, writes: u64) -> Row {
        Row {
            id: ConversationId {
                session: "s".into(),
                agent: None,
            },
            day: date(2026, 1, day),
            project,
            setup: Setup {
                version: "1.0.0".into(),
                model: "model-a".into(),
                effort: None,
                entry_point: None,
            },
            counts: Counts {
                calls,
                writes,
                ..Counts::default()
            },
        }
    }

    fn cell(day: usize, group: usize, y: f64) -> detect::Cell {
        detect::Cell { day, group, y }
    }

    fn cells(series: &Series, number: Number) -> &[detect::Cell] {
        let index = Number::ALL.iter().position(|n| *n == number).unwrap();
        &series.input.series[index]
    }

    #[test]
    fn sessions_of_a_day_and_project_are_added_before_dividing() {
        let mut other = row(1, 7, 30, 900);
        other.id.session = "t".into();
        let series = build(&[row(1, 7, 10, 100), other]);

        assert_eq!(cells(&series, WRITES), [cell(0, 0, 25.0_f64.ln_1p())]);
    }

    #[test]
    fn a_cell_needs_five_calls() {
        let series = build(&[row(1, 1, 4, 40), row(2, 1, 5, 50)]);

        assert_eq!(series.days, [date(2026, 1, 2)]);
        assert_eq!(cells(&series, WRITES), [cell(0, 0, 10.0_f64.ln_1p())]);
    }

    #[test]
    fn the_last_active_day_is_that_of_the_number() {
        let mut agent = row(3, 1, 9, 90);
        agent.id.agent = Some("a".into());
        // Too few calls on 2 January. Only a subagent works on 3 January.
        let series = build(&[row(1, 1, 9, 90), row(2, 1, 4, 40), agent, row(4, 1, 9, 90)]);
        assert_eq!(series.days.len(), 3);

        assert_eq!(series.last_active_day(WRITES, 2), Some(date(2026, 1, 1)));
        assert_eq!(series.last_active_day(WRITES, 3), Some(date(2026, 1, 4)));
        assert_eq!(series.last_active_day(WRITES, 0), None);
    }

    #[test]
    fn each_metric_has_its_test_scale() {
        let mut rows = [row(1, 1, 10, 200)];
        rows[0].counts.reads = 300;
        rows[0].counts.output = 400;
        rows[0].counts.prompts = 4;
        rows[0].counts.hour_writes = 50;
        let series = build(&rows);

        for (metric, y) in [
            (Metric::CacheWrites, 20.0_f64.ln_1p()),
            (Metric::CacheReads, 30.0_f64.ln_1p()),
            (Metric::Output, 40.0_f64.ln_1p()),
            (Metric::CallsPerPrompt, 2.5_f64.ln()),
            (Metric::HourShare, 0.25),
        ] {
            assert_eq!(cells(&series, main(metric)), [cell(0, 0, y)], "{metric:?}");
        }
    }

    #[test]
    fn a_number_without_a_divisor_has_no_cell() {
        let series = build(&[row(1, 1, 10, 0)]);

        assert_eq!(cells(&series, main(Metric::CallsPerPrompt)), []);
        assert_eq!(cells(&series, main(Metric::HourShare)), []);
        assert_eq!(cells(&series, WRITES), [cell(0, 0, 0.0)]);
    }

    #[test]
    fn main_and_subagent_rows_stay_apart() {
        let mut sub = row(1, 1, 10, 900);
        sub.id.agent = Some("a".into());
        let series = build(&[row(1, 1, 10, 100), sub]);

        let subagent = Number {
            role: Role::Subagent,
            ..WRITES
        };
        assert_eq!(cells(&series, WRITES), [cell(0, 0, 10.0_f64.ln_1p())]);
        assert_eq!(cells(&series, subagent), [cell(0, 0, 90.0_f64.ln_1p())]);
    }

    #[test]
    fn days_are_the_sorted_union_and_groups_are_sorted_projects() {
        let mut sub = row(2, 3, 5, 0);
        sub.id.agent = Some("a".into());
        let series = build(&[row(3, 9, 5, 0), sub, row(1, 9, 5, 0)]);

        assert_eq!(
            series.days,
            [date(2026, 1, 1), date(2026, 1, 2), date(2026, 1, 3)]
        );
        assert_eq!(series.input.days, 3);
        assert_eq!(series.input.series.len(), Number::ALL.len());
        assert_eq!(
            series.input.limits,
            Number::ALL.map(|number| limits(number.metric))
        );
        assert_eq!(cells(&series, WRITES), [cell(0, 1, 0.0), cell(2, 1, 0.0)]);
    }

    #[test]
    fn setups_are_apart_by_model_and_effort_but_not_version() {
        let mut newer = row(1, 1, 3, 30);
        newer.setup.version = "2.0.0".into();
        newer.setup.entry_point = Some("cli".into());
        let mut model = row(1, 1, 5, 100);
        model.setup.model = "model-b".into();
        let mut effort = row(1, 1, 5, 150);
        effort.setup.effort = Some("high".into());
        let rows = [row(1, 1, 2, 20), newer, model, effort];

        assert_eq!(
            cells_by_setup(&rows, WRITES, &[date(2026, 1, 1)]),
            [
                cell(0, 0, 10.0_f64.ln_1p()),
                cell(0, 1, 30.0_f64.ln_1p()),
                cell(0, 2, 20.0_f64.ln_1p()),
            ]
        );
    }

    #[test]
    fn a_row_on_a_day_outside_the_list_is_left_out() {
        let rows = [row(1, 1, 5, 0), row(2, 1, 5, 0)];

        assert_eq!(
            cells_by_setup(&rows, WRITES, &[date(2026, 1, 2)]),
            [cell(0, 0, 0.0)]
        );
    }

    #[test]
    fn average_is_the_total_of_one_role_divided_once() {
        let mut sub = row(1, 1, 10, 9000);
        sub.id.agent = Some("a".into());
        let rows = [row(1, 1, 10, 100), row(2, 2, 30, 900), sub];

        assert_eq!(average(&rows, WRITES), Some(25.0));
        assert_eq!(average(&rows, main(Metric::CallsPerPrompt)), None);
        assert_eq!(average(&[], WRITES), None);
    }

    #[test]
    fn value_ignores_the_minimum_number_of_calls() {
        let counts = row(1, 1, 2, 30).counts;

        assert_eq!(value(Metric::CacheWrites, &counts), Some(15.0));
        assert_eq!(value(Metric::CacheWrites, &Counts::default()), None);
    }
}

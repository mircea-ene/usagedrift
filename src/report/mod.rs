//! Assembles the report.

use std::collections::{BTreeMap, BTreeSet};

use jiff::ToSpan;

use crate::context::{self, Aspect, Change, SameSetup, Unknown};
use crate::detect::{self, Candidate, Settings};
use crate::model::{Data, Day, Metric, Number, Period, Problem, Role, Row, Unreadable};
use crate::series::{self, Series};
use verdict::{Reason, Status, verdict};

pub mod json;
#[cfg(test)]
mod samples;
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
    pub unknown: Vec<Unknown>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub number: Number,
    pub status: Status,
    pub reasons: Vec<Reason>,
    pub active_days: usize,
    /// The first and last day between which a large change is ruled out.
    pub judged: Option<(Day, Day)>,
    /// Whether it is ruled out in every project with enough active days, or only
    /// over all projects together. `None` if it is not ruled out.
    pub every_project: Option<bool>,
    pub jump: Option<Jump>,
}

/// Prompts per active day before and since a day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Work {
    pub since: Day,
    pub before: Option<f64>,
    pub after: Option<f64>,
}

/// Unreadable responses with the same version, field and problem.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnreadableDetail {
    pub version: Option<String>,
    pub field: String,
    pub problem: Problem,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Warning {
    Unreadable {
        count: u64,
        total: u64,
        details: Vec<UnreadableDetail>,
    },
    SharedIds(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub period: Period,
    pub active_days: usize,
    pub sessions: u64,
    pub calls: u64,
    /// Whether all calls belong to one project.
    pub one_project: bool,
    pub items: Vec<Item>,
    pub work: Option<Work>,
    pub warnings: Vec<Warning>,
}

/// Days up to the end of the period whose work is compared with the days before.
const RECENT_DAYS: i64 = 14;

pub fn build(data: &Data, period: Period, shared_ids: u64, settings: &Settings) -> Report {
    let calls = data.calls();
    let unreadable = data.unreadable_count();
    // More than 5% of all responses, readable or not.
    let too_many_unreadable = 20 * unreadable > calls + unreadable;

    let series = series::build(&data.rows);
    let findings = detect::analyze(&series.input, settings);
    let items = Number::ALL
        .into_iter()
        .zip(findings)
        .map(|(number, finding)| {
            let (status, reasons) = verdict(number.metric, &finding, too_many_unreadable);
            let is_ruled_out = status == Status::NoLargeChange;
            let judged = finding
                .every_group
                .or(finding.bounds.map(|b| (b.first_day, b.last_day)))
                .filter(|_| is_ruled_out)
                .map(|(first, last)| (series.days[first], series.days[last]));
            let jump = finding
                .candidate
                .filter(|_| matches!(status, Status::Confirmed | Status::NotConfirmed))
                .map(|candidate| jump(data, number, &series, candidate));
            Item {
                number,
                status,
                reasons,
                active_days: finding.active_days,
                judged,
                every_project: is_ruled_out.then_some(finding.every_group.is_some()),
                jump,
            }
        })
        .collect();

    let responses = || data.rows.iter().filter(|row| row.counts.calls > 0);
    let sessions: BTreeSet<&str> = responses().map(|row| row.id.session.as_str()).collect();
    let active: BTreeSet<Day> = responses().map(|row| row.day).collect();
    let projects: BTreeSet<i64> = responses().map(|row| row.project).collect();
    Report {
        period,
        active_days: active.len(),
        sessions: sessions.len() as u64,
        calls,
        one_project: projects.len() == 1,
        work: Some(work(&data.rows, &active, period.until)),
        items,
        warnings: warnings(data, shared_ids),
    }
}

/// What the user should know about the logs of a period.
pub fn warnings(data: &Data, shared_ids: u64) -> Vec<Warning> {
    let unreadable = data.unreadable_count();
    let mut warnings = Vec::new();
    if unreadable > 0 {
        warnings.push(Warning::Unreadable {
            count: unreadable,
            total: data.calls() + unreadable,
            details: details(&data.unreadable),
        });
    }
    if shared_ids > 0 {
        warnings.push(Warning::SharedIds(shared_ids));
    }
    warnings
}

fn jump(data: &Data, number: Number, series: &Series, candidate: Candidate) -> Jump {
    let since = series.days[candidate.first_after];
    let range = (
        series.days[candidate.range.0],
        series.days[candidate.range.1],
    );
    // The test works with logarithms of factors, but the share is a difference.
    let plain = |size: f64| match number.metric {
        Metric::HourShare => size,
        _ => size.exp(),
    };
    let average = |is_after: bool| {
        let rows = data
            .rows
            .iter()
            .filter(|row| (row.day >= since) == is_after);
        series::average(rows, number).expect("a jump has values on both sides")
    };
    let window_start = series
        .last_active_day(number, candidate.range.0)
        .and_then(|day| day.tomorrow().ok())
        .expect("a jump has an active day before it");
    let found = context::changes(data, number, since, (window_start, range.1));
    Jump {
        since,
        range,
        size: plain(candidate.size),
        strength: candidate.strength,
        before: average(false),
        after: average(true),
        same_setup: match found.same_setup {
            SameSetup::Size(size) => SameSetup::Size(plain(size)),
            other => other,
        },
        changes: found.changes,
        unchanged: found.unchanged,
        unknown: found.unknown,
    }
}

/// Prompts of the main session per active day.
fn work(rows: &[Row], active: &BTreeSet<Day>, until: Day) -> Work {
    let since = until.saturating_sub((RECENT_DAYS - 1).days());
    let per_day = |is_since: bool| {
        let days = active
            .iter()
            .filter(|&&day| (day >= since) == is_since)
            .count();
        let prompts: u64 = rows
            .iter()
            .filter(|row| row.id.role() == Role::Main && (row.day >= since) == is_since)
            .map(|row| row.counts.prompts)
            .sum();
        (days > 0).then_some(prompts as f64 / days as f64)
    };
    Work {
        since,
        before: per_day(false),
        after: per_day(true),
    }
}

/// One entry per version, field and problem, the most frequent first.
fn details(unreadable: &[Unreadable]) -> Vec<UnreadableDetail> {
    let mut counts: BTreeMap<(&Option<String>, &str, Problem), u64> = BTreeMap::new();
    for entry in unreadable {
        *counts
            .entry((&entry.version, &entry.field, entry.problem))
            .or_default() += entry.count;
    }
    let mut details: Vec<_> = counts
        .into_iter()
        .map(|((version, field, problem), count)| UnreadableDetail {
            version: version.clone(),
            field: field.to_string(),
            problem,
            count,
        })
        .collect();
    // Stable, so that equal counts stay sorted by version, field and problem.
    details.sort_by_key(|detail| std::cmp::Reverse(detail.count));
    details
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;
    use jiff::civil::date;

    use super::*;
    use crate::model::{ConversationId, Counts, PluginVersion, Setup};

    const CALLS: u64 = 19;
    const MISSING: (&str, Problem) = ("model", Problem::Missing);
    const BROKEN: (&str, Problem) = ("line", Problem::InvalidJson);

    fn day(index: usize) -> Day {
        date(2026, 9, 29)
            .checked_add((index as i64).days())
            .unwrap()
    }

    fn period(days: usize) -> Period {
        Period {
            since: day(0),
            until: day(days - 1),
        }
    }

    fn settings(shuffles: usize) -> Settings {
        Settings { shuffles, seed: 1 }
    }

    fn row(index: usize, project: i64, session: &str, counts: Counts) -> Row {
        Row {
            id: ConversationId {
                session: session.into(),
                agent: None,
            },
            day: day(index),
            project,
            setup: Setup {
                version: "1.0.0".into(),
                model: "model-a".into(),
                effort: None,
                entry_point: None,
            },
            counts,
        }
    }

    /// Two projects over 64 days. `values` gives the cache writes per call and
    /// the percentage of them that lasts 1 hour, before and since day 40.
    fn history(values: [(u64, u64); 2]) -> Data {
        let mut rows = Vec::new();
        for index in 0..64 {
            for project in [1, 2] {
                let since = index >= 40;
                let (writes, percent) = values[usize::from(since)];
                // Up and down from day to day, so that there are no waves.
                let noise = 2 * (index as u64 % 2) + index as u64 * 7 % 5;
                let writes = (writes + 20 * noise) * CALLS;
                let counts = Counts {
                    calls: CALLS,
                    prompts: 5,
                    writes,
                    hour_writes: writes * percent / 100,
                    reads: 100 * CALLS,
                    output: 10 * CALLS,
                };
                let mut row = row(index, project, &format!("s{index}-{project}"), counts);
                if since {
                    row.setup.version = "2.0.0".into();
                }
                rows.push(row);
            }
        }
        Data {
            rows,
            version_first_day: [("1.0.0".into(), day(0)), ("2.0.0".into(), day(40))].into(),
            ..Data::default()
        }
    }

    /// Subagents of the same sessions, with values unlike the main session's.
    fn add_subagents(data: &mut Data) {
        let subagents: Vec<Row> = data
            .rows
            .iter()
            .map(|row| {
                let mut row = row.clone();
                row.id.agent = Some("x".into());
                row.counts.writes = 5000 * CALLS;
                row.counts.hour_writes = 4500 * CALLS;
                row
            })
            .collect();
        data.rows.extend(subagents);
    }

    fn built(data: &Data) -> Report {
        build(data, period(64), 0, &settings(99))
    }

    fn item(report: &Report, metric: Metric) -> &Item {
        let number = Number {
            role: Role::Main,
            metric,
        };
        report.items.iter().find(|i| i.number == number).unwrap()
    }

    fn unreadable(
        index: usize,
        version: Option<&str>,
        (field, problem): (&str, Problem),
        count: u64,
    ) -> Unreadable {
        Unreadable {
            day: day(index),
            version: version.map(Into::into),
            field: field.into(),
            problem,
            count,
        }
    }

    fn detail(
        version: Option<&str>,
        (field, problem): (&str, Problem),
        count: u64,
    ) -> UnreadableDetail {
        UnreadableDetail {
            version: version.map(Into::into),
            field: field.into(),
            problem,
            count,
        }
    }

    fn assert_shape(report: &Report) {
        let numbers: Vec<Number> = report.items.iter().map(|i| i.number).collect();
        assert_eq!(numbers, Number::ALL);
        for item in &report.items {
            let has_jump = matches!(item.status, Status::Confirmed | Status::NotConfirmed);
            assert_eq!(item.jump.is_some(), has_jump, "{item:?}");
            let is_judged = item.status == Status::NoLargeChange;
            assert_eq!(item.judged.is_some(), is_judged, "{item:?}");
            assert_eq!(item.every_project.is_some(), is_judged, "{item:?}");
        }
    }

    #[test]
    fn a_rise_is_confirmed_with_its_figures_and_the_version_change() {
        let mut data = history([(1000, 50), (1800, 50)]);
        add_subagents(&mut data);
        let report = built(&data);
        assert_shape(&report);

        let item = item(&report, Metric::CacheWrites);
        assert_eq!(item.status, Status::Confirmed, "{item:?}");
        assert_eq!(item.reasons, []);
        assert_eq!(item.active_days, 64);
        let jump = item.jump.as_ref().unwrap();
        assert_eq!(jump.since, day(40));
        assert!(jump.range.0 <= day(40) && day(40) <= jump.range.1);
        assert!((jump.size - 1.8).abs() < 0.15, "{}", jump.size);
        let plain = |rows: &[Row]| {
            let writes: u64 = rows.iter().map(|r| r.counts.writes).sum();
            writes as f64 / (rows.len() as u64 * CALLS) as f64
        };
        assert_eq!(jump.before, plain(&data.rows[..80]));
        assert_eq!(jump.after, plain(&data.rows[80..128]));
        assert!(jump.changes.contains(&Change::Version {
            from: vec!["1.0.0".into()],
            to: vec!["2.0.0".into()],
            used_before: false,
        }));
        assert!(jump.unchanged.contains(&Aspect::Model));
        let SameSetup::Size(same) = jump.same_setup else {
            panic!("{:?}", jump.same_setup);
        };
        assert!((same - 1.8).abs() < 0.15, "{same}");
        // The text leaves the line out after a confirmed rise, the report does not.
        assert_eq!(
            report.work,
            Some(Work {
                since: day(50),
                before: Some(10.0),
                after: Some(10.0),
            })
        );
        assert!(!text::report(&report).contains("per active day"));
    }

    #[test]
    fn the_size_of_the_share_stays_a_difference() {
        let mut data = history([(1000, 20), (1000, 80)]);
        add_subagents(&mut data);
        let report = built(&data);
        assert_shape(&report);

        let jump = item(&report, Metric::HourShare).jump.as_ref().unwrap();
        assert!((jump.size - 0.6).abs() < 0.01, "{}", jump.size);
        let SameSetup::Size(same) = jump.same_setup else {
            panic!("{:?}", jump.same_setup);
        };
        assert!((same - 0.6).abs() < 0.01, "{same}");
        assert!((jump.before - 0.2).abs() < 0.001, "{}", jump.before);
        assert!((jump.after - 0.8).abs() < 0.001, "{}", jump.after);
    }

    #[test]
    fn days_are_those_with_data_not_counted_from_the_start_of_the_period() {
        let without_ten_days = |values| {
            let mut data = history(values);
            data.rows
                .retain(|row| !(day(3)..day(13)).contains(&row.day));
            data
        };

        let report = built(&without_ten_days([(1000, 50), (1800, 50)]));
        let jump = item(&report, Metric::CacheWrites).jump.as_ref().unwrap();
        assert_eq!(jump.since, day(40));
        assert_eq!(jump.range, (day(40), day(40)));

        // With 54 days, the splits for the bounds start on the 8th and end on the 48th.
        let report = built(&without_ten_days([(1000, 50), (1000, 50)]));
        let flat = item(&report, Metric::CacheReads);
        assert_eq!(flat.judged, Some((day(17), day(57))));
    }

    /// The last active day before the jump is day 37, then come two quiet days.
    /// `first` is the first day with version 2.0.0 and with an updated plugin.
    fn quiet_days_before_the_jump(first: usize) -> Vec<Change> {
        let mut data = history([(1000, 50), (1800, 50)]);
        data.rows
            .retain(|row| !(day(38)..day(40)).contains(&row.day));
        for row in &mut data.rows {
            if row.day >= day(first) {
                row.setup.version = "2.0.0".into();
            }
        }
        let few_calls = Counts {
            calls: 3,
            ..Counts::default()
        };
        let mut quiet = row(38, 1, "quiet", few_calls);
        quiet.setup.version = "2.0.0".into();
        data.rows.push(quiet);
        data.version_first_day.insert("2.0.0".into(), day(first));
        data.plugin_versions = [(0, "1.0"), (first, "2.0")]
            .map(|(index, version)| PluginVersion {
                day: day(index),
                plugin: "tidy".into(),
                version: Some(version.into()),
            })
            .into();

        let report = built(&data);
        let jump = item(&report, Metric::CacheWrites).jump.as_ref().unwrap();
        assert_eq!(jump.range, (day(40), day(40)));
        jump.changes.clone()
    }

    #[test]
    fn a_change_on_a_quiet_day_just_before_the_range_is_seen() {
        assert_eq!(
            quiet_days_before_the_jump(38),
            [
                Change::Version {
                    from: vec!["1.0.0".into()],
                    to: vec!["2.0.0".into()],
                    used_before: false,
                },
                Change::PluginUpdated {
                    name: "tidy".into(),
                    from: "1.0".into(),
                    to: "2.0".into(),
                },
            ]
        );
        assert_eq!(quiet_days_before_the_jump(37), []);
    }

    #[test]
    fn a_flat_history_is_judged_between_two_days_and_shows_the_work() {
        let report = built(&history([(1000, 50), (1000, 50)]));
        assert_shape(&report);

        // With 64 days, the splits used for the bounds start on day 9 and end on day 55.
        let flat = item(&report, Metric::CacheReads);
        assert_eq!(flat.status, Status::NoLargeChange);
        assert_eq!(flat.judged, Some((day(9), day(55))));
        assert_eq!(flat.every_project, Some(true));
        assert!(!report.one_project);
        assert!(
            text::report(&report).contains("15 active days, from\n  8 October to 23 November\n")
        );
        let json = json::report(&report);
        assert!(json.contains("\"judged_from\": \"2026-10-08\""));
        assert!(json.contains("\"judged_until\": \"2026-11-23\""));

        assert_eq!(
            report.work,
            Some(Work {
                since: day(50),
                before: Some(10.0),
                after: Some(10.0),
            })
        );
    }

    #[test]
    fn a_project_that_cannot_be_tested_leaves_the_weaker_statement() {
        let mut data = history([(1000, 50), (1000, 50)]);
        // The second project has 14 of 64 values, and it needs 15 to be tested.
        data.rows.retain(|row| match row.project {
            1 => row.day < day(50),
            _ => (day(20)..day(34)).contains(&row.day),
        });
        let report = built(&data);
        assert_shape(&report);

        let flat = item(&report, Metric::CacheReads);
        assert_eq!(flat.status, Status::NoLargeChange);
        assert_eq!(flat.every_project, Some(false));
        assert!(text::report(&report).contains("  One project alone can still have risen.\n"));
        assert!(json::report(&report).contains("\"every_project\": false"));

        data.rows.retain(|row| row.project == 1);
        let report = built(&data);
        assert!(report.one_project);
        assert_eq!(item(&report, Metric::CacheReads).every_project, Some(true));
    }

    #[test]
    fn sessions_and_active_days_are_those_with_responses() {
        let counts = Counts {
            calls: 2,
            ..Counts::default()
        };
        let mut agent = row(0, 1, "a", counts);
        agent.id.agent = Some("x".into());
        let prompt_only = Counts {
            prompts: 1,
            ..Counts::default()
        };
        let data = Data {
            rows: vec![
                row(0, 1, "a", counts),
                agent,
                row(1, 1, "b", counts),
                row(1, 2, "a", counts),
                row(2, 1, "c", prompt_only),
            ],
            ..Data::default()
        };
        let report = build(&data, period(3), 0, &settings(0));

        assert_eq!(report.period, period(3));
        assert_eq!(report.sessions, 2);
        assert_eq!(report.active_days, 2);
        assert_eq!(report.calls, 8);
        assert_eq!(report.warnings, []);
    }

    #[test]
    fn work_is_prompts_of_the_main_session_per_active_day() {
        let counts = |prompts| Counts {
            calls: 1,
            prompts,
            ..Counts::default()
        };
        let mut agent = row(20, 1, "a", counts(100));
        agent.id.agent = Some("x".into());
        let mut lone_agent = row(21, 1, "a", counts(100));
        lone_agent.id.agent = Some("x".into());
        // The last 14 days of 34 start on day 20. Day 21 has only a subagent.
        let mut data = Data {
            rows: vec![
                row(0, 1, "a", counts(4)),
                row(19, 1, "a", counts(2)),
                row(20, 1, "a", counts(9)),
                agent,
                lone_agent,
            ],
            ..Data::default()
        };
        let work = |data: &Data| build(data, period(34), 0, &settings(0)).work;
        assert_eq!(
            work(&data),
            Some(Work {
                since: day(20),
                before: Some(3.0),
                after: Some(4.5),
            })
        );

        data.rows.drain(..2);
        assert_eq!(work(&data).unwrap().before, None);
        data.rows.clear();
        assert_eq!(work(&data).unwrap().after, None);
    }

    #[test]
    fn more_than_5_percent_unreadable_responses_block_every_verdict() {
        let mut data = history([(1000, 50), (1800, 50)]);
        let readable = 64 * 2 * CALLS;
        data.unreadable = vec![unreadable(1, Some("1.0.0"), MISSING, 128)];
        let report = built(&data);
        assert_eq!(item(&report, Metric::CacheWrites).status, Status::Confirmed);
        assert_eq!(
            item(&report, Metric::CacheReads).status,
            Status::NoLargeChange
        );

        data.unreadable[0].count = 131;
        let report = built(&data);
        assert_shape(&report);
        let writes = item(&report, Metric::CacheWrites);
        assert_eq!(writes.status, Status::NotConfirmed);
        assert_eq!(writes.reasons, [Reason::Unreadable]);
        assert!(
            report
                .items
                .iter()
                .all(|i| !matches!(i.status, Status::Confirmed | Status::NoLargeChange))
        );
        assert_eq!(
            report.warnings,
            [Warning::Unreadable {
                count: 131,
                total: readable + 131,
                details: vec![detail(Some("1.0.0"), MISSING, 131)],
            }]
        );
    }

    #[test]
    fn warnings_add_up_the_days_and_put_the_most_frequent_first() {
        let data = Data {
            unreadable: vec![
                unreadable(0, Some("1"), MISSING, 2),
                unreadable(0, Some("2"), BROKEN, 3),
                unreadable(1, Some("1"), MISSING, 2),
                unreadable(1, Some("1"), ("model", Problem::WrongType), 3),
                unreadable(1, None, BROKEN, 1),
            ],
            ..Data::default()
        };
        let report = build(&data, period(2), 3, &settings(0));

        assert_eq!(
            report.warnings,
            [
                Warning::Unreadable {
                    count: 11,
                    total: 11,
                    details: vec![
                        detail(Some("1"), MISSING, 4),
                        detail(Some("1"), ("model", Problem::WrongType), 3),
                        detail(Some("2"), BROKEN, 3),
                        detail(None, BROKEN, 1),
                    ],
                },
                Warning::SharedIds(3),
            ]
        );
    }

    #[test]
    fn an_empty_period_has_ten_numbers_without_enough_data() {
        let report = build(&Data::default(), period(90), 0, &settings(19));

        assert_shape(&report);
        assert!(
            report
                .items
                .iter()
                .all(|i| i.status == Status::NotEnoughData && i.active_days == 0)
        );
        assert_eq!(
            (report.active_days, report.sessions, report.calls),
            (0, 0, 0)
        );
        assert_eq!(report.warnings, []);
    }
}

//! Output as JSON.
//!
//! The format is public. It has its own types, so that a change of the internal
//! ones cannot change it by accident. serde_json writes `NaN` and infinity as
//! `null`.

use serde::Serialize;

use super::verdict::{Reason, Status};
use super::{Item, Jump, Report, Warning, Work};
use crate::context::{Aspect, Change, SameSetup, Unknown};
use crate::model::{Metric, Period, Role};
use crate::series;
use crate::versions::VersionRow;

const SCHEMA: u32 = 1;

pub fn report(r: &Report) -> String {
    to_text(&ReportOut {
        schema: SCHEMA,
        period: period_out(r.period),
        active_days: r.active_days,
        sessions: r.sessions,
        calls: r.calls,
        numbers: r.items.iter().map(number_out).collect(),
        work: r.work.map(work_out),
        warnings: r.warnings.iter().map(warning_out).collect(),
    })
}

pub fn versions(period: Period, rows: &[VersionRow]) -> String {
    to_text(&VersionsOut {
        schema: SCHEMA,
        period: period_out(period),
        versions: rows.iter().map(version_out).collect(),
    })
}

fn to_text(out: &impl Serialize) -> String {
    let mut text = serde_json::to_string_pretty(out).expect("plain structs always serialize");
    text.push('\n');
    text
}

#[derive(Serialize)]
struct ReportOut<'a> {
    schema: u32,
    period: PeriodOut,
    active_days: usize,
    sessions: u64,
    calls: u64,
    numbers: Vec<NumberOut<'a>>,
    work: Option<WorkOut>,
    warnings: Vec<WarningOut<'a>>,
}

#[derive(Serialize)]
struct PeriodOut {
    since: String,
    until: String,
}

#[derive(Serialize)]
struct NumberOut<'a> {
    role: &'static str,
    metric: &'static str,
    status: &'static str,
    active_days: usize,
    reasons: Vec<&'static str>,
    judged_from: Option<String>,
    judged_until: Option<String>,
    every_project: Option<bool>,
    jump: Option<JumpOut<'a>>,
}

#[derive(Serialize)]
struct JumpOut<'a> {
    since: String,
    range: [String; 2],
    unit: &'static str,
    size: f64,
    before: f64,
    after: f64,
    same_setup: SameSetupOut,
    changes: Vec<ChangeOut<'a>>,
    unchanged: Vec<&'static str>,
    unknown: Vec<UnknownOut>,
}

#[derive(Serialize)]
struct UnknownOut {
    aspect: &'static str,
    before: f64,
    after: f64,
}

#[derive(Serialize)]
struct SameSetupOut {
    status: &'static str,
    size: Option<f64>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ChangeOut<'a> {
    Version {
        from: &'a [String],
        to: &'a [String],
        used_before: bool,
    },
    PluginAdded {
        name: &'a str,
    },
    PluginRemoved {
        name: &'a str,
    },
    PluginUpdated {
        name: &'a str,
        from: &'a str,
        to: &'a str,
    },
    Share {
        aspect: &'static str,
        name: &'a str,
        before: f64,
        after: f64,
    },
}

#[derive(Serialize)]
struct WorkOut {
    since: String,
    prompts_per_day_before: Option<f64>,
    prompts_per_day_after: Option<f64>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WarningOut<'a> {
    Unreadable {
        count: u64,
        total: u64,
        details: Vec<DetailOut<'a>>,
    },
    SharedIds {
        count: u64,
    },
}

#[derive(Serialize)]
struct DetailOut<'a> {
    version: Option<&'a str>,
    field: &'a str,
    problem: &'static str,
    count: u64,
}

#[derive(Serialize)]
struct VersionsOut<'a> {
    schema: u32,
    period: PeriodOut,
    versions: Vec<VersionOut<'a>>,
}

#[derive(Serialize)]
struct VersionOut<'a> {
    role: &'static str,
    version: &'a str,
    sessions: u64,
    calls: u64,
    cache_reads_per_call: Option<f64>,
    cache_writes_per_call: Option<f64>,
    output_per_call: Option<f64>,
    hour_share: Option<f64>,
}

fn period_out(period: Period) -> PeriodOut {
    PeriodOut {
        since: period.since.to_string(),
        until: period.until.to_string(),
    }
}

fn number_out(item: &Item) -> NumberOut<'_> {
    let metric = item.number.metric;
    NumberOut {
        role: role_name(item.number.role),
        metric: metric_name(metric),
        status: status_name(item.status),
        active_days: item.active_days,
        reasons: item.reasons.iter().copied().map(reason_name).collect(),
        judged_from: item.judged.map(|(first, _)| first.to_string()),
        judged_until: item.judged.map(|(_, last)| last.to_string()),
        every_project: item.every_project,
        jump: item.jump.as_ref().map(|jump| jump_out(metric, jump)),
    }
}

fn jump_out(metric: Metric, jump: &Jump) -> JumpOut<'_> {
    let (status, size) = match jump.same_setup {
        SameSetup::Size(size) => ("size", Some(size)),
        SameSetup::Inseparable => ("inseparable", None),
        SameSetup::UnknownEffort => ("unknown_effort", None),
        SameSetup::NotEnoughData => ("not_enough_data", None),
    };
    JumpOut {
        since: jump.since.to_string(),
        range: [jump.range.0.to_string(), jump.range.1.to_string()],
        unit: match metric {
            Metric::HourShare => "share",
            _ => "times",
        },
        size: jump.size,
        before: jump.before,
        after: jump.after,
        same_setup: SameSetupOut { status, size },
        changes: jump.changes.iter().map(change_out).collect(),
        unchanged: jump.unchanged.iter().copied().map(aspect_name).collect(),
        unknown: jump.unknown.iter().map(unknown_out).collect(),
    }
}

fn unknown_out(unknown: &Unknown) -> UnknownOut {
    UnknownOut {
        aspect: aspect_name(unknown.aspect),
        before: unknown.before,
        after: unknown.after,
    }
}

fn change_out(change: &Change) -> ChangeOut<'_> {
    match change {
        Change::Version {
            from,
            to,
            used_before,
        } => ChangeOut::Version {
            from,
            to,
            used_before: *used_before,
        },
        Change::PluginAdded(name) => ChangeOut::PluginAdded { name },
        Change::PluginRemoved(name) => ChangeOut::PluginRemoved { name },
        Change::PluginUpdated { name, from, to } => ChangeOut::PluginUpdated { name, from, to },
        Change::Share {
            aspect,
            name,
            before,
            after,
        } => ChangeOut::Share {
            aspect: aspect_name(*aspect),
            name,
            before: *before,
            after: *after,
        },
    }
}

fn work_out(work: Work) -> WorkOut {
    WorkOut {
        since: work.since.to_string(),
        prompts_per_day_before: work.before,
        prompts_per_day_after: work.after,
    }
}

fn warning_out(warning: &Warning) -> WarningOut<'_> {
    match warning {
        Warning::Unreadable {
            count,
            total,
            details,
        } => WarningOut::Unreadable {
            count: *count,
            total: *total,
            details: details
                .iter()
                .map(|detail| DetailOut {
                    version: detail.version.as_deref(),
                    field: &detail.field,
                    problem: detail.problem.name(),
                    count: detail.count,
                })
                .collect(),
        },
        Warning::SharedIds(count) => WarningOut::SharedIds { count: *count },
    }
}

fn version_out(row: &VersionRow) -> VersionOut<'_> {
    let value = |metric| series::value(metric, &row.counts);
    VersionOut {
        role: role_name(row.role),
        version: &row.version,
        sessions: row.sessions,
        calls: row.counts.calls,
        cache_reads_per_call: value(Metric::CacheReads),
        cache_writes_per_call: value(Metric::CacheWrites),
        output_per_call: value(Metric::Output),
        hour_share: value(Metric::HourShare),
    }
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Main => "main",
        Role::Subagent => "subagent",
    }
}

fn metric_name(metric: Metric) -> &'static str {
    match metric {
        Metric::CacheWrites => "cache_writes_per_call",
        Metric::CacheReads => "cache_reads_per_call",
        Metric::Output => "output_per_call",
        Metric::CallsPerPrompt => "calls_per_prompt",
        Metric::HourShare => "hour_share",
    }
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Confirmed => "confirmed",
        Status::NotConfirmed => "not_confirmed",
        Status::NoLargeChange => "no_large_change",
        Status::NotEnoughData => "not_enough_data",
    }
}

fn reason_name(reason: Reason) -> &'static str {
    match reason {
        Reason::FewDays { .. } => "few_days",
        Reason::Chance => "chance",
        Reason::OneProject => "one_project",
        Reason::Waves => "waves",
        Reason::Unreadable => "unreadable",
    }
}

fn aspect_name(aspect: Aspect) -> &'static str {
    match aspect {
        Aspect::Version => "version",
        Aspect::Model => "model",
        Aspect::Effort => "effort",
        Aspect::Plugins => "plugins",
        Aspect::EntryPoint => "entry_point",
        Aspect::Projects => "projects",
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use serde_json::{Value, json};

    use super::*;
    use crate::model::{Counts, Number, Problem};
    use crate::report::UnreadableDetail;
    use crate::report::samples::{jump, period};

    fn item(number: Number) -> Item {
        Item {
            number,
            status: Status::Confirmed,
            reasons: vec![],
            active_days: 64,
            judged: None,
            every_project: None,
            jump: Some(jump()),
        }
    }

    fn sample() -> Report {
        Report {
            period: period(),
            active_days: 64,
            sessions: 212,
            calls: 9412,
            one_project: false,
            items: vec![item(Number::ALL[0])],
            work: Some(Work {
                since: date(2026, 12, 14),
                before: Some(31.0),
                after: Some(58.0),
            }),
            warnings: vec![
                Warning::Unreadable {
                    count: 212,
                    total: 9412,
                    details: vec![UnreadableDetail {
                        version: Some("2.1.350".into()),
                        field: "usage.output_tokens".into(),
                        problem: Problem::Missing,
                        count: 212,
                    }],
                },
                Warning::SharedIds(3),
            ],
        }
    }

    fn parsed(r: &Report) -> Value {
        serde_json::from_str(&report(r)).unwrap()
    }

    fn parsed_item(change: impl FnOnce(&mut Item)) -> Value {
        let mut r = sample();
        change(&mut r.items[0]);
        parsed(&r)["numbers"][0].take()
    }

    #[test]
    fn report_matches_the_public_interface() {
        let expected = json!({
            "schema": 1,
            "period": {"since": "2026-09-29", "until": "2026-12-27"},
            "active_days": 64, "sessions": 212, "calls": 9412,
            "numbers": [{
                "role": "main", "metric": "cache_writes_per_call", "status": "confirmed",
                "active_days": 64, "reasons": [], "judged_from": null, "judged_until": null,
                "every_project": null,
                "jump": {
                    "since": "2026-12-13", "range": ["2026-12-11", "2026-12-15"],
                    "unit": "times", "size": 1.8, "before": 7400.0, "after": 13300.0,
                    "same_setup": {"status": "size", "size": 1.7},
                    "changes": [{"kind": "version", "from": ["2.1.337"], "to": ["2.1.346"],
                                 "used_before": false}],
                    "unchanged": ["model", "effort", "plugins", "entry_point", "projects"],
                    "unknown": []
                }
            }],
            "work": {"since": "2026-12-14", "prompts_per_day_before": 31.0, "prompts_per_day_after": 58.0},
            "warnings": [
                {"kind": "unreadable", "count": 212, "total": 9412,
                 "details": [{"version": "2.1.350", "field": "usage.output_tokens",
                              "problem": "missing", "count": 212}]},
                {"kind": "shared_ids", "count": 3}
            ]
        });
        assert_eq!(parsed(&sample()), expected);
    }

    #[test]
    fn ten_numbers_keep_their_order_and_names() {
        let mut r = sample();
        r.items = Number::ALL.into_iter().map(item).collect();
        let v = parsed(&r);
        let names: Vec<(&str, &str, &str)> = v["numbers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["role"].as_str().unwrap(),
                    n["metric"].as_str().unwrap(),
                    n["jump"]["unit"].as_str().unwrap(),
                )
            })
            .collect();
        let metrics = [
            ("cache_writes_per_call", "times"),
            ("cache_reads_per_call", "times"),
            ("output_per_call", "times"),
            ("calls_per_prompt", "times"),
            ("hour_share", "share"),
        ];
        let expected: Vec<(&str, &str, &str)> = ["main", "subagent"]
            .iter()
            .flat_map(|role| metrics.map(|(metric, unit)| (*role, metric, unit)))
            .collect();
        assert_eq!(names, expected);
    }

    #[test]
    fn not_confirmed_with_every_reason() {
        let v = parsed_item(|i| {
            i.status = Status::NotConfirmed;
            i.reasons = vec![
                Reason::FewDays { have: 14 },
                Reason::Chance,
                Reason::OneProject,
                Reason::Waves,
                Reason::Unreadable,
            ];
        });
        assert_eq!(v["status"], "not_confirmed");
        assert_eq!(
            v["reasons"],
            json!(["few_days", "chance", "one_project", "waves", "unreadable"])
        );
    }

    #[test]
    fn no_large_change() {
        let v = parsed_item(|i| {
            i.status = Status::NoLargeChange;
            i.judged = Some((date(2026, 10, 8), date(2026, 12, 17)));
            i.every_project = Some(true);
            i.jump = None;
        });
        assert_eq!(v["status"], "no_large_change");
        assert_eq!(v["every_project"], true);
        assert_eq!(v["judged_from"], "2026-10-08");
        assert_eq!(v["judged_until"], "2026-12-17");
        assert_eq!(v.get("jump"), Some(&Value::Null));
    }

    #[test]
    fn not_enough_data() {
        let v = parsed_item(|i| {
            i.status = Status::NotEnoughData;
            i.active_days = 0;
            i.jump = None;
        });
        assert_eq!(v["status"], "not_enough_data");
        assert_eq!(v["active_days"], 0);
        assert_eq!(v.get("judged_from"), Some(&Value::Null));
        assert_eq!(v.get("judged_until"), Some(&Value::Null));
        assert_eq!(v.get("jump"), Some(&Value::Null));
    }

    fn parsed_change(change: Change) -> Value {
        parsed_item(|i| i.jump.as_mut().unwrap().changes = vec![change])["jump"]["changes"][0]
            .take()
    }

    #[test]
    fn version_used_before() {
        let change = Change::Version {
            from: vec!["2".into()],
            to: vec!["1".into()],
            used_before: true,
        };
        assert_eq!(
            parsed_change(change),
            json!({"kind": "version", "from": ["2"], "to": ["1"], "used_before": true})
        );
    }

    #[test]
    fn unknown_effort_and_entry_point() {
        let v = parsed_item(|i| {
            i.jump.as_mut().unwrap().unknown = vec![
                Unknown {
                    aspect: Aspect::Effort,
                    before: 0.4,
                    after: 1.0,
                },
                Unknown {
                    aspect: Aspect::EntryPoint,
                    before: 0.0,
                    after: 0.25,
                },
            ];
        });
        assert_eq!(
            v["jump"]["unknown"],
            json!([
                {"aspect": "effort", "before": 0.4, "after": 1.0},
                {"aspect": "entry_point", "before": 0.0, "after": 0.25}
            ])
        );
    }

    #[test]
    fn plugin_added() {
        assert_eq!(
            parsed_change(Change::PluginAdded("a".into())),
            json!({"kind": "plugin_added", "name": "a"})
        );
    }

    #[test]
    fn plugin_removed() {
        assert_eq!(
            parsed_change(Change::PluginRemoved("a".into())),
            json!({"kind": "plugin_removed", "name": "a"})
        );
    }

    #[test]
    fn plugin_updated() {
        let change = Change::PluginUpdated {
            name: "a".into(),
            from: "1".into(),
            to: "2".into(),
        };
        assert_eq!(
            parsed_change(change),
            json!({"kind": "plugin_updated", "name": "a", "from": "1", "to": "2"})
        );
    }

    #[test]
    fn share_of_every_aspect() {
        for (aspect, name) in [
            (Aspect::Version, "version"),
            (Aspect::Model, "model"),
            (Aspect::Effort, "effort"),
            (Aspect::Plugins, "plugins"),
            (Aspect::EntryPoint, "entry_point"),
            (Aspect::Projects, "projects"),
        ] {
            let change = Change::Share {
                aspect,
                name: "x".into(),
                before: 0.25,
                after: 0.75,
            };
            assert_eq!(
                parsed_change(change),
                json!({"kind": "share", "aspect": name, "name": "x", "before": 0.25, "after": 0.75})
            );
        }
    }

    #[test]
    fn same_setup_without_a_size() {
        for (same_setup, status) in [
            (SameSetup::Inseparable, "inseparable"),
            (SameSetup::UnknownEffort, "unknown_effort"),
            (SameSetup::NotEnoughData, "not_enough_data"),
        ] {
            let v = parsed_item(|i| i.jump.as_mut().unwrap().same_setup = same_setup);
            assert_eq!(
                v["jump"]["same_setup"],
                json!({"status": status, "size": null})
            );
        }
    }

    #[test]
    fn unknown_values_are_null_and_empty_lists_stay() {
        let mut r = sample();
        r.work = None;
        r.warnings = vec![];
        let v = parsed(&r);
        assert_eq!(v.get("work"), Some(&Value::Null));
        assert_eq!(v["warnings"], json!([]));

        r.work = Some(Work {
            since: date(2026, 12, 14),
            before: None,
            after: None,
        });
        r.warnings = vec![Warning::Unreadable {
            count: 1,
            total: 2,
            details: Problem::ALL
                .map(|problem| UnreadableDetail {
                    version: None,
                    field: "version".into(),
                    problem,
                    count: 1,
                })
                .to_vec(),
        }];
        let v = parsed(&r);
        assert_eq!(
            v["work"],
            json!({"since": "2026-12-14", "prompts_per_day_before": null, "prompts_per_day_after": null})
        );
        assert_eq!(
            v["warnings"][0]["details"],
            json!(
                ["missing", "wrong_type", "too_large", "invalid_json"].map(|problem| json!(
                    {"version": null, "field": "version", "problem": problem, "count": 1}
                ))
            )
        );
    }

    #[test]
    fn numbers_that_are_not_finite_are_null() {
        let mut r = sample();
        let jump = r.items[0].jump.as_mut().unwrap();
        jump.size = f64::NAN;
        jump.before = f64::INFINITY;
        jump.after = f64::NEG_INFINITY;
        jump.same_setup = SameSetup::Size(f64::NAN);
        jump.changes = vec![Change::Share {
            aspect: Aspect::Model,
            name: "x".into(),
            before: f64::NAN,
            after: f64::INFINITY,
        }];
        r.work = Some(Work {
            since: date(2026, 12, 14),
            before: Some(f64::NAN),
            after: Some(f64::INFINITY),
        });
        let v = parsed(&r);
        let jump = &v["numbers"][0]["jump"];
        for value in [
            &jump["size"],
            &jump["before"],
            &jump["after"],
            &jump["same_setup"]["size"],
            &jump["changes"][0]["before"],
            &jump["changes"][0]["after"],
            &v["work"]["prompts_per_day_before"],
            &v["work"]["prompts_per_day_after"],
        ] {
            assert_eq!(*value, Value::Null);
        }
    }

    #[test]
    fn versions_matches_the_public_interface() {
        let rows = [
            VersionRow {
                role: Role::Main,
                version: "2.1.346".into(),
                sessions: 2,
                counts: Counts {
                    calls: 4,
                    prompts: 1,
                    writes: 1000,
                    hour_writes: 250,
                    reads: 2000,
                    output: 10,
                },
            },
            VersionRow {
                role: Role::Subagent,
                version: "2.1.330".into(),
                sessions: 1,
                counts: Counts::default(),
            },
        ];
        let v: Value = serde_json::from_str(&versions(period(), &rows)).unwrap();
        let expected = json!({
            "schema": 1,
            "period": {"since": "2026-09-29", "until": "2026-12-27"},
            "versions": [
                {"role": "main", "version": "2.1.346", "sessions": 2, "calls": 4,
                 "cache_reads_per_call": 500.0, "cache_writes_per_call": 250.0,
                 "output_per_call": 2.5, "hour_share": 0.25},
                {"role": "subagent", "version": "2.1.330", "sessions": 1, "calls": 0,
                 "cache_reads_per_call": null, "cache_writes_per_call": null,
                 "output_per_call": null, "hour_share": null}
            ]
        });
        assert_eq!(v, expected);
    }

    #[test]
    fn output_is_indented_and_ends_with_a_line_break() {
        for text in [report(&sample()), versions(period(), &[])] {
            assert!(text.starts_with("{\n  \"schema\": 1,\n"));
            assert!(text.ends_with("}\n"));
        }
    }
}

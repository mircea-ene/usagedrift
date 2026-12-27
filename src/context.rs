//! What changed around a day.

use std::collections::{BTreeMap, BTreeSet};

use crate::detect;
use crate::model::{Data, Day, Number, PluginVersion, Row};
use crate::series;

const UNKNOWN: &str = "unknown";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Aspect {
    Version,
    Model,
    Effort,
    Plugins,
    EntryPoint,
    Projects,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Version {
        from: Vec<String>,
        to: Vec<String>,
    },
    PluginAdded(String),
    PluginRemoved(String),
    PluginUpdated {
        name: String,
        from: String,
        to: String,
    },
    Share {
        aspect: Aspect,
        name: String,
        before: f64,
        after: f64,
    },
}

/// The size of the jump with the same model and effort.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SameSetup {
    /// On the test scale.
    Size(f64),
    Inseparable,
    NotEnoughData,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changes {
    pub changes: Vec<Change>,
    pub unchanged: Vec<Aspect>,
    pub same_setup: SameSetup,
}

/// Compares the days before `first_after` with the rest. Versions and plugins
/// must have changed within `range`, which includes both days.
pub fn changes(data: &Data, number: Number, first_after: Day, range: (Day, Day)) -> Changes {
    let rows: Vec<&Row> = data
        .rows
        .iter()
        .filter(|row| row.id.role() == number.role)
        .collect();
    let (before, after): (Vec<&Row>, Vec<&Row>) =
        rows.iter().partition(|row| row.day < first_after);

    let mut changes = Vec::new();
    let mut unchanged = Vec::new();
    for aspect in [
        Aspect::Version,
        Aspect::Model,
        Aspect::Effort,
        Aspect::Plugins,
        Aspect::EntryPoint,
        Aspect::Projects,
    ] {
        let found = match aspect {
            Aspect::Version => Some(versions(&rows, &data.version_first_day, range)),
            Aspect::Plugins => plugins(data, first_after, range),
            Aspect::Model => shares(aspect, &before, &after, |row| (&row.setup.model, 0)),
            Aspect::Effort => shares(aspect, &before, &after, |row| {
                (or_unknown(&row.setup.effort), 0)
            }),
            Aspect::EntryPoint => shares(aspect, &before, &after, |row| {
                (or_unknown(&row.setup.entry_point), 0)
            }),
            // With the id, because two projects can have the same name.
            Aspect::Projects => shares(aspect, &before, &after, |row| {
                let name = data.project_names.get(&row.project);
                (name.map_or(UNKNOWN, String::as_str), row.project)
            }),
        };
        match found {
            Some(found) if found.is_empty() => unchanged.push(aspect),
            Some(found) => changes.extend(found),
            None => {}
        }
    }
    Changes {
        changes,
        unchanged,
        same_setup: same_setup(data, number, first_after, &before, &after),
    }
}

fn or_unknown(name: &Option<String>) -> &str {
    name.as_deref().unwrap_or(UNKNOWN)
}

fn versions(
    rows: &[&Row],
    first_days: &BTreeMap<String, Day>,
    (start, end): (Day, Day),
) -> Vec<Change> {
    let first_day = |row: &Row| first_days.get(&row.setup.version).copied();
    // What was used on the first day of the history may be older than the history.
    let history_start = first_days.values().min().copied();
    let last_day_before = rows
        .iter()
        .map(|row| row.day)
        .filter(|day| *day < start)
        .max();

    let from: BTreeSet<_> = rows
        .iter()
        .filter(|row| Some(row.day) == last_day_before)
        .map(|row| (first_day(row), &row.setup.version))
        .collect();
    let to: BTreeSet<_> = rows
        .iter()
        .filter(|row| (start..=end).contains(&row.day))
        .map(|row| (first_day(row), &row.setup.version))
        .filter(|(first, _)| *first >= Some(start) && *first != history_start)
        .collect();
    if to.is_empty() {
        return Vec::new();
    }
    let names = |versions: BTreeSet<(_, &String)>| {
        versions.into_iter().map(|(_, name)| name.clone()).collect()
    };
    vec![Change::Version {
        from: names(from),
        to: names(to),
    }]
}

/// The groups whose share of the calls differs by at least 25 percentage points.
/// A group is a name, and an id to tell equal names apart. `None` without calls on both sides.
fn shares<'a>(
    aspect: Aspect,
    before: &[&'a Row],
    after: &[&'a Row],
    group: impl Fn(&'a Row) -> (&'a str, i64),
) -> Option<Vec<Change>> {
    let mut calls: BTreeMap<(&str, i64), [u64; 2]> = BTreeMap::new();
    let mut total = [0, 0];
    for (side, rows) in [before, after].into_iter().enumerate() {
        for row in rows {
            calls.entry(group(row)).or_default()[side] += row.counts.calls;
            total[side] += row.counts.calls;
        }
    }
    if total.contains(&0) {
        return None;
    }

    let [all_before, all_after] = total.map(u128::from);
    let changes = calls
        .into_iter()
        .filter(|(_, calls)| {
            // In whole numbers, so that exactly 25 points always count.
            let [before, after] = calls.map(u128::from);
            4 * (before * all_after).abs_diff(after * all_before) >= all_before * all_after
        })
        .map(|((name, _), calls)| Change::Share {
            aspect,
            name: name.into(),
            before: calls[0] as f64 / total[0] as f64,
            after: calls[1] as f64 / total[1] as f64,
        })
        .collect();
    Some(changes)
}

/// `None` if the logs do not show whether plugins changed.
fn plugins(data: &Data, first_after: Day, (start, end): (Day, Day)) -> Option<Vec<Change>> {
    let listed = || data.plugins_seen.iter().map(|seen| seen.day);
    let last_list_before = listed().filter(|day| *day < start).max();
    let listed_after = listed().any(|day| day >= first_after);
    let listed_later = listed().any(|day| day > end);

    let mut seen: BTreeMap<&str, (Day, Day)> = BTreeMap::new();
    for plugin in &data.plugins_seen {
        let (first, last) = seen
            .entry(&plugin.plugin)
            .or_insert((plugin.day, plugin.day));
        *first = plugin.day.min(*first);
        *last = plugin.day.max(*last);
    }

    let mut changes = Vec::new();
    if let Some(last_list_before) = last_list_before {
        for (&name, (first, _)) in &seen {
            if (start..=end).contains(first) {
                changes.push(Change::PluginAdded(name.into()));
            }
        }
        for (&name, (first, last)) in &seen {
            // A plugin missing from the last list before the range was removed earlier.
            if listed_later && *first < start && (last_list_before..=end).contains(last) {
                changes.push(Change::PluginRemoved(name.into()));
            }
        }
    }
    changes.extend(plugin_updates(&data.plugin_versions, (start, end)));

    let known = last_list_before.is_some() && listed_after;
    (known || !changes.is_empty()).then_some(changes)
}

fn plugin_updates(versions: &[PluginVersion], (start, end): (Day, Day)) -> Vec<Change> {
    // Without the entries of unknown version, which do not show an update.
    let mut known: Vec<(&str, Day, &str)> = versions
        .iter()
        .filter_map(|entry| Some((entry.plugin.as_str(), entry.day, entry.version.as_deref()?)))
        .collect();
    known.sort_unstable();
    known
        .windows(2)
        .filter_map(|pair| {
            let [(plugin, _, from), (name, day, to)] = pair else {
                return None;
            };
            let updated = plugin == name && from != to && (start..=end).contains(day);
            updated.then(|| Change::PluginUpdated {
                name: name.to_string(),
                from: from.to_string(),
                to: to.to_string(),
            })
        })
        .collect()
}

fn same_setup(
    data: &Data,
    number: Number,
    first_after: Day,
    before: &[&Row],
    after: &[&Row],
) -> SameSetup {
    let days: BTreeSet<Day> = before.iter().chain(after).map(|row| row.day).collect();
    let days: Vec<Day> = days.into_iter().collect();
    let cells = series::cells_by_setup(&data.rows, number, &days);
    let position = days.partition_point(|day| *day < first_after);
    if let Some(size) = detect::size_at(&cells, position) {
        return SameSetup::Size(size);
    }

    let setups = |rows: &[&Row]| -> BTreeSet<_> {
        rows.iter()
            .map(|row| (row.setup.model.clone(), row.setup.effort.clone()))
            .collect()
    };
    if setups(before).is_disjoint(&setups(after)) {
        SameSetup::Inseparable
    } else {
        SameSetup::NotEnoughData
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use jiff::civil::date;

    use super::*;
    use crate::model::{
        ConversationId, Counts, Metric, PluginSeen, PluginVersion, Role, Row, Setup,
    };

    const WRITES: Number = Number {
        role: Role::Main,
        metric: Metric::CacheWrites,
    };

    /// The jump is on 13 January, somewhere from 11 to 15 January.
    const JUMP: i8 = 13;

    type Edit = fn(&mut Row);

    fn day(day: i8) -> Day {
        date(2026, 1, day)
    }

    fn row(on: i8, calls: u64) -> Row {
        Row {
            id: ConversationId {
                session: "s".into(),
                agent: None,
            },
            day: day(on),
            project: 1,
            setup: Setup {
                version: "1.0.0".into(),
                model: "model-a".into(),
                effort: Some("high".into()),
                entry_point: Some("cli".into()),
            },
            counts: Counts {
                calls,
                writes: calls * if on < JUMP { 99 } else { 199 },
                ..Counts::default()
            },
        }
    }

    /// One row of 100 calls on each day, changed by `edit`.
    fn data(days: impl IntoIterator<Item = i8>, edit: impl Fn(i8, &mut Row)) -> Data {
        let mut data = Data {
            project_names: [(1, "shop".into()), (2, "blog".into())].into(),
            ..Data::default()
        };
        for on in days {
            let mut row = row(on, 100);
            edit(on, &mut row);
            add(&mut data, row);
        }
        data
    }

    fn add(data: &mut Data, row: Row) {
        let first = data
            .version_first_day
            .entry(row.setup.version.clone())
            .or_insert(row.day);
        *first = row.day.min(*first);
        data.rows.push(row);
    }

    fn see(data: &mut Data, plugin: &str, days: impl IntoIterator<Item = i8>) {
        data.plugins_seen
            .extend(days.into_iter().map(|on| PluginSeen {
                day: day(on),
                session: "s".into(),
                plugin: plugin.into(),
            }));
    }

    fn install(data: &mut Data, plugin: &str, on: i8, version: Option<&str>) {
        data.plugin_versions.push(PluginVersion {
            day: day(on),
            plugin: plugin.into(),
            version: version.map(Into::into),
        });
    }

    fn find(data: &Data) -> Changes {
        changes(data, WRITES, day(JUMP), (day(11), day(15)))
    }

    fn version(from: &[&str], to: &[&str]) -> Change {
        let own = |names: &[&str]| names.iter().map(|&n| n.into()).collect();
        Change::Version {
            from: own(from),
            to: own(to),
        }
    }

    fn share(aspect: Aspect, name: &str, before: f64, after: f64) -> Change {
        Change::Share {
            aspect,
            name: name.into(),
            before,
            after,
        }
    }

    fn updated(name: &str, from: &str, to: &str) -> Change {
        Change::PluginUpdated {
            name: name.into(),
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn a_version_first_used_in_the_range_is_a_change() {
        for first in [11, 13, 15] {
            let mut data = data(1..=20, |on, row| {
                row.setup.version = match on {
                    1..=5 => "1.0.0",
                    on if on < first => "1.1.0",
                    _ => "1.2.0",
                }
                .into();
            });
            // Used again on the last day before the range.
            add(&mut data, row(10, 10));

            let found = find(&data);
            assert_eq!(found.changes, [version(&["1.0.0", "1.1.0"], &["1.2.0"])]);
            assert!(!found.unchanged.contains(&Aspect::Version));
        }
    }

    #[test]
    fn from_has_the_versions_of_the_last_active_day_before_the_range() {
        let data = data((1..=7).chain(12..=20), |on, row| {
            row.setup.version = match on {
                1..=6 => "1.0.0",
                7 => "1.1.0",
                _ => "1.2.0",
            }
            .into();
        });

        assert_eq!(find(&data).changes, [version(&["1.1.0"], &["1.2.0"])]);
    }

    #[test]
    fn versions_are_in_the_order_of_their_first_day() {
        let data = data(1..=20, |on, row| {
            row.setup.version = match on {
                1..=10 => "1.0.8",
                11 => "1.0.9",
                _ => "1.0.10",
            }
            .into();
        });

        assert_eq!(
            find(&data).changes,
            [version(&["1.0.8"], &["1.0.9", "1.0.10"])]
        );
    }

    #[test]
    fn a_version_first_used_outside_the_range_is_no_change() {
        for first in [10, 16] {
            let data = data(1..=20, |on, row| {
                if on >= first {
                    row.setup.version = "1.1.0".into();
                }
            });

            let found = find(&data);
            assert_eq!(found.changes, []);
            assert!(found.unchanged.contains(&Aspect::Version));
        }
    }

    #[test]
    fn a_version_known_from_before_the_period_is_no_change() {
        let mut data = data(5..=20, |on, row| {
            if on >= JUMP {
                row.setup.version = "1.1.0".into();
            }
        });
        data.version_first_day.insert("1.1.0".into(), day(2));

        assert_eq!(find(&data).changes, []);
    }

    #[test]
    fn a_version_from_the_first_day_of_the_history_is_no_change() {
        let found = find(&data(11..=20, |_, _| ()));

        assert_eq!(found.changes, []);
        assert!(found.unchanged.contains(&Aspect::Version));
    }

    #[test]
    fn a_share_needs_25_points() {
        let edits: [(Aspect, &str, &str, Edit); 4] = [
            (Aspect::Model, "model-a", "model-b", |r| {
                r.setup.model = "model-b".into()
            }),
            (Aspect::Effort, "high", "low", |r| {
                r.setup.effort = Some("low".into())
            }),
            (Aspect::EntryPoint, "cli", "ide", |r| {
                r.setup.entry_point = Some("ide".into())
            }),
            (Aspect::Projects, "shop", "blog", |r| r.project = 2),
        ];
        for (aspect, old, new, edit) in edits {
            let found = |share_after: u64| {
                let mut data = Data {
                    project_names: [(1, "shop".into()), (2, "blog".into())].into(),
                    ..Data::default()
                };
                for on in 1..=20 {
                    let calls = if on < JUMP { 10 } else { share_after };
                    let mut other = row(on, calls);
                    edit(&mut other);
                    add(&mut data, other);
                    add(&mut data, row(on, 100 - calls));
                }
                find(&data)
            };

            let small = found(34);
            assert_eq!(small.changes, []);
            assert!(small.unchanged.contains(&aspect));

            // 0.35 - 0.1 is a little less than 0.25 in floating point.
            for (percent, after) in [(35, 0.35), (36, 0.36)] {
                let mut expected = [
                    share(aspect, old, 0.9, 1.0 - after),
                    share(aspect, new, 0.1, after),
                ];
                if new < old {
                    expected.reverse();
                }
                let large = found(percent);
                assert_eq!(large.changes, expected);
                assert!(!large.unchanged.contains(&aspect));
            }
        }
    }

    #[test]
    fn unknown_effort_and_entry_point_have_a_name() {
        let data = data(1..=20, |on, row| {
            if on < JUMP {
                row.setup.effort = None;
                row.setup.entry_point = None;
            }
        });

        assert_eq!(
            find(&data).changes,
            [
                share(Aspect::Effort, "high", 0.0, 1.0),
                share(Aspect::Effort, "unknown", 1.0, 0.0),
                share(Aspect::EntryPoint, "cli", 0.0, 1.0),
                share(Aspect::EntryPoint, "unknown", 1.0, 0.0),
            ]
        );
    }

    #[test]
    fn without_calls_on_one_side_the_shares_are_unknown() {
        let found = find(&data(1..=10, |_, _| ()));

        assert_eq!(found.changes, []);
        assert_eq!(found.unchanged, [Aspect::Version]);
    }

    #[test]
    fn projects_with_the_same_name_stay_apart() {
        let mut data = data(1..=20, |on, row| {
            row.project = if on < JUMP { 1 } else { 2 };
        });
        data.project_names.insert(2, "shop".into());

        assert_eq!(
            find(&data).changes,
            [
                share(Aspect::Projects, "shop", 1.0, 0.0),
                share(Aspect::Projects, "shop", 0.0, 1.0),
            ]
        );
    }

    #[test]
    fn only_rows_of_the_role_count() {
        let mut data = data(1..=20, |_, _| ());
        for on in 1..=20 {
            let mut sub = row(on, 900);
            sub.id.agent = Some("a".into());
            if on >= JUMP {
                sub.setup.version = "1.1.0".into();
                sub.setup.model = "model-b".into();
            }
            add(&mut data, sub);
        }

        let main = find(&data);
        assert_eq!(main.changes, []);
        assert!(matches!(main.same_setup, SameSetup::Size(_)));

        let subagent = Number {
            role: Role::Subagent,
            ..WRITES
        };
        let sub = changes(&data, subagent, day(JUMP), (day(11), day(15)));
        assert_eq!(
            sub.changes,
            [
                version(&["1.0.0"], &["1.1.0"]),
                share(Aspect::Model, "model-a", 1.0, 0.0),
                share(Aspect::Model, "model-b", 0.0, 1.0),
            ]
        );
        assert_eq!(sub.same_setup, SameSetup::Inseparable);
    }

    #[test]
    fn a_plugin_first_seen_in_the_range_is_added() {
        for (first, expected) in [
            (10, vec![]),
            (11, vec![Change::PluginAdded("new".into())]),
            (15, vec![Change::PluginAdded("new".into())]),
            (16, vec![]),
        ] {
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, "old", 1..=20);
            see(&mut data, "new", first..=20);

            let found = find(&data);
            assert_eq!(found.changes, expected, "first seen on {first}");
            assert_eq!(
                found.unchanged.contains(&Aspect::Plugins),
                expected.is_empty()
            );
        }
    }

    #[test]
    fn a_plugin_last_seen_around_the_range_is_removed() {
        for (last, expected) in [
            (9, vec![]),
            (10, vec![Change::PluginRemoved("gone".into())]),
            (15, vec![Change::PluginRemoved("gone".into())]),
            (16, vec![]),
        ] {
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, "old", 1..=20);
            see(&mut data, "gone", 1..=last);

            assert_eq!(find(&data).changes, expected, "last seen on {last}");
        }
    }

    #[test]
    fn a_plugin_is_removed_only_if_a_later_session_lists_plugins() {
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, "old", 1..=15);
        see(&mut data, "gone", 1..=10);

        assert_eq!(find(&data).changes, []);
    }

    #[test]
    fn plugins_listed_on_one_side_only_are_unknown() {
        for listed in [1..=10, 11..=20, 13..=20] {
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, "a", listed);

            let found = find(&data);
            assert_eq!(found.changes, []);
            assert!(!found.unchanged.contains(&Aspect::Plugins));
        }
    }

    #[test]
    fn a_plugin_with_another_version_in_the_range_is_updated() {
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, "a", 1..=20);
        install(&mut data, "first-entry", 12, Some("1.0"));
        install(&mut data, "early", 5, Some("1.0"));
        install(&mut data, "early", 10, Some("2.0"));
        install(&mut data, "early", 12, Some("2.0"));
        install(&mut data, "late", 12, Some("1.0"));
        install(&mut data, "late", 16, Some("2.0"));
        assert_eq!(find(&data).changes, []);

        install(&mut data, "last-day", 1, Some("1.0"));
        install(&mut data, "last-day", 15, Some("2.0"));
        install(&mut data, "first-day", 1, Some("3.0"));
        install(&mut data, "first-day", 11, Some("3.1"));
        let found = find(&data);
        assert_eq!(
            found.changes,
            [
                updated("first-day", "3.0", "3.1"),
                updated("last-day", "1.0", "2.0"),
            ]
        );
        assert!(!found.unchanged.contains(&Aspect::Plugins));
    }

    #[test]
    fn an_unknown_plugin_version_is_no_update() {
        let mut data = data(1..=20, |_, _| ());
        for (on, version) in [(1, None), (11, Some("1.0")), (12, None), (13, Some("1.0"))] {
            install(&mut data, "a", on, version);
        }
        assert_eq!(find(&data).changes, []);

        install(&mut data, "a", 14, None);
        install(&mut data, "a", 15, Some("2.0"));
        assert_eq!(find(&data).changes, [updated("a", "1.0", "2.0")]);
    }

    #[test]
    fn without_changes_every_aspect_is_unchanged() {
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, "a", 1..=20);

        let found = find(&data);
        assert_eq!(found.changes, []);
        assert_eq!(
            found.unchanged,
            [
                Aspect::Version,
                Aspect::Model,
                Aspect::Effort,
                Aspect::Plugins,
                Aspect::EntryPoint,
                Aspect::Projects,
            ]
        );
    }

    #[test]
    fn changes_are_sorted_by_aspect_and_name() {
        let mut data = data(1..=20, |on, row| {
            if on >= JUMP {
                row.setup = Setup {
                    version: "1.1.0".into(),
                    model: "model-b".into(),
                    effort: Some("low".into()),
                    entry_point: Some("ide".into()),
                };
                row.project = 2;
            }
        });
        for (plugin, days) in [
            ("new-b", 13..=20),
            ("new-a", 13..=20),
            ("gone-b", 1..=12),
            ("gone-a", 1..=12),
        ] {
            see(&mut data, plugin, days);
        }
        install(&mut data, "kept", 1, Some("1.0"));
        install(&mut data, "kept", 13, Some("2.0"));

        let found = find(&data);
        assert_eq!(
            found.changes,
            [
                version(&["1.0.0"], &["1.1.0"]),
                share(Aspect::Model, "model-a", 1.0, 0.0),
                share(Aspect::Model, "model-b", 0.0, 1.0),
                share(Aspect::Effort, "high", 1.0, 0.0),
                share(Aspect::Effort, "low", 0.0, 1.0),
                Change::PluginAdded("new-a".into()),
                Change::PluginAdded("new-b".into()),
                Change::PluginRemoved("gone-a".into()),
                Change::PluginRemoved("gone-b".into()),
                updated("kept", "1.0", "2.0"),
                share(Aspect::EntryPoint, "cli", 1.0, 0.0),
                share(Aspect::EntryPoint, "ide", 0.0, 1.0),
                share(Aspect::Projects, "blog", 0.0, 1.0),
                share(Aspect::Projects, "shop", 1.0, 0.0),
            ]
        );
        assert_eq!(found.unchanged, []);
    }

    #[track_caller]
    fn assert_size(data: &Data, expected: f64) {
        let SameSetup::Size(size) = find(data).same_setup else {
            panic!("no size");
        };
        assert!((size - expected).abs() < 1e-9, "{size} is not {expected}");
    }

    #[test]
    fn with_the_same_mix_the_setup_has_the_size_of_the_jump() {
        assert_size(&data(1..=20, |_, _| ()), LN_2);
    }

    #[test]
    fn the_size_leaves_out_what_the_model_adds() {
        // The other model writes 4 times as much and is used more after the jump.
        let mut data = data(1..=20, |_, _| ());
        for on in 1..=20 {
            let mut other = row(on, if on < JUMP { 10 } else { 1000 });
            other.setup.model = "model-b".into();
            other.counts.writes = other.counts.calls * if on < JUMP { 399 } else { 799 };
            add(&mut data, other);
        }

        assert_size(&data, LN_2);
    }

    #[test]
    fn a_complete_change_of_model_or_effort_is_inseparable() {
        let edits: [Edit; 2] = [
            |row| row.setup.model = "model-b".into(),
            |row| row.setup.effort = None,
        ];
        for edit in edits {
            let data = data(1..=20, |on, row| {
                if on >= JUMP {
                    edit(row);
                }
            });
            assert_eq!(find(&data).same_setup, SameSetup::Inseparable);
        }
    }

    #[test]
    fn too_little_data_with_the_same_setup_has_no_size() {
        // One day before and any number after weigh less than 1.
        let data = data(12..=20, |_, _| ());
        assert_eq!(find(&data).same_setup, SameSetup::NotEnoughData);
    }

    #[test]
    fn a_change_of_project_alone_is_not_inseparable() {
        let data = data(1..=20, |on, row| {
            if on >= JUMP {
                row.project = 2;
            }
        });
        assert_eq!(find(&data).same_setup, SameSetup::NotEnoughData);
    }
}

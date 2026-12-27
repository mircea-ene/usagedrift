//! What changed around a day.

use std::collections::{BTreeMap, BTreeSet};

use crate::detect;
use crate::model::{Data, Day, Number, Row, Setup};
use crate::series;

mod plugins;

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

impl Aspect {
    /// Every aspect, in the order of the report.
    pub const ALL: [Aspect; 6] = [
        Aspect::Version,
        Aspect::Model,
        Aspect::Effort,
        Aspect::Plugins,
        Aspect::EntryPoint,
        Aspect::Projects,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Version {
        from: Vec<String>,
        to: Vec<String>,
        /// A switch to a version that was used before, such as a downgrade.
        used_before: bool,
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
    /// Too many calls have no effort level to tell whether it changed.
    UnknownEffort,
    NotEnoughData,
}

/// The shares of the calls without a value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unknown {
    pub aspect: Aspect,
    pub before: f64,
    pub after: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changes {
    pub changes: Vec<Change>,
    pub unchanged: Vec<Aspect>,
    pub unknown: Vec<Unknown>,
    pub same_setup: SameSetup,
}

/// Compares the days before `first_after` with the rest. Versions and plugins
/// must have changed within `window`. It starts on the day after the number's
/// last active day before the jump and ends with the last day the jump can be on.
pub fn changes(data: &Data, number: Number, first_after: Day, window: (Day, Day)) -> Changes {
    let rows: Vec<&Row> = data
        .rows
        .iter()
        .filter(|row| row.id.role() == number.role)
        .collect();
    let (before, after): (Vec<&Row>, Vec<&Row>) =
        rows.iter().partition(|row| row.day < first_after);

    let effort = without_value(Aspect::Effort, &before, &after, |setup| &setup.effort);
    let entry_point = without_value(Aspect::EntryPoint, &before, &after, |setup| {
        &setup.entry_point
    });

    let mut changes = Vec::new();
    let mut unchanged = Vec::new();
    for aspect in Aspect::ALL {
        let found = match aspect {
            Aspect::Version => versions(&rows, &data.version_first_day, first_after, window),
            Aspect::Plugins => plugins::changes(data, window),
            Aspect::Model => shares(aspect, &before, &after, |row| (&row.setup.model, 0)),
            Aspect::Effort if effort.is_some() => None,
            Aspect::Effort => shares(aspect, &before, &after, |row| {
                (or_unknown(&row.setup.effort), 0)
            }),
            Aspect::EntryPoint if entry_point.is_some() => None,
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
        same_setup: same_setup(data, number, first_after, &before, &after, effort.is_some()),
        unknown: effort.into_iter().chain(entry_point).collect(),
    }
}

fn or_unknown(name: &Option<String>) -> &str {
    name.as_deref().unwrap_or(UNKNOWN)
}

/// `None` if the logs show neither a change nor that nothing changed.
fn versions(
    rows: &[&Row],
    first_days: &BTreeMap<String, Day>,
    first_after: Day,
    (start, end): (Day, Day),
) -> Option<Vec<Change>> {
    // With the first day, so that the versions are sorted by it.
    let version = |row: &Row| {
        let name = &row.setup.version;
        (first_days.get(name).copied(), name.clone())
    };
    // What was used on the first day of the history may be older than the history.
    let history_start = first_days.values().min().copied();
    let last_active_day = rows
        .iter()
        .map(|row| row.day)
        .filter(|day| *day < start)
        .max();
    let on_last_active_day: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| Some(row.day) == last_active_day)
        .collect();
    let names =
        |versions: BTreeSet<(_, String)>| versions.into_iter().map(|(_, name)| name).collect();

    let new: BTreeSet<_> = rows
        .iter()
        .filter(|row| (start..=end).contains(&row.day))
        .map(|row| version(row))
        .filter(|(first, _)| *first >= Some(start) && *first != history_start)
        .collect();
    let mut changes = Vec::new();
    if !new.is_empty() {
        changes.push(Change::Version {
            from: names(on_last_active_day.iter().map(|row| version(row)).collect()),
            to: names(new.clone()),
            used_before: false,
        });
    }

    let since_jump: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|row| (first_after..=end).contains(&row.day))
        .collect();
    let mut is_same_mix = false;
    if let Some(calls) = Calls::by(&on_last_active_day, &since_jump, version) {
        is_same_mix = !calls.groups.values().any(|&group| calls.differs(group));
        let mut from = BTreeSet::new();
        let mut to = BTreeSet::new();
        for (version, &group) in &calls.groups {
            let [before, after] = calls.shares(group);
            if after < before {
                from.insert(version.clone());
            } else if calls.differs(group) && !new.contains(version) {
                to.insert(version.clone());
            }
        }
        if !to.is_empty() {
            changes.push(Change::Version {
                from: names(from),
                to: names(to),
                used_before: true,
            });
        }
    }
    (is_same_mix || !changes.is_empty()).then_some(changes)
}

/// The calls before and after, by group.
struct Calls<G> {
    groups: BTreeMap<G, [u64; 2]>,
    total: [u64; 2],
}

impl<G: Ord> Calls<G> {
    /// `None` without calls on both sides.
    fn by<'a>(before: &[&'a Row], after: &[&'a Row], group: impl Fn(&'a Row) -> G) -> Option<Self> {
        let mut groups: BTreeMap<G, [u64; 2]> = BTreeMap::new();
        let mut total = [0, 0];
        for (side, rows) in [before, after].into_iter().enumerate() {
            for row in rows {
                groups.entry(group(row)).or_default()[side] += row.counts.calls;
                total[side] += row.counts.calls;
            }
        }
        (!total.contains(&0)).then_some(Calls { groups, total })
    }

    fn shares(&self, calls: [u64; 2]) -> [f64; 2] {
        [0, 1].map(|side| calls[side] as f64 / self.total[side] as f64)
    }

    /// By at least 25 percentage points.
    fn differs(&self, calls: [u64; 2]) -> bool {
        // In whole numbers, so that exactly 25 points always count.
        let [all_before, all_after] = self.total.map(u128::from);
        let [before, after] = calls.map(u128::from);
        4 * (before * all_after).abs_diff(after * all_before) >= all_before * all_after
    }
}

/// `None` if fewer than 25% of the calls before and after have no value.
fn without_value(
    aspect: Aspect,
    before: &[&Row],
    after: &[&Row],
    value: fn(&Setup) -> &Option<String>,
) -> Option<Unknown> {
    let calls = Calls::by(before, after, |row| value(&row.setup).is_none())?;
    let without = *calls.groups.get(&true)?;
    let is_large = |side: usize| 4 * u128::from(without[side]) >= u128::from(calls.total[side]);
    let [before, after] = calls.shares(without);
    (is_large(0) || is_large(1)).then_some(Unknown {
        aspect,
        before,
        after,
    })
}

/// The groups whose share of the calls differs by at least 25 percentage points.
/// A group is a name, and an id to tell equal names apart. `None` without calls on both sides.
fn shares<'a>(
    aspect: Aspect,
    before: &[&'a Row],
    after: &[&'a Row],
    group: impl Fn(&'a Row) -> (&'a str, i64),
) -> Option<Vec<Change>> {
    let calls = Calls::by(before, after, group)?;
    let changes = calls
        .groups
        .iter()
        .filter(|&(_, &group)| calls.differs(group))
        .map(|(&(name, _), &group)| {
            let [before, after] = calls.shares(group);
            Change::Share {
                aspect,
                name: name.into(),
                before,
                after,
            }
        })
        .collect();
    Some(changes)
}

fn same_setup(
    data: &Data,
    number: Number,
    first_after: Day,
    before: &[&Row],
    after: &[&Row],
    effort_is_unknown: bool,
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
    let models =
        |rows: &[&Row]| -> BTreeSet<_> { rows.iter().map(|row| row.setup.model.clone()).collect() };
    if !setups(before).is_disjoint(&setups(after)) {
        SameSetup::NotEnoughData
    } else if effort_is_unknown && !models(before).is_disjoint(&models(after)) {
        SameSetup::UnknownEffort
    } else {
        SameSetup::Inseparable
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use jiff::civil::date;

    use super::*;
    use crate::model::{ConversationId, Counts, Metric, PluginSeen, PluginVersion, Role};

    const WRITES: Number = Number {
        role: Role::Main,
        metric: Metric::CacheWrites,
    };

    const JUMP: i8 = 13;

    /// The last active day before the range is 10 January, and 15 January is
    /// the last day of the range.
    const WINDOW: (Day, Day) = (date(2026, 1, 11), date(2026, 1, 15));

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

    /// Lists plugins in a session of its own for each project. Its responses are
    /// from a subagent, so that they do not change the numbers of the main session.
    fn see(data: &mut Data, project: i64, plugin: &str, days: impl IntoIterator<Item = i8>) {
        see_in_session(data, &[project], plugin, days);
    }

    fn see_in_session(
        data: &mut Data,
        projects: &[i64],
        plugin: &str,
        days: impl IntoIterator<Item = i8>,
    ) {
        let session = format!("{projects:?}");
        for on in days {
            for &project in projects {
                let mut sub = row(on, 1);
                sub.id = ConversationId {
                    session: session.clone(),
                    agent: Some("a".into()),
                };
                sub.project = project;
                add(data, sub);
            }
            data.plugins_seen.push(PluginSeen {
                day: day(on),
                session: session.clone(),
                plugin: plugin.into(),
            });
        }
    }

    fn install(data: &mut Data, on: i8, plugins: &[(&str, Option<&str>)]) {
        for (plugin, version) in plugins {
            data.plugin_versions.push(PluginVersion {
                day: day(on),
                plugin: (*plugin).into(),
                version: version.map(Into::into),
            });
        }
    }

    /// 20 days with the same installed versions before and after the range.
    fn same_versions() -> Data {
        let mut data = data(1..=20, |_, _| ());
        for on in [1, 20] {
            install(&mut data, on, &[("base", Some("1.0"))]);
        }
        data
    }

    fn added(name: &str) -> Change {
        Change::PluginAdded(name.into())
    }

    fn removed(name: &str) -> Change {
        Change::PluginRemoved(name.into())
    }

    #[track_caller]
    fn assert_plugins_unchanged(data: &Data) {
        let found = find(data);
        assert_eq!(found.changes, []);
        assert!(found.unchanged.contains(&Aspect::Plugins));
    }

    /// Neither changed nor unchanged.
    #[track_caller]
    fn assert_plugins_unknown(data: &Data) {
        let found = find(data);
        assert_eq!(found.changes, []);
        assert!(!found.unchanged.contains(&Aspect::Plugins));
    }

    #[track_caller]
    fn assert_plugin_changes(data: &Data, expected: &[Change]) {
        let found = find(data);
        assert_eq!(found.changes, expected);
        assert!(!found.unchanged.contains(&Aspect::Plugins));
    }

    fn find(data: &Data) -> Changes {
        changes(data, WRITES, day(JUMP), WINDOW)
    }

    fn version(from: &[&str], to: &[&str]) -> Change {
        let own = |names: &[&str]| names.iter().map(|&n| n.into()).collect();
        Change::Version {
            from: own(from),
            to: own(to),
            used_before: false,
        }
    }

    fn older_version(from: &[&str], to: &[&str]) -> Change {
        let Change::Version { from, to, .. } = version(from, to) else {
            unreachable!()
        };
        Change::Version {
            from,
            to,
            used_before: true,
        }
    }

    fn unknown(aspect: Aspect, before: f64, after: f64) -> Unknown {
        Unknown {
            aspect,
            before,
            after,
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
    fn a_version_known_from_before_the_period_was_used_before() {
        let mut data = data(5..=20, |on, row| {
            if on >= JUMP {
                row.setup.version = "1.1.0".into();
            }
        });
        data.version_first_day.insert("1.1.0".into(), day(2));

        assert_eq!(find(&data).changes, [older_version(&["1.0.0"], &["1.1.0"])]);
    }

    #[test]
    fn a_downgrade_is_a_switch_to_a_version_used_before() {
        let data = data(1..=20, |on, row| {
            if (6..JUMP).contains(&on) {
                row.setup.version = "1.1.0".into();
            }
        });

        let found = find(&data);
        assert_eq!(found.changes, [older_version(&["1.1.0"], &["1.0.0"])]);
        assert!(!found.unchanged.contains(&Aspect::Version));
    }

    #[test]
    fn subagents_can_switch_to_a_version_the_main_session_used_before() {
        let mut data = data(1..=20, |on, row| {
            if on >= 3 {
                row.setup.version = "1.1.0".into();
            }
        });
        for on in 1..=20 {
            let mut sub = row(on, 100);
            sub.id.agent = Some("a".into());
            if on >= JUMP {
                sub.setup.version = "1.1.0".into();
            }
            add(&mut data, sub);
        }

        let main = find(&data);
        assert_eq!(main.changes, []);
        assert!(main.unchanged.contains(&Aspect::Version));

        let subagent = Number {
            role: Role::Subagent,
            ..WRITES
        };
        let sub = changes(&data, subagent, day(JUMP), WINDOW);
        assert_eq!(sub.changes, [older_version(&["1.0.0"], &["1.1.0"])]);
    }

    /// Two versions, both used on day 2. `share` gives the percentage of the
    /// calls with the newer one on each other day.
    fn two_versions(share: impl Fn(i8) -> u64) -> Data {
        let mut data = data([1], |_, _| ());
        for on in 2..=20 {
            let calls = if on == 2 { 50 } else { share(on) };
            let mut newer = row(on, calls);
            newer.setup.version = "1.1.0".into();
            add(&mut data, newer);
            add(&mut data, row(on, 100 - calls));
        }
        data
    }

    #[test]
    fn a_switch_to_an_older_version_needs_25_points() {
        for (after, is_switch) in [(34, false), (35, true)] {
            let found = find(&two_versions(|on| if on < JUMP { 10 } else { after }));
            if is_switch {
                assert_eq!(found.changes, [older_version(&["1.0.0"], &["1.1.0"])]);
            } else {
                assert_eq!(found.changes, []);
            }
            assert_eq!(found.unchanged.contains(&Aspect::Version), !is_switch);
        }
    }

    #[test]
    fn a_switch_compares_the_last_active_day_with_the_jump_to_the_end_of_the_range() {
        // Only the days before, between and after these differ.
        let found = find(&two_versions(|on| match on {
            10 | 13..=15 => 10,
            _ => 90,
        }));
        assert_eq!(found.changes, []);
        assert!(found.unchanged.contains(&Aspect::Version));

        let found = find(&two_versions(|on| match on {
            10 => 10,
            13..=15 => 90,
            _ => 50,
        }));
        assert_eq!(found.changes, [older_version(&["1.0.0"], &["1.1.0"])]);
    }

    #[test]
    fn a_version_replaced_by_several_with_small_shares_is_in_neither_list() {
        let others = ["1.1.0", "1.2.0", "1.3.0", "1.4.0", "1.5.0"];
        let mut data = data(1..JUMP, |_, _| ());
        for on in [2].into_iter().chain(JUMP..=20) {
            for version in others {
                let mut row = row(on, 20);
                row.setup.version = version.into();
                add(&mut data, row);
            }
        }

        let found = find(&data);
        assert_eq!(found.changes, []);
        assert!(!found.unchanged.contains(&Aspect::Version));
    }

    #[test]
    fn a_new_version_on_a_quiet_day_does_not_hide_a_switch_to_an_older_one() {
        let versions = |since_jump: &str| {
            let mut data = data((1..=10).chain(JUMP..=20), |on, row| {
                row.setup.version = match on {
                    1..=5 => "1.0.0",
                    6..=10 => "1.1.0",
                    _ => since_jump,
                }
                .into();
            });
            let mut quiet = row(11, 3);
            quiet.setup.version = "1.2.0".into();
            add(&mut data, quiet);
            find(&data).changes
        };

        assert_eq!(
            versions("1.0.0"),
            [
                version(&["1.1.0"], &["1.2.0"]),
                older_version(&["1.1.0"], &["1.0.0"]),
            ]
        );
        // An ordinary update.
        assert_eq!(versions("1.2.0"), [version(&["1.1.0"], &["1.2.0"])]);
    }

    #[test]
    fn updates_long_before_and_after_the_jump_are_no_change() {
        let data = data(1..=20, |on, row| {
            row.setup.version = match on {
                1..=5 => "1.0.0",
                6..=15 => "1.1.0",
                _ => "1.2.0",
            }
            .into();
        });

        let found = find(&data);
        assert_eq!(found.changes, []);
        assert!(found.unchanged.contains(&Aspect::Version));
    }

    #[test]
    fn a_version_tried_on_the_last_active_day_was_used_before() {
        let mut data = data(1..=20, |on, row| {
            if on >= JUMP {
                row.setup.version = "1.1.0".into();
            }
        });
        let mut first = row(10, 3);
        first.setup.version = "1.1.0".into();
        add(&mut data, first);

        assert_eq!(find(&data).changes, [older_version(&["1.0.0"], &["1.1.0"])]);
    }

    #[test]
    fn a_version_from_the_first_day_of_the_history_is_no_change() {
        let found = find(&data(11..=20, |_, _| ()));

        assert_eq!(found.changes, []);
        // There is no day before to compare with.
        assert!(!found.unchanged.contains(&Aspect::Version));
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
    fn effort_and_entry_point_without_a_value_are_only_unknown() {
        let find_without = |is_unknown: fn(i8) -> bool| {
            find(&data(1..=20, |on, row| {
                if is_unknown(on) {
                    row.setup.effort = None;
                    row.setup.entry_point = None;
                }
            }))
        };

        // The second one is logged only from the day of the jump on.
        for (found, after) in [
            (find_without(|_| true), 1.0),
            (find_without(|on| on < JUMP), 0.0),
        ] {
            assert_eq!(
                found.unknown,
                [
                    unknown(Aspect::Effort, 1.0, after),
                    unknown(Aspect::EntryPoint, 1.0, after),
                ]
            );
            assert_eq!(found.changes, []);
            assert_eq!(
                found.unchanged,
                [Aspect::Version, Aspect::Model, Aspect::Projects]
            );
        }
    }

    #[test]
    fn an_aspect_is_unknown_from_25_percent_on() {
        let edits: [(Aspect, Edit); 2] = [
            (Aspect::Effort, |row| row.setup.effort = None),
            (Aspect::EntryPoint, |row| row.setup.entry_point = None),
        ];
        for (aspect, edit) in edits {
            for (before, after) in [(24, 0), (25, 0), (0, 24), (0, 25)] {
                let mut data = data([], |_, _| ());
                for on in 1..=20 {
                    let calls = if on < JUMP { before } else { after };
                    let mut without = row(on, calls);
                    edit(&mut without);
                    add(&mut data, without);
                    add(&mut data, row(on, 100 - calls));
                }

                let found = find(&data);
                assert_eq!(found.changes, []);
                if before + after == 25 {
                    let (before, after) = (before as f64 / 100.0, after as f64 / 100.0);
                    assert_eq!(found.unknown, [unknown(aspect, before, after)]);
                    assert!(!found.unchanged.contains(&aspect));
                } else {
                    assert_eq!(found.unknown, []);
                    assert!(found.unchanged.contains(&aspect));
                }
            }
        }
    }

    #[test]
    fn without_calls_on_one_side_the_shares_are_unknown() {
        let found = find(&data(1..=10, |_, _| ()));

        assert_eq!(found.changes, []);
        assert_eq!(found.unchanged, []);
        assert_eq!(found.unknown, []);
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
        let sub = changes(&data, subagent, day(JUMP), WINDOW);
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
    fn a_plugin_first_listed_in_the_range_is_added() {
        for first in [10, 11, 15, 16, 17] {
            let mut data = same_versions();
            see(&mut data, 1, "old", 1..=20);
            see(&mut data, 1, "new", first..=20);

            match first {
                11..=15 => assert_plugin_changes(&data, &[added("new")]),
                // It can have been added on the last day of the range.
                16 => assert_plugins_unknown(&data),
                _ => assert_plugins_unchanged(&data),
            }
        }
    }

    #[test]
    fn a_plugin_first_missing_in_the_range_is_removed() {
        for missing in [10, 11, 15, 16, 17] {
            let mut data = same_versions();
            see(&mut data, 1, "old", 1..=20);
            see(&mut data, 1, "gone", 1..missing);

            match missing {
                11..=15 => assert_plugin_changes(&data, &[removed("gone")]),
                16 => assert_plugins_unknown(&data),
                _ => assert_plugins_unchanged(&data),
            }
        }
    }

    #[test]
    fn a_plugin_listed_only_within_the_range_is_added_and_removed() {
        let mut data = same_versions();
        see(&mut data, 1, "old", 1..=20);
        see(&mut data, 1, "short", 12..=13);

        assert_plugin_changes(&data, &[added("short"), removed("short")]);
    }

    #[test]
    fn a_removal_needs_no_list_after_the_range() {
        let mut data = same_versions();
        see(&mut data, 1, "old", 1..=15);
        see(&mut data, 1, "gone", 1..=14);

        assert_plugin_changes(&data, &[removed("gone")]);
    }

    #[test]
    fn a_plugin_that_comes_back_is_no_change_but_not_unchanged() {
        for (missing, unchanged) in [
            (5..=9, true),
            (8..=10, false),
            (8..=12, false),
            (12..=13, false),
            (14..=17, false),
            (17..=18, true),
            // Missing before, during and after the range.
            (10..=16, true),
        ] {
            let mut data = same_versions();
            see(&mut data, 1, "old", 1..=20);
            see(
                &mut data,
                1,
                "a",
                (1..=20).filter(|on| !missing.contains(on)),
            );

            if unchanged {
                assert_plugins_unchanged(&data);
            } else {
                assert_plugins_unknown(&data);
            }
        }
    }

    #[test]
    fn a_change_counts_on_the_first_day_that_shows_it() {
        for (before, first, in_range) in [(1, 12, true), (10, 16, false), (11, 20, false)] {
            let mut lists = same_versions();
            see(&mut lists, 1, "old", [before, first]);
            see(&mut lists, 1, "gone", [before]);
            see(&mut lists, 1, "new", [first]);
            let mut versions = data(1..=20, |_, _| ());
            see(&mut versions, 1, "a", 1..=20);
            install(&mut versions, before, &[("a", Some("1.0"))]);
            install(&mut versions, first, &[("a", Some("2.0"))]);

            if in_range {
                assert_plugin_changes(&lists, &[added("new"), removed("gone")]);
                assert_plugin_changes(&versions, &[updated("a", "1.0", "2.0")]);
            } else {
                assert_plugins_unknown(&lists);
                assert_plugins_unknown(&versions);
            }
        }
    }

    #[test]
    fn plugins_need_a_list_on_both_sides_of_the_range() {
        for listed in [1..=10, 1..=14, 11..=20, 16..=20] {
            let mut data = same_versions();
            see(&mut data, 1, "a", listed);

            assert_plugins_unknown(&data);
        }

        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=15);
        assert_plugins_unchanged(&data);
    }

    #[test]
    fn work_that_moves_to_another_project_changes_no_plugins() {
        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=12);
        see(&mut data, 2, "b", 13..=20);
        assert_plugins_unknown(&data);

        // A third project shows that nothing changed there.
        see(&mut data, 3, "c", 1..=20);
        assert_plugins_unchanged(&data);
    }

    #[test]
    fn plugin_changes_are_found_within_each_project() {
        let mut data = same_versions();
        // The last list before the range is from the other project.
        see(&mut data, 1, "old", (1..=9).chain(12..=20));
        see(&mut data, 1, "gone", 1..=9);
        see(&mut data, 2, "b", 1..=20);
        see(&mut data, 2, "new", 14..=20);

        assert_plugin_changes(&data, &[added("new"), removed("gone")]);
    }

    #[test]
    fn a_session_in_two_projects_proves_no_change() {
        // Its list can be from either project.
        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=20);
        see(&mut data, 2, "b", 1..=20);
        see_in_session(&mut data, &[1, 2], "a", [13]);
        assert_plugins_unknown(&data);

        // "new" may have been in project 1 before the range.
        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=20);
        see(&mut data, 1, "new", 13..=20);
        assert_plugin_changes(&data, &[added("new")]);
        see_in_session(&mut data, &[1, 2], "new", [5]);
        assert_plugins_unknown(&data);
    }

    #[test]
    fn a_list_of_a_session_without_responses_is_left_out() {
        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=20);
        data.plugins_seen.push(PluginSeen {
            day: day(13),
            session: "empty".into(),
            plugin: "b".into(),
        });

        assert_plugins_unchanged(&data);
    }

    #[test]
    fn a_plugin_with_another_version_in_the_range_is_updated() {
        for on in [10, 11, 15, 16, 17] {
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, 1, "a", 1..=20);
            for day in 1..=20 {
                let version = if day < on { "1.0" } else { "2.0" };
                install(&mut data, day, &[("a", Some(version))]);
            }

            match on {
                11..=15 => assert_plugin_changes(&data, &[updated("a", "1.0", "2.0")]),
                16 => assert_plugins_unknown(&data),
                _ => assert_plugins_unchanged(&data),
            }
        }
    }

    #[test]
    fn an_update_is_known_without_lists() {
        let mut data = data(1..=20, |_, _| ());
        install(&mut data, 1, &[("a", Some("1.0"))]);
        install(&mut data, 13, &[("a", Some("2.0"))]);

        assert_plugin_changes(&data, &[updated("a", "1.0", "2.0")]);
    }

    #[test]
    fn plugins_need_installed_versions_on_both_sides_of_the_range() {
        for days in [vec![], vec![1, 14], vec![11, 20], vec![16, 20]] {
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, 1, "a", 1..=20);
            for on in days {
                install(&mut data, on, &[("a", Some("1.0"))]);
            }

            assert_plugins_unknown(&data);
        }
    }

    #[test]
    fn a_plugin_without_skills_installed_on_one_day_is_unknown() {
        let mut data = same_versions();
        see(&mut data, 1, "base", 1..=20);
        install(
            &mut data,
            13,
            &[("base", Some("1.0")), ("no-skills", Some("1.0"))],
        );

        assert_plugins_unknown(&data);
    }

    #[test]
    fn a_plugin_without_skills_missing_on_one_day_is_unknown() {
        let base = ("base", Some("1.0"));
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, 1, "base", 1..=20);
        for on in [1, 20] {
            install(&mut data, on, &[base, ("no-skills", Some("1.0"))]);
        }
        install(&mut data, 13, &[base]);

        assert_plugins_unknown(&data);
    }

    #[test]
    fn a_plugin_without_skills_installed_after_the_range_can_be_unknown() {
        // It can have been installed on the last day of the range, if the last
        // entry before it is from that day.
        for (last_without, unchanged) in [(15, false), (16, true)] {
            let base = ("base", Some("1.0"));
            let mut data = data(1..=20, |_, _| ());
            see(&mut data, 1, "base", 1..=20);
            for on in 1..=20 {
                install(&mut data, on, &[base]);
                if on > last_without {
                    install(&mut data, on, &[("no-skills", Some("1.0"))]);
                }
            }

            if unchanged {
                assert_plugins_unchanged(&data);
            } else {
                assert_plugins_unknown(&data);
            }
        }
    }

    #[test]
    fn a_newly_installed_plugin_without_skills_is_unknown() {
        let base = ("base", Some("1.0"));
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, 1, "base", 1..=20);
        install(&mut data, 1, &[base]);
        for on in [13, 20] {
            install(&mut data, on, &[base, ("no-skills", Some("1.0"))]);
        }

        assert_plugins_unknown(&data);
    }

    #[test]
    fn versions_installed_side_by_side_are_no_update() {
        let both = [("a", Some("1.0")), ("a", Some("2.0"))];
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, 1, "a", 1..=20);
        for on in [1, 13, 20] {
            install(&mut data, on, &both);
        }
        assert_plugins_unchanged(&data);

        install(&mut data, 14, &[("a", Some("1.0")), ("a", Some("3.0"))]);
        install(&mut data, 15, &[("a", Some("3.0"))]);
        assert_plugin_changes(
            &data,
            &[
                updated("a", "1.0, 2.0", "1.0, 3.0"),
                updated("a", "1.0, 3.0", "3.0"),
            ],
        );
    }

    #[test]
    fn an_unknown_plugin_version_proves_nothing() {
        let mut data = data(1..=20, |_, _| ());
        see(&mut data, 1, "a", 1..=20);
        for (on, version) in [(1, None), (11, Some("1.0")), (12, None), (20, Some("1.0"))] {
            install(&mut data, on, &[("a", version)]);
        }
        assert_plugins_unknown(&data);

        install(&mut data, 15, &[("a", Some("2.0"))]);
        assert_plugin_changes(&data, &[updated("a", "1.0", "2.0")]);

        // Known on both sides, so a day between them does not matter.
        data.plugin_versions.clear();
        for (on, version) in [(1, Some("1.0")), (12, None), (20, Some("1.0"))] {
            install(&mut data, on, &[("a", version)]);
        }
        assert_plugins_unchanged(&data);

        // The same on both sides, but unknown.
        data.plugin_versions.clear();
        for on in [1, 20] {
            install(&mut data, on, &[("a", None)]);
        }
        assert_plugins_unknown(&data);

        // Known before the range only.
        data.plugin_versions.clear();
        install(&mut data, 1, &[("a", Some("1.0"))]);
        install(&mut data, 20, &[("a", None)]);
        assert_plugins_unknown(&data);
    }

    #[test]
    fn without_changes_every_aspect_is_unchanged() {
        let mut data = same_versions();
        see(&mut data, 1, "a", 1..=20);

        let found = find(&data);
        assert_eq!(found.changes, []);
        assert_eq!(found.unchanged, Aspect::ALL);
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
            see(&mut data, 1, plugin, days);
        }
        for (on, version) in [(1, "1.0"), (13, "2.0")] {
            install(
                &mut data,
                on,
                &[("kept-b", Some(version)), ("kept-a", Some(version))],
            );
        }

        let found = find(&data);
        assert_eq!(
            found.changes,
            [
                version(&["1.0.0"], &["1.1.0"]),
                share(Aspect::Model, "model-a", 1.0, 0.0),
                share(Aspect::Model, "model-b", 0.0, 1.0),
                share(Aspect::Effort, "high", 1.0, 0.0),
                share(Aspect::Effort, "low", 0.0, 1.0),
                added("new-a"),
                added("new-b"),
                removed("gone-a"),
                removed("gone-b"),
                updated("kept-a", "1.0", "2.0"),
                updated("kept-b", "1.0", "2.0"),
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
            |row| row.setup.effort = Some("low".into()),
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
    fn an_unknown_effort_cannot_be_separated_from_the_jump() {
        let edits: [(Edit, SameSetup); 3] = [
            (|row| row.setup.effort = None, SameSetup::UnknownEffort),
            // The models alone already make it impossible.
            (
                |row| {
                    row.setup.effort = None;
                    row.setup.model = "model-b".into();
                },
                SameSetup::Inseparable,
            ),
            // Only the effort counts, not the entry point.
            (
                |row| {
                    row.setup.effort = Some("low".into());
                    row.setup.entry_point = None;
                },
                SameSetup::Inseparable,
            ),
        ];
        for (edit, expected) in edits {
            let data = data(1..=20, |on, row| {
                if on >= JUMP {
                    edit(row);
                }
            });
            assert_eq!(find(&data).same_setup, expected);
        }
    }

    #[test]
    fn calls_without_an_effort_are_compared_with_each_other() {
        assert_size(&data(1..=20, |_, row| row.setup.effort = None), LN_2);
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

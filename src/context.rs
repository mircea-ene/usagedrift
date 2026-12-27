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
            Aspect::Plugins => plugins(data, range),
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

/// What was there on each day with an entry.
type History<T> = BTreeMap<Day, BTreeSet<T>>;

/// A change between two entries. It counts on the first day that shows it.
#[derive(Clone, Copy)]
struct Step {
    last_before: Day,
    first_shown: Day,
}

impl Step {
    fn is_in(self, (start, end): (Day, Day)) -> bool {
        (start..=end).contains(&self.first_shown)
    }

    /// Also true if the change can have happened within the range and shows later.
    fn can_be_in(self, (start, end): (Day, Day)) -> bool {
        self.first_shown >= start && self.last_before <= end
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Listing {
    Added,
    Removed,
}

/// `None` if the logs show neither a change nor that nothing changed.
fn plugins(data: &Data, range: (Day, Day)) -> Option<Vec<Change>> {
    // The list of a session in several projects can belong to any of them. So
    // only what holds with and without these lists is certain.
    let certain = plugin_lists(data, false);
    let possible = plugin_lists(data, true);
    let mut listings = BTreeSet::new();
    let mut open = certain
        .values()
        .chain(possible.values())
        .any(|list| can_differ_in(list, range));
    for (project, list) in &possible {
        let with = listing_steps(list);
        let without = certain.get(project).map(listing_steps).unwrap_or_default();
        for (listing, step) in with {
            let also_without = without.get(&listing).is_some_and(|step| step.is_in(range));
            if step.is_in(range) && also_without {
                listings.insert(listing);
            }
        }
    }
    let updates = update_steps(&data.plugin_versions);
    open |= updates.iter().any(|(step, _)| step.can_be_in(range));

    let mut changes: Vec<Change> = listings
        .into_iter()
        .map(|(listing, name)| match listing {
            Listing::Added => Change::PluginAdded(name.into()),
            Listing::Removed => Change::PluginRemoved(name.into()),
        })
        .collect();
    let updates = updates.into_iter().filter(|(step, _)| step.is_in(range));
    changes.extend(updates.map(|(_, change)| change));
    if !changes.is_empty() {
        return Some(changes);
    }

    let mut installed: History<&str> = BTreeMap::new();
    let mut versions: History<Option<&str>> = BTreeMap::new();
    for entry in &data.plugin_versions {
        let plugins = installed.entry(entry.day).or_default();
        plugins.insert(&entry.plugin);
        let versions = versions.entry(entry.day).or_default();
        versions.insert(entry.version.as_deref());
    }
    // Plugins without skills are only here, not in the lists.
    open |= can_differ_in(&installed, range);
    let versions_known = both_sides(&versions, range)
        .is_some_and(|(before, after)| !before.contains(&None) && !after.contains(&None));
    let listed = certain
        .values()
        .any(|list| both_sides(list, range).is_some());
    (!open && listed && versions_known).then_some(changes)
}

/// Any difference counts, also a plugin that is missing for some days.
fn can_differ_in(list: &History<&str>, range: (Day, Day)) -> bool {
    list.iter()
        .zip(list.iter().skip(1))
        .any(|((&last_before, before), (&first_shown, after))| {
            let step = Step {
                last_before,
                first_shown,
            };
            before != after && step.can_be_in(range)
        })
}

/// The last entry before the range and the first one on or after its last day.
fn both_sides<T>(
    history: &History<T>,
    (start, end): (Day, Day),
) -> Option<(&BTreeSet<T>, &BTreeSet<T>)> {
    let (_, before) = history.range(..start).next_back()?;
    let (_, after) = history.range(end..).next()?;
    Some((before, after))
}

/// The listed plugins by project, because plugins can belong to one project.
fn plugin_lists(data: &Data, with_shared_sessions: bool) -> BTreeMap<i64, History<&str>> {
    let mut projects: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for row in &data.rows {
        let session = projects.entry(&row.id.session).or_default();
        session.insert(row.project);
    }
    let mut lists: BTreeMap<i64, History<&str>> = BTreeMap::new();
    for seen in &data.plugins_seen {
        let Some(projects) = projects.get(seen.session.as_str()) else {
            continue;
        };
        if projects.len() > 1 && !with_shared_sessions {
            continue;
        }
        for &project in projects {
            let list = lists.entry(project).or_default();
            list.entry(seen.day).or_default().insert(&seen.plugin);
        }
    }
    lists
}

/// When each plugin was first listed and first missing for good. The first list
/// of all adds nothing, and the last one removes nothing.
fn listing_steps<'a>(list: &History<&'a str>) -> BTreeMap<(Listing, &'a str), Step> {
    let mut listed: BTreeMap<&str, (Day, Day)> = BTreeMap::new();
    for (&day, plugins) in list {
        for plugin in plugins {
            listed.entry(plugin).or_insert((day, day)).1 = day;
        }
    }
    let mut steps = BTreeMap::new();
    for (plugin, (first, last)) in listed {
        if let Some(&last_before) = list.keys().rfind(|day| **day < first) {
            let step = Step {
                last_before,
                first_shown: first,
            };
            steps.insert((Listing::Added, plugin), step);
        }
        if let Some(&first_shown) = list.keys().find(|day| **day > last) {
            let step = Step {
                last_before: last,
                first_shown,
            };
            steps.insert((Listing::Removed, plugin), step);
        }
    }
    steps
}

/// Sorted by plugin and day.
fn update_steps(versions: &[PluginVersion]) -> Vec<(Step, Change)> {
    // One plugin can be installed in several versions at the same time.
    let mut installed: BTreeMap<&str, History<Option<&str>>> = BTreeMap::new();
    for entry in versions {
        let days = installed.entry(&entry.plugin).or_default();
        let versions = days.entry(entry.day).or_default();
        versions.insert(entry.version.as_deref());
    }

    let mut steps = Vec::new();
    for (name, days) in installed {
        // An unknown version shows no update, so its day is left out.
        let known: Vec<(Day, String)> = days
            .into_iter()
            .filter_map(|(day, versions)| {
                let versions: Option<Vec<&str>> = versions.into_iter().collect();
                Some((day, versions?.join(", ")))
            })
            .collect();
        for ((last_before, from), (first_shown, to)) in known.iter().zip(known.iter().skip(1)) {
            if from != to {
                let step = Step {
                    last_before: *last_before,
                    first_shown: *first_shown,
                };
                let change = Change::PluginUpdated {
                    name: name.into(),
                    from: from.clone(),
                    to: to.clone(),
                };
                steps.push((step, change));
            }
        }
    }
    steps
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

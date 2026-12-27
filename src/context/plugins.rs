//! Which plugins were added, removed or updated.

use std::collections::{BTreeMap, BTreeSet};

use super::Change;
use crate::model::{Data, Day, PluginVersion};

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
pub(super) fn changes(data: &Data, range: (Day, Day)) -> Option<Vec<Change>> {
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

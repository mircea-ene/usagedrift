//! Averages per version.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Counts, Data, Role};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VersionRow {
    pub role: Role,
    pub version: String,
    pub sessions: u64,
    pub counts: Counts,
}

/// One row per role and version, sorted by role, first day of the version and name.
pub fn table(data: &Data) -> Vec<VersionRow> {
    let mut groups = BTreeMap::new();
    for row in &data.rows {
        let version = row.setup.version.as_str();
        let first_day = data.version_first_day.get(version);
        let (sessions, counts) = groups
            .entry((row.id.role(), first_day, version))
            .or_insert_with(|| (BTreeSet::new(), Counts::default()));
        sessions.insert(row.id.session.as_str());
        *counts += row.counts;
    }
    groups
        .into_iter()
        .map(|((role, _, version), (sessions, counts))| VersionRow {
            role,
            version: version.to_string(),
            sessions: sessions.len() as u64,
            counts,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{ConversationId, Day, Row, Setup};

    fn row(session: &str, agent: Option<&str>, version: &str, day: Day, counts: Counts) -> Row {
        Row {
            id: ConversationId {
                session: session.into(),
                agent: agent.map(Into::into),
            },
            day,
            project: 1,
            setup: Setup {
                version: version.into(),
                model: "m".into(),
                effort: None,
                entry_point: None,
            },
            counts,
        }
    }

    fn calls(calls: u64) -> Counts {
        Counts {
            calls,
            ..Counts::default()
        }
    }

    fn data(rows: Vec<Row>, first_days: &[(&str, Day)]) -> Data {
        Data {
            rows,
            version_first_day: first_days
                .iter()
                .map(|&(version, day)| (version.to_string(), day))
                .collect(),
            ..Data::default()
        }
    }

    fn version_row(role: Role, version: &str, sessions: u64, counts: Counts) -> VersionRow {
        VersionRow {
            role,
            version: version.into(),
            sessions,
            counts,
        }
    }

    #[test]
    fn a_session_with_two_versions_counts_in_both_rows() {
        let day = date(2026, 1, 1);
        let data = data(
            vec![
                row("s", None, "1.0.0", day, calls(1)),
                row("s", None, "1.0.1", day, calls(2)),
            ],
            &[("1.0.0", day), ("1.0.1", day)],
        );

        assert_eq!(
            table(&data),
            [
                version_row(Role::Main, "1.0.0", 1, calls(1)),
                version_row(Role::Main, "1.0.1", 1, calls(2)),
            ]
        );
    }

    #[test]
    fn two_subagents_of_one_session_count_as_one_session() {
        let day = date(2026, 1, 1);
        let data = data(
            vec![
                row("s", Some("a"), "1.0.0", day, calls(1)),
                row("s", Some("b"), "1.0.0", day, calls(2)),
            ],
            &[("1.0.0", day)],
        );

        assert_eq!(
            table(&data),
            [version_row(Role::Subagent, "1.0.0", 1, calls(3))]
        );
    }

    #[test]
    fn rows_are_sorted_by_role_then_first_day_then_name() {
        let early = date(2026, 1, 1);
        let late = date(2026, 1, 2);
        // "2.1.9" was used first, although by name it sorts after the others.
        let data = data(
            vec![
                row("s", Some("a"), "2.1.10", late, calls(1)),
                row("s", None, "2.1.8", late, calls(1)),
                row("s", None, "2.1.9", late, calls(1)),
                row("s", None, "2.1.10", late, calls(1)),
                row("s", None, "2.1.7", late, calls(1)),
            ],
            &[
                ("2.1.10", late),
                ("2.1.7", late),
                ("2.1.8", late),
                ("2.1.9", early),
            ],
        );

        let order: Vec<_> = table(&data)
            .into_iter()
            .map(|row| (row.role, row.version))
            .collect();

        assert_eq!(
            order,
            [
                (Role::Main, "2.1.9".to_string()),
                (Role::Main, "2.1.10".to_string()),
                (Role::Main, "2.1.7".to_string()),
                (Role::Main, "2.1.8".to_string()),
                (Role::Subagent, "2.1.10".to_string()),
            ]
        );
    }

    #[test]
    fn totals_are_plain_sums_over_days_and_sessions() {
        let first = date(2026, 1, 1);
        let one = Counts {
            calls: 1,
            prompts: 2,
            writes: 3,
            hour_writes: 4,
            reads: 5,
            output: 6,
        };
        let two = Counts {
            calls: 10,
            prompts: 20,
            writes: 30,
            hour_writes: 40,
            reads: 50,
            output: 60,
        };
        let data = data(
            vec![
                row("s", None, "1.0.0", first, one),
                row("t", None, "1.0.0", date(2026, 1, 2), two),
            ],
            &[("1.0.0", first)],
        );
        let mut sum = one;
        sum += two;

        assert_eq!(table(&data), [version_row(Role::Main, "1.0.0", 2, sum)]);
    }
}

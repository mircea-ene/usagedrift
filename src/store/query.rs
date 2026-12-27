//! Reading a period from the store.

use rusqlite::types::Type;
use rusqlite::{Connection, Params, Row as SqlRow};

use super::{Store, failed};
use crate::Error;
use crate::model::{
    ConversationId, Counts, Data, Day, Period, PluginSeen, PluginVersion, Problem, Row, Setup,
    Unreadable,
};

impl Store {
    pub fn load(&self, period: Period) -> Result<Data, Error> {
        read(&self.connection, period).map_err(failed)
    }
}

fn read(connection: &Connection, period: Period) -> rusqlite::Result<Data> {
    // One transaction for all queries, so that a sync cannot happen between
    // them. It writes nothing, so dropping it is enough.
    let transaction = connection.unchecked_transaction()?;
    let (since, until) = (period.since.to_string(), period.until.to_string());
    let days = [since.as_str(), until.as_str()];
    Ok(Data {
        rows: query(
            &transaction,
            "SELECT session, agent, day, project, version, model, effort, entry_point,
               calls, prompts, writes, hour_writes, reads, output
             FROM total JOIN conversation ON conversation.id = total.conversation
             WHERE day BETWEEN ?1 AND ?2
             ORDER BY day, session, agent, project, version, model, effort, entry_point",
            days,
            row,
        )?,
        unreadable: query(
            &transaction,
            "SELECT day, version, field, problem, count FROM unreadable
             WHERE day BETWEEN ?1 AND ?2 ORDER BY day, version, field, problem, count",
            days,
            |row| {
                Ok(Unreadable {
                    day: day(row, 0)?,
                    version: row.get(1)?,
                    field: row.get(2)?,
                    problem: problem(row, 3)?,
                    count: count(row, 4)?,
                })
            },
        )?,
        project_names: query(
            &transaction,
            "SELECT id, name FROM project
             WHERE id IN (SELECT project FROM total WHERE day BETWEEN ?1 AND ?2)
             ORDER BY id",
            days,
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?,
        version_first_day: query(
            &transaction,
            "SELECT version, min(day) FROM total GROUP BY version ORDER BY version",
            [],
            |row| Ok((row.get(0)?, day(row, 1)?)),
        )?,
        plugins_seen: query(
            &transaction,
            "SELECT day, session, plugin FROM plugin_seen
             WHERE day BETWEEN ?1 AND ?2 ORDER BY day, session, plugin",
            days,
            |row| {
                Ok(PluginSeen {
                    day: day(row, 0)?,
                    session: row.get(1)?,
                    plugin: row.get(2)?,
                })
            },
        )?,
        plugin_versions: query(
            &transaction,
            "SELECT day, plugin, version FROM plugin_version AS entry
             WHERE day BETWEEN ?1 AND ?2
               OR day = (SELECT max(day) FROM plugin_version
                         WHERE plugin = entry.plugin AND day < ?1)
             ORDER BY day, plugin, version",
            days,
            |row| {
                Ok(PluginVersion {
                    day: day(row, 0)?,
                    plugin: row.get(1)?,
                    version: row.get(2)?,
                })
            },
        )?,
    })
}

fn query<T, C: FromIterator<T>>(
    connection: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(&SqlRow) -> rusqlite::Result<T>,
) -> rusqlite::Result<C> {
    connection.prepare(sql)?.query_map(params, read)?.collect()
}

fn row(row: &SqlRow) -> rusqlite::Result<Row> {
    let agent: String = row.get(1)?;
    Ok(Row {
        id: ConversationId {
            session: row.get(0)?,
            agent: Some(agent).filter(|agent| !agent.is_empty()),
        },
        day: day(row, 2)?,
        project: row.get(3)?,
        setup: Setup {
            version: row.get(4)?,
            model: row.get(5)?,
            effort: row.get(6)?,
            entry_point: row.get(7)?,
        },
        counts: Counts {
            calls: count(row, 8)?,
            prompts: count(row, 9)?,
            writes: count(row, 10)?,
            hour_writes: count(row, 11)?,
            reads: count(row, 12)?,
            output: count(row, 13)?,
        },
    })
}

fn day(row: &SqlRow, column: usize) -> rusqlite::Result<Day> {
    let text: String = row.get(column)?;
    text.parse().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
    })
}

fn problem(row: &SqlRow, column: usize) -> rusqlite::Result<Problem> {
    let name: String = row.get(column)?;
    Problem::from_name(&name)
        .ok_or_else(|| rusqlite::Error::InvalidColumnType(column, "problem".into(), Type::Text))
}

/// SQLite has no unsigned integers.
fn count(row: &SqlRow, column: usize) -> rusqlite::Result<u64> {
    let number: i64 = row.get(column)?;
    u64::try_from(number).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(column, number))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use jiff::civil::date;
    use tempfile::{TempDir, tempdir};

    use super::*;
    use crate::logs::{Conversation, Key, Scan};

    const SINCE: Day = date(2026, 12, 10);
    const UNTIL: Day = date(2026, 12, 20);
    const BEFORE: Day = date(2026, 12, 9);
    const AFTER: Day = date(2026, 12, 21);
    const PERIOD: Period = Period {
        since: SINCE,
        until: UNTIL,
    };

    fn temp_store() -> (TempDir, Store) {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("usage.db")).unwrap();
        (dir, store)
    }

    fn setup(version: &str) -> Setup {
        Setup {
            version: version.into(),
            model: "opus".into(),
            effort: None,
            entry_point: Some("cli".into()),
        }
    }

    fn key(day: Day, cwd: &Path, version: &str) -> Key {
        Key {
            day,
            cwd: cwd.into(),
            setup: setup(version),
        }
    }

    fn counts(calls: u64) -> Counts {
        Counts {
            calls,
            prompts: 2,
            writes: 3,
            hour_writes: 4,
            reads: 5,
            output: 6,
        }
    }

    fn conversation(session: &str, agent: Option<&str>, totals: Vec<(Key, u64)>) -> Conversation {
        Conversation {
            id: ConversationId {
                session: session.into(),
                agent: agent.map(String::from),
            },
            totals: totals
                .into_iter()
                .map(|(key, calls)| (key, counts(calls)))
                .collect(),
            plugins: BTreeSet::new(),
            unreadable: vec![],
        }
    }

    fn sync(store: &mut Store, conversations: Vec<Conversation>) {
        let scan = Scan {
            conversations,
            installed: vec![],
            shared_ids: 0,
        };
        store.sync(&scan, UNTIL).unwrap();
    }

    fn install(store: &mut Store, day: Day, installed: &[(&str, Option<&str>)]) {
        let scan = Scan {
            conversations: vec![],
            installed: installed
                .iter()
                .map(|&(plugin, version)| (plugin.into(), version.map(String::from)))
                .collect(),
            shared_ids: 0,
        };
        store.sync(&scan, day).unwrap();
    }

    /// Outside any repository, so the folder is its own project.
    fn folder(dir: &TempDir, name: &str) -> PathBuf {
        dir.path().join(name)
    }

    #[test]
    fn empty_store_has_no_data() {
        let (_dir, store) = temp_store();
        assert_eq!(store.load(PERIOD).unwrap(), Data::default());
    }

    #[test]
    fn only_the_days_of_the_period_are_loaded() {
        let (dir, mut store) = temp_store();
        let cwd = folder(&dir, "a");
        let days = [BEFORE, SINCE, UNTIL, AFTER];
        let mut main = conversation(
            "s1",
            None,
            days.map(|day| (key(day, &cwd, "1"), 1)).to_vec(),
        );
        main.plugins = days.map(|day| (day, "p".to_string())).into();
        main.unreadable = days
            .map(|day| Unreadable {
                day,
                version: None,
                field: "line".into(),
                problem: Problem::InvalidJson,
                count: 7,
            })
            .to_vec();
        sync(&mut store, vec![main]);
        let data = store.load(PERIOD).unwrap();
        let loaded: Vec<Day> = data.rows.iter().map(|row| row.day).collect();
        assert_eq!(loaded, [SINCE, UNTIL]);
        let unreadable = [SINCE, UNTIL].map(|day| Unreadable {
            day,
            version: None,
            field: "line".into(),
            problem: Problem::InvalidJson,
            count: 7,
        });
        assert_eq!(data.unreadable, unreadable);
        let seen = [SINCE, UNTIL].map(|day| PluginSeen {
            day,
            session: "s1".into(),
            plugin: "p".into(),
        });
        assert_eq!(data.plugins_seen, seen);
    }

    #[test]
    fn every_problem_of_a_field_is_loaded() {
        let (_dir, mut store) = temp_store();
        let mut main = conversation("s1", None, vec![]);
        main.unreadable = Problem::ALL
            .map(|problem| Unreadable {
                day: SINCE,
                version: Some("1".into()),
                field: "model".into(),
                problem,
                count: 7,
            })
            .to_vec();
        sync(&mut store, vec![main.clone()]);
        let mut loaded = store.load(PERIOD).unwrap().unreadable;
        loaded.sort_unstable();
        assert_eq!(loaded, main.unreadable);
    }

    #[test]
    fn an_unknown_problem_is_an_error() {
        let (_dir, mut store) = temp_store();
        let mut main = conversation("s1", None, vec![]);
        main.unreadable = vec![Unreadable {
            day: SINCE,
            version: None,
            field: "model".into(),
            problem: Problem::Missing,
            count: 7,
        }];
        sync(&mut store, vec![main]);
        store.load(PERIOD).unwrap();
        store
            .connection
            .execute("UPDATE unreadable SET problem = 'other'", [])
            .unwrap();
        let error = store.load(PERIOD).unwrap_err();
        assert!(matches!(error, Error::Store(_)), "{error:?}");
    }

    #[test]
    fn every_value_of_a_row_is_loaded() {
        let (dir, mut store) = temp_store();
        let cwd = folder(&dir, "a");
        let mut known = key(SINCE, &cwd, "1");
        known.setup.effort = Some("high".into());
        known.setup.entry_point = None;
        let main = conversation("s1", None, vec![(known.clone(), 1)]);
        let agent = conversation("s1", Some("x"), vec![(key(UNTIL, &cwd, "2"), 8)]);
        sync(&mut store, vec![main, agent]);
        let data = store.load(PERIOD).unwrap();
        let project = data.rows[0].project;
        let row = |agent: Option<&str>, day, setup, calls| Row {
            id: ConversationId {
                session: "s1".into(),
                agent: agent.map(String::from),
            },
            day,
            project,
            setup,
            counts: counts(calls),
        };
        assert_eq!(
            data.rows,
            [
                row(None, SINCE, known.setup, 1),
                row(Some("x"), UNTIL, setup("2"), 8),
            ]
        );
        assert_eq!(data.rows[1].setup.effort, None);
    }

    #[test]
    fn rows_are_sorted_by_day_session_agent_project_and_setup() {
        let (dir, mut store) = temp_store();
        let [a, b] = ["a", "b"].map(|name| folder(&dir, name));
        // The first sync gives `a` the lower project id.
        sync(
            &mut store,
            vec![conversation("s0", None, vec![(key(BEFORE, &a, "1"), 1)])],
        );
        let late = conversation("s1", None, vec![(key(UNTIL, &a, "1"), 1)]);
        sync(&mut store, vec![late]);
        let second = conversation("s2", None, vec![(key(SINCE, &a, "1"), 2)]);
        let agent = conversation("s1", Some("x"), vec![(key(SINCE, &a, "1"), 3)]);
        sync(&mut store, vec![second, agent]);
        let mut totals = vec![(key(SINCE, &b, "1"), 4), (key(SINCE, &a, "2"), 5)];
        totals.push((key(SINCE, &a, "1"), 6));
        totals.push((key(UNTIL, &a, "1"), 1));
        sync(&mut store, vec![conversation("s1", None, totals)]);
        let data = store.load(PERIOD).unwrap();
        let calls: Vec<u64> = data.rows.iter().map(|row| row.counts.calls).collect();
        assert_eq!(calls, [6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn only_projects_of_the_loaded_rows_have_a_name() {
        let (dir, mut store) = temp_store();
        let [a, b, c] = ["a", "b", "c"].map(|name| folder(&dir, name));
        let totals = vec![
            (key(BEFORE, &a, "1"), 1),
            (key(SINCE, &b, "1"), 1),
            (key(AFTER, &c, "1"), 1),
        ];
        sync(&mut store, vec![conversation("s1", None, totals)]);
        let data = store.load(PERIOD).unwrap();
        let expected = BTreeMap::from([(data.rows[0].project, "b".to_string())]);
        assert_eq!(data.project_names, expected);
    }

    #[test]
    fn first_day_of_a_version_covers_the_whole_history() {
        let (dir, mut store) = temp_store();
        let cwd = folder(&dir, "a");
        let totals = vec![
            (key(BEFORE, &cwd, "1"), 1),
            (key(SINCE, &cwd, "1"), 1),
            (key(AFTER, &cwd, "2"), 1),
        ];
        sync(&mut store, vec![conversation("s1", None, totals)]);
        let data = store.load(PERIOD).unwrap();
        let expected = BTreeMap::from([("1".to_string(), BEFORE), ("2".to_string(), AFTER)]);
        assert_eq!(data.version_first_day, expected);
    }

    #[test]
    fn plugin_versions_include_the_last_day_before_the_period() {
        let (_dir, mut store) = temp_store();
        let early = date(2026, 12, 1);
        install(&mut store, early, &[("p", Some("0.9")), ("old", None)]);
        install(
            &mut store,
            BEFORE,
            &[("p", Some("1.1")), ("p", Some("1.0"))],
        );
        install(&mut store, SINCE, &[("p", Some("2.0"))]);
        install(&mut store, UNTIL, &[("p", Some("2.0")), ("new", None)]);
        install(&mut store, AFTER, &[("p", Some("3.0"))]);
        let entry = |day, plugin: &str, version: Option<&str>| PluginVersion {
            day,
            plugin: plugin.into(),
            version: version.map(String::from),
        };
        assert_eq!(
            store.load(PERIOD).unwrap().plugin_versions,
            [
                entry(early, "old", None),
                entry(BEFORE, "p", Some("1.0")),
                entry(BEFORE, "p", Some("1.1")),
                entry(SINCE, "p", Some("2.0")),
                entry(UNTIL, "new", None),
                entry(UNTIL, "p", Some("2.0")),
            ]
        );
    }

    #[test]
    fn load_gives_up_while_another_run_is_writing() {
        let (dir, store) = temp_store();
        let file = dir.path().join("usage.db");
        let waiting = Store::open_waiting(&file, Duration::from_millis(100)).unwrap();
        store.connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let error = waiting.load(PERIOD).unwrap_err();
        assert!(matches!(error, Error::StoreBusy), "{error:?}");
        store.connection.execute_batch("ROLLBACK").unwrap();
        waiting.load(PERIOD).unwrap();
    }
}

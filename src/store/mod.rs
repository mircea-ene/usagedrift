//! The SQLite file: schema, opening and sync.

use std::collections::{BTreeMap, HashSet};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::logs::{Conversation, Scan};
use crate::model::{Counts, Day, Setup};
use crate::project;

mod query;

/// How long to wait for another run that is writing.
const WAIT: Duration = Duration::from_secs(5);

/// The `user_version` of the file. 0 is a file without tables.
const FORMAT: i64 = 1;

/// The `application_id` of the file, "usdr". It tells a store from the
/// databases of other programs.
const MARKER: i32 = 0x7573_6472;

const SCHEMA: &str = "
CREATE TABLE project(id INTEGER PRIMARY KEY, path_hash BLOB NOT NULL UNIQUE, name TEXT NOT NULL);
CREATE TABLE folder(cwd_hash BLOB PRIMARY KEY, project INTEGER NOT NULL REFERENCES project);
CREATE TABLE conversation(id INTEGER PRIMARY KEY, session TEXT NOT NULL, agent TEXT NOT NULL,
  responses INTEGER NOT NULL, UNIQUE(session, agent));              -- agent '' is the main session
CREATE TABLE total(conversation INTEGER NOT NULL REFERENCES conversation ON DELETE CASCADE,
  day TEXT NOT NULL, project INTEGER NOT NULL REFERENCES project, version TEXT NOT NULL,
  model TEXT NOT NULL, effort TEXT, entry_point TEXT, calls INTEGER NOT NULL, prompts INTEGER NOT NULL,
  writes INTEGER NOT NULL, hour_writes INTEGER NOT NULL, reads INTEGER NOT NULL, output INTEGER NOT NULL);
CREATE INDEX total_day ON total(day);
CREATE TABLE unreadable(conversation INTEGER NOT NULL REFERENCES conversation ON DELETE CASCADE,
  day TEXT NOT NULL, version TEXT, field TEXT NOT NULL, problem TEXT NOT NULL,
  count INTEGER NOT NULL);
CREATE TABLE plugin_seen(session TEXT NOT NULL, day TEXT NOT NULL, plugin TEXT NOT NULL,
  PRIMARY KEY(session, day, plugin));
CREATE TABLE plugin_version(day TEXT NOT NULL, plugin TEXT NOT NULL, version TEXT);
CREATE INDEX plugin_version_day ON plugin_version(plugin, day);
";

#[derive(Debug)]
pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(file: &Path) -> Result<Store, Error> {
        Store::open_waiting(file, WAIT)
    }

    fn open_waiting(file: &Path, wait: Duration) -> Result<Store, Error> {
        let usable = create_file(file)
            .and_then(|()| is_empty_or_store(file))
            .map_err(|source| Error::Io {
                path: file.to_path_buf(),
                source,
            })?;
        if !usable {
            return Err(Error::NotAStore(file.to_path_buf()));
        }
        let Some((connection, found)) = connect(file, wait).map_err(failed)? else {
            return Err(Error::NotAStore(file.to_path_buf()));
        };
        if found > FORMAT {
            return Err(Error::NewerStore {
                found,
                known: FORMAT,
            });
        }
        Ok(Store { connection })
    }

    pub fn sessions(&self) -> Result<HashSet<String>, Error> {
        stored_sessions(&self.connection).map_err(failed)
    }

    pub fn sync(&mut self, scan: &Scan, today: Day) -> Result<(), Error> {
        save(&mut self.connection, scan, today).map_err(failed)
    }
}

fn failed(error: rusqlite::Error) -> Error {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy) => Error::StoreBusy,
        _ => Error::Store(error),
    }
}

/// Creates the file and its folder for this user only. SQLite would use the
/// default permissions. An existing file stays as it is.
fn create_file(file: &Path) -> io::Result<()> {
    let mut folder = DirBuilder::new();
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        folder.mode(0o700);
        options.mode(0o600);
    }
    if let Some(parent) = file.parent() {
        folder.recursive(true).create(parent)?;
    }
    match options.write(true).create_new(true).open(file) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

/// Reads the header without SQLite, which can change the file of another
/// program or leave files next to it just by opening it. This must happen
/// before SQLite opens the file: on Unix, closing a file releases all locks
/// that the process holds on it.
fn is_empty_or_store(file: &Path) -> io::Result<bool> {
    let mut header = Vec::new();
    File::open(file)?.take(100).read_to_end(&mut header)?;
    let is_store = header.starts_with(b"SQLite format 3\0")
        && header.get(68..72) == Some(&MARKER.to_be_bytes()[..]);
    Ok(header.is_empty() || is_store)
}

/// Opens the file, creates the tables if it is empty, and returns its format.
/// `None` if another program has written to the file since its header was read.
fn connect(file: &Path, wait: Duration) -> rusqlite::Result<Option<(Connection, i64)>> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut connection = Connection::open_with_flags(file, flags)?;
    connection.busy_timeout(wait)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    if marker(&connection)? != MARKER {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Another run may have created the tables in the meantime.
        if marker(&transaction)? != MARKER {
            if !is_empty(&transaction)? {
                return Ok(None);
            }
            transaction.execute_batch(SCHEMA)?;
            transaction.pragma_update(None, "application_id", MARKER)?;
            transaction.pragma_update(None, "user_version", FORMAT)?;
        }
        transaction.commit()?;
    }
    let found = format(&connection)?;
    Ok(Some((connection, found)))
}

fn marker(connection: &Connection) -> rusqlite::Result<i32> {
    connection.pragma_query_value(None, "application_id", |row| row.get(0))
}

fn is_empty(connection: &Connection) -> rusqlite::Result<bool> {
    let has_tables: bool =
        connection.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
            row.get(0)
        })?;
    Ok(!has_tables && marker(connection)? == 0 && format(connection)? == 0)
}

fn format(connection: &Connection) -> rusqlite::Result<i64> {
    connection.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn stored_sessions(connection: &Connection) -> rusqlite::Result<HashSet<String>> {
    connection
        .prepare("SELECT DISTINCT session FROM conversation")?
        .query_map([], |row| row.get(0))?
        .collect()
}

fn save(connection: &mut Connection, scan: &Scan, today: Day) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut accepted = Vec::new();
    for conversation in &scan.conversations {
        save_plugins(&transaction, conversation)?;
        if let Some(id) = accept(&transaction, conversation)? {
            accepted.push((id, conversation));
        }
    }
    delete_totals(&transaction, accepted.iter().map(|&(id, _)| id))?;
    for (id, conversation) in accepted {
        insert_totals(&transaction, id, conversation)?;
    }
    // An empty list means unknown, not that no plugin is installed.
    if !scan.installed.is_empty() {
        transaction.execute(
            "DELETE FROM plugin_version WHERE day = ?1",
            [today.to_string()],
        )?;
    }
    let mut insert = transaction
        .prepare("INSERT INTO plugin_version(day, plugin, version) VALUES (?1, ?2, ?3)")?;
    for (plugin, version) in &scan.installed {
        insert.execute(params![today.to_string(), plugin, version])?;
    }
    drop(insert);
    transaction.commit()
}

fn save_plugins(connection: &Connection, conversation: &Conversation) -> rusqlite::Result<()> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO plugin_seen(session, day, plugin) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
    )?;
    for (day, plugin) in &conversation.plugins {
        insert.execute(params![conversation.id.session, day.to_string(), plugin])?;
    }
    Ok(())
}

/// The id of the conversation if its new totals replace the stored ones, or
/// `None` if the store knows more responses, because logs have been deleted.
fn accept(connection: &Connection, conversation: &Conversation) -> rusqlite::Result<Option<i64>> {
    let calls: u64 = conversation
        .totals
        .values()
        .map(|counts| counts.calls)
        .sum();
    let unreadable: u64 = conversation
        .unreadable
        .iter()
        .map(|entry| entry.count)
        .sum();
    connection
        .prepare_cached(
            "INSERT INTO conversation(session, agent, responses) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET responses = excluded.responses
             WHERE excluded.responses >= conversation.responses
             RETURNING id",
        )?
        .query_row(
            params![
                conversation.id.session,
                conversation.id.agent.as_deref().unwrap_or(""),
                integer(calls + unreadable)?,
            ],
            |row| row.get(0),
        )
        .optional()
}

/// Deletes for all conversations at once, because these tables have no index
/// on the conversation. One by one, every deletion would read all rows.
fn delete_totals(
    connection: &Connection,
    conversations: impl Iterator<Item = i64>,
) -> rusqlite::Result<()> {
    let ids = serde_json::Value::from_iter(conversations).to_string();
    for table in ["total", "unreadable"] {
        connection.execute(
            &format!("DELETE FROM {table} WHERE conversation IN (SELECT value FROM json_each(?1))"),
            [&ids],
        )?;
    }
    Ok(())
}

fn insert_totals(
    connection: &Connection,
    id: i64,
    conversation: &Conversation,
) -> rusqlite::Result<()> {
    // Several working folders can belong to one project.
    let mut totals: BTreeMap<(Day, i64, &Setup), Counts> = BTreeMap::new();
    for (key, counts) in &conversation.totals {
        let project = project_id(connection, &key.cwd)?;
        *totals.entry((key.day, project, &key.setup)).or_default() += *counts;
    }
    let mut insert = connection.prepare_cached(
        "INSERT INTO total(conversation, day, project, version, model, effort, entry_point,
           calls, prompts, writes, hour_writes, reads, output)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for ((day, project, setup), counts) in totals {
        insert.execute(params![
            id,
            day.to_string(),
            project,
            setup.version,
            setup.model,
            setup.effort,
            setup.entry_point,
            integer(counts.calls)?,
            integer(counts.prompts)?,
            integer(counts.writes)?,
            integer(counts.hour_writes)?,
            integer(counts.reads)?,
            integer(counts.output)?,
        ])?;
    }

    let mut insert = connection.prepare_cached(
        "INSERT INTO unreadable(conversation, day, version, field, problem, count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for entry in &conversation.unreadable {
        insert.execute(params![
            id,
            entry.day.to_string(),
            entry.version,
            entry.field,
            entry.problem.name(),
            integer(entry.count)?,
        ])?;
    }
    Ok(())
}

/// The project of a working folder. The first one found is kept, because the
/// folder can be deleted or moved later.
fn project_id(connection: &Connection, cwd: &Path) -> rusqlite::Result<i64> {
    let cwd_hash = hash(cwd);
    let known = connection
        .prepare_cached("SELECT project FROM folder WHERE cwd_hash = ?1")?
        .query_row([cwd_hash], |row| row.get(0))
        .optional()?;
    if let Some(id) = known {
        return Ok(id);
    }
    let project = project::resolve(cwd);
    let path_hash = hash(&project.path);
    connection.execute(
        "INSERT INTO project(path_hash, name) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        params![path_hash, project.name],
    )?;
    let id = connection.query_row(
        "SELECT id FROM project WHERE path_hash = ?1",
        [path_hash],
        |row| row.get(0),
    )?;
    connection.execute(
        "INSERT INTO folder(cwd_hash, project) VALUES (?1, ?2)",
        params![cwd_hash, id],
    )?;
    Ok(id)
}

fn hash(path: &Path) -> [u8; 32] {
    Sha256::digest(path.to_string_lossy().as_bytes()).into()
}

/// SQLite has no unsigned integers.
fn integer(count: u64) -> rusqlite::Result<i64> {
    i64::try_from(count).map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::env;
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};

    use jiff::civil::date;
    use rusqlite::types::Value;
    use tempfile::{TempDir, tempdir};

    use super::*;
    use crate::logs::{Conversation, Key};
    use crate::model::{ConversationId, Counts, Problem, Setup, Unreadable};

    const TODAY: Day = date(2026, 12, 27);

    fn temp_store() -> (TempDir, Store) {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("usage.db")).unwrap();
        (dir, store)
    }

    fn repo(path: PathBuf) -> PathBuf {
        fs::create_dir_all(path.join(".git")).unwrap();
        path
    }

    fn key(cwd: impl Into<PathBuf>) -> Key {
        Key {
            day: TODAY,
            cwd: cwd.into(),
            setup: Setup {
                version: "2.1.346".into(),
                model: "opus".into(),
                effort: None,
                entry_point: Some("cli".into()),
            },
        }
    }

    fn counts(calls: u64) -> Counts {
        Counts {
            calls,
            prompts: 1,
            writes: 20,
            hour_writes: 10,
            reads: 30,
            output: 40,
        }
    }

    fn unreadable(count: u64) -> Unreadable {
        Unreadable {
            day: TODAY,
            version: None,
            field: "line".into(),
            problem: Problem::InvalidJson,
            count,
        }
    }

    fn conversation(session: &str, agent: Option<&str>, totals: &[(Key, Counts)]) -> Conversation {
        Conversation {
            id: ConversationId {
                session: session.into(),
                agent: agent.map(String::from),
            },
            totals: totals.iter().cloned().collect::<BTreeMap<_, _>>(),
            plugins: BTreeSet::new(),
            unreadable: vec![],
        }
    }

    fn scan(conversations: Vec<Conversation>) -> Scan {
        Scan {
            conversations,
            installed: vec![],
            shared_ids: 0,
        }
    }

    /// The content of every table, sorted.
    fn dump(store: &Store) -> BTreeMap<String, Vec<Vec<Value>>> {
        let tables: Vec<String> = rows(
            store,
            "SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name",
        )
        .into_iter()
        .map(|row| match &row[0] {
            Value::Text(name) => name.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
        assert_eq!(tables.len(), 7);
        tables
            .into_iter()
            .map(|table| {
                let mut content = rows(store, &format!("SELECT * FROM {table}"));
                content.sort_by_key(|row| format!("{row:?}"));
                (table, content)
            })
            .collect()
    }

    fn rows(store: &Store, sql: &str) -> Vec<Vec<Value>> {
        let mut statement = store.connection.prepare(sql).unwrap();
        let columns = statement.column_count();
        statement
            .query_map([], |row| (0..columns).map(|at| row.get(at)).collect())
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn numbers(store: &Store, sql: &str) -> Vec<i64> {
        rows(store, sql)
            .into_iter()
            .map(|row| match row[..] {
                [Value::Integer(number)] => number,
                _ => panic!("{row:?}"),
            })
            .collect()
    }

    #[test]
    fn syncing_twice_changes_nothing() {
        let (dir, mut store) = temp_store();
        let mut main = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        main.unreadable = vec![unreadable(2)];
        main.plugins = BTreeSet::from([(TODAY, "a".into())]);
        let agent = conversation("s1", Some("x"), &[(key(dir.path()), counts(5))]);
        let mut scan = scan(vec![main, agent]);
        scan.installed = vec![("a".into(), Some("1.0".into())), ("b".into(), None)];
        store.sync(&scan, TODAY).unwrap();
        let first = dump(&store);
        assert!(first.values().all(|rows| !rows.is_empty()), "{first:?}");
        store.sync(&scan, TODAY).unwrap();
        assert_eq!(dump(&store), first);
    }

    #[test]
    fn every_value_is_stored_in_its_column() {
        let (dir, mut store) = temp_store();
        let mut main = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        main.unreadable = vec![unreadable(2)];
        let agent = conversation("s1", Some("x"), &[]);
        store.sync(&scan(vec![main, agent]), TODAY).unwrap();
        let text = |text: &str| Value::Text(text.into());
        assert_eq!(
            rows(
                &store,
                "SELECT day, version, model, effort, entry_point,
                 calls, prompts, writes, hour_writes, reads, output FROM total"
            ),
            [[
                text("2026-12-27"),
                text("2.1.346"),
                text("opus"),
                Value::Null,
                text("cli"),
                Value::Integer(3),
                Value::Integer(1),
                Value::Integer(20),
                Value::Integer(10),
                Value::Integer(30),
                Value::Integer(40),
            ]]
        );
        assert_eq!(
            rows(
                &store,
                "SELECT day, version, field, problem, count FROM unreadable"
            ),
            [[
                text("2026-12-27"),
                Value::Null,
                text("line"),
                text("invalid_json"),
                Value::Integer(2)
            ]]
        );
        assert_eq!(
            rows(
                &store,
                "SELECT session, agent, responses FROM conversation ORDER BY agent"
            ),
            [
                [text("s1"), text(""), Value::Integer(5)],
                [text("s1"), text("x"), Value::Integer(0)],
            ]
        );
    }

    #[test]
    fn fewer_responses_keep_the_stored_totals() {
        let (dir, mut store) = temp_store();
        let mut full = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        full.unreadable = vec![unreadable(2)];
        store.sync(&scan(vec![full]), TODAY).unwrap();
        let before = dump(&store);
        let mut partial = conversation("s1", None, &[(key(dir.path()), counts(4))]);
        store.sync(&scan(vec![partial.clone()]), TODAY).unwrap();
        assert_eq!(dump(&store), before);
        partial.totals.clear();
        partial.unreadable = vec![unreadable(4)];
        store.sync(&scan(vec![partial]), TODAY).unwrap();
        assert_eq!(dump(&store), before);
    }

    #[test]
    fn as_many_or_more_responses_replace_the_stored_ones() {
        let (dir, mut store) = temp_store();
        let mut old = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        old.unreadable = vec![unreadable(2)];
        let other = conversation("s1", Some("x"), &[(key(dir.path()), counts(7))]);
        store.sync(&scan(vec![old, other]), TODAY).unwrap();

        // The two unreadable responses can be read now.
        let same = conversation("s1", None, &[(key(dir.path()), counts(5))]);
        store.sync(&scan(vec![same]), TODAY).unwrap();
        let calls = "SELECT calls FROM total ORDER BY calls";
        assert_eq!(numbers(&store, calls), [5, 7]);
        assert!(numbers(&store, "SELECT count FROM unreadable").is_empty());

        let mut more = conversation("s1", None, &[(key(dir.path()), counts(5))]);
        more.unreadable = vec![unreadable(1)];
        store.sync(&scan(vec![more]), TODAY).unwrap();
        assert_eq!(numbers(&store, calls), [5, 7]);
        assert_eq!(numbers(&store, "SELECT count FROM unreadable"), [1]);
        assert_eq!(
            numbers(
                &store,
                "SELECT responses FROM conversation ORDER BY responses"
            ),
            [6, 7]
        );
    }

    #[test]
    fn conversation_missing_from_the_scan_stays() {
        let (dir, mut store) = temp_store();
        let old = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        store.sync(&scan(vec![old]), TODAY).unwrap();
        let new = conversation("s2", None, &[(key(dir.path()), counts(4))]);
        store.sync(&scan(vec![new]), TODAY).unwrap();
        assert_eq!(
            numbers(&store, "SELECT calls FROM total ORDER BY calls"),
            [3, 4]
        );
        assert_eq!(
            store.sessions().unwrap(),
            HashSet::from(["s1".into(), "s2".into()])
        );
    }

    #[test]
    fn folders_of_one_project_share_one_row() {
        let (dir, mut store) = temp_store();
        let main = repo(dir.path().join("repo"));
        let totals = [(key(&main), counts(3)), (key(main.join("src")), counts(4))];
        store
            .sync(&scan(vec![conversation("s1", None, &totals)]), TODAY)
            .unwrap();
        assert_eq!(numbers(&store, "SELECT calls FROM total"), [7]);
        assert_eq!(numbers(&store, "SELECT output FROM total"), [80]);
        assert_eq!(
            rows(&store, "SELECT name FROM project"),
            [[Value::Text("repo".into())]]
        );
        assert_eq!(numbers(&store, "SELECT count(*) FROM folder"), [2]);
    }

    #[test]
    fn folders_with_the_same_name_are_two_projects() {
        let (dir, mut store) = temp_store();
        let totals = ["a", "b"].map(|parent| {
            let path = repo(dir.path().join(parent).join("repo"));
            (key(path), counts(1))
        });
        store
            .sync(&scan(vec![conversation("s1", None, &totals)]), TODAY)
            .unwrap();
        assert_eq!(
            numbers(&store, "SELECT count(DISTINCT project) FROM total"),
            [2]
        );
    }

    #[test]
    fn folder_keeps_its_first_project_after_it_is_deleted() {
        let (dir, mut store) = temp_store();
        let main = repo(dir.path().join("repo"));
        let worktree = dir.path().join("elsewhere");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(worktree.join(".git"), "gitdir: ../repo/.git/worktrees/a\n").unwrap();
        let totals = [(key(&worktree), counts(3))];
        let scan = scan(vec![conversation("s1", None, &totals)]);
        store.sync(&scan, TODAY).unwrap();
        let before = dump(&store);
        fs::remove_dir_all(&worktree).unwrap();
        fs::remove_dir_all(&main).unwrap();
        store.sync(&scan, TODAY).unwrap();
        assert_eq!(dump(&store), before);
    }

    #[test]
    fn seen_plugins_stay_and_versions_of_the_same_day_are_replaced() {
        let (_dir, mut store) = temp_store();
        let yesterday = date(2026, 12, 26);
        let sync = |store: &mut Store, seen: &str, version: &str, today| {
            let mut conversation = conversation("s1", None, &[]);
            conversation.plugins = BTreeSet::from([(TODAY, seen.into())]);
            let mut scan = scan(vec![conversation]);
            scan.installed = vec![("p".into(), Some(version.into()))];
            store.sync(&scan, today).unwrap();
        };
        sync(&mut store, "a", "1.0", yesterday);
        sync(&mut store, "b", "1.1", TODAY);
        sync(&mut store, "b", "1.2", TODAY);
        let text = |text: &str| Value::Text(text.into());
        assert_eq!(
            rows(&store, "SELECT plugin FROM plugin_seen ORDER BY plugin"),
            [[text("a")], [text("b")]]
        );
        assert_eq!(
            rows(
                &store,
                "SELECT day, version FROM plugin_version ORDER BY day"
            ),
            [
                [text("2026-12-26"), text("1.0")],
                [text("2026-12-27"), text("1.2")]
            ]
        );
    }

    #[test]
    fn every_installed_version_is_kept_and_the_same_day_is_replaced() {
        let (_dir, mut store) = temp_store();
        let sync = |store: &mut Store, installed: &[(&str, Option<&str>)], today| {
            let mut scan = scan(vec![]);
            scan.installed = installed
                .iter()
                .map(|&(plugin, version)| (plugin.into(), version.map(String::from)))
                .collect();
            store.sync(&scan, today).unwrap();
        };
        let yesterday = date(2026, 12, 26);
        sync(&mut store, &[("p", Some("1.0"))], yesterday);
        sync(&mut store, &[("p", Some("1.0")), ("q", None)], TODAY);
        sync(
            &mut store,
            &[("p", None), ("p", Some("1.1")), ("p", Some("1.2"))],
            TODAY,
        );
        let text = |text: &str| Value::Text(text.into());
        assert_eq!(
            rows(
                &store,
                "SELECT day, plugin, version FROM plugin_version ORDER BY day, plugin, version"
            ),
            [
                [text("2026-12-26"), text("p"), text("1.0")],
                [text("2026-12-27"), text("p"), Value::Null],
                [text("2026-12-27"), text("p"), text("1.1")],
                [text("2026-12-27"), text("p"), text("1.2")],
            ]
        );
    }

    /// An empty list means unknown: the file is missing or was not read.
    #[test]
    fn empty_plugin_list_keeps_the_versions_of_the_day() {
        let (_dir, mut store) = temp_store();
        let mut listed = scan(vec![]);
        listed.installed = vec![("p".into(), Some("1.0".into()))];
        store.sync(&listed, TODAY).unwrap();
        let before = dump(&store);
        store.sync(&scan(vec![]), TODAY).unwrap();
        assert_eq!(dump(&store), before);
    }

    #[test]
    fn opening_again_keeps_the_content() {
        let (dir, mut store) = temp_store();
        let totals = [(key(dir.path()), counts(3))];
        store
            .sync(&scan(vec![conversation("s1", None, &totals)]), TODAY)
            .unwrap();
        let before = dump(&store);
        drop(store);
        let store = Store::open(&dir.path().join("usage.db")).unwrap();
        assert_eq!(dump(&store), before);
    }

    #[test]
    fn newer_format_is_an_error_and_leaves_the_file_alone() {
        let (dir, store) = temp_store();
        let file = dir.path().join("usage.db");
        store
            .connection
            .pragma_update(None, "user_version", 2)
            .unwrap();
        drop(store);
        let before = fs::read(&file).unwrap();
        let error = Store::open(&file).unwrap_err();
        assert!(
            matches!(error, Error::NewerStore { found: 2, known: 1 }),
            "{error:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), before);
    }

    /// The name and content of every file in a folder.
    fn files(dir: &Path) -> BTreeMap<OsString, Vec<u8>> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
            .collect()
    }

    fn assert_refused(dir: &Path) {
        let file = dir.join("usage.db");
        let before = files(dir);
        let error = Store::open(&file).unwrap_err();
        assert!(
            matches!(&error, Error::NotAStore(path) if *path == file),
            "{error:?}"
        );
        assert!(files(dir) == before, "a file changed");
    }

    #[test]
    fn database_of_another_program_is_refused_and_stays() {
        for content in [
            "CREATE TABLE a(b)",
            "PRAGMA application_id = 1",
            "PRAGMA application_id = 1; PRAGMA user_version = 9; CREATE TABLE a(b)",
            "PRAGMA journal_mode = WAL; CREATE TABLE a(b)",
        ] {
            let dir = tempdir().unwrap();
            let other = Connection::open(dir.path().join("usage.db")).unwrap();
            other.execute_batch(content).unwrap();
            // Also while the other program is running.
            assert_refused(dir.path());
            drop(other);
            assert_refused(dir.path());
        }
    }

    /// Another program can write to an empty file after its header was read.
    #[test]
    fn file_that_got_content_before_the_store_was_created_is_refused() {
        for content in [
            "CREATE TABLE a(b)",
            "PRAGMA application_id = 1",
            "PRAGMA user_version = 1; CREATE TABLE a(b)",
            "PRAGMA user_version = 9",
        ] {
            let dir = tempdir().unwrap();
            let file = dir.path().join("usage.db");
            let other = Connection::open(&file).unwrap();
            other.execute_batch(content).unwrap();
            drop(other);
            let before = files(dir.path());
            assert!(connect(&file, WAIT).unwrap().is_none(), "{content}");
            assert!(files(dir.path()) == before, "{content}: a file changed");
        }
    }

    #[test]
    fn file_that_is_no_database_is_refused_and_stays() {
        let notes = "These are notes and not a database. ".repeat(40);
        for content in ["x", "SQLite format 3\0", &notes] {
            let dir = tempdir().unwrap();
            fs::write(dir.path().join("usage.db"), content).unwrap();
            assert_refused(dir.path());
        }
    }

    #[test]
    fn empty_file_becomes_a_store() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("usage.db");
        fs::write(&file, "").unwrap();
        Store::open(&file).unwrap();
        let store = Store::open(&file).unwrap();
        assert_eq!(numbers(&store, "PRAGMA user_version"), [1]);
        assert_eq!(numbers(&store, "PRAGMA application_id"), [0x7573_6472]);
    }

    #[test]
    fn sync_that_fails_halfway_changes_nothing() {
        let (dir, mut store) = temp_store();
        let mut old = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        old.unreadable = vec![unreadable(1)];
        store.sync(&scan(vec![old]), TODAY).unwrap();
        let before = dump(&store);

        let mut valid = conversation("s1", None, &[(key(dir.path().join("a")), counts(9))]);
        valid.plugins = BTreeSet::from([(TODAY, "a".into())]);
        let too_large = Counts {
            reads: u64::MAX,
            ..counts(1)
        };
        let invalid = conversation("s2", None, &[(key(dir.path()), too_large)]);
        let error = store
            .sync(&scan(vec![valid.clone(), invalid]), TODAY)
            .unwrap_err();
        assert!(matches!(error, Error::Store(_)), "{error:?}");
        assert_eq!(dump(&store), before);

        store.sync(&scan(vec![valid]), TODAY).unwrap();
        assert_eq!(numbers(&store, "SELECT calls FROM total"), [9]);
    }

    #[test]
    fn sync_gives_up_while_another_run_is_writing() {
        let (dir, mut store) = temp_store();
        let file = dir.path().join("usage.db");
        let first = conversation("s1", None, &[(key(dir.path()), counts(3))]);
        store.sync(&scan(vec![first]), TODAY).unwrap();
        let before = dump(&store);

        let mut waiting = Store::open_waiting(&file, Duration::from_millis(100)).unwrap();
        store.connection.execute_batch("BEGIN IMMEDIATE").unwrap();
        let more = conversation("s1", None, &[(key(dir.path()), counts(4))]);
        let scan = scan(vec![more]);
        let error = waiting.sync(&scan, TODAY).unwrap_err();
        assert!(matches!(error, Error::StoreBusy), "{error:?}");
        store.connection.execute_batch("ROLLBACK").unwrap();
        assert_eq!(dump(&store), before);

        waiting.sync(&scan, TODAY).unwrap();
        assert_eq!(numbers(&store, "SELECT calls FROM total"), [4]);
    }

    /// Starts this test again as separate processes, because SQLite handles
    /// two connections of one process differently.
    #[test]
    fn runs_at_the_same_time_create_one_store_and_all_count() {
        const FOLDER: &str = "USAGEDRIFT_TEST_FOLDER";
        const SESSION: &str = "USAGEDRIFT_TEST_SESSION";
        let store_in = |folder: &Path| Store::open(&folder.join("new").join("usage.db")).unwrap();

        if let (Some(folder), Ok(session)) = (env::var_os(FOLDER), env::var(SESSION)) {
            let folder = PathBuf::from(folder);
            let totals = [(key(&folder), counts(3))];
            let scan = scan(vec![
                conversation("shared", None, &totals),
                conversation(&session, None, &totals),
            ]);
            store_in(&folder).sync(&scan, TODAY).unwrap();
            return;
        }

        let dir = tempdir().unwrap();
        let name = "store::tests::runs_at_the_same_time_create_one_store_and_all_count";
        let runs: Vec<Child> = (0..8)
            .map(|run| {
                Command::new(env::current_exe().unwrap())
                    .args(["--exact", name])
                    .env(FOLDER, dir.path())
                    .env(SESSION, format!("s{run}"))
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for mut run in runs {
            assert!(run.wait().unwrap().success());
        }
        let store = store_in(dir.path());
        assert_eq!(numbers(&store, "SELECT sum(calls) FROM total"), [9 * 3]);
        assert_eq!(numbers(&store, "SELECT count(*) FROM project"), [1]);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_can_read_a_new_store() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let folder = dir.path().join("data").join("usagedrift");
        let file = folder.join("usage.db");
        Store::open(&file).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }

    #[test]
    fn no_text_contains_a_path() {
        let (dir, mut store) = temp_store();
        let main = repo(dir.path().join("repo"));
        let totals = [
            (key(main.join("src")), counts(1)),
            (key(main.join(".claude/worktrees/gone")), counts(1)),
            (key(dir.path().join("plain").join("gone")), counts(1)),
            (key(r"C:\x\other\.claude\worktrees\a"), counts(1)),
            (key("/x/other/sub/"), counts(1)),
        ];
        let mut main = conversation("s1", Some("x"), &totals);
        main.unreadable = vec![unreadable(2)];
        main.plugins = BTreeSet::from([(TODAY, "a".into())]);
        let mut scan = scan(vec![main]);
        scan.installed = vec![("a".into(), Some("1.0".into()))];
        store.sync(&scan, TODAY).unwrap();
        for (table, rows) in dump(&store) {
            assert!(!rows.is_empty(), "{table}");
            for value in rows.into_iter().flatten() {
                if let Value::Text(text) = value {
                    assert!(!text.contains(['/', '\\']), "{table}: {text}");
                }
            }
        }
    }
}

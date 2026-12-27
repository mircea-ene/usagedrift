//! Finds log files, removes duplicates and builds conversations.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rayon::prelude::*;
use serde_json::Value;

use self::entry::{Entry, Prompt, Response};
use crate::Error;
use crate::model::{ConversationId, Counts, Day, Problem, Role, Setup, Unreadable};

pub mod entry;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub day: Day,
    pub cwd: PathBuf,
    pub setup: Setup,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Conversation {
    pub id: ConversationId,
    pub totals: BTreeMap<Key, Counts>,
    pub plugins: BTreeSet<(Day, String)>,
    pub unreadable: Vec<Unreadable>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scan {
    /// Sorted by id.
    pub conversations: Vec<Conversation>,
    pub installed: Vec<(String, Option<String>)>,
    pub shared_ids: u64,
}

/// Where and how to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
    pub dirs: &'a [PathBuf],
    pub installed_plugins: Option<&'a Path>,
    pub time_zone: &'a TimeZone,
    pub today: Day,
}

/// The folder of Claude Code. Its logs are in `projects`.
pub fn config_folder() -> Result<PathBuf, Error> {
    match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(folder) if !folder.is_empty() => Ok(folder.into()),
        _ => Ok(env::home_dir().ok_or(Error::NoHome)?.join(".claude")),
    }
}

/// Reads all log files. The result does not depend on the order of the files.
pub fn scan(source: &Source, stored_sessions: &HashSet<String>) -> Result<Scan, Error> {
    let read: Vec<Result<Found, Error>> = log_files(source.dirs)?
        .par_iter()
        .map(|path| read_file(path, source))
        .collect();
    let mut found = Found::default();
    for file in read {
        found.append(file?);
    }
    let (conversations, shared_ids) = merge(found, stored_sessions, source.time_zone);
    let installed = source.installed_plugins.and_then(installed_plugins);
    Ok(Scan {
        conversations,
        installed: installed.unwrap_or_default(),
        shared_ids,
    })
}

/// What the log files contain, with repeated entries.
#[derive(Debug, Default)]
struct Found {
    responses: Vec<Response>,
    prompts: Vec<Prompt>,
    bad: Vec<Bad>,
    /// Session, day and name.
    plugins: Vec<(String, Day, String)>,
}

/// A response that could not be read, after its file filled the gaps.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Bad {
    message_id: Option<String>,
    id: ConversationId,
    day: Day,
    version: Option<String>,
    field: String,
    problem: Problem,
}

impl Found {
    fn append(&mut self, other: Found) {
        self.responses.extend(other.responses);
        self.prompts.extend(other.prompts);
        self.bad.extend(other.bad);
        self.plugins.extend(other.plugins);
    }
}

/// All log files below the folders, sorted, each one once.
fn log_files(dirs: &[PathBuf]) -> Result<BTreeSet<PathBuf>, Error> {
    let mut files = BTreeSet::new();
    let mut folders = Vec::new();
    for dir in dirs {
        // One folder can be given twice, or below another one.
        let folder = if_exists(dir.canonicalize()).map_err(|source| io_error(dir, source))?;
        folders.push(folder.ok_or_else(|| Error::NoLogFolder(dir.clone()))?);
    }
    while let Some(folder) = folders.pop() {
        let fail = |source| io_error(&folder, source);
        let Some(entries) = if_exists(fs::read_dir(&folder)).map_err(fail)? else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(fail)?;
            let path = entry.path();
            // This is the type of a link itself, so links are not followed.
            let kind = entry.file_type().map_err(fail)?;
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|end| end == "jsonl") {
                files.insert(path);
            }
        }
    }
    Ok(files)
}

fn read_file(path: &Path, source: &Source) -> Result<Found, Error> {
    let fail = |source| io_error(path, source);
    match if_exists(File::open(path)).map_err(fail)? {
        Some(file) => read_lines(BufReader::new(file), path, source).map_err(fail),
        None => Ok(Found::default()),
    }
}

fn read_lines(mut reader: impl BufRead, path: &Path, source: &Source) -> io::Result<Found> {
    let mut found = Found::default();
    let day_of = |time| source.time_zone.to_datetime(time).date();
    let mut last_day = source.today;
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        let is_finished = line.ends_with(b"\n");
        match entry::parse(&line) {
            Entry::Response(response) => {
                last_day = day_of(response.time);
                found.responses.push(response);
            }
            Entry::Prompt(prompt) => {
                last_day = day_of(prompt.time);
                found.prompts.push(prompt);
            }
            Entry::Plugins {
                session,
                time,
                names,
            } => {
                last_day = day_of(time);
                let plugins = names
                    .into_iter()
                    .map(|name| (session.clone(), last_day, name));
                found.plugins.extend(plugins);
            }
            // The session is still writing this line.
            Entry::Bad(bad) if bad.problem == Problem::InvalidJson && !is_finished => {}
            Entry::Bad(bad) => found.bad.push(Bad {
                message_id: bad.message_id,
                id: bad.id.unwrap_or_else(|| named_by(path)),
                day: bad.time.map_or(last_day, day_of),
                version: bad.version,
                field: bad.field,
                problem: bad.problem,
            }),
            Entry::Other => {}
        }
        // The file can grow meanwhile, and then the rest of the line would
        // look like a line of its own.
        if !is_finished {
            break;
        }
        line.clear();
    }
    Ok(found)
}

/// The conversation of a log file: `<session>.jsonl`, or
/// `<session>/subagents/agent-<agent>.jsonl` for a subagent.
fn named_by(path: &Path) -> ConversationId {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let session = path
        .parent()
        .filter(|folder| folder.ends_with("subagents"))
        .and_then(|folder| folder.parent()?.file_name());
    match (session, stem.strip_prefix("agent-")) {
        (Some(session), Some(agent)) => ConversationId {
            session: session.to_string_lossy().into_owned(),
            agent: Some(agent.into()),
        },
        _ => ConversationId {
            session: stem.into_owned(),
            agent: None,
        },
    }
}

/// Removes repeated entries and adds up each conversation. Also counts the
/// message ids that appear under more than one session.
fn merge(
    mut found: Found,
    stored_sessions: &HashSet<String>,
    time_zone: &TimeZone,
) -> (Vec<Conversation>, u64) {
    let mut first_response: HashMap<&str, Timestamp> = HashMap::new();
    for response in &found.responses {
        let first = first_response
            .entry(&response.id.session)
            .or_insert(response.time);
        *first = response.time.min(*first);
    }
    // An entry of several sessions counts for the one with the lowest rank.
    let rank = |session: &str| {
        let first = first_response.get(session).copied();
        let is_new = !stored_sessions.contains(session);
        (is_new, first.unwrap_or(Timestamp::MAX))
    };

    // Everything is sorted before one of several entries is picked, so the
    // order of the files never matters.
    let mut lines: Vec<&Response> = found.responses.iter().collect();
    lines.sort_unstable();
    let mut shared_ids = 0;
    let mut responses: Vec<Response> = Vec::new();
    for lines in lines.chunk_by(|a, b| a.message_id == b.message_id) {
        if lines[0].id.session != lines[lines.len() - 1].id.session {
            shared_ids += 1;
        }
        let largest = lines.iter().min_by_key(|line| {
            let session = &line.id.session;
            (rank(session), session, Reverse(line.output))
        });
        // The largest line is often the last one, but a prompt can already
        // wait for the next response while this one is written.
        responses.extend(largest.map(|&largest| {
            Response {
                time: lines
                    .iter()
                    .filter(|line| line.id.session == largest.id.session)
                    .fold(largest.time, |time, line| time.min(line.time)),
                ..largest.clone()
            }
        }));
    }

    found.prompts.sort_unstable();
    let mut prompts: HashMap<&str, Vec<Timestamp>> = HashMap::new();
    for copies in found.prompts.chunk_by(|a, b| a.entry_id == b.entry_id) {
        if let Some(prompt) = copies.iter().min_by_key(|copy| rank(&copy.session)) {
            prompts
                .entry(&prompt.session)
                .or_default()
                .push(prompt.time);
        }
    }

    found.bad.sort_unstable();
    let mut unreadable: BTreeMap<_, u64> = BTreeMap::new();
    for copies in found
        .bad
        .chunk_by(|a, b| a.message_id.is_some() && a.message_id == b.message_id)
    {
        let is_readable = copies[0].message_id.as_ref().is_some_and(|id| {
            lines
                .binary_search_by(|line| line.message_id.cmp(id))
                .is_ok()
        });
        if is_readable {
            continue;
        }
        if let Some(bad) = copies.iter().min_by_key(|copy| rank(&copy.id.session)) {
            let key = (&bad.id, bad.day, &bad.version, &bad.field, bad.problem);
            *unreadable.entry(key).or_default() += 1;
        }
    }

    let mut conversations = BTreeMap::new();
    responses.sort_unstable_by(|a, b| {
        (&a.id, a.time, &a.message_id).cmp(&(&b.id, b.time, &b.message_id))
    });
    for responses in responses.chunk_by(|a, b| a.id == b.id) {
        let id = &responses[0].id;
        let prompts = match id.role() {
            // Starting a subagent is its only prompt.
            Role::Subagent => vec![responses[0].time],
            Role::Main => prompts.remove(id.session.as_str()).unwrap_or_default(),
        };
        conversation(&mut conversations, id).totals = totals(responses, &prompts, time_zone);
    }
    for ((id, day, version, field, problem), count) in unreadable {
        let unreadable = Unreadable {
            day,
            version: version.clone(),
            field: field.clone(),
            problem,
            count,
        };
        conversation(&mut conversations, id)
            .unreadable
            .push(unreadable);
    }
    for (session, day, plugin) in found.plugins {
        let id = ConversationId {
            session,
            agent: None,
        };
        conversation(&mut conversations, &id)
            .plugins
            .insert((day, plugin));
    }
    (conversations.into_values().collect(), shared_ids)
}

fn conversation<'a>(
    all: &'a mut BTreeMap<ConversationId, Conversation>,
    id: &ConversationId,
) -> &'a mut Conversation {
    all.entry(id.clone()).or_insert_with(|| Conversation {
        id: id.clone(),
        totals: BTreeMap::new(),
        plugins: BTreeSet::new(),
        unreadable: Vec::new(),
    })
}

/// Adds up the responses of one conversation, which are sorted by time.
fn totals(
    responses: &[Response],
    prompts: &[Timestamp],
    time_zone: &TimeZone,
) -> BTreeMap<Key, Counts> {
    let key = |response: &Response| Key {
        day: time_zone.to_datetime(response.time).date(),
        cwd: response.cwd.clone(),
        setup: response.setup.clone(),
    };
    let mut totals: BTreeMap<Key, Counts> = BTreeMap::new();
    for response in responses {
        *totals.entry(key(response)).or_default() += Counts {
            calls: 1,
            prompts: 0,
            writes: response.writes,
            hour_writes: response.hour_writes,
            reads: response.reads,
            output: response.output,
        };
    }
    for &prompt in prompts {
        let next = responses.partition_point(|response| response.time < prompt);
        // A prompt without a later response is left out.
        if let Some(response) = responses.get(next) {
            totals.entry(key(response)).or_default().prompts += 1;
        }
    }
    totals
}

/// Names and versions, each pair once, sorted. One plugin can be installed
/// several times. The file belongs to Claude Code, so anything unexpected in it
/// is skipped.
fn installed_plugins(file: &Path) -> Option<Vec<(String, Option<String>)>> {
    let content: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let mut installed = BTreeSet::new();
    for (key, copies) in content["plugins"].as_object()? {
        // The key is `plugin@marketplace`.
        let name = key.split_once('@').map_or(key.as_str(), |(name, _)| name);
        for copy in copies.as_array().into_iter().flatten() {
            let version = copy["version"].as_str().map(String::from);
            installed.insert((name.to_string(), version));
        }
    }
    Some(installed.into_iter().collect())
}

/// Claude Code deletes old logs, possibly while they are read.
fn if_exists<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.into(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};
    use tempfile::{TempDir, tempdir};

    use super::*;

    const TODAY: Day = jiff::civil::date(2026, 12, 27);

    fn write(dir: &TempDir, name: &str, content: impl AsRef<[u8]>) {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn lines(entries: &[Value]) -> String {
        entries.iter().map(|entry| format!("{entry}\n")).collect()
    }

    fn scan_in(dir: &TempDir, time_zone: &TimeZone, stored: &[&str]) -> Scan {
        let source = Source {
            dirs: &[dir.path().to_path_buf()],
            installed_plugins: None,
            time_zone,
            today: TODAY,
        };
        let stored = stored.iter().map(|session| session.to_string()).collect();
        scan(&source, &stored).unwrap()
    }

    fn scan_dir(dir: &TempDir) -> Scan {
        scan_in(dir, &TimeZone::UTC, &[])
    }

    /// A response of the main session `s1` with 10 output tokens.
    fn response(message_id: &str, time: &str) -> Value {
        json!({
            "type": "assistant",
            "sessionId": "s1",
            "timestamp": time,
            "cwd": "/work/demo",
            "version": "2.0.1",
            "message": {
                "id": message_id,
                "model": "model-x",
                "usage": {
                    "cache_creation_input_tokens": 5,
                    "cache_read_input_tokens": 7,
                    "output_tokens": 10,
                    "cache_creation": {"ephemeral_1h_input_tokens": 3}
                }
            }
        })
    }

    fn with_output(mut line: Value, output: impl Into<Value>) -> Value {
        line["message"]["usage"]["output_tokens"] = output.into();
        line
    }

    fn without_output(line: Value) -> Value {
        with_output(line, Value::Null)
    }

    fn with(mut line: Value, key: &str, value: &str) -> Value {
        line[key] = json!(value);
        line
    }

    fn prompt(uuid: &str, time: &str) -> Value {
        json!({
            "type": "user",
            "uuid": uuid,
            "sessionId": "s1",
            "timestamp": time,
            "message": {"content": "made up"}
        })
    }

    fn day(text: &str) -> Day {
        text.parse().unwrap()
    }

    fn find<'a>(scan: &'a Scan, session: &str, agent: Option<&str>) -> &'a Conversation {
        let id = ConversationId {
            session: session.into(),
            agent: agent.map(String::from),
        };
        let mut found = scan.conversations.iter().filter(|c| c.id == id);
        let conversation = found.next().expect("conversation is missing");
        assert!(found.next().is_none(), "conversation is there twice");
        conversation
    }

    fn sum(conversation: &Conversation) -> Counts {
        let mut sum = Counts::default();
        for counts in conversation.totals.values() {
            sum += *counts;
        }
        sum
    }

    fn calls(scan: &Scan) -> u64 {
        scan.conversations.iter().map(|c| sum(c).calls).sum()
    }

    fn unreadable(scan: &Scan) -> Vec<Unreadable> {
        let all = scan.conversations.iter();
        all.flat_map(|c| c.unreadable.clone()).collect()
    }

    #[test]
    fn repeated_message_counts_once_with_its_largest_output() {
        let small = with_output(response("m1", "2026-03-04T10:00:00Z"), 1);
        let large = with_output(response("m1", "2026-03-04T10:00:01Z"), 50);
        for (first, second) in [("a.jsonl", "b.jsonl"), ("b.jsonl", "a.jsonl")] {
            let dir = tempdir().unwrap();
            write(&dir, first, lines(&[small.clone(), small.clone()]));
            write(&dir, second, lines(std::slice::from_ref(&large)));
            let scan = scan_dir(&dir);
            let expected = Counts {
                calls: 1,
                prompts: 0,
                writes: 5,
                hour_writes: 3,
                reads: 7,
                output: 50,
            };
            assert_eq!(sum(find(&scan, "s1", None)), expected);
            assert_eq!(scan.shared_ids, 0);
        }
    }

    #[test]
    fn responses_are_totalled_per_day_folder_and_setup() {
        let dir = tempdir().unwrap();
        let entries = [
            response("m1", "2026-03-04T10:00:00Z"),
            response("m2", "2026-03-04T11:00:00Z"),
            with(response("m3", "2026-03-04T12:00:00Z"), "cwd", "/work/other"),
            with(response("m4", "2026-03-04T13:00:00Z"), "effort", "high"),
            response("m5", "2026-03-05T10:00:00Z"),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let totals = &find(&scan, "s1", None).totals;
        let mut calls: Vec<u64> = totals.values().map(|counts| counts.calls).collect();
        calls.sort();
        assert_eq!(calls, [1, 1, 1, 2]);
        let key = Key {
            day: day("2026-03-04"),
            cwd: "/work/demo".into(),
            setup: Setup {
                version: "2.0.1".into(),
                model: "model-x".into(),
                effort: None,
                entry_point: None,
            },
        };
        assert_eq!(totals[&key].calls, 2);
    }

    #[test]
    fn copied_prompt_counts_once() {
        let dir = tempdir().unwrap();
        let first = prompt("u1", "2026-03-04T10:00:00Z");
        let answer = response("m1", "2026-03-04T10:00:01Z");
        write(&dir, "a.jsonl", lines(&[first.clone(), answer]));
        write(&dir, "b.jsonl", lines(&[first]));
        assert_eq!(sum(find(&scan_dir(&dir), "s1", None)).prompts, 1);
    }

    #[test]
    fn prompt_belongs_to_the_next_response_of_the_main_conversation() {
        let dir = tempdir().unwrap();
        let entries = [
            response("m1", "2026-03-04T10:00:00Z"),
            prompt("late", "2026-03-04T23:59:00Z"),
            with(
                response("agent", "2026-03-04T23:59:30Z"),
                "agentId",
                "agent-1",
            ),
            with(response("other", "2026-03-04T23:59:30Z"), "sessionId", "s2"),
            response("m2", "2026-03-05T00:01:00Z"),
            prompt("same time", "2026-03-06T10:00:00Z"),
            response("m3", "2026-03-06T10:00:00Z"),
            prompt("unanswered", "2026-03-06T11:00:00Z"),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let prompts: Vec<(Day, u64)> = find(&scan, "s1", None)
            .totals
            .iter()
            .map(|(key, counts)| (key.day, counts.prompts))
            .collect();
        let expected = [
            (day("2026-03-04"), 0),
            (day("2026-03-05"), 1),
            (day("2026-03-06"), 1),
        ];
        assert_eq!(prompts, expected);
        assert_eq!(sum(find(&scan, "s2", None)).prompts, 0);
    }

    #[test]
    fn response_happens_at_the_time_of_its_first_line() {
        let dir = tempdir().unwrap();
        let entries = [
            with_output(response("m1", "2026-03-04T23:59:00Z"), 1),
            prompt("queued", "2026-03-04T23:59:30Z"),
            with_output(response("m1", "2026-03-05T00:00:30Z"), 50),
            response("m2", "2026-03-06T10:00:00Z"),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let rows: Vec<(Day, u64, u64)> = find(&scan, "s1", None)
            .totals
            .iter()
            .map(|(key, counts)| (key.day, counts.prompts, counts.output))
            .collect();
        let expected = [(day("2026-03-04"), 0, 50), (day("2026-03-06"), 1, 10)];
        assert_eq!(rows, expected);
    }

    #[test]
    fn subagent_has_one_prompt_with_its_first_response() {
        let dir = tempdir().unwrap();
        let agent = |id, time| with(response(id, time), "agentId", "a1");
        let entries = [
            agent("m2", "2026-03-05T10:00:00Z"),
            agent("m1", "2026-03-04T10:00:00Z"),
            agent("m3", "2026-03-05T11:00:00Z"),
        ];
        write(&dir, "s1/subagents/agent-a1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let totals = &find(&scan, "s1", Some("a1")).totals;
        let prompts: Vec<u64> = totals.values().map(|counts| counts.prompts).collect();
        assert_eq!(prompts, [1, 0]);
    }

    #[test]
    fn days_follow_the_time_zone_across_a_clock_change() {
        let dir = tempdir().unwrap();
        let entries = [
            // 23:30 and 00:30 in summer time, then the same in winter time.
            response("m1", "2026-10-24T21:30:00Z"),
            response("m2", "2026-10-24T22:30:00Z"),
            response("m3", "2026-10-25T22:30:00Z"),
            response("m4", "2026-10-25T23:30:00Z"),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let berlin = TimeZone::get("Europe/Berlin").unwrap();
        let scan = scan_in(&dir, &berlin, &[]);
        let days: Vec<(Day, u64)> = find(&scan, "s1", None)
            .totals
            .iter()
            .map(|(key, counts)| (key.day, counts.calls))
            .collect();
        let expected = [
            (day("2026-10-24"), 1),
            (day("2026-10-25"), 2),
            (day("2026-10-26"), 1),
        ];
        assert_eq!(days, expected);
    }

    #[test]
    fn cut_off_line_is_unreadable_only_inside_a_file() {
        let first = response("m1", "2026-03-04T10:00:00Z").to_string();
        let last = response("m3", "2026-03-04T12:00:00Z").to_string();
        let cut = r#"{"type":"assistant","message":{"id":"m2""#;

        let dir = tempdir().unwrap();
        write(&dir, "s1.jsonl", format!("{first}\n{cut}"));
        let scan = scan_dir(&dir);
        assert_eq!(calls(&scan), 1);
        assert_eq!(unreadable(&scan), []);

        write(&dir, "s1.jsonl", format!("{first}\n{cut}\n{last}\n"));
        let scan = scan_dir(&dir);
        assert_eq!(calls(&scan), 2);
        let expected = Unreadable {
            day: day("2026-03-04"),
            version: None,
            field: "line".into(),
            problem: Problem::InvalidJson,
            count: 1,
        };
        assert_eq!(find(&scan, "s1", None).unreadable, [expected]);
    }

    #[test]
    fn complete_last_line_without_a_line_break_counts() {
        let dir = tempdir().unwrap();
        let good = response("m1", "2026-03-04T10:00:00Z");
        write(&dir, "a.jsonl", good.to_string());
        let bad = without_output(response("m2", "2026-03-04T10:00:00Z"));
        write(&dir, "b.jsonl", bad.to_string());
        let scan = scan_dir(&dir);
        assert_eq!(calls(&scan), 1);
        assert_eq!(unreadable(&scan).len(), 1);
    }

    /// Reports the end of the file after each part, like a file that grows.
    struct Growing(Vec<&'static [u8]>);

    impl io::Read for Growing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            unreachable!("lines are read from the buffer")
        }
    }

    impl BufRead for Growing {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if self.0.len() > 1 && self.0[0].is_empty() {
                self.0.remove(0);
                return Ok(&[]);
            }
            Ok(self.0[0])
        }

        fn consume(&mut self, amount: usize) {
            self.0[0] = &self.0[0][amount..];
        }
    }

    #[test]
    fn reading_stops_at_an_unfinished_line_even_if_the_file_grows() {
        let content = lines(&[
            response("m1", "2026-03-04T10:00:00Z"),
            response("m2", "2026-03-04T11:00:00Z"),
        ]);
        let content: &'static [u8] = content.leak().as_bytes();
        let source = Source {
            dirs: &[],
            installed_plugins: None,
            time_zone: &TimeZone::UTC,
            today: TODAY,
        };
        let second = content.len() / 2;
        // Inside the second line, and just before its line break.
        for (written, expected) in [(second + 20, 1), (content.len() - 1, 2)] {
            let (start, rest) = content.split_at(written);
            let reader = Growing(vec![start, rest]);
            let found = read_lines(reader, Path::new("s1.jsonl"), &source).unwrap();
            assert_eq!(found.responses.len(), expected);
            assert_eq!(found.bad, []);
        }
    }

    #[test]
    fn strange_lines_do_not_stop_the_file() {
        let dir = tempdir().unwrap();
        let mut content = lines(&[response("m1", "2026-03-04T10:00:00Z")]).into_bytes();
        content.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xff\xfe\"}\n\n");
        let long = json!({"type": "progress", "data": "x".repeat(5 * 1024 * 1024)});
        content.extend_from_slice(lines(&[long]).as_bytes());
        content.extend_from_slice(lines(&[response("m2", "2026-03-04T11:00:00Z")]).as_bytes());
        write(&dir, "s1.jsonl", content);
        let scan = scan_dir(&dir);
        assert_eq!(calls(&scan), 2);
        assert_eq!(unreadable(&scan), []);
    }

    #[test]
    fn unreadable_response_without_a_time_gets_the_day_before_it() {
        let dir = tempdir().unwrap();
        let mut timeless = without_output(response("bad", ""));
        timeless.as_object_mut().unwrap().remove("timestamp");
        let entries = [prompt("u1", "2026-03-04T10:00:00Z"), timeless.clone()];
        write(&dir, "a.jsonl", lines(&entries));
        timeless["message"]["id"] = json!("other");
        write(&dir, "b.jsonl", lines(&[timeless]));
        let scan = scan_dir(&dir);
        let days: Vec<Day> = unreadable(&scan).iter().map(|u| u.day).collect();
        assert_eq!(days, [day("2026-03-04"), TODAY]);
    }

    #[test]
    fn unreadable_message_counts_once_and_only_if_no_line_is_readable() {
        let bad = |id| without_output(response(id, "2026-03-04T10:00:00Z"));
        let good = response("m2", "2026-03-04T10:00:01Z");
        for (first, second) in [("a.jsonl", "b.jsonl"), ("b.jsonl", "a.jsonl")] {
            let dir = tempdir().unwrap();
            write(&dir, first, lines(&[bad("m1"), bad("m1"), bad("m2")]));
            write(&dir, second, lines(&[bad("m1"), good.clone()]));
            let scan = scan_dir(&dir);
            assert_eq!(calls(&scan), 1);
            let expected = Unreadable {
                day: day("2026-03-04"),
                version: Some("2.0.1".into()),
                field: "usage.output_tokens".into(),
                problem: Problem::Missing,
                count: 1,
            };
            assert_eq!(unreadable(&scan), [expected]);
        }
    }

    #[test]
    fn unreadable_responses_are_counted_per_day_version_field_and_problem() {
        let dir = tempdir().unwrap();
        let bad = |id, time| without_output(response(id, time));
        let entries = [
            bad("m1", "2026-03-04T10:00:00Z"),
            bad("m2", "2026-03-04T11:00:00Z"),
            bad("m3", "2026-03-05T10:00:00Z"),
            with(bad("m4", "2026-03-05T10:00:00Z"), "version", "2.0.2"),
            with_output(response("m5", "2026-03-05T10:00:00Z"), "30"),
            with_output(response("m6", "2026-03-05T10:00:00Z"), 1e20),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let unreadable = unreadable(&scan);
        let counts: Vec<_> = unreadable.iter().map(|u| (u.problem, u.count)).collect();
        assert_eq!(
            counts,
            [
                (Problem::Missing, 2),
                (Problem::Missing, 1),
                (Problem::WrongType, 1),
                (Problem::TooLarge, 1),
                (Problem::Missing, 1),
            ]
        );
    }

    #[test]
    fn unreadable_message_with_two_problems_does_not_depend_on_the_order_of_the_files() {
        let with = |output| lines(&[with_output(response("m1", "2026-03-04T10:00:00Z"), output)]);
        for (first, second) in [("a.jsonl", "b.jsonl"), ("b.jsonl", "a.jsonl")] {
            let dir = tempdir().unwrap();
            write(&dir, first, with(json!(1e20)));
            write(&dir, second, with(json!("30")));
            let scan = scan_dir(&dir);
            let found: Vec<_> = unreadable(&scan)
                .iter()
                .map(|u| (u.problem, u.count))
                .collect();
            assert_eq!(found, [(Problem::WrongType, 1)]);
        }
    }

    #[test]
    fn unreadable_response_without_a_session_belongs_to_its_file() {
        let dir = tempdir().unwrap();
        let mut line = response("m1", "2026-03-04T10:00:00Z");
        line["sessionId"] = json!(null);
        write(&dir, "demo/file-name.jsonl", lines(&[line]));
        let scan = scan_dir(&dir);
        let conversation = find(&scan, "file-name", None);
        assert_eq!(conversation.unreadable[0].field, "sessionId");
    }

    #[test]
    fn broken_line_of_a_subagent_file_belongs_to_the_subagent() {
        let dir = tempdir().unwrap();
        let cut = "{\"type\":\"assistant\",\n";
        write(&dir, "demo/s1/subagents/agent-a1.jsonl", cut);
        write(&dir, "demo/agent-s2.jsonl", cut);
        let scan = scan_dir(&dir);
        assert_eq!(scan.conversations.len(), 2);
        assert_eq!(find(&scan, "s1", Some("a1")).unreadable.len(), 1);
        assert_eq!(find(&scan, "agent-s2", None).unreadable.len(), 1);
    }

    #[test]
    fn entries_of_two_sessions_count_for_the_stored_or_the_earlier_one() {
        // Sorted by name, the copy would come first.
        let dir = tempdir().unwrap();
        let shared = [
            prompt("u1", "2026-03-04T09:59:00Z"),
            response("shared", "2026-03-04T10:00:00Z"),
            without_output(response("bad", "2026-03-04T10:01:00Z")),
        ];
        let write_session = |session: &str, own: Value| {
            let entries = shared.iter().cloned().chain([own]);
            let entries: Vec<Value> = entries
                .map(|entry| with(entry, "sessionId", session))
                .collect();
            write(&dir, &format!("{session}.jsonl"), lines(&entries));
        };
        write_session("copy", response("new", "2026-03-06T10:00:00Z"));
        write_session("original", response("old", "2026-03-04T09:00:00Z"));

        let owner = (2, 1, 1);
        let other = (1, 0, 0);
        for (stored, copy, original) in [
            (&[][..], other, owner),
            (&["copy"][..], owner, other),
            (&["original"][..], other, owner),
            (&["copy", "original"][..], other, owner),
        ] {
            let scan = scan_in(&dir, &TimeZone::UTC, stored);
            for (session, expected) in [("copy", copy), ("original", original)] {
                let conversation = find(&scan, session, None);
                let counts = sum(conversation);
                let found = (counts.calls, counts.prompts, conversation.unreadable.len());
                assert_eq!(found, expected, "{session}, stored: {stored:?}");
            }
            assert_eq!(scan.shared_ids, 1);
        }
    }

    #[test]
    fn plugins_are_kept_per_session_and_day() {
        let dir = tempdir().unwrap();
        let listing = |time: &str, names: &[&str]| {
            json!({
                "type": "attachment",
                "sessionId": "s1",
                "timestamp": time,
                "attachment": {"type": "skill_listing", "names": names}
            })
        };
        let entries = [
            listing("2026-03-04T10:00:00Z", &["a:x", "b:y"]),
            listing("2026-03-04T11:00:00Z", &["a:x"]),
            listing("2026-03-05T10:00:00Z", &["a:x"]),
        ];
        write(&dir, "s1.jsonl", lines(&entries));
        let scan = scan_dir(&dir);
        let expected = BTreeSet::from([
            (day("2026-03-04"), "a".to_string()),
            (day("2026-03-04"), "b".to_string()),
            (day("2026-03-05"), "a".to_string()),
        ]);
        assert_eq!(find(&scan, "s1", None).plugins, expected);
    }

    #[test]
    fn only_log_files_in_nested_folders_are_read() {
        let dir = tempdir().unwrap();
        let line = |id| lines(&[response(id, "2026-03-04T10:00:00Z")]);
        write(&dir, "top.jsonl", line("m1"));
        write(&dir, "a/b/c/deep.jsonl", line("m2"));
        write(&dir, "a/notes.txt", line("m3"));
        assert_eq!(calls(&scan_dir(&dir)), 2);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;

        let outside = tempdir().unwrap();
        let line = lines(&[response("m1", "2026-03-04T10:00:00Z")]);
        write(&outside, "s1.jsonl", line);
        let dir = tempdir().unwrap();
        symlink(outside.path(), dir.path().join("folder")).unwrap();
        let file = outside.path().join("s1.jsonl");
        symlink(file, dir.path().join("file.jsonl")).unwrap();
        assert_eq!(scan_dir(&dir).conversations, []);
    }

    #[test]
    fn folder_given_twice_counts_once() {
        let dir = tempdir().unwrap();
        // Without a message id, nothing but the path tells the two apart.
        let cut = "{\"type\":\"assistant\",\n";
        write(&dir, "nested/s1.jsonl", cut);
        let source = Source {
            dirs: &[dir.path().to_path_buf(), dir.path().join("nested")],
            installed_plugins: None,
            time_zone: &TimeZone::UTC,
            today: TODAY,
        };
        let scan = scan(&source, &HashSet::new()).unwrap();
        assert_eq!(unreadable(&scan)[0].count, 1);
    }

    #[test]
    fn file_that_disappears_is_skipped() {
        let dir = tempdir().unwrap();
        let source = Source {
            dirs: &[],
            installed_plugins: None,
            time_zone: &TimeZone::UTC,
            today: TODAY,
        };
        let found = read_file(&dir.path().join("deleted.jsonl"), &source).unwrap();
        assert!(found.responses.is_empty());
    }

    #[test]
    fn missing_folder_is_an_error() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing");
        let source = Source {
            dirs: &[dir.path().to_path_buf(), missing.clone()],
            installed_plugins: None,
            time_zone: &TimeZone::UTC,
            today: TODAY,
        };
        match scan(&source, &HashSet::new()) {
            Err(Error::NoLogFolder(path)) => assert_eq!(path, missing),
            other => panic!("expected NoLogFolder, got {other:?}"),
        }
    }

    #[test]
    fn installed_plugins_are_read() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("installed_plugins.json");
        let installed = |content: Option<&str>| {
            if let Some(content) = content {
                fs::write(&file, content).unwrap();
            }
            let source = Source {
                dirs: &[],
                installed_plugins: Some(&file),
                time_zone: &TimeZone::UTC,
                today: TODAY,
            };
            scan(&source, &HashSet::new()).unwrap().installed
        };
        assert_eq!(installed(None), []);
        for strange in [
            "",
            "[]",
            "{}",
            r#"{"plugins": 1}"#,
            r#"{"plugins": {"a@m": 1}}"#,
        ] {
            assert_eq!(installed(Some(strange)), [], "{strange}");
        }
        let two = r#"{"version": 2, "plugins": {"a@m": [{"version": "1.0"}], "b@m": [{}]}}"#;
        let expected = [
            ("a".to_string(), Some("1.0".to_string())),
            ("b".into(), None),
        ];
        assert_eq!(installed(Some(two)), expected);
        // Each different version counts, and equal entries count once.
        let twice = r#"{"plugins": {"a@m": [{"version": "1.1"}, {"version": "1.0"}],
            "a@n": [{"version": "1.0"}, {}]}}"#;
        let expected = [
            ("a".to_string(), None),
            ("a".into(), Some("1.0".into())),
            ("a".into(), Some("1.1".into())),
        ];
        assert_eq!(installed(Some(twice)), expected);
    }
}

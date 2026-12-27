//! Runs the program. Every history is made up. No test uses the logs or the
//! store of the person who runs it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{self, Stdio};

use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin;
use jiff::ToSpan;
use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const SINCE: &str = "--since=2026-12-01";
const UNTIL: &str = "--until=2026-12-27";

/// A home folder of its own for every test.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempdir().unwrap(),
        };
        fs::create_dir(home.logs()).unwrap();
        home
    }

    /// Two sessions on two days with two versions.
    fn with_history() -> Home {
        let home = Home::new();
        let first = Session::new("one", date(2026, 12, 10), "2.1.337");
        let second = Session::new("two", date(2026, 12, 20), "2.1.346");
        home.write_logs("one.jsonl", &first.lines());
        home.write_logs("two.jsonl", &second.lines());
        home
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn logs(&self) -> PathBuf {
        self.path("logs")
    }

    fn store(&self) -> PathBuf {
        self.path("usage.db")
    }

    fn write(&self, name: &str, content: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn write_logs(&self, name: &str, lines: &[Value]) {
        let content: String = lines.iter().map(|line| format!("{line}\n")).collect();
        self.write(&format!("logs/{name}"), &content);
    }

    /// Without `--logs` and `--store`.
    fn bare(&self, args: &[&str]) -> Command {
        Command::from_std(self.process(args))
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.bare(args);
        command.arg("--logs").arg(self.logs());
        command.arg("--store").arg(self.store());
        command
    }

    fn process(&self, args: &[&str]) -> process::Command {
        let mut command = process::Command::new(cargo_bin!("usagedrift"));
        command
            .args(args)
            .current_dir(self.dir.path())
            .env("TZ", "UTC")
            .env("HOME", self.path("home"))
            .env("USERPROFILE", self.path("home"))
            .env("LOCALAPPDATA", self.path("local"))
            .env("XDG_DATA_HOME", self.path("data"))
            .env("CLAUDE_CONFIG_DIR", self.path("config"));
        command
    }

    /// Standard output and standard error of a command that works.
    fn run(&self, args: &[&str]) -> (String, String) {
        outputs(&mut self.command(args), 0)
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.run(args).0).unwrap()
    }

    /// Standard error of a command that fails and prints nothing else.
    fn error(&self, args: &[&str], code: i32) -> String {
        error(&mut self.command(args), code)
    }
}

fn outputs(command: &mut Command, code: i32) -> (String, String) {
    let output = command.assert().code(code).get_output().clone();
    (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn error(command: &mut Command, code: i32) -> String {
    let (stdout, stderr) = outputs(command, code);
    assert_eq!(stdout, "");
    stderr
}

/// One prompt and its responses, which are all alike.
struct Session<'a> {
    name: &'a str,
    day: Date,
    version: &'a str,
    effort: Option<&'a str>,
    calls: usize,
    reads: u64,
    writes: u64,
    hour_writes: u64,
    output: u64,
}

impl<'a> Session<'a> {
    fn new(name: &'a str, day: Date, version: &'a str) -> Session<'a> {
        Session {
            name,
            day,
            version,
            effort: Some("high"),
            calls: 6,
            reads: 300_000,
            writes: 7_000,
            hour_writes: 7_000,
            output: 2_000,
        }
    }

    fn lines(&self) -> Vec<Value> {
        let noon = self.day.at(12, 0, 0, 0);
        let prompt = json!({
            "type": "user",
            "sessionId": self.name,
            "uuid": format!("{}-prompt", self.name),
            "timestamp": format!("{noon}Z"),
            "message": {"content": "made up"},
        });
        let response = |number: usize| {
            let mut response = json!({
                "type": "assistant",
                "sessionId": self.name,
                "timestamp": format!("{}Z", noon + (number as i64 + 1).seconds()),
                "cwd": "/work/app",
                "version": self.version,
                "entrypoint": "cli",
                "message": {
                    "id": format!("{}-{number}", self.name),
                    "model": "model-a",
                    "usage": {
                        "cache_creation_input_tokens": self.writes,
                        "cache_read_input_tokens": self.reads,
                        "output_tokens": self.output,
                        "cache_creation": {"ephemeral_1h_input_tokens": self.hour_writes},
                    },
                },
            });
            if let Some(effort) = self.effort {
                response["effort"] = effort.into();
            }
            response
        };
        [prompt]
            .into_iter()
            .chain((0..self.calls).map(response))
            .collect()
    }

    /// The same responses in a format that cannot be read.
    fn unreadable_lines(&self) -> Vec<Value> {
        let mut lines = self.lines();
        for line in &mut lines[1..] {
            let usage = line["message"]["usage"].as_object_mut().unwrap();
            usage.remove("output_tokens");
        }
        lines
    }
}

/// Every plugin whose installed version is stored.
fn stored_plugins(store: &Path) -> Vec<String> {
    let connection = Connection::open(store).unwrap();
    let mut query = connection
        .prepare("SELECT plugin FROM plugin_version")
        .unwrap();
    let plugins = query.query_map([], |row| row.get(0)).unwrap();
    plugins.collect::<Result<_, _>>().unwrap()
}

const INSTALLED: &str = r#"{"version": 2, "plugins": {"tidy@market": [{"version": "1.0"}]}}"#;

#[test]
fn report_as_text_and_json() {
    let home = Home::with_history();

    let (text, warnings) = home.run(&[UNTIL]);
    assert!(
        text.starts_with(
            "usagedrift: 29 September to 27 December 2026\n\
             2 active days, 2 sessions, 12 calls\n"
        ),
        "{text}"
    );
    assert_eq!(warnings, "");

    let report = home.json(&[SINCE, UNTIL, "--json"]);
    assert_eq!(report["schema"], 1);
    assert_eq!(
        report["period"],
        json!({"since": "2026-12-01", "until": "2026-12-27"})
    );
    assert_eq!(report["calls"], 12);
    assert_eq!(report["numbers"].as_array().unwrap().len(), 10);
    assert_eq!(report["warnings"], json!([]));
}

#[test]
fn versions_as_text_and_json() {
    let home = Home::with_history();

    let (text, warnings) = home.run(&["versions", UNTIL]);
    assert!(text.starts_with("Main session, per call\n"), "{text}");
    assert!(text.contains("\n2.1.337 "), "{text}");
    assert_eq!(warnings, "");

    let versions = home.json(&["versions", UNTIL, "--json"]);
    assert_eq!(versions["period"]["since"], "2026-09-29");
    assert_eq!(versions["versions"][0]["version"], "2.1.337");
    assert_eq!(versions["versions"][1]["version"], "2.1.346");
}

#[test]
fn both_ends_of_the_period_are_included() {
    let home = Home::with_history();

    let calls = |since, until| home.json(&[since, until, "--json"])["calls"].clone();
    assert_eq!(calls("--since=2026-12-10", "--until=2026-12-20"), 12);
    assert_eq!(calls("--since=2026-12-11", "--until=2026-12-20"), 6);
    assert_eq!(calls("--since=2026-12-10", "--until=2026-12-19"), 6);
}

/// Its days start 14 hours before those in UTC.
const FAR_EAST: &str = "Pacific/Kiritimati";

#[test]
fn days_follow_the_time_zone_of_the_system() {
    let home = Home::with_history();

    // The responses are from 12:00 UTC on 10 December.
    for (day, calls) in [("2026-12-10", 0), ("2026-12-11", 6)] {
        let mut command = home.command(&["--json", "--since", day, "--until", day]);
        let (report, _) = outputs(command.env("TZ", FAR_EAST), 0);
        let report: Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["calls"], calls, "{day}");
    }
}

#[test]
fn period_ends_today_by_default() {
    let home = Home::new();
    for name in ["UTC", FAR_EAST] {
        let time_zone = TimeZone::get(name).unwrap();
        let today = || {
            let now = time_zone.to_datetime(jiff::Timestamp::now());
            now.date().to_string()
        };

        let before = today();
        let (report, _) = outputs(home.command(&["--json"]).env("TZ", name), 0);
        let report: Value = serde_json::from_str(&report).unwrap();
        let until = &report["period"]["until"];

        // Midnight can pass meanwhile.
        assert!(*until == before || *until == today(), "{name}: {until}");
    }
}

#[test]
fn several_log_folders_are_read() {
    let home = Home::with_history();
    let third = Session::new("three", date(2026, 12, 21), "2.1.346");
    home.write_logs("three.jsonl", &third.lines());
    fs::create_dir(home.path("more")).unwrap();
    fs::rename(home.path("logs/three.jsonl"), home.path("more/three.jsonl")).unwrap();

    let report = home.json(&[UNTIL, "--json", "--logs", "more"]);

    assert_eq!(report["calls"], 18);
}

#[test]
fn log_folders_that_overlap_count_once() {
    let home = Home::with_history();
    // The second one contains the folder `logs`.
    for again in ["logs", "."] {
        let report = home.json(&[UNTIL, "--json", "--logs", again]);
        assert_eq!(report["calls"], 12, "{again}");
        assert_eq!(report["warnings"], json!([]), "{again}");
    }
}

#[test]
fn version_is_printed() {
    let home = Home::new();
    let expected = concat!("usagedrift ", env!("CARGO_PKG_VERSION"), "\n");
    let printed = outputs(&mut home.bare(&["--version"]), 0);
    assert_eq!(printed, (expected.into(), String::new()));
}

#[test]
fn sync_saves_and_prints_nothing() {
    let home = Home::with_history();
    let bad = Session::new("bad", date(2026, 12, 21), "2.1.350");
    home.write_logs("bad.jsonl", &bad.unreadable_lines());

    assert_eq!(home.run(&["sync"]), (String::new(), String::new()));

    // The next report shows what was wrong.
    let (_, warnings) = home.run(&[UNTIL]);
    assert!(
        warnings.starts_with("warning: 6 of 18 responses could not be read"),
        "{warnings}"
    );
}

#[test]
fn history_stays_after_the_logs_are_deleted() {
    let home = Home::with_history();
    home.run(&["sync"]);
    let before = home.run(&[UNTIL]);

    fs::remove_dir_all(home.logs()).unwrap();
    fs::create_dir(home.logs()).unwrap();

    assert_eq!(home.run(&[UNTIL]), before);
}

#[test]
fn wrong_options_are_refused_before_a_store_exists() {
    let home = Home::with_history();
    for args in [
        &["--unknown"][..],
        &["unknown"],
        &["--since=yesterday"],
        &["--until=2026-02-30"],
        &["--until=2026-12-27T10:00"],
        &["--since=2026-12-20", "--until=2026-12-19"],
        &["versions", "--since=2026-12-20", "--until=2026-12-19"],
        &["sync", "--json"],
        &["sync", SINCE],
        &["sync", UNTIL],
    ] {
        let message = home.error(args, 2);
        assert!(message.starts_with("error: "), "{args:?}: {message}");
    }
    // Options of the report must not be dropped silently.
    let message = error(&mut home.bare(&["--json", "sync"]), 2);
    assert!(message.starts_with("error: "), "{message}");
    assert!(!home.store().exists());
}

#[test]
fn since_after_until_names_both_days() {
    let home = Home::new();

    let message = home.error(&["--since=2026-12-20", "--until=2026-12-19"], 2);
    assert!(
        message.starts_with("error: --since 2026-12-20 is after --until 2026-12-19\n"),
        "{message}"
    );
    assert!(
        message.contains("\nUsage: usagedrift [OPTIONS]\n"),
        "{message}"
    );

    let args = ["versions", "--since=2026-12-20", "--until=2026-12-19"];
    let message = home.error(&args, 2);
    assert!(
        message.contains("\nUsage: usagedrift versions [OPTIONS]\n"),
        "{message}"
    );

    let message = home.error(&["--since=9000-01-01"], 2);
    assert!(
        message.starts_with("error: --since 9000-01-01 is after today, "),
        "{message}"
    );
}

#[test]
fn missing_log_folder_is_an_error_and_creates_no_store() {
    let home = Home::with_history();

    let message = home.error(&["--logs", "missing"], 1);
    assert_eq!(message, "error: the log folder missing does not exist\n");
    assert!(!home.store().exists());

    // A file is no folder.
    let message = home.error(&["--logs", "logs/one.jsonl"], 1);
    assert!(message.starts_with("error: cannot access "), "{message}");
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(!home.store().exists());

    let message = error(&mut home.bare(&["sync"]), 1);
    assert!(message.ends_with(" does not exist\n"), "{message}");
    assert!(!home.path("data").exists());
    assert!(!home.path("local").exists());
    assert!(!home.path("home").exists());
}

#[test]
fn newer_store_is_an_error() {
    let home = Home::with_history();
    home.run(&["sync"]);
    let connection = Connection::open(home.store()).unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    drop(connection);

    let message = home.error(&[], 1);

    assert!(
        message.starts_with("error: the store has format 99, "),
        "{message}"
    );
    assert_eq!(message.lines().count(), 1, "{message}");
}

#[test]
fn file_of_another_program_is_an_error() {
    let home = Home::with_history();
    home.write("usage.db", "something else");

    let message = home.error(&["sync"], 1);

    assert!(message.contains("This file is not a usagedrift store."));
    assert_eq!(fs::read_to_string(home.store()).unwrap(), "something else");
}

#[test]
fn period_without_data_is_no_error() {
    let home = Home::with_history();
    let (since, until) = ("--since=2026-11-01", "--until=2026-11-30");
    let message = "No responses found between 1 November and 30 November 2026.\n";

    for command in [&[since, until][..], &["versions", since, until]] {
        assert_eq!(home.run(command), (message.into(), String::new()));
    }
    assert_eq!(home.json(&[since, until, "--json"])["calls"], 0);
    assert_eq!(
        home.json(&["versions", since, until, "--json"])["versions"],
        json!([])
    );
}

#[test]
fn only_unreadable_responses_are_not_called_none() {
    let home = Home::new();
    let bad = Session::new("bad", date(2026, 12, 21), "2.1.350");
    home.write_logs("bad.jsonl", &bad.unreadable_lines());

    for args in [&[UNTIL][..], &["versions", UNTIL]] {
        let (text, warnings) = home.run(args);
        assert_eq!(
            text,
            "No readable responses found between 29 September and 27 December 2026.\n"
        );
        assert!(
            warnings.starts_with("warning: 6 of 6 responses could not be read"),
            "{warnings}"
        );
    }
}

#[test]
fn token_counts_that_are_too_large_are_unreadable() {
    let home = Home::with_history();
    // The first one does not fit into the store.
    for (number, count) in [u64::MAX, u64::from(u32::MAX) + 1].into_iter().enumerate() {
        let name = format!("large-{number}");
        let mut large = Session::new(&name, date(2026, 12, 21), "2.1.350");
        large.calls = 1;
        large.output = count;
        home.write_logs(&format!("{name}.jsonl"), &large.lines());
    }

    assert_eq!(home.run(&["sync"]), (String::new(), String::new()));
    let (_, warnings) = home.run(&[UNTIL]);
    assert!(
        warnings.starts_with(
            "warning: 2 of 14 responses could not be read, all from version 2.1.350.\n"
        ),
        "{warnings}"
    );
    assert_eq!(home.json(&[UNTIL, "--json"])["calls"], 12);
}

#[test]
fn unreadable_responses_are_listed_with_their_problem() {
    let home = Home::with_history();
    let bad = Session::new("bad", date(2026, 12, 21), "2.1.350");
    let mut lines = bad.lines();
    for (line, output) in lines[1..].iter_mut().zip([
        Value::Null,
        Value::Null,
        Value::Null,
        json!("2000"),
        json!("2000"),
        json!(1e20),
    ]) {
        line["message"]["usage"]["output_tokens"] = output;
    }
    let mut text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    text += "{\"type\":\"assistant\",\"message\":{\n";
    fs::write(home.logs().join("bad.jsonl"), text).unwrap();

    let (_, warnings) = home.run(&[UNTIL]);
    assert!(
        warnings.ends_with(
            "\
         Include: version 2.1.350, field \"usage.output_tokens\" missing
         Include: version 2.1.350, field \"usage.output_tokens\" wrong type
         Include: unknown version, line is not valid JSON
         Include: version 2.1.350, field \"usage.output_tokens\" too large
"
        ),
        "{warnings}"
    );
    let output = |problem: &str, count: u64| {
        json!({"version": "2.1.350", "field": "usage.output_tokens",
               "problem": problem, "count": count})
    };
    assert_eq!(
        home.json(&[UNTIL, "--json"])["warnings"],
        json!([{
            "kind": "unreadable", "count": 7, "total": 19,
            "details": [
                output("missing", 3),
                output("wrong_type", 2),
                {"version": null, "field": "line", "problem": "invalid_json", "count": 1},
                output("too_large", 1),
            ],
        }])
    );
}

#[test]
fn warnings_go_to_standard_error() {
    let home = Home::with_history();
    let bad = Session::new("bad", date(2026, 12, 21), "2.1.350");
    home.write_logs("bad.jsonl", &bad.unreadable_lines());
    let warning = "warning: 6 of 18 responses could not be read, all from version 2.1.350.\n";

    for command in ["report", "versions"] {
        for json in [false, true] {
            let mut args = vec![UNTIL];
            args.extend((command == "versions").then_some("versions"));
            args.reverse();
            args.extend(json.then_some("--json"));

            let (stdout, stderr) = home.run(&args);

            assert!(stderr.starts_with(warning), "{args:?}: {stderr}");
            assert!(!stdout.contains("could not be read"), "{args:?}: {stdout}");
            if json {
                let value: Value = serde_json::from_str(&stdout).unwrap();
                assert_eq!(value["schema"], 1);
            }
        }
    }

    // Only entries of the period count.
    let (_, stderr) = home.run(&["versions", SINCE, "--until=2026-12-20"]);
    assert_eq!(stderr, "");
}

#[test]
fn config_folder_gives_logs_and_installed_plugins() {
    let home = Home::with_history();
    fs::create_dir(home.path("config")).unwrap();
    fs::rename(home.logs(), home.path("config/projects")).unwrap();
    home.write("config/plugins/installed_plugins.json", INSTALLED);

    let mut command = home.bare(&[UNTIL, "--json", "--store", "usage.db"]);
    let report: Value = serde_json::from_str(&outputs(&mut command, 0).0).unwrap();

    assert_eq!(report["calls"], 12);
    assert_eq!(stored_plugins(&home.store()), ["tidy"]);
}

#[test]
fn without_a_config_folder_the_home_folder_is_used() {
    let home = Home::with_history();
    fs::create_dir_all(home.path("home/.claude")).unwrap();
    fs::rename(home.logs(), home.path("home/.claude/projects")).unwrap();
    home.write("home/.claude/plugins/installed_plugins.json", INSTALLED);

    for unset in [true, false] {
        let mut command = home.bare(&[UNTIL, "--json", "--store", "usage.db"]);
        if unset {
            command.env_remove("CLAUDE_CONFIG_DIR");
        } else {
            command.env("CLAUDE_CONFIG_DIR", "");
        }
        let report: Value = serde_json::from_str(&outputs(&mut command, 0).0).unwrap();

        assert_eq!(report["calls"], 12);
        assert_eq!(stored_plugins(&home.store()), ["tidy"]);
    }
}

#[test]
fn chosen_logs_come_without_installed_plugins() {
    let home = Home::with_history();
    home.write("config/plugins/installed_plugins.json", INSTALLED);
    home.write("home/.claude/plugins/installed_plugins.json", INSTALLED);

    home.run(&["sync"]);

    assert_eq!(stored_plugins(&home.store()), [""; 0]);
}

/// The store that `sync` creates without `--store`.
fn assert_default_store(home: &Home, command: &mut Command, expected: &str) {
    command.arg("--logs").arg(home.logs());
    assert_eq!(outputs(command, 0), (String::new(), String::new()));
    assert!(home.path(expected).is_file(), "{expected}");
}

#[test]
fn default_store_is_in_the_data_folder_of_the_system() {
    let home = Home::with_history();
    let expected = if cfg!(windows) {
        "local/usagedrift/usage.db"
    } else if cfg!(target_os = "macos") {
        "home/Library/Application Support/usagedrift/usage.db"
    } else {
        "data/usagedrift/usage.db"
    };
    assert_default_store(&home, &mut home.bare(&["sync"]), expected);
}

/// macOS has no variable for this folder.
#[test]
#[cfg(not(target_os = "macos"))]
fn default_store_without_a_usable_data_folder_is_below_the_home_folder() {
    let (variable, expected) = if cfg!(windows) {
        ("LOCALAPPDATA", "home/AppData/Local/usagedrift/usage.db")
    } else {
        ("XDG_DATA_HOME", "home/.local/share/usagedrift/usage.db")
    };

    let home = Home::with_history();
    let mut command = home.bare(&["sync"]);
    command.env_remove(variable);
    assert_default_store(&home, &mut command, expected);

    // The specification of the folders on Linux says to ignore relative paths.
    let home = Home::with_history();
    let mut command = home.bare(&["sync"]);
    command.env(variable, "relative");
    assert_default_store(&home, &mut command, expected);
}

#[test]
fn output_that_is_closed_early_is_no_error() {
    let home = Home::with_history();
    for args in [&[UNTIL][..], &["versions", UNTIL], &["--help"]] {
        // Nobody reads this pipe, so already the first write fails.
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);

        let output = home
            .process(args)
            .arg("--logs")
            .arg(home.logs())
            .arg("--store")
            .arg(home.store())
            .stdout(writer)
            .stderr(Stdio::piped())
            .output()
            .unwrap();

        assert_eq!(String::from_utf8(output.stderr).unwrap(), "", "{args:?}");
        assert_eq!(output.status.code(), Some(0), "{args:?}");
    }
}

/// The averages are those people posted in issue 117010 of Claude Code.
/// Everything else is made up.
#[test]
fn issue_117010_shows_the_averages_but_is_not_confirmed() {
    let home = Home::new();
    let write = |version, calls: usize, days: &[Date], tokens: [u64; 4]| {
        let [reads, writes, hour_writes, output] = tokens;
        for (index, &day) in days.iter().enumerate() {
            let name = format!("{version}-{index}");
            let session = Session {
                name: &name,
                day,
                version,
                effort: Some("high"),
                calls: calls / days.len() + usize::from(index < calls % days.len()),
                reads,
                writes,
                hour_writes,
                output,
            };
            home.write_logs(&format!("{name}.jsonl"), &session.lines());
        }
    };
    let december = |day| date(2026, 12, day);
    write(
        "2.1.330",
        156,
        &[date(2026, 11, 20), december(6), december(6), december(7)],
        [337_000, 8_300, 8_300, 1_900],
    );
    write(
        "2.1.337",
        173,
        &[8, 8, 9, 10, 10, 11].map(december),
        [303_000, 7_400, 6_290, 2_000],
    );
    write(
        "2.1.346",
        550,
        &[13, 14].map(december),
        [490_000, 13_700, 9_453, 2_100],
    );

    let (versions, _) = home.run(&["versions", UNTIL]);
    assert_eq!(
        versions,
        "\
Main session, per call
version  sessions  calls  cache reads  cache writes  output  1 h writes
2.1.330         4    156         337k          8.3k    1.9k        100%
2.1.337         6    173         303k          7.4k    2.0k         85%
2.1.346         2    550         490k         13.7k    2.1k         69%

These are plain averages, not a test.
"
    );
    let versions = home.json(&["versions", UNTIL, "--json"]);
    let figure = |row: usize, name: &str| versions["versions"][row][name].as_f64().unwrap();
    let writes = |row| figure(row, "calls") * figure(row, "cache_writes_per_call");
    let earlier = (writes(0) + writes(1)) / (figure(0, "calls") + figure(1, "calls"));
    let rise = figure(2, "cache_writes_per_call") / earlier;
    assert!((rise - 1.8).abs() < 0.1, "{rise}");

    let (report, _) = home.run(&[UNTIL]);
    let jump = "NOT CONFIRMED  Cache writes per call, main session: 1.8 times higher\n";
    let (_, jump) = report.split_once(jump).expect(&report);
    let averages = "  7,830 before, 13,700 after, over all projects\n";
    assert!(jump.contains(averages), "{report}");
    assert!(jump.contains("9 active days, 60 needed."), "{report}");
    assert!(jump.contains("version   2.1.337 to 2.1.346\n"), "{report}");
    assert!(!report.contains("\nCONFIRMED"), "{report}");
}

/// Ten days with 7,000 cache writes per call, two quiet days, then ten days with
/// 14,000. `edit` changes each session, and the number of its day comes with it.
fn write_jump(home: &Home, edit: impl Fn(i8, &mut Session)) {
    for number in 1..=22 {
        let name = format!("day-{number}");
        let mut session = Session::new(&name, date(2026, 12, number), "2.1.346");
        if matches!(number, 11 | 12) {
            session.calls = 3;
        }
        if number > 12 {
            session.writes = 14_000;
            session.hour_writes = 14_000;
        }
        edit(number, &mut session);
        home.write_logs(&format!("{name}.jsonl"), &session.lines());
    }
}

#[test]
fn a_downgrade_and_an_unknown_effort_are_shown() {
    let home = Home::new();
    write_jump(&home, |number, session| {
        if number <= 2 || number > 12 {
            session.version = "2.1.337";
        }
        if number <= 5 || number > 12 {
            session.effort = None;
        }
    });

    let (report, _) = home.run(&[UNTIL]);
    let changes = "
  With the same model and, where known, the same effort: 2.0 times
  Why not confirmed: 20 active days, 60 needed. Fewer than two projects show
  it.

  Changed around that day:
    version   2.1.346 to 2.1.337 (used before)
  Did not change: model, entry point, projects
  Unknown: effort (no value for 45% of calls before, 100% after)
";
    assert!(report.contains(changes), "{report}");

    let report = home.json(&[UNTIL, "--json"]);
    let jump = &report["numbers"][0]["jump"];
    assert_eq!(
        jump["changes"],
        json!([{"kind": "version", "from": ["2.1.346"], "to": ["2.1.337"], "used_before": true}])
    );
    assert_eq!(jump["unknown"][0]["aspect"], "effort");
    assert_eq!(jump["unknown"][0]["after"], 1.0);
}

#[test]
fn a_new_version_on_a_quiet_day_before_the_jump_is_shown() {
    let home = Home::new();
    write_jump(&home, |number, session| {
        if number > 10 {
            session.version = "2.1.350";
        }
    });

    let (report, _) = home.run(&[UNTIL]);
    assert!(report.contains("  since about 13 December\n"), "{report}");
    assert!(
        report.contains("    version   2.1.346 to 2.1.350\n"),
        "{report}"
    );
}

#[test]
fn a_flat_history_leaves_three_explanations() {
    let home = Home::new();
    for number in 0..40 {
        let name = format!("day-{number}");
        let day = date(2026, 11, 10) + number.days();
        let session = Session::new(&name, day, "2.1.346");
        home.write_logs(&format!("{name}.jsonl"), &session.lines());
    }

    let (report, _) = home.run(&[UNTIL]);
    // There is only one project.
    let heading = "NO RISE OF 2 TIMES OR MORE from 16 November to 14 December\n";
    assert!(report.contains(heading), "{report}");
    let explanations = "
  If your limit still runs out faster, there are three explanations left:
    more work      1 prompt per active day before 14 December, 1 since
    other projects work may have moved to projects that use more per call, or
                   only one project rose
    not in these logs, such as another device or how the server counts
";
    assert!(report.ends_with(explanations), "{report}");

    let report = home.json(&[UNTIL, "--json"]);
    assert_eq!(report["numbers"][0]["judged_from"], "2026-11-16");
    assert_eq!(report["numbers"][0]["every_project"], true);
    // Without subagents.
    assert_eq!(
        report["numbers"][9].get("every_project"),
        Some(&Value::Null)
    );
}

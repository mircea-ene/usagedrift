# usagedrift Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the first version of `usagedrift`, a command-line tool that finds the day a Claude Code usage number changed and lists what else changed around that day.

**Architecture:** One Rust package with a library and a small binary. Data flows one way: log files, `logs`, `store` (SQLite), `series`, `detect` (statistics only), `context`, `report`. Task 1 creates every module with its final types and `todo!()` bodies, so later tasks can be built at the same time without touching the same files.

**Tech Stack:** Rust 2024, clap, serde, rusqlite with SQLite built in, jiff, rayon, sha2, thiserror.

**Spec:** `docs/superpowers/specs/2026-12-27-usagedrift-design.md`. Read it together with your task. Where a task quotes no text or value, the spec has it.

## Global Constraints

- `edition = "2024"`, `rust-version = "1.89"`. Dependencies, all from the spec: `clap` 4.6 (derive), `serde` 1.0 (derive), `serde_json` 1.0, `rusqlite` 0.44 (`bundled`), `jiff` 1.1, `rayon` 1.12, `sha2` 0.11, `thiserror` 2.0; for tests `assert_cmd` 2.2 and `tempfile` 3.27. No others.
- Look up every library, tool and API in context7 before planning with it or writing or reviewing code for it. If context7 does not have it, use its official documentation.
- Must build and pass on macOS, Linux and Windows. No `unsafe`. No network access.
- `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` pass at the end of every task.
- An unknown value is `None` or `null`, never 0 or a guess.
- Never print or store prompts, answers, file contents or full paths, except the file or folder named in an error message.
- Tests use made-up data only. Nobody opens real session logs, except the person who runs the local check of Task 19, which prints only counts.
- The repository is public: no local paths, client names or names of other private projects.
- Only Task 1 and Task 21 change `Cargo.toml`. Only Task 1 and Task 17 change `src/lib.rs`.
- If a finding contradicts the spec or this plan, or changes something users see, stop and report it. Do not decide it alone.

## Review Focus

1. A session is still running, so a file ends in the middle of a line or grows while it is read: the finished lines count, no warning, no error (Task 4).
2. A log file contains bytes that are not UTF-8, or very long lines without usage data: they are skipped and the rest of the file counts (Task 4).
3. A user never writes to the cache, so a number is 0 on every day: no crash, no `NaN`, status "not enough data" for the share and no jump for cache writes (Tasks 7, 9).
4. `usagedrift | head -1` closes the output early: the program ends quietly without a panic message (Task 17).
5. `--since` is after `--until`, or the period has no data: a clear message instead of an empty or broken report (Task 17).

## Public interface

Exactly as in the spec under "Commands". Defaults: `--until` today, `--since` 89 days before `--until`, `--logs` `$CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`, `--store` the data folder of the system. `sync` with `--since`, `--until` or `--json` is a wrong option (exit code 2), and so is `--since` after `--until`. A log folder that does not exist, an unreadable store or a newer store format is exit code 1.

JSON of the report. Every key is always present:

```json
{
  "schema": 1,
  "period": {"since": "2026-09-29", "until": "2026-12-27"},
  "active_days": 64, "sessions": 212, "calls": 9412,
  "numbers": [{
    "role": "main", "metric": "cache_writes_per_call", "status": "confirmed",
    "active_days": 64, "reasons": [], "judged_from": null, "judged_until": null, "every_project": null,
    "jump": {
      "since": "2026-12-13", "range": ["2026-12-11", "2026-12-15"],
      "unit": "times", "size": 1.8, "before": 7400.0, "after": 13300.0,
      "same_setup": {"status": "size", "size": 1.7},
      "changes": [{"kind": "version", "from": ["2.1.337"], "to": ["2.1.346"], "used_before": false}],
      "unchanged": ["model", "effort", "plugins", "projects"],
      "unknown": [{"aspect": "entry_point", "before": 0.4, "after": 1.0}]
    }
  }],
  "work": {"since": "2026-12-14", "prompts_per_day_before": 31.0, "prompts_per_day_after": 58.0},
  "warnings": [
    {"kind": "unreadable", "count": 212, "total": 9412,
     "details": [{"version": "2.1.350", "field": "usage.output_tokens", "problem": "missing", "count": 212}]},
    {"kind": "shared_ids", "count": 3}
  ]
}
```

- `role`: `main`, `subagent`. `metric`: `cache_writes_per_call`, `cache_reads_per_call`, `output_per_call`, `calls_per_prompt`, `hour_share`. Always ten entries in this order, main session first.
- `status`: `confirmed`, `not_confirmed`, `no_large_change`, `not_enough_data`. `reasons`: `few_days`, `chance`, `one_project`, `waves`, `unreadable`.
- `unit`: `times` (a drop is below 1) or `share` (difference between -1 and 1, for `hour_share`).
- `same_setup.status`: `size`, `inseparable`, `unknown_effort`, `not_enough_data`; `size` is `null` for all but the first.
- `unknown`: `effort` and `entry_point` if at least 25% of the calls `before` or `after` have no value, with these shares. Can be empty.
- `changes[].kind`: `version` (`from`, `to`, `used_before`: a switch to a version used before), `plugin_added`, `plugin_removed` (`name`), `plugin_updated` (`name`, `from`, `to`), `share` (`aspect`, `name`, `before`, `after`). `aspect` and `unchanged` use `version`, `model`, `effort`, `plugins`, `entry_point`, `projects`.
- `problem`: `missing`, `wrong_type`, `too_large`, `invalid_json` (only with the field `line`).
- `every_project`: for `no_large_change`, `true` if a large change is ruled out in every project with at least 15 active days, `false` if only over all projects together; otherwise `null`.
- `jump`, `work`, `judged_from`, `judged_until` can be `null`. `warnings` can be empty.

JSON of `versions`: `{"schema": 1, "period": {...}, "versions": [{"role", "version", "sessions", "calls", "cache_reads_per_call", "cache_writes_per_call", "output_per_call", "hour_share"}]}`, sorted by role, then by the first day each version was used. `hour_share` is `null` without cache writes.

## File Structure

| File | Responsibility |
|---|---|
| `src/lib.rs`, `src/main.rs` | Modules and `Error`; calls `cli::run` |
| `src/model.rs` | Plain types shared by the parts |
| `src/logs/entry.rs` | One log line to one `Entry` |
| `src/logs/mod.rs` | Finds files, removes duplicates, builds conversations, installed plugins |
| `src/project.rs` | Working folder to project |
| `src/store/mod.rs`, `src/store/query.rs` | Schema, opening, sync; reading a period |
| `src/series.rs` | Totals to one value per number, project and day |
| `src/detect/fit.rs`, `src/detect/checks.rs`, `src/detect/mod.rs` | Split sums; two projects, waves, range; shuffles and `analyze` |
| `src/context.rs`, `src/context/plugins.rs`, `src/versions.rs` | What changed around a day; the part for plugins; averages per version |
| `src/report/verdict.rs`, `mod.rs`, `text.rs`, `json.rs`, `samples.rs` | Status rules; assembling; output; made-up values for the tests of both outputs |
| `src/cli.rs` | Options, paths, order of steps, exit codes |
| `tests/cli.rs`, `tests/statistics.rs`, `tests/support/mod.rs` | Binary tests; limits from the spec; generator |
| `examples/local_check.rs` | Local check on real logs |

Unit tests live in a `tests` module inside each file.

---

### Task 1: Skeleton, shared types and CI

**Parallel with:** none

**Files:** Create `Cargo.toml`, `Cargo.lock`, every file under `src/` from the table, `.github/workflows/ci.yml`. Modify `.gitignore` (add `/target`).

**Interfaces:** Produces everything below. Later tasks fill in bodies and may add private items, but do not change these signatures. All types derive `Debug, Clone, PartialEq`, and `Copy, Eq, Ord, Hash` where the fields allow it.

```rust
// lib.rs
pub enum Error {            // thiserror; messages in plain English
    Io { path: PathBuf, source: std::io::Error },
    NoLogFolder(PathBuf), NoHome,
    Store(rusqlite::Error), StoreBusy, NewerStore { found: i64, known: i64 },
    NotAStore(PathBuf),     // "This file is not a usagedrift store. Choose another one with --store.", with the path
}

// model.rs
pub type Day = jiff::civil::Date;
pub struct Period { pub since: Day, pub until: Day }                  // both included
pub enum Role { Main, Subagent }
pub enum Metric { CacheWrites, CacheReads, Output, CallsPerPrompt, HourShare }
pub struct Number { pub role: Role, pub metric: Metric }
impl Number { pub const ALL: [Number; 10]; }                          // main first, Metric order
pub struct ConversationId { pub session: String, pub agent: Option<String> }
impl ConversationId { pub fn role(&self) -> Role; }                   // agent => Subagent
pub struct Setup { pub version: String, pub model: String,
                   pub effort: Option<String>, pub entry_point: Option<String> }
#[derive(Default)]
pub struct Counts { pub calls: u64, pub prompts: u64, pub writes: u64,
                    pub hour_writes: u64, pub reads: u64, pub output: u64 }   // + AddAssign
pub struct Unreadable { pub day: Day, pub version: Option<String>, pub field: String, pub count: u64 }
pub struct Row { pub id: ConversationId, pub day: Day, pub project: i64,
                 pub setup: Setup, pub counts: Counts }
pub struct PluginSeen { pub day: Day, pub session: String, pub plugin: String }
pub struct PluginVersion { pub day: Day, pub plugin: String, pub version: Option<String> }
#[derive(Default)]
pub struct Data { pub rows: Vec<Row>, pub unreadable: Vec<Unreadable>,
                  pub project_names: BTreeMap<i64, String>,
                  pub version_first_day: BTreeMap<String, Day>,       // whole history
                  pub plugins_seen: Vec<PluginSeen>, pub plugin_versions: Vec<PluginVersion> }
impl Data { pub fn calls(&self) -> u64; pub fn unreadable_count(&self) -> u64; }

// logs/entry.rs
pub struct Response { pub message_id: String, pub id: ConversationId, pub time: Timestamp,
                      pub cwd: PathBuf, pub setup: Setup, pub writes: u64, pub hour_writes: u64,
                      pub reads: u64, pub output: u64 }
pub struct Prompt { pub entry_id: String, pub session: String, pub time: Timestamp }
pub struct BadResponse { pub id: Option<ConversationId>, pub message_id: Option<String>,
                         pub time: Option<Timestamp>, pub version: Option<String>, pub field: String }
pub enum Entry { Response(Response), Prompt(Prompt), Bad(BadResponse), Other,
                 Plugins { session: String, time: Timestamp, names: Vec<String> } }
pub fn parse(line: &[u8]) -> Entry;

// logs/mod.rs
pub struct Key { pub day: Day, pub cwd: PathBuf, pub setup: Setup }
pub struct Conversation { pub id: ConversationId, pub totals: BTreeMap<Key, Counts>,
                          pub plugins: BTreeSet<(Day, String)>, pub unreadable: Vec<Unreadable> }
pub struct Scan { pub conversations: Vec<Conversation>,               // sorted by id
                  pub installed: Vec<(String, Option<String>)>, pub shared_ids: u64 }
pub struct Source<'a> { pub dirs: &'a [PathBuf], pub installed_plugins: Option<&'a Path>,
                        pub time_zone: &'a TimeZone, pub today: Day }
pub fn config_folder() -> Result<PathBuf, Error>;                     // of Claude Code
pub fn scan(source: &Source, stored_sessions: &HashSet<String>) -> Result<Scan, Error>;

// project.rs
pub struct Project { pub path: PathBuf, pub name: String }
pub fn resolve(cwd: &Path) -> Project;

// store
pub struct Store { /* private */ }
impl Store {
    pub fn open(file: &Path) -> Result<Store, Error>;
    pub fn sessions(&self) -> Result<HashSet<String>, Error>;
    pub fn sync(&mut self, scan: &Scan, today: Day) -> Result<(), Error>;
    pub fn load(&self, period: Period) -> Result<Data, Error>;        // query.rs
}

// series.rs
pub const MIN_CALLS: u64 = 5;
pub struct Series { pub days: Vec<Day>, pub input: detect::Input }    // input.series in Number::ALL order
pub fn build(rows: &[Row]) -> Series;
pub fn value(metric: Metric, counts: &Counts) -> Option<f64>;         // plain value, no minimum
pub fn cells_by_setup(rows: &[Row], number: Number, days: &[Day]) -> Vec<detect::Cell>;
pub fn average<'a>(rows: impl IntoIterator<Item = &'a Row>, number: Number) -> Option<f64>;   // plain average over all rows

// detect
pub struct Cell { pub day: usize, pub group: usize, pub y: f64 }      // y already on its test scale
pub struct Input { pub days: usize, pub series: Vec<Vec<Cell>> }
pub struct Settings { pub shuffles: usize, pub seed: u64 }            // Default: 1999, 1
pub struct Candidate { pub first_after: usize, pub range: (usize, usize), pub size: f64,
                       pub strength: f64, pub beats_chance: bool, pub two_groups: bool, pub steady: bool }
pub struct Bounds { pub low: f64, pub high: f64, pub first_day: usize, pub last_day: usize }
pub struct Finding { pub active_days: usize, pub candidate: Option<Candidate>, pub bounds: Option<Bounds> }
pub const FULL_DAYS: usize = 60;
pub fn analyze(input: &Input, settings: &Settings) -> Vec<Finding>;   // same order as series
pub fn size_at(cells: &[Cell], first_after: usize) -> Option<f64>;    // in fit.rs, re-exported
#[doc(hidden)]
pub struct SplitMix64(pub u64);                                       // also for made-up data in tests

// context.rs
pub enum Aspect { Version, Model, Effort, Plugins, EntryPoint, Projects }
pub enum Change { Version { from: Vec<String>, to: Vec<String> }, PluginAdded(String), PluginRemoved(String),
                  PluginUpdated { name: String, from: String, to: String },
                  Share { aspect: Aspect, name: String, before: f64, after: f64 } }
pub enum SameSetup { Size(f64), Inseparable, NotEnoughData }          // size on the test scale
pub struct Changes { pub changes: Vec<Change>, pub unchanged: Vec<Aspect>, pub same_setup: SameSetup }
pub fn changes(data: &Data, number: Number, first_after: Day, range: (Day, Day)) -> Changes;

// versions.rs
pub struct VersionRow { pub role: Role, pub version: String, pub sessions: u64, pub counts: Counts }
pub fn table(data: &Data) -> Vec<VersionRow>;

// report/verdict.rs
pub enum Status { Confirmed, NotConfirmed, NoLargeChange, NotEnoughData }
pub enum Reason { FewDays { have: usize }, Chance, OneProject, Waves, Unreadable }
pub fn verdict(metric: Metric, finding: &Finding, too_many_unreadable: bool) -> (Status, Vec<Reason>);

// report/mod.rs
pub struct Jump { pub since: Day, pub range: (Day, Day), pub size: f64,   // factor, or difference for the share
                  pub strength: f64, pub before: f64, pub after: f64,
                  pub same_setup: SameSetup, pub changes: Vec<Change>, pub unchanged: Vec<Aspect> }
pub struct Item { pub number: Number, pub status: Status, pub reasons: Vec<Reason>,
                  pub active_days: usize, pub judged: Option<(Day, Day)>, pub jump: Option<Jump> }
pub struct Work { pub since: Day, pub before: Option<f64>, pub after: Option<f64> }
pub enum Warning { Unreadable { count: u64, total: u64, details: Vec<(Option<String>, String, u64)> },
                   SharedIds(u64) }
pub struct Report { pub period: Period, pub active_days: usize, pub sessions: u64, pub calls: u64,
                    pub items: Vec<Item>, pub work: Option<Work>, pub warnings: Vec<Warning> }
pub fn build(data: &Data, period: Period, shared_ids: u64, settings: &Settings) -> Report;
// report/text.rs
pub fn report(r: &Report) -> String;
pub fn versions(period: Period, rows: &[VersionRow], warnings: &[Warning]) -> String;
pub fn warnings(w: &[Warning]) -> String;                             // empty string without warnings
// report/json.rs
pub fn report(r: &Report) -> String;
pub fn versions(period: Period, rows: &[VersionRow]) -> String;

// cli.rs
pub fn run() -> ExitCode;
```

In `Jump`, `same_setup` holds the size as a factor or difference, like `size`. `report::build` converts it.

- [ ] **Step 1:** Create the package with the dependencies from "Global Constraints" and `[profile.test] opt-level = 2`. Write all types and signatures above. Function bodies are `todo!()`, except `Number::ALL`, `ConversationId::role`, `AddAssign for Counts` and `Default for Settings`. Put `#![allow(dead_code, unused_variables)]` with the comment `// Removed in Task 17.` into `lib.rs`.
- [ ] **Step 2:** Unit tests in `model.rs`: `ALL` has ten different entries, the first is main and `CacheWrites`; a conversation with an agent has the role `Subagent`; adding two `Counts` adds all six fields.
- [ ] **Step 3:** `ci.yml`: on push to `main` and on pull requests; matrix `ubuntu-latest`, `macos-latest`, `windows-latest`; `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`; one more job on Ubuntu that runs `cargo check --locked` with Rust 1.89. `permissions: contents: read`. Third-party actions pinned to a commit hash.
- [ ] **Step 4:** Run `cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check`. Expected: 3 tests pass, no warnings.
- [ ] **Step 5:** Commit `Add package skeleton, shared types and CI`.

### Task 2: Read one log line

**Parallel with:** 3, 7, 10, 11, 13, 14, 15

**Files:** `src/logs/entry.rs`

**Interfaces:** Produces `parse`. Field names in the log:

| Value | Field |
|---|---|
| kind | `type`: `assistant`, `user`, `attachment` |
| conversation | `sessionId`, `agentId` (missing for the main session) |
| time, folder, version | `timestamp`, `cwd`, `version` |
| model, message id | `message.model`, `message.id` |
| effort, entry point | `effort`, `entrypoint` (both may be missing) |
| tokens | `message.usage.cache_creation_input_tokens`, `.cache_read_input_tokens`, `.output_tokens`, `.cache_creation.ephemeral_1h_input_tokens` |
| prompt | `uuid`, `isMeta`, `isCompactSummary`, `isSidechain`, `origin.kind`, `message.content` |
| plugins | `attachment.type` = `skill_listing`, `attachment.names`, `attachment.listedServers` |

- [ ] **Step 1:** Write failing tests, each with a made-up JSON line:
  - a full main response gives every field; with `agentId` it belongs to the subagent
  - missing `effort` and `entrypoint` give `None`, not `Bad`
  - model `<synthetic>` and `isApiErrorMessage: true` give `Other`
  - each missing or wrongly typed required field gives `Bad` with the field name as in the table without `message.` (for example `usage.output_tokens`), and keeps the version and time if they are readable
  - a user entry with text and no `origin`, and one with `origin.kind` `human`, are prompts; `peer` is a prompt although `isMeta` is true
  - no prompt: a tool result (a content block of type `tool_result`), `isMeta` without `peer`, `isCompactSummary`, `isSidechain`, `origin.kind` `task-notification`, any `agentId`
  - skill names `["a:x", "a:y", "plain", "apps/web:z", "srv:q"]` with `listedServers: ["srv"]` give the plugin names `["a"]`
  - invalid JSON that contains `"type":"assistant"` gives `Bad` with the field `line`; other invalid JSON and unknown types give `Other`
- [ ] **Step 2:** Run `cargo test --lib logs::entry`. Expected: FAIL with `not yet implemented`.
- [ ] **Step 3:** Implement `parse`. First search the bytes for `"assistant"`, `"user"` or `"skill_listing"` and return `Other` without parsing if none is there. Parse into small `serde` structs that ignore all other fields. A field with the wrong type must be reported by name, so read the token counts as `serde_json::Value` or a similar tolerant type.
- [ ] **Step 4:** Run the tests again. Expected: PASS.
- [ ] **Step 5:** Commit `Read responses, prompts and plugins from log lines`.

### Task 3: Find the project of a folder

**Parallel with:** 2, 7, 10, 11, 13, 14, 15

**Files:** `src/project.rs`

- [ ] **Step 1:** Write failing tests with `tempfile` folders:
  - a subfolder of a folder with a `.git` directory gives that folder and its name
  - a linked worktree (`.git` is a file with `gitdir: <main>/.git/worktrees/<name>`, absolute or relative) gives the main repository
  - a submodule (`gitdir: <main>/.git/modules/<name>`) gives its own folder
  - an existing folder without any `.git` above gives the folder itself
  - missing folders `/x/repo/.claude/worktrees/a`, `/x/repo/.superpowers/worktrees/a/src`, `/x/repo/.worktrees/a` and `C:\x\repo\.claude\worktrees\a` give the name `repo`
  - if the worktree is gone but the repository exists, the result is the repository
  - a deleted subfolder of an existing repository, also several levels deep, gives the repository
  - a deleted folder without a repository above it keeps its path; reached through a symbolic link (macOS and Linux), it has the same path as before it was deleted
- [ ] **Step 2:** Run `cargo test --lib project`. Expected: FAIL.
- [ ] **Step 3:** Implement `resolve`: if the folder does not exist, cut the path before the worktree part, treating `/` and `\` as separators on every system. Go up to the nearest parent that exists, make its spelling canonical, and walk up from there to the nearest `.git`. Without one, the result is the folder itself: the canonical parent joined with the missing rest. Paths that are not absolute on this system stay as they are. A `.git` file that cannot be read counts as a repository of its own.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Map working folders to projects`.

### Task 4: Read all log files

**Parallel with:** 5, 6, 8, 9, 12

**Files:** `src/logs/mod.rs`

**Interfaces:** Consumes `entry::parse`. Produces `scan`.

- [ ] **Step 1:** Write failing tests that write `.jsonl` files into a `tempfile` folder:
  - the same message id on three lines and in two files counts once, and the line with the largest output wins, whichever file is read first
  - a copied prompt with the same `uuid` in two files counts once
  - a prompt is counted in the row of the first response at or after its time in the same main conversation; a prompt without a later response is left out
  - a subagent has exactly one prompt, in the row of its first response
  - 23:30 and 00:30 local time give two days, tested with the time zone `Europe/Berlin` across the clock change of 25 October 2026
  - a file that ends in the middle of a line counts its finished lines and has no unreadable entry; the same broken line in the middle of a file is one unreadable entry
  - a line with bytes that are not UTF-8 and a line of 5 MB of other data are skipped, and later lines count
  - an unreadable response without a time gets the day of the last readable entry before it in the file, otherwise `today`; repeated lines of one unreadable message id count once; if another line of the same id is readable, it does not count at all
  - one message id under two sessions counts for the stored session, otherwise for the session whose first response is earlier; `shared_ids` is 1
  - files in nested folders count, links are not followed, a missing folder is `Error::NoLogFolder`
  - `installed_plugins.json` as `{"version": 2, "plugins": {"a@m": [{"version": "1.0"}], "b@m": [{}]}}` gives `[("a", Some("1.0")), ("b", None)]`; a missing or strange file gives an empty list
- [ ] **Step 2:** Run `cargo test --lib logs::tests`. Expected: FAIL.
- [ ] **Step 3:** Implement `scan`: collect and sort the paths, read files with `rayon` and a buffered reader, split at `\n` bytes, then merge in path order so that the result never depends on timing.
- [ ] **Step 4:** Run the tests. Expected: PASS. Then measure a made-up folder of 1 GB with `cargo run --release` or an ignored test. Expected: below 3 seconds. Report the measured time; do not commit the data.
- [ ] **Step 5:** Commit `Read all log files and remove duplicates`.

### Task 5: Store and sync

**Parallel with:** 4, 8, 9, 12

**Files:** `src/store/mod.rs`, and `Error::NotAStore` in `src/lib.rs`

**Interfaces:** Consumes `Scan`, `project::resolve`. Produces `open`, `sessions`, `sync` and this schema with `PRAGMA user_version = 1` and `PRAGMA application_id = 0x75736472` ("usdr"):

```sql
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
  day TEXT NOT NULL, version TEXT, field TEXT NOT NULL, count INTEGER NOT NULL);
CREATE TABLE plugin_seen(session TEXT NOT NULL, day TEXT NOT NULL, plugin TEXT NOT NULL,
  PRIMARY KEY(session, day, plugin));
CREATE TABLE plugin_version(day TEXT NOT NULL, plugin TEXT NOT NULL, version TEXT);   -- all installed versions
CREATE INDEX plugin_version_day ON plugin_version(plugin, day);
```

- [ ] **Step 1:** Write failing tests:
  - syncing the same scan twice leaves all tables equal
  - a scan with fewer responses for a conversation keeps the stored totals; with the same number or more it replaces them, including the unreadable entries
  - a conversation that is missing from the scan stays
  - two folders of one project and the same setup and day end up in one project
  - a folder keeps its first project after the folder is deleted
  - `plugin_seen` keeps earlier entries, and `plugin_version` of the same day is replaced
  - `user_version` 2 is `Error::NewerStore { found: 2, known: 1 }`, and the file is unchanged
  - a SQLite file with another `application_id`, one with `application_id` 0 that contains tables, and a file that is no SQLite database are `Error::NotAStore` and stay byte-identical; an empty file becomes a store
  - a sync that fails after it has written some conversations leaves every table as it was
  - while another connection holds a write transaction for longer than the waiting time, `sync` gives `Error::StoreBusy` and changes nothing (make the waiting time a private parameter, so that the test takes 100 ms)
  - on macOS and Linux a new file has the mode 0600 and a new folder 0700
  - no text column contains a `/` or `\` after a sync with absolute paths
- [ ] **Step 2:** Run `cargo test --lib store`. Expected: FAIL.
- [ ] **Step 3:** Implement: `foreign_keys` on, waiting time 5 seconds, one `TransactionBehavior::Immediate` transaction for schema creation and one per sync. Hashes are SHA-256 over the path as text. Create the file with its mode before SQLite opens it.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Keep totals in a SQLite store`.

### Task 6: Load a period

**Parallel with:** 4, 8, 9, 12

**Files:** `src/store/query.rs`; `installed_plugins` in `src/logs/mod.rs`; `plugin_version` and the creation of the store in `src/store/mod.rs`

- [ ] **Step 1:** Write failing tests on a store filled through `sync`: rows on `since` and `until` are included and the days next to them are not; `version_first_day` also covers days before the period; `project_names` has only projects of the loaded rows; unknown effort stays `None`; rows come sorted by day, session, agent, project and setup.
  Two small changes in finished parts, also test first: all different installed versions of a plugin are kept per day (a plugin installed twice has two entries, equal entries count once, a second sync on the same day replaces the day, unless its list is empty, because that means unknown), and creating the store checks inside its transaction that the file is still empty, otherwise `Error::NotAStore`.
- [ ] **Step 2:** Run `cargo test --lib store::query`. Expected: FAIL.
- [ ] **Step 3:** Implement `load` with one `SELECT` per field of `Data` and an `ORDER BY` in each. `plugin_versions` includes all entries of each plugin on its last day before the period, so that an update on the first day is visible.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Load a period from the store`.

### Task 7: Fit splits

**Parallel with:** 2, 3, 10, 11, 13, 14, 15

**Files:** `src/detect/fit.rs`

**Interfaces:** Produces `size_at` and, for the other `detect` files:

```rust
pub(super) struct Prepared { pub cells: Vec<Cell>, /* sorted by day; residuals, group sizes, tss */ }
pub(super) struct Split { pub first_after: usize, pub weight: f64, pub size: f64,
                          pub rss: f64, pub error: f64, pub strength: f64 }
pub(super) fn prepare(cells: &[Cell]) -> Prepared;
pub(super) fn active_days(p: &Prepared) -> usize;
/// All splits with weight >= min_weight, after moving day d to position order[d].
pub(super) fn splits(p: &Prepared, order: &[usize], min_weight: f64) -> Vec<Split>;
```

With `r` the value minus the average of its group, `b` and `a` the cells of a group before and after the split, `n` all cells and `G` the groups: `weight = Σ b·a/(b+a)`, `size = (Σ r after)/weight`, `rss = Σ r² − size²·weight`, `error = sqrt(rss / ((n−G−1)·weight))`, `strength = |size|/error`. One pass over the days updates `weight` and the sum. Days without cells give no split of their own.

- [ ] **Step 1:** Write failing tests:
  - two groups with 30 and 5 days before and 5 and 30 after, group averages 0 and 3, a jump of ln 2 and no noise: `size_at` gives ln 2 within 1e-9
  - on 50 random made-up series, `size`, `rss` and `error` of every split equal a direct least-squares fit with one column per group and one for the jump, within 1e-9
  - weight for one group with 5 days before and 5 after is 2.5
  - groups that lie completely on one side add no weight, and if all do, `size_at` is `None`
  - all values equal, a single cell, and no cells: no panic, no `NaN`, no split with a strength
  - a different `order` gives the same splits as moving the days by hand
- [ ] **Step 2:** Run `cargo test --lib detect::fit`. Expected: FAIL.
- [ ] **Step 3:** Implement. If `n−G−1 < 1` there are no splits. An `rss` below `1e-12` of the total counts as 0. With `rss` 0 the strength is infinite if the size is not 0, and the split is left out if the size is 0.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Fit jumps within projects`.

### Task 8: Checks on a candidate

**Parallel with:** 4, 5, 6, 12

**Files:** `src/detect/checks.rs`

**Interfaces:** Consumes `Prepared`, `Split`. Produces:

```rust
pub(super) fn two_groups(p: &Prepared, best: &Split) -> bool;                  // spec, step 7
pub(super) fn wave(p: &Prepared, best: Option<&Split>) -> Option<f64>;         // lag-1 value, step 8
pub(super) fn steady(own: Option<f64>, all: &[f64], active_days: usize) -> bool;   // Task 9 makes `own` optional
pub(super) fn range(splits: &[Split], best: &Split, cells: usize) -> (usize, usize);  // step 9
```

- [ ] **Step 1:** Write failing tests:
  - `two_groups`: true with two groups that both jump; false if the second one goes the other way, shows less than half the size, or has only 2 days on one side
  - `wave`: values that switch every ten days give more than 0.5 after removing one jump; a pure jump with alternating noise gives less than 0; fewer than 3 active days give `None`
  - removing a jump uses the fit within groups: with the uneven groups from Task 7 and independent noise the value stays below 0.2
  - `steady(0.09, &[-0.1, 0.05], 64)` is true, `steady(0.11, …, 64)` is false because the limit is 0.1, and an average of `all` of exactly 0 is false
  - `range` contains the best split, and a split with `n·ln(rss/rss_best)` of 6.1 is outside
- [ ] **Step 2:** Run `cargo test --lib detect::checks`. Expected: FAIL.
- [ ] **Step 3:** Implement after the spec. If the best `rss` is 0, the range is the best day alone.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Check projects, waves and the range of a jump`.

### Task 9: Shuffle test

**Parallel with:** 4, 5, 6, 12

**Files:** `src/detect/mod.rs`, and `steady` in `src/detect/checks.rs`

- [ ] **Step 1:** Write failing tests:
  - 64 days, two groups, ten series with small alternating noise, a jump of ln 1.8 in the first after day 40: `beats_chance`, `two_groups` and `steady` are true, `size` is within 0.1 of ln 1.8, and the range contains day 40
  - the same input twice gives equal findings
  - swapping the order of the cells within a series changes nothing
  - 20 active days: a candidate is found with a weight of at least 1, and `bounds` is `None`; 30 active days: `bounds` is `Some`
  - one series with 6 days and extreme values does not change `beats_chance` of nine series with 64 days
  - no change and little noise: `bounds.high` is below ln 2, `first_day` is after the first day and `last_day` before the last day
  - a share of 1 on every day has bounds of 0 and no candidate
  - two identical series give identical findings, and the bounds of a small series equal values calculated by hand
  - an empty input, a series without cells, and a series of zeros give findings without a candidate
- [ ] **Step 2:** Run `cargo test --lib detect::tests`. Expected: FAIL.
- [ ] **Step 3:** Implement `analyze` after "Finding a jump" and "Ruling out a rise" in the spec:
  - minimum weight 2.5 for series with at least `FULL_DAYS` active days, otherwise 1
  - each shuffle draws one order of all days (Fisher-Yates with unbiased numbers from SplitMix64, started with `seed` plus the number of the shuffle) and applies it to every series
  - two maxima per shuffle, one over the series with at least `FULL_DAYS` days and one over the others; `beats_chance` means `(1 + shuffles with a maximum >= strength) / (1 + shuffles) <= 0.05`; ties count, so compare with a relative tolerance of 1e-9, because the same division of days in another order can differ in the last digits
  - bounds: only splits with a weight of at least `n/9` (passed as `min_weight`), the cutoff is the smallest own maximum that at least 95% of the shuffles do not exceed, `high = max(size + cutoff·error)`, `low = min(size − cutoff·error)`, `first_day` and `last_day` are the first and last `first_after` among these splits; a number without any variation gets `low = high = 0` with the days of the splits it would have; with fewer than 19 shuffles that have such a split there are no bounds
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Add the shuffle test`.

### Task 10: One value per project and day

**Parallel with:** 2, 3, 7, 11, 13, 14, 15

**Files:** `src/series.rs`

- [ ] **Step 1:** Write failing tests: rows of two sessions on one day and project are added before dividing; 4 calls give no cell and 5 do; the scales are `ln(v+1)` for tokens per call, `ln(v)` for calls per prompt, `v` for the share; no prompt or no cache writes gives no cell for that number; main and subagent rows stay apart; `days` is the sorted union over all series; `cells_by_setup` separates model and effort but not version; `average` of 10 calls with 100 tokens and 30 calls with 900 is 25.
- [ ] **Step 2:** Run `cargo test --lib series`. Expected: FAIL.
- [ ] **Step 3:** Implement. Group numbers are positions in the sorted list of projects (or of project, model and effort).
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Turn totals into daily values`.

### Task 11: Averages per version

**Parallel with:** 2, 3, 7, 10, 13, 14, 15

**Files:** `src/versions.rs`

- [ ] **Step 1:** Write failing tests: a session with two versions counts in both rows; two subagents of one session count as one session; rows are sorted by role, then by `version_first_day`, then by name; totals are plain sums.
- [ ] **Step 2:** Run `cargo test --lib versions`. Expected: FAIL.
- [ ] **Step 3:** Implement `table`.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Add averages per version`.

### Task 12: What changed around a day

**Parallel with:** 4, 5, 6, 8, 9

**Files:** `src/context.rs`, and `size_at` in `src/detect/fit.rs`

**Interfaces:** Consumes `series::cells_by_setup`, `detect::size_at`. Before is every day before `first_after`, after is the rest. Only rows of the role of `number` count, except for plugins.

- [ ] **Step 1:** Write failing tests:
  - a version whose first day lies in the range is in `to`; `from` has the versions used on the last active day before the range; a version first used the day before the range is no change
  - a version whose first day is the first day of the whole history is no change
  - a model that goes from 10% to 36% of calls is a `Share` change, one from 10% to 34% is not; the same for effort, entry point and project, with the project's name
  - an unknown effort is compared under the name `unknown`
  - a plugin is added on the first day a list has it, if an earlier list of the project lacks it, and removed on the first day the lists of the project lack it, if an earlier one has it and no later one does. An update counts on the first day with an entry that differs from the previous one. The change is listed if that day lies in the range
  - aspects without a change are in `unchanged`
  - lists of plugins are compared only within the same project, because plugins can belong to one project: stopping work in one project or starting in another is no change
  - plugins are in `unchanged` only if at least one project has a list on both sides, installed versions are known on both sides, and no difference is left open. Otherwise, without a proven change, they are in neither list. A difference is left open if the first day that shows it lies after the range, but the last list before it lies before or in the range, or if a plugin is missing on some days within the range and is back later. The same holds for the names of the installed plugins, which include plugins without skills
  - an update means that the set of installed versions of a plugin differs from the previous day with an entry; two versions installed side by side on both days are no update
  - with the same mix `same_setup` is `Size`; if the model changes completely on the day, `Inseparable`; without a change of model or effort and with too little data, `NotEnoughData`. Too little data means a weight below 1, the minimum for a jump with few days: `size_at` returns `None` then
- [ ] **Step 2:** Run `cargo test --lib context`. Expected: FAIL.
- [ ] **Step 3:** Implement. Order of `changes`: version, model, effort, plugins, entry point, projects; within one kind by name.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `List what changed around a day`.

### Task 13: Status of a number

**Parallel with:** 2, 3, 7, 10, 11, 14, 15

**Files:** `src/report/verdict.rs`

- [ ] **Step 1:** Write a failing test for each row of the status table in the spec, and for these cases: a drop is confirmed like a rise; a jump that beats chance but shows one project is `NotConfirmed` even if a rise of 2 times is ruled out; a jump of 1.6 times that does not beat chance, with `high` below ln 2, is `NoLargeChange`; the limits 1.25 times and 10 points are included; for the share, `low` of -0.26 is not `NoLargeChange`; 59 active days are `FewDays { have: 59 }`; too many unreadable responses never give `Confirmed` or `NoLargeChange`.
- [ ] **Step 2:** Run `cargo test --lib verdict`. Expected: FAIL.
- [ ] **Step 3:** Implement. Reasons keep the order of the enum. With `FewDays`, `Chance` is left out, because the test was not meant for so few days.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Decide the status of a number`.

### Task 14: Text output

**Parallel with:** 2, 3, 7, 10, 11, 13, 15

**Files:** `src/report/text.rs`

- [ ] **Step 1:** Write failing tests that build a `Report` by hand and compare the whole text with the examples in the spec under "Report" (confirmed, not confirmed, nothing rose), "Versions" and "Unreadable entries". Further tests:
  - a drop reads `1.8 times lower`; the share reads `Share of cache writes that last 1 hour, main session: from 100% to 69%`
  - the line `The averages differ from the 1.8 times because they are taken over all projects, while the jump is measured within each project.` appears if the averages and the size differ by more than 1.1 times, or 5 points for the share
  - `Inseparable` reads `The model or effort changed at the same time, so the two cannot be separated.`; `NotEnoughData` reads `Not enough data to compare the same model and effort.`
  - no changes read `Nothing else in the logs changed around that day.`
  - an unconfirmed jump shows the same lines about the same model and what changed as a confirmed one; `This shows what changed at the same time, not what caused it.` appears once, after the last jump with figures
  - unreadable entries of two versions, of an unknown version, and of a line that is not valid JSON, in the wording of the spec
  - with five unconfirmed jumps the three strongest are shown with figures, and the others follow in one line `Also not confirmed: …`
  - numbers judged between different days are grouped by these days; a one-day range is shown as `since about 13 December`
  - days in another year than `until` include the year
  - the explanations appear only if no rise is shown, confirmed or not, and at least one number of the four without the share is `NoLargeChange`; in other reports without a confirmed rise only the line `Prompts per active day, main session: 31 before 14 December, 58 since` appears; without a figure for one side both are left out
  - no calls at all read `No responses found between 29 September and 27 December 2026.`; if there were only unreadable ones, the report and `versions` read `No readable responses found between …`
  - control characters in names are replaced by `?`
  - shared ids read `warning: 3 responses appear under two sessions and were counted once.`
- [ ] **Step 2:** Run `cargo test --lib report::text`. Expected: FAIL.
- [ ] **Step 3:** Implement. Numbers: three significant digits with thousands separators in the report (`7,400`), short form in the version table (`337k`, `8.3k`, `950`). Ratios have one decimal. Lines are at most 80 characters long. The reasons, in the wording of the spec: `14 active days, 60 needed`, `Chance could produce a jump this big`, `Fewer than two projects show it`, `The history moves in waves, so different phases of work cannot be told apart from a jump`, `Too many responses could not be read`.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Add text output`.

### Task 15: JSON output

**Parallel with:** 2, 3, 7, 10, 11, 13, 14

**Files:** `src/report/json.rs`

- [ ] **Step 1:** Write failing tests that parse the output and compare it with the object in "Public interface", one per status and per kind of change, one for `versions`, and one that no value is `NaN` or infinite (they become `null`).
- [ ] **Step 2:** Run `cargo test --lib report::json`. Expected: FAIL.
- [ ] **Step 3:** Implement with private `serde` structs, so that a change of the internal types cannot change the public format by accident. Output is indented and ends with a line break.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Add JSON output`.

### Task 16: Assemble the report

**Parallel with:** 18

**Files:** `src/report/mod.rs`; the two days of `judged` in `src/report/text.rs` and `src/report/json.rs`

**Interfaces:** Consumes `series::{build, average}`, `detect::analyze`, `verdict`, `context::changes`.

- [ ] **Step 1:** Write failing tests with made-up `Data`:
  - 64 days, two projects, a new version on day 40 and 1.8 times the cache writes: the first item is `Confirmed`, `size` is within 0.15 of 1.8, `before` and `after` are the plain averages, and the version change is listed
  - always ten items in the order of `Number::ALL`; only `Confirmed` and `NotConfirmed` have a jump, only `NoLargeChange` has `judged`; it is shown as `from 8 October to 17 December` and in the JSON as `judged_from` and `judged_until`
  - `SameSetup::Size` becomes a factor like `size`, and stays a difference for the share
  - `sessions` counts sessions, not conversations; `active_days` counts days with at least one response
  - `work`: prompts of the main session divided by days with a response, for the last 14 calendar days up to `until` and for the days before; `None` for a side without days
  - 5% unreadable responses change nothing, 5.1% block every verdict; `total` is readable plus unreadable; the details are sorted by count, largest first
- [ ] **Step 2:** Run `cargo test --lib report::tests`. Expected: FAIL.
- [ ] **Step 3:** Implement. The size becomes a factor with `exp`, except for the share.
- [ ] **Step 4:** Run the tests. Expected: PASS.
- [ ] **Step 5:** Commit `Assemble the report`.

### Task 17: Command line

**Parallel with:** 18

**Files:** `src/cli.rs`, `src/main.rs`, `src/lib.rs`, `tests/cli.rs`

- [ ] **Step 1:** Write failing tests that run the binary with `--logs` and `--store` in a `tempfile` folder:
  - the report, `versions` and `--json` work on a small made-up history and exit with 0; `sync` prints nothing on both outputs, even with unreadable entries
  - deleting the logs after `sync` leaves the report unchanged, as long as the folder exists
  - exit code 2: an unknown option, a wrong date, `--since` after `--until`, `sync --json`; exit code 1: a missing log folder, a newer store
  - a period without data prints the message from Task 14 and exits with 0
  - warnings go to standard error, also with `--json`, and standard output stays valid JSON
  - `CLAUDE_CONFIG_DIR` is used for logs and installed plugins; with `--logs` no installed plugins are read
  - the default store path for each system, tested through the environment variables of the child process
  - closing standard output early does not print a panic
  - **issue 117010:** made-up sessions with the averages from the spec's version table and the days 20 November, 6 to 11 December, 13 and 14 December 2026, one project: `versions` shows `13.7k` for 2.1.346 and about 1.8 times the average of the earlier versions, and the report shows cache writes as `NOT CONFIRMED` with the reason about active days
- [ ] **Step 2:** Run `cargo test --test cli`. Expected: FAIL.
- [ ] **Step 3:** Implement `run`: options, store path, `Store::open`, `sessions`, `scan`, `sync`, `load`, then output. Write with `writeln!` and treat `BrokenPipe` as success. Remove the `allow` from `lib.rs` and what is unused.
- [ ] **Step 4:** Run `cargo test`. Expected: PASS.
- [ ] **Step 5:** Commit `Add the command line`.

### Task 18: Proof of the statistics

**Parallel with:** 16, 17

**Files:** `tests/support/mod.rs`, `tests/statistics.rs`

**Interfaces:** Consumes `detect::analyze`, `verdict`.

- [ ] **Step 1:** Write the generator `history(settings: &History, seed: u64) -> Input` with the settings from the table in the spec under "What a simulation showed", and a test that the measured spread of its parts matches the settings within 10%.
- [ ] **Step 2:** Write the tests for the limits in the spec under "Proof of the statistics": 300 histories per case, 60 active days, two and six projects, 200 shuffles each, status through `verdict`. Print the measured value of every case. False alarms count a history if any number is `Confirmed`.
- [ ] **Step 3:** Run `cargo test --test statistics -- --nocapture`. Expected: all limits met, in less than 60 seconds. If a limit is missed, first look for an error in Tasks 7 to 9. If there is none, stop and report the values. Do not change a limit or the method.
- [ ] **Step 4:** Commit `Prove error rates on made-up histories`.

### Task 19: Local check on real logs

**Parallel with:** 20, 21

**Files:** `examples/local_check.rs`

- [ ] **Step 1:** Write unit tests in the example for the two pure functions: `resample(input: &Input, days: usize, seed: u64) -> Input` draws whole days with replacement, and `add_jump(input: &mut Input, series: usize, first_after: usize, size: f64)` changes only cells from that day on.
- [ ] **Step 2:** Implement: read the logs with `scan` into a store in a temporary folder, build the series, draw 200 histories of 60 days, and count confirmed jumps without a change, with 1.8 times and with 3 times. Print only these lines: number of active days available, histories, false alarms, jumps found, message ids under two sessions, unreadable responses. No dates, names, figures or versions.
- [ ] **Step 3:** Run `cargo test --example local_check`, then only its tests' made-up folder. Running it on the real logs is done in the project session, not by the implementer.
- [ ] **Step 4:** Commit `Add a local check for real logs`.

### Task 20: Documentation

**Parallel with:** 19, 21

**Files:** `README.md`, `CLAUDE.md`

- [ ] **Step 1:** README: what it does, an example report from made-up data that was really produced by the program, installation from source, the commands and options, what "confirmed" means with its limits (60 active days, long phases of work, the figures from the spec), what is stored and where, the optional hook, how to report unreadable entries, how to build and test. Keep the note "In development" until the first release.
- [ ] **Step 2:** The hook is a `SessionStart` command hook that runs `usagedrift sync` in the background. Check the official hooks documentation for `async` on this event before writing it down. If it is not supported, describe a hook that waits and say how long it takes.
- [ ] **Step 3:** CLAUDE.md: replace "There is no code yet …" with the commands (build, all tests, one test, lint, format, local check), the data flow, and the rules that are easy to break: `detect` knows nothing about logs or text, unknown is never 0, the limits in `tests/statistics.rs` are never loosened, the JSON format is public. Leave "How this project is built" unchanged.
- [ ] **Step 4:** Run every command in both files. Expected: they work as described.
- [ ] **Step 5:** Commit `Document usage and development`.

### Task 21: Release setup

> Built and then removed: there are no releases until people use the tool. See "Release" in the design.

**Parallel with:** 19, 20

**Files:** `Cargo.toml`, `dist-workspace.toml`, `.github/workflows/release.yml`, `.github/workflows/publish-crate.yml`, `.github/workflows/publish-npm.yml`, `docs/releasing.md`

- [ ] **Step 1:** Add the package metadata (description, license `MIT`, repository, readme, keywords, categories) and run `cargo publish --dry-run`. Expected: no errors.
- [ ] **Step 2:** Set up `dist` 0.34 after its documentation: targets `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`; installers `shell`, `powershell`, `homebrew`, `npm`; tap `mircea-ene/homebrew-tap`; publish jobs `homebrew`, `./publish-crate`, `./publish-npm`. The release workflow runs only for version tags.
- [ ] **Step 3:** `publish-crate.yml` is a reusable workflow that runs `cargo publish --locked` with the secret `CARGO_REGISTRY_TOKEN`. `publish-npm.yml` publishes the npm package from the release with npm's trusted publishing (`id-token: write`, no stored token).
- [ ] **Step 4:** `docs/releasing.md` lists what only the owner can do: accounts on crates.io and npm, the `homebrew-tap` repository, the secrets `HOMEBREW_TAP_TOKEN` and `CARGO_REGISTRY_TOKEN`, the first npm version by hand and then the trusted publisher on npm, and the tag.
- [ ] **Step 5:** Run `dist plan` and build for this system with `dist build`. Expected: both succeed. Push no tag and publish nothing.
- [ ] **Step 6:** Commit `Prepare releases`.

---

### Task 23: Claim only what the data shows

**Parallel with:** none

**Files:** `src/detect/mod.rs`, `src/context.rs`, `src/context/plugins.rs`, `src/report/mod.rs`, `src/report/text.rs`, `src/report/json.rs`, `tests/support/mod.rs`, `tests/statistics.rs`, `tests/cli.rs`, `README.md`

**Interfaces:** changes these public parts:

```rust
// context.rs
pub enum Change { Version { from: Vec<String>, to: Vec<String>, used_before: bool }, /* others as before */ }
pub enum SameSetup { Size(f64), Inseparable, UnknownEffort, NotEnoughData }
pub struct Unknown { pub aspect: Aspect, pub before: f64, pub after: f64 }   // shares of calls without a value
pub struct Changes { /* as before */ pub unknown: Vec<Unknown> }
// report/mod.rs
pub struct Jump { /* as before */ pub unknown: Vec<Unknown> }
```

JSON: `changes[]` of kind `version` always has `used_before`. `jump.unknown` is always there and can be empty: `[{"aspect": "effort", "before": 0.4, "after": 1.0}]`, with `aspect` `effort` or `entry_point`. `same_setup.status` can be `unknown_effort`, with `size` `null`.

- [ ] **Step 1: Window for versions and plugins.** It starts on the day after the number's last active day before the range, and ends with the range. An active day of a number is a day with a value in its series. Failing tests: the last active day is a Friday, the version is first used on Saturday with 3 calls, the range is Monday to Monday: the version is listed; the same for a plugin update that a run on Saturday recorded; a first use on that Friday is not listed.
- [ ] **Step 2: Switch to a version used before.** Also if a version is first used in the window, compare the share of calls of each version in the role of the number: on the last active day before the range, and on the days from the day of the jump to the end of the range. If at least one share of a version that is not first used in the window rose by 25 points or more, there is a change `Version { from, to, used_before: true }`: `to` holds these versions, `from` those that fell. It comes after the change for a first use, if there is one. If no version is first used in the window and no share differs by 25 points or more, the version is unchanged. Otherwise it is in neither list. Failing tests: a downgrade; subagents that switch on the day of the jump to a version the main session used weeks before; exactly 25 points; one version replaced by several with less than 25 points each (neither list); a first use with 3 calls on a quiet day, followed by a switch to an older version (both changes); an ordinary update (only the first use); regular updates long before and after the jump with the same version around it (unchanged).
- [ ] **Step 3: Unknown effort and entry point.** If 25% or more of the calls before or after the jump have no value, the aspect is only in `unknown`. `same_setup`: a size is still computed, with "no value" as a group of its own. If there is none and the models before and after overlap, but the setups do not, and the effort is in `unknown`, the result is `UnknownEffort`. Completely different models stay `Inseparable`. Failing tests: unknown on both sides; logged only from the day of the jump on; 24% and 25%.
- [ ] **Step 4: Texts.**

```text
  With the same model and, where known, the same effort: 1.7 times

  Changed around that day:
    version   2.1.346 to 2.1.337 (used before)
  Did not change: model, plugins, projects
  Unknown: effort (no value for 40% of calls before, 100% after)
```

The first line replaces "With the same model and effort" only if the effort is in `unknown`. For `UnknownEffort`: "The effort level is unknown for many calls, so its effect cannot be separated." "Nothing else in the logs changed around that day." appears only if every aspect is in "Did not change". If an aspect is unknown or in neither list, the line is left out.

- [ ] **Step 5: Three explanations.** They appear only if the report shows no rise, confirmed or not, and a rise of 2 times is ruled out for every number that has data, apart from the share of 1-hour cache writes, and for at least one. A number without any active day has no data.

```text
  If your limit still runs out faster, there are three explanations left:
    more work      31 prompts per active day before 14 December, 58 since
    other projects work may have moved to projects that use more per call
    not in these logs, such as another device or how the server counts
```

Failing tests: one number under NOT ENOUGH DATA gives the neutral line; a number without data does not matter.
- [ ] **Step 6: "No rise" only over tested days.** `bounds` returns `None` unless every active day of the series between the first and the last day with a central split has a central split too. Failing test: 60 days, one value per day, all work moves from project 0 to project 1 on day 30 and the number triples that day: no bounds. In `tests/statistics.rs`, add such a move, with a doubling on the same day, as a case of `a_doubling_is_rarely_ruled_out`, with its limit of 8%. No limit changes.
- [ ] **Step 7:** Update the README where it describes these lines, and the end-to-end tests. Run `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Report the measured statistics.
- [ ] **Step 8:** Commit in sensible steps.

### Task 25: Name the reason of an unreadable entry

**Parallel with:** none (after Task 23, same files)

**Files:** `src/model.rs`, `src/logs/entry.rs`, `src/logs/mod.rs`, `src/store/mod.rs`, `src/store/query.rs`, `src/report/mod.rs`, `src/report/text.rs`, `src/report/json.rs`, `tests/cli.rs`

**Interfaces:**

```rust
// model.rs
pub enum Problem { Missing, WrongType, TooLarge, InvalidJson }
pub struct Unreadable { pub day: Day, pub version: Option<String>, pub field: String, pub problem: Problem, pub count: u64 }
// logs/entry.rs: BadResponse gets `pub problem: Problem`
// report/mod.rs
pub struct UnreadableDetail { pub version: Option<String>, pub field: String, pub problem: Problem, pub count: u64 }
pub enum Warning { Unreadable { count: u64, total: u64, details: Vec<UnreadableDetail> }, SharedIds(u64) }
```

The table `unreadable` gets the column `problem TEXT NOT NULL` after `field`. Stored values and JSON values are the same: `missing`, `wrong_type`, `too_large`, `invalid_json`. `user_version` stays 1, because no version has been released and no store with the old table exists.

- [ ] **Step 1:** Failing tests in `entry.rs`: a field that is not there and one that is `null` are `Missing`; a text instead of a number, a negative number, a fraction, a number instead of a text and a time that cannot be read are `WrongType`; 4,294,967,296 and 1e20 are `TooLarge`; a line that is not valid JSON is `InvalidJson` with the field `line`. If a parent such as `usage` is not there, its fields are `Missing`.
- [ ] **Step 2:** Failing tests: the same field with two problems gives two entries in the scan, the store and the report; a store read back has the same problems; an unknown value in the store is an error, not a guess.
- [ ] **Step 3:** Texts: `field "usage.output_tokens" missing`, `field "usage.output_tokens" wrong type`, `field "usage.output_tokens" too large`, `line is not valid JSON`. JSON: every entry of `details` has `problem`.
- [ ] **Step 4:** Implement, run `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, commit `Name the reason of an unreadable entry`.

### Task 26: Test every project on its own

**Parallel with:** none

**Files:** Create `src/detect/groups.rs`. Modify `src/detect/mod.rs`, `src/series.rs`, `src/report/verdict.rs`, `src/report/mod.rs`, `src/report/text.rs`, `src/report/json.rs`, `examples/local_check.rs`, `tests/support/mod.rs`, `tests/statistics.rs`, `tests/cli.rs`, `README.md`

**Interfaces:**

```rust
// detect
pub struct Limits { pub low: f64, pub high: f64 }             // changes on the test scale that must not fit any more
pub struct Input { pub days: usize, pub series: Vec<Vec<Cell>>, pub limits: Vec<Limits> }   // limits in the order of series
pub struct Finding { /* as before */ pub every_group: Option<(usize, usize)> }              // first and last day
// report/mod.rs
pub struct Item { /* as before */ pub every_project: Option<bool> }
```

The limits of a number (a rise of ln 2; 0.25 in both directions for the share) are defined in one place and used by `series` and `verdict`. `every_group` is computed only if `bounds` lies within the limits. `detect` still knows nothing about projects, metrics or text.

JSON: `every_project` is `true` if every tested project passes, `false` if only all projects together do, `null` if the status is not `no_large_change`. `judged_from` and `judged_until` are the days of the statement that is shown.

- [ ] **Step 1:** Failing unit tests in `groups.rs`: a rise in one of two groups with the other steady gives `None`; both steady give a period; the middle passes and an outer split fails: the period ends before it; a group with 14 days and 20% of the values gives `None`, with less than 20% it is ignored; two groups whose periods do not overlap give `None`; one group alone; a drop does not matter for a number, but does for the share; the same input gives the same result with any number of threads.
- [ ] **Step 2:** Implement "Ruling out a rise", steps 6 to 9 of the design. The shuffles are those of `analyze` (same seeds, whole days).
- [ ] **Step 3:** `tests/statistics.rs`: a doubling in only one project, after 30, 50 and 80% of the days, with 2, 3 and 6 projects, without and with long phases. Limit: the strong statement with the day of the doubling inside the named days in at most 8% of the histories in which that project was tested. Print how often each level is given without a change. No existing limit changes.
- [ ] **Step 4:** Texts as in the design under "Report", both levels, both kinds of numbers, one project only, "in any number" (`in any number, in any project with at least 15 active days, from …` for the strong level). One heading per level and kind of number. If its numbers share the same days, the days are in the heading; otherwise each group of days is a line below it, in order of the days, with its numbers indented by two more spaces. The line "One project alone can still have risen." stands once, below the last block of the weaker level for this kind of number. The three explanations need the weaker level at least. If all calls of the period belong to one project, "other projects" is left out and the line says "there are two explanations left".
- [ ] **Step 5:** README: the example (real, unedited output), "What it cannot tell you", and the explanation of the two levels in plain words.
- [ ] **Step 6:** Run `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Report all measured values and the time of a report with 90 days and 6 projects. Commit in sensible steps.

## Order

| Round | Tasks |
|---|---|
| 1 | 1 |
| 2 | 2, 3, 7, 10, 11, 13, 14, 15 |
| 3 | 4, 5, 8, 12 |
| 4 | 6, 9 |
| 5 | 16, 18 |
| 6 | 17 |
| 7 | 19, 20, 21 |
| 8 | 23 |
| 9 | 25 |
| 10 | 26 |

A task may start as soon as everything it uses is merged. After Task 21 comes the final review of the whole branch by three reviewers at the same time (simplicity, bugs, conventions). Task 22 fixed its findings and has no section here. Task 23 follows from four findings that changed the design. Its Step 6 was built on its own as Task 24. Task 25 follows from a finding in the review of Task 22, and Task 26 from one in the review of Task 24. Where an earlier task says something else, these tasks apply. The local check on real logs comes last.

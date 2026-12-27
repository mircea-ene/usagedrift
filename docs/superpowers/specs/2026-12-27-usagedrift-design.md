# usagedrift: design of the first version

Status: approved on 2026-12-27.

## Purpose

People who use Claude Code every day see their usage jump and cannot tell whether a new version, a plugin, the model, the effort level or simply different work is behind it. usagedrift reads the session logs on their machine, finds the day a number changed and lists what else changed around that day.

A confident wrong answer is worse than none. The tool therefore says "confirmed" only under strict conditions and otherwise shows the figures with the reason why they are not confirmed.

### Goals

- Find the clearest jump in each of five numbers, for the main session and for subagents.
- List the versions, models, effort levels, plugins, entry points and projects that changed around that day.
- Say "not confirmed" or "no rise of 2 times or more" when that is the honest answer.
- Keep history after Claude Code has deleted its logs.

### Not in the first version

- Proof of a cause. The tool shows what changed at the same time, nothing more.
- Prices, plan limits, or how the server counts usage.
- Agents other than Claude Code, OpenTelemetry, several machines in one report.
- An estimate of what token-saving tools could save.

## Decisions

Decided by the user:

| Topic | Decision |
|---|---|
| Language | Rust |
| Systems | macOS, Linux and Windows, all tested in CI |
| Search | All days, from the numbers alone. What else changed is looked up afterwards |
| Method | Shuffle test |
| Confirmed | Strict: two projects, 60 active days, and a history that does not already move in waves |
| False alarms | At most 1 in 20 reports, over all numbers and days together, if the work has no long phases. With long phases the simulation showed up to 11% |
| Thin data | Show the figures, marked "not confirmed" |
| No change | Say it only if a rise of 2 times or more is ruled out: in every project with at least 15 active days, or, as a weaker statement, over all projects together |
| Figures | Next to the size of a jump stand the plain averages over all projects. If they do not match the size, a line says why |
| `sync` | Silent about unreadable entries. The next report shows them |
| Work | If nothing rose, prompts per active day in the last 14 days and before |
| Several jumps | The clearest one per number. `--since` and `--until` help to look for others |
| Day | Best day plus a range |
| Period | Last 90 days by default |
| Numbers | Cache writes, cache reads and output per call, calls per prompt, share of cache writes that last 1 hour |
| Model mix | Report the jump, then say how much is left with the same model and effort |
| Projects | Store and show the folder name |
| Collecting | Every run saves new numbers first. The README describes an optional hook |
| Store | SQLite, with totals per session and day |
| Unreadable entries | Skip, count, warn, and ask the user to open an issue |
| Commands | Report, `sync`, `versions` and `--json` |
| Installation | GitHub Releases, Homebrew, crates.io and npm |
| Proof | Made-up histories in CI, plus a local check on real logs that prints only counts |

## Approaches considered

| Approach | Trade-off |
|---|---|
| **Shuffle test (picked)** | Few assumptions and easy to explain. Controls false alarms over all numbers and days together. Needs many days |
| Change point formula such as PELT or CUSUM | Fast, but its limits assume long and regular data |
| Bayesian model | Handles little data gracefully, but depends on starting assumptions that have to be defended |

### What a simulation showed

The method was tried on made-up histories before this design was written. The percentages depend on the assumed spread between days: about 0.2 to 0.3 on a log scale from day to day and 0.4 to 0.5 from session to session.

- Shuffling single sessions is wrong. Sessions of one day resemble each other, and up to 99% of unchanged histories raised a false alarm. Whole days must be shuffled.
- Projects differ, so days must be compared within the same project. Without that, up to 91% were false alarms.
- Long phases of different work look exactly like a jump. Requiring two projects is not enough (30 to 97% false alarms). A check for waves in the rest of the history is needed as well.

With 60 active days:

| Rule | False alarms, no long phases | False alarms, long phases | 1.8 times jump found, no long phases |
|---|---|---|---|
| No extra rule | 4% | 46 to 99% | 99% |
| Two projects | 2 to 3% | 30 to 97% | 97 to 99% |
| Two projects and wave check | 1 to 2% | 0 to 11% | 81 to 91% |

A 3 times jump is confirmed in 81 to 88% of histories without long phases. It is not found more often than a smaller one, because the wave check turns away a part of all histories.

"No rise of 2 times or more" was said wrongly in at most 5% of the histories with a real rise of 2 times, with 30 and with 60 active days, with and without long phases. In histories without long phases, the range of days held the true day in 93 to 97% of cases.

Settings, all on a natural log scale:

| Setting | Value |
|---|---|
| Numbers | 10, independent of each other |
| Projects | 2 or 6. One main project per day, which changes with a chance of 20% per day. A second one on up to half of the days |
| Spread between projects | 0, 0.2 or 0.25 |
| Spread between days | 0.2 |
| Spread between sessions | 0.4, with 1 to 5 sessions per project and day |
| Long phases | A new level with a chance of 20% per day, spread 0.25 or 0.4, for each project alone or for all together |
| Jump | In one number, after 30, 50 or 80% of the days |
| Repetitions | 300 histories with 200 shuffles each |

Limits of this evidence:

- The simulated phases affect all numbers at once.
- The shares of confirmed jumps in the table are for a jump in the middle of the history. A jump after 80% of 60 active days leaves 12 days to prove it, and only 65 to 78% are confirmed, because two projects often do not have enough days after it. Running the tool again some days later helps. The tests in CI confirm 77 to 91% of the jumps of 1.8 and 3 times after 30 or 50% of the days.
- With 30 active days, an earlier version of the wave check still gave up to 25% false alarms, which is why 60 are required.
- In histories with long phases, a real jump is rarely confirmed. The same happens when one number jumps twice within the period, because the second jump looks like a wave. `--since` and `--until` can separate the two.

A second simulation looked at a doubling in only one of several projects (600 histories per case, 60 active days, 200 shuffles). One common jump for all projects hides it, so every project is also tested on its own:

| Projects | 1 | 2 | 3 | 6 |
|---|---|---|---|---|
| Doubling in one project ruled out on a named day, all projects together: mean (highest) | 1.7% (3.3%) | 22% (39%) | 39% (69%) | 52% (85%) |
| The same, every project tested on its own, if that project was tested | 1.7% (3.3%) | 1.0% (2.3%) | 0.3% (1.2%) | 0.2% (0.8%) |
| Numbers without a change that are ruled out, all projects together | 53% | 62% | 64% | 65% |
| The same, every project tested on its own | 53% | 45% | 24% | 17% |

With other schedules and lengths, a doubling in a tested project was ruled out in at most 6.2% of the histories. The strong statement is rare with several projects, because a project with 15 to 25 days can often not be told apart from one that doubled. The report therefore shows both levels. The weaker statement then appears on a named day, although only one project doubled, on average in 19% (2 projects), 35% (3) and 40% (6) of the histories (1,500 per case). The 1-hour share was not part of this simulation.

## What the user sees

### Commands

| Command | What it does |
|---|---|
| `usagedrift` | Saves new numbers, then prints the report |
| `usagedrift sync` | Only saves. Prints nothing on success, because the output of some hooks goes into the conversation |
| `usagedrift versions` | Saves new numbers, then prints averages per version |

| Option | Applies to | Default |
|---|---|---|
| `--since <YYYY-MM-DD>` | report, `versions` | 89 days before `--until` |
| `--until <YYYY-MM-DD>` | report, `versions` | today |
| `--json` | report, `versions` | off |
| `--logs <DIR>` | all, can be repeated | `$CLAUDE_CONFIG_DIR/projects`, otherwise `~/.claude/projects` |
| `--store <FILE>` | all | `usage.db` in the data folder of the system, see "Store" |
| `--version` | without a command | prints the name and version, such as `usagedrift 0.1.0` |

Options of a command come after it. `--since` and `--until` include the given day. Days are calendar days in the time zone of the system.

Exit codes: 0 when the command worked, whatever the report says; 1 when it failed; 2 for wrong options. Reports go to standard output, warnings and errors to standard error.

### Report

A confirmed jump:

```text
usagedrift: 29 September to 27 December 2026
64 active days, 212 sessions, 9,412 calls

CONFIRMED  Cache writes per call, main session: 1.8 times higher
  since about 13 December (11 to 15 December)
  7,400 before, 13,300 after, over all projects
  With the same model and effort: 1.7 times

  Changed around that day:
    version   2.1.337 to 2.1.346
  Did not change: model, effort, plugins, entry point, projects

  This shows what changed at the same time, not what caused it.

NO RISE OF 2 TIMES OR MORE in any project with at least 15 active days, from
  20 October to 2 December
  Main session: output per call

NO RISE OF 2 TIMES OR MORE over all projects together, from 8 October to
  17 December
  Main session: cache reads per call, calls per prompt
  Subagents: cache writes per call, cache reads per call, output per call
  One project alone can still have risen.

NO CHANGE OF 25 POINTS OR MORE in any project with at least 15 active days, from
  8 October to 17 December
  Main session, subagents: share of cache writes that last 1 hour

NOT ENOUGH DATA
  Subagents: calls per prompt
```

A jump that is not confirmed keeps its figures and the list of what else changed:

```text
NOT CONFIRMED  Cache writes per call, main session: 1.8 times higher
  since about 13 December (6 to 13 December)
  7,400 before, 13,700 after, over all projects
  With the same model and effort: 1.7 times
  Why not confirmed: 14 active days, 60 needed. Fewer than two projects show
  it.

  Changed around that day:
    version   2.1.337 to 2.1.346
  Did not change: model, effort, plugins, entry point, projects

  This shows what changed at the same time, not what caused it.
```

With several jumps, the last line appears once, after the last jump with figures.

Each number is ruled out between its own days. If the numbers under one heading do not share the same days, the days stand below it:

```text
NO RISE OF 2 TIMES OR MORE in any project with at least 15 active days
  From 21 October to 27 November
    Main session: output per call
    Subagents: output per call
  From 21 October to 10 December
    Main session: cache writes per call, calls per prompt
```

A switch to a version that was used before is marked, and values that the logs do not contain get a line of their own:

```text
  With the same model and, where known, the same effort: 1.7 times

  Changed around that day:
    version   2.1.346 to 2.1.337 (used before)
  Did not change: model, plugins, projects
  Unknown: effort (no value for 40% of calls before, 100% after)
```

When nothing rose:

```text
NO RISE OF 2 TIMES OR MORE in any number over all projects together, from
  8 October to 17 December
  One project alone can still have risen.

  If your limit still runs out faster, there are three explanations left:
    more work      31 prompts per active day before 14 December, 58 since
    other projects work may have moved to projects that use more per call, or
                   only one project rose
    not in these logs, such as another device or how the server counts
```

The three explanations appear only if the report shows no rise, confirmed or not, and rules out a rise of 2 times, at least over all projects together, for every number that has data, apart from the share of 1-hour cache writes. Work in other projects is one of them because a jump is measured within each project. In all other reports without a confirmed rise, one line shows the amount of work without explaining it: `Prompts per active day, main session: 31 before 14 December, 58 since`.

For the 1-hour share, the line below the weaker statement is "One project alone can still have changed." If all calls of the period belong to one project, there is only one level, and the headings are shorter: `NO RISE OF 2 TIMES OR MORE from 8 October to 17 December`. There are then only two explanations, because work in other projects is none.

A text such as "your tokens did not change, so the cause is not on this machine" would be wrong when someone simply works more, so the report shows the amount of work next to it.

The size of a jump compares days within the same project, while the figures are plain averages over all projects, so that they can be checked with `usagedrift versions`. If the two differ by more than 1.1 times (5 points for the share), this line follows: "The averages differ from the 1.8 times because they are taken over all projects, while the jump is measured within each project."

Possible reasons for "not confirmed", each with its figures:

1. Fewer than 60 active days.
2. Chance could produce a jump this big.
3. Fewer than two projects show it.
4. The history moves in waves, so different phases of work cannot be told apart from a jump.
5. Too many responses could not be read.

Every number of both roles gets exactly one status. The first rule that fits decides:

| Status | Rule |
|---|---|
| Confirmed | Passes every condition in "Finding a jump" |
| Not confirmed | Stronger than chance (step 5), but fails another condition |
| No large change | A rise of 2 times is ruled out, at least over all projects together. For the 1-hour share: a change of 25 percentage points in either direction |
| Not confirmed | The best split shows a rise or drop of at least 1.25 times, or 10 percentage points for the share |
| Not enough data | Everything else |

The report shows the figures of at most three unconfirmed jumps, the clearest first, so that noise does not look like a list of findings. It names the other unconfirmed numbers in one line. The JSON contains the figures of all of them. Drops are reported in the same way as rises.

### Versions

```text
Main session, per call
version  sessions  calls  cache reads  cache writes  output  1 h writes
2.1.330         4    156         337k          8.3k    1.9k        100%
2.1.337         6    173         303k          7.4k    2.0k         85%
2.1.346         2    550         490k         13.7k    2.1k         69%
```

A second table with the heading `Subagents, per call` shows subagents. The averages are plain totals divided by calls, so they can be compared with figures people post in issues. Below the tables stands the line `These are plain averages, not a test.`

### JSON

`--json` prints one object with `schema: 1`, the period, the totals, one entry per number and role with its status (`confirmed`, `not_confirmed`, `no_large_change`, `not_enough_data`), the figures, the day and range, the reasons, the changes around the day, and the warnings. Unknown values are `null`, never 0. The plan lists every field.

### Unreadable entries

```text
warning: 212 of 9,412 responses could not be read, all from version 2.1.350.
         The log format may have changed. Please open an issue so that it can be
         updated: https://github.com/mircea-ene/usagedrift/issues/new
         Include: version 2.1.350, field "usage.output_tokens" missing
```

With several versions, the first line ends with `from versions 2.1.349 and 2.1.350.`, and one `Include:` line follows per version, field and reason. A response whose version is unknown is listed as `unknown version`, and a line that is not valid JSON as `line is not valid JSON` instead of a field. After the field comes the reason: `missing` (not there or `null`), `too large` (a number above the limit for tokens) or `wrong type` (anything else that cannot be used).

The warning names versions and fields, never content. If more than 5% of the responses in the period could not be read, nothing is confirmed or ruled out.

## How it works

Data flows one way:

```text
log files -> logs -> store -> series -> detect -> context -> report
                          \-> versions
```

One package with a library and a small binary. Each part can be tested alone:

| Part | Responsibility |
|---|---|
| `logs` | Finds files, reads responses, prompts and plugins, removes duplicates, counts what it cannot read |
| `store` | Creates, updates and queries the SQLite file |
| `series` | Turns stored totals into one value per number, role, project and day |
| `detect` | Statistics only. Knows nothing about logs, versions or text |
| `context` | Finds what changed around a day, and the effect with the same model and effort |
| `versions` | Averages per version |
| `report` | Text and JSON |
| `cli` | Options, exit codes, order of the steps |

### Reading logs

- All `.jsonl` files below the log folder are read on every run, several at once. There is no record of files already read. That keeps the result correct when files are moved or copied. Links are not followed.
- A response is an entry of type `assistant`. It can appear on several lines and in several files, so it is counted once per message id.
- Entries with the model `<synthetic>` and API error messages are left out.
- From each response: message id, session id, agent id, time, version, model, effort, entry point, working folder, and the token counts with 5-minute and 1-hour cache writes separate.
- A response with an agent id belongs to a subagent, any other to the main session.
- A prompt in the main session is a user entry that is not a tool result, not marked as meta or as a summary, and either has no origin or comes from a human. Messages from other sessions also count, although they are marked as meta. Prompts are counted once per entry id. Each started subagent counts as one prompt. A prompt belongs to the first response that follows it in the same conversation, and takes its day, project, model and effort from there. A prompt without a response is left out.
- The project is the repository of the working folder: the nearest parent with a `.git`. A linked worktree counts as its main repository. If the folder no longer exists, its worktree part is left out (`.claude/worktrees/<name>`, `.superpowers/worktrees/<name>`, `.worktrees/<name>`), and the repository around the nearest parent that still exists counts. Without such a repository, the remaining path counts. The store keeps the last folder name, plus a hash of the full path to tell two folders with the same name apart.
- The first project found for a working folder is kept, so deleting or moving the folder later does not create a new project. Two separate clones of one repository count as two projects.
- Plugins are taken from the names in skill listings, such as `plugin:skill`. Plugins without skills are missing there. The list of installed plugins with their versions is saved on every run without `--logs`, so plugin updates are known only from the first such run on. With `--logs` the list is not read.
- If the lines of one response differ in their token counts, the line with the largest output counts.
- A missing session id, message id, time, working folder, version, model or token count makes a response unreadable. So does a token count above 4,294,967,295, which no response can have. A missing effort or entry point is stored as unknown. A cut-off last line is ignored without a warning, because the session may still be running.

### Store

Location: `~/Library/Application Support/usagedrift/usage.db` on macOS, `$XDG_DATA_HOME/usagedrift/usage.db` or `~/.local/share/usagedrift/usage.db` on Linux, `%LOCALAPPDATA%\usagedrift\usage.db` on Windows. On macOS and Linux only the user can read it.

- One row holds the totals for one conversation (main session or a single subagent), day, project, version, model, effort and entry point.
- For each conversation, the new totals replace the stored ones if they contain at least as many responses. Running twice changes nothing, and deleted logs do not remove history.
- Copied sessions: in the logs checked, a copied response always keeps the session id of the original, so it is never credited to the copy. If one message id does appear under two session ids, it counts for the session that is already stored, otherwise for the one with the earlier first response, and the report warns. If a future log format gives copies a new session id, a session whose original log was deleted before the copy was read could be counted twice. The local check looks for this case. The store does not keep message ids.
- Another table links hashed working folders to projects.
- Other tables hold plugins per session and day, installed plugin versions per day, and unreadable entries per conversation, day, version, field and reason.
- The store contains no prompts, answers, file contents or full paths.
- Each sync is one transaction. A second run at the same time waits up to 5 seconds, then reports an error.
- The file carries a format number. A newer format than the program knows is an error with the advice to update. The file is never deleted or recreated on its own.
- The store carries a fixed marker (SQLite's `application_id`). If `--store` points to any other file with content, the program stops with "This file is not a usagedrift store. Choose another one with --store.", exit code 1, and leaves the file unchanged.

### Numbers

One value per project and day, separately for the main session and subagents:

| Number | Value | Scale in the test |
|---|---|---|
| Cache writes, cache reads, output per call | tokens divided by calls | logarithm of value + 1 |
| Calls per prompt | calls divided by prompts | logarithm |
| Share of cache writes that last 1 hour | part of all cache writes | as it is |

A project's day needs at least 5 calls to count. Calls per prompt also needs a prompt, and the share needs cache writes. An active day of a number is a day with at least one value.

### Finding a jump

1. For every possible split between two active days, fit one average per project and one common jump together. The size of the jump therefore comes only from changes within projects, also when projects are unevenly spread over time.
2. The strength of a split is the size divided by its standard error.
3. A split needs enough data: the sum over all projects of `before × after / (before + after)`, counted in days, must be at least 2.5. That equals 5 days before and 5 after in one project. The strongest valid split is the candidate.
4. Shuffle the order of whole days 1,999 times. All numbers, both roles and all projects of a day stay together. Each time, fit all splits again and note the strongest one over all numbers with at least 60 active days. Numbers with fewer days form a group of their own, because a few days can produce extreme values and would hide real jumps in the others.
5. The jump must be stronger than 95% of these. This keeps the limit of 1 in 20 for the whole report.
6. The number must have at least 60 active days.
7. At least two projects with 3 or more days before and after must show the jump in the same direction and with at least half its size.
8. Wave check: from every number, remove its own strongest split, average the rest over the projects of a day, and measure how much each active day resembles the previous one (lag-1 autocorrelation). For the tested number, this value must be below 0.8 divided by the square root of the number of active days. The average over all numbers of both roles with a valid split must be below 0. If removing the split leaves nothing, as with a share that is always 100% and then always 0%, there are no waves: the tested number passes, and it does not count in the average. If no number has a value left to average, that condition passes too.
9. The range contains all days whose split fits almost as well as the best one: `n × ln(rest of this split / rest of the best split)` is at most 6, where `n` is the number of values and "rest" is the sum of squared deviations.

With fewer than 60 active days, nothing can be confirmed. The search then also accepts splits with a sum of 1, which equals 2 days before and 2 after in one project, so that short histories such as the one in [issue 117010 of Claude Code](https://github.com/anthropics/claude-code/issues/117010) still get figures.

The random numbers start from a fixed value, so the same data always gives the same report.

### Ruling out a rise

This needs at least 30 active days, but neither two projects nor the wave check.

1. Use only splits whose sum from step 3 is at least one ninth of the number of values. This leaves out the first and last days of the period.
2. Take the cutoff that 95% of the shuffles of this number stay below, over these splits.
3. For each split, add the cutoff times the standard error to the size of the jump. The largest result is the largest rise that still fits the data.
4. If it is below 2 times, a rise of 2 times or more is ruled out between the first and the last day of these splits, but only if every active day of the number between the two has such a split. A day can lack one when the work moves from one project to another, because no project then has enough days on both sides, and a rise on that day would not be seen. The number then counts as "not enough data". The report names both days, because a rise before the first one cannot be ruled out. With many projects, that can be weeks after the start.
5. A number with the same value on every day has a size and an error of 0, so any change is ruled out. If fewer than 19 shuffles have a split from step 1, nothing is ruled out.

These steps look at one common jump for all projects, which hides a rise in only one of them. If a rise is ruled out, every project with at least 15 active days of this number is therefore tested on its own, with only its own values and the same shuffles:

6. Use the splits whose weight in this project is at least one ninth of its days, and take the cutoff that 95% of the shuffles stay below, over these splits. The largest rise that fits a split is its size plus the cutoff times its standard error.
7. The middle of the project is made of the splits with a weight of at least one fifth of its days. Every one of them must rule out a rise of 2 times or more.
8. From the middle, the period of the project grows day by day in both directions, over the splits of step 6, and stops before the first one that does not rule it out.
9. If every tested project passes, the strong statement applies: "in any project with at least 15 active days". The report names the days that lie in the period of step 4 and in the periods of all tested projects. If a project fails, if no project has 15 active days, if no day is left, or if a project with fewer than 15 active days has at least 20% of the values, the weaker statement stays: "over all projects together".

A rise in only one project that has fewer than 15 active days and less than 20% of the values can be missed, also with the strong statement, which therefore names the 15 days. For the 1-hour share, the same steps apply to a change of 25 points in both directions.

The period may grow because a false statement needs the test on the true day to fail, and with a cutoff over all splits this happens in at most 5% of the histories, however the period was chosen. No correction for the number of projects is needed, because every one of them must pass.

The limit of 5% holds for each number, not for the whole report.

### What changed around the day

- **Window:** for versions and plugins, it starts on the day after the number's last active day before the range, and ends with the range. A change on a quiet day just before the jump is therefore seen.
- **Version:** used for the first time within the window. The shares of calls per version in the same role (main session or subagents) are also compared: those on the last active day before the range with those from the day of the jump to the end of the range. A version that rises by at least 25 percentage points and is not new in the window is a switch to a version used before, such as a downgrade. If there are both, for example because someone tried a release and went back to an older one, the report lists both. The version "did not change" only if none is new and no share differs by 25 points; otherwise the report names it neither as changed nor as unchanged. The whole time before and after is not compared, because it would always differ with regular updates. Versions from the first day of the history never count as a change, because they may be older than the history.
- **Plugins:** added, removed or updated within the window. A change counts on the first day a session shows it (for updates: the first run that records it), like the first use of a version. Lists are compared within the same project only. If the logs cannot show whether plugins changed, the report names them neither as changed nor as unchanged.
- **Model, effort, entry point, project:** the share of calls differs by at least 25 percentage points before and after.
- **Unknown effort or entry point:** if at least 25% of the calls before or after the jump have no value, the report says so and names the aspect neither as changed nor as unchanged. Otherwise, a change could be reported when only the logging began.
- **Same model and effort:** the size of the jump is computed again, comparing only days with the same project, model and effort. If model or effort changed completely with the jump, the report says that the two cannot be separated. Calls without an effort level form a group of their own. If the effort is unknown as above, the text says "where known", or that its effect cannot be separated.

If every aspect was checked and none changed, the report says so. It does not guess.

## Quality

### Tests

- Every part has unit tests with made-up entries. The command line is tested through the binary on all three systems.
- Reading: duplicates across files, copied sessions, missing fields, cut-off lines, unknown entry types, worktrees, time zones.
- Store: two runs in a row, deleted logs, two runs at once, a newer format.
- Report: fixed expected text and JSON for every status.

### Proof of the statistics

A generator makes histories with known properties. CI checks these limits with 60 active days, two and six projects. The histories use the settings from "What a simulation showed". The limits leave room for the limited number of repetitions in CI:

| Check | Limit |
|---|---|
| False alarms without long phases | at most 6% |
| False alarms with long phases | at most 15% |
| 1.8 and 3 times jumps after 30 or 50% of the days confirmed, no long phases | at least 75% |
| 1.8 and 3 times jumps after 80% of the days confirmed, no long phases | at least 60% |
| True day inside the range, no long phases | at least 88% |
| "No rise of 2 times" said over all projects together, although all of them rose 2 times | at most 8% |
| "No rise of 2 times" said for every project on a named day, although one tested project rose 2 times on that day | at most 8% |

If a limit cannot be met, the method goes back to the user. The limits are not loosened quietly.

**[Issue 117010 of Claude Code](https://github.com/anthropics/claude-code/issues/117010):** a made-up history has the public averages of that issue. `versions` must show the 1.8 times, and the report must show it as "not confirmed", because it has too few days.

**Local check:** a developer tool reads the real logs of the person who runs it, draws days from them at random to build longer histories, and adds known jumps. It prints only how many were found and how many false alarms there were. Nothing from it goes into the repository.

### Speed

A full run over 1 GB of logs should take less than 3 seconds on a current laptop.

## Technology

Versions were checked on crates.io and in the documentation on 2026-12-27.

| Purpose | Choice |
|---|---|
| Command line | `clap` 4.6 |
| JSON | `serde` and `serde_json` 1.0 |
| Store | `rusqlite` 0.44 with SQLite built in. This needs a C compiler when building from source, and Rust 1.89 |
| Dates and time zones | `jiff` 1.1, which brings its own time zone data on Windows |
| Reading files at the same time | `rayon` 1.12 |
| Hash of project paths | `sha2` 0.11 |
| Errors | `thiserror` 2.0 |
| Tests | `assert_cmd` 2.2, `tempfile` 3.27 |
| Releases | `dist` 0.34 |

The statistics and the random number generator are written in the project, because they are small and have to give the same result on every system. No `unsafe` code. The tool never uses the network.

## Release

- CI runs tests, `clippy` and the format check on macOS, Linux and Windows.
- `dist` builds binaries for macOS (Apple and Intel), Linux (x86-64 and ARM) and Windows (x86-64), with a shell and a PowerShell install script, a Homebrew formula and an npm package. Separate jobs publish to crates.io and npm. The npm job uses npm's trusted publishing instead of a stored token, because npm removes direct publishing with tokens in January 2027. The owner publishes the first npm version by hand.
- Only the user can set this up: accounts on crates.io and npm, a public `homebrew-tap` repository, the access tokens for Homebrew and crates.io as secrets in the repository, and the trusted publisher on npm. Until then everything except publishing can be built and tested.
- Nothing is published without the user's approval.

## Assumptions

These are smaller choices made while writing. Each one can be changed.

1. All files are read on every run instead of remembering what was read.
2. `sync` prints nothing on success.
3. A project's day needs at least 5 calls.
4. The limits for the wave check, the range and the 25 percentage points come from the simulation or from judgement. The tests above decide whether they stay.
5. Messages from other sessions count as prompts, automatic notifications do not.
6. More than 5% unreadable responses block every verdict.
7. At most three unconfirmed jumps are shown with figures, and only if they reach 1.25 times or 10 points, or are stronger than chance.
8. The report is in English and has no colours.
9. For the 1-hour share, "no change" means that a change of 25 points is ruled out.
10. "No rise" needs 30 active days, and 15 in a project that is tested on its own.
11. Users whose 90 days contain fewer than 60 active days can go further back with `--since`.

## Risks

- **Few confirmed answers.** Most people need about three months of history, and people whose work comes in phases may never get one. The figures and the list of changes remain useful without it.
- **The log format is internal** and can change with any version. Unreadable entries are counted and reported.
- **Claude Code could add this** to `/usage`.

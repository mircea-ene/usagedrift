# usagedrift

A command-line tool that finds the day your Claude Code usage changed, and what else changed with it.

> In development. There is no release yet, so you install it from source, and it can still change.

## What it does

Sometimes usage jumps and you cannot tell why: a new version, a plugin, the model, the effort level or simply different work. usagedrift reads the session logs on your machine and looks at five numbers, separately for your main sessions and for subagents:

- cache writes, cache reads and output tokens per call (a call is one response from the model)
- calls per prompt
- the share of cache writes that last 1 hour

A cache write is the tokens that a call saves in the prompt cache, so that later calls can read them back at a lower price.

For each number it finds the day of the clearest jump and lists what else changed around that day. It also says when there is not enough data for an answer, or when a large rise can be ruled out.

It shows what changed at the same time, not what caused it.

## Example

This report comes from made-up logs:

```text
usagedrift: 29 September to 27 December 2026
68 active days, 229 sessions, 8,660 calls

CONFIRMED  Cache writes per call, main session: 1.8 times higher
  since about 25 November
  7,690 before, 13,800 after, over all projects
  With the same model and effort: 1.8 times

  Changed around that day:
    version   2.1.337 to 2.1.346
  Did not change: model, effort, entry point, projects

  This shows what changed at the same time, not what caused it.

NO RISE OF 2 TIMES OR MORE from 15 October to 16 December
  Main session: cache reads per call, output per call, calls per prompt
  Subagents: cache writes per call, cache reads per call, output per call,
    calls per prompt

NO CHANGE OF 25 POINTS OR MORE from 15 October to 16 December
  Main session, subagents: share of cache writes that last 1 hour
```

A change is "confirmed" when there are at least 60 active days (days with usage), chance is unlikely to explain the jump, at least two projects show it, and the rest of the history does not move up and down in waves of different work.

A jump that is not confirmed is shown as `NOT CONFIRMED`, with its figures and the reason.

## Install

You need [Rust](https://rustup.rs) 1.89 or newer and a C compiler.

```sh
cargo install --git https://github.com/mircea-ene/usagedrift
```

To remove it, run `cargo uninstall usagedrift`.

## Use

| Command | What it does |
|---|---|
| `usagedrift` | Saves new numbers, then prints the report |
| `usagedrift sync` | Only saves. Prints nothing when it works |
| `usagedrift versions` | Saves new numbers, then prints plain averages per Claude Code version |

| Option | For | Default |
|---|---|---|
| `--since <YYYY-MM-DD>` | report, `versions` | 89 days before `--until` |
| `--until <YYYY-MM-DD>` | report, `versions` | today |
| `--json` | report, `versions` | off |
| `--logs <DIR>` | all, can be repeated | `$CLAUDE_CONFIG_DIR/projects`, otherwise `~/.claude/projects` |
| `--store <FILE>` | all | `usage.db`, see [What is stored](#what-is-stored) |
| `--version` | without a command | |

Options of a command come after it: `usagedrift versions --json`. Both days of `--since` and `--until` are included. With `--logs`, the list of installed plugins is not read.

The exit code is 0 when the command worked, whatever the report says, 1 when it failed, and 2 for wrong options. Warnings and errors go to standard error.

## What it cannot tell you

- **The cause.** It only shows what changed at the same time.
- **Anything without history.** A jump can be confirmed only with 60 active days, and at least two projects must show it. See [Build up history](#build-up-history).
- **A recent jump, reliably.** In a simulation with 60 active days and a jump of 1.8 or 3 times, 65 to 78% of the jumps with 12 active days after them were confirmed, and 77 to 91% of earlier ones. Run it again some days later.
- **A jump hidden by long phases of work.** If you spend weeks on one kind of work and then weeks on another, a real jump is rarely confirmed. The same happens when one number jumps twice in the period. Use `--since` and `--until` to look at the two jumps separately.
- **That nothing rose at all.** "No rise of 2 times or more" holds only between the two days it names. A rise before the first day or after the second is not ruled out.
- **Whether plugins changed, in every case.** If plugins are in neither the changed list nor the "Did not change" list, as in the example above, the logs do not prove either.

It can also be wrong. In the simulation, at most 1 in 20 reports confirmed a jump that did not happen when the work had no long phases, and up to 11% when it had. The [design](docs/superpowers/specs/2026-12-27-usagedrift-design.md) describes the method.

## Build up history

Claude Code deletes old session logs, by [default after 30 days](https://code.claude.com/docs/en/settings-reference#cleanupperioddays) (it keeps sessions from the desktop app and Cowork longer). usagedrift keeps the numbers it has already saved, so run it regularly. Your first report may not have enough days to confirm anything.

A [Claude Code hook](https://code.claude.com/docs/en/hooks) can save the numbers for you each time you start a session. Add this to `~/.claude/settings.json`. If the file already has settings or hooks, merge it into them:

```json
{
  "hooks": {
    "SessionStart": [
      {
        "matcher": "startup",
        "hooks": [
          {
            "type": "command",
            "command": "usagedrift sync",
            "async": true
          }
        ]
      }
    ]
  }
}
```

With `async`, the hook runs in the background and your session does not wait for it. You do not see its errors, so run `usagedrift sync` yourself once to check that it works. If Claude Code cannot find the command, use the full path to the program. In `claude -p` runs, Claude Code can stop the hook before it finishes; the next run saves what is missing.

## What is stored

usagedrift never uses the network. It keeps one file:

| System | File |
|---|---|
| macOS | `~/Library/Application Support/usagedrift/usage.db` |
| Linux | `$XDG_DATA_HOME/usagedrift/usage.db`, otherwise `~/.local/share/usagedrift/usage.db` |
| Windows | `%LOCALAPPDATA%\usagedrift\usage.db` |

The file holds totals of calls, prompts and tokens with their day, session and subagent ids, version, model, effort level, entry point and project. A project is stored as its folder name and a hash of its path. The file also holds plugin names and versions, and counts of unreadable entries. It holds no prompts, answers, file contents or full paths.

To delete it, remove the `usagedrift` folder that contains it. History from logs that Claude Code has already deleted is then gone.

## Unreadable entries

The log format of Claude Code is not public and can change with any version. usagedrift skips what it cannot read and the next report warns you:

```text
warning: 212 of 9,412 responses could not be read, all from version 2.1.350.
```

The warning goes on with a link and `Include:` lines. Please [open an issue](https://github.com/mircea-ene/usagedrift/issues/new) and paste it. It holds only versions, field names and counts. If more than 5% of the responses in the period are unreadable, nothing is confirmed or ruled out.

## Build and test

```sh
git clone https://github.com/mircea-ene/usagedrift
cd usagedrift
cargo build
cargo test
cargo test --example local_check
```

`cargo run --release --example local_check` checks the method on your own logs. It prints only counts.

## License

[MIT](LICENSE)

# <img src="docs/images/logo.svg" width="44" align="absmiddle" alt=""> usagedrift

A command-line tool that finds the day your Claude Code usage changed, and what else changed with it.

![Example report: cache writes per call are 1.8 times higher since about 25 November, and the Claude Code version changed around that day](docs/images/report.png)

> In development. There is no release yet, so you install it from source, and it can still change.

## What it does

When usage jumps, the cause could be a new version, a plugin, the model, the effort level or different work. usagedrift reads the session logs on your machine and looks at five numbers, separately for your main sessions and for subagents (helper agents that Claude Code starts for side tasks):

- cache writes, cache reads and output tokens per call (a call is one response from the model)
- calls per prompt
- the share of cache writes that last 1 hour, not 5 minutes

A cache write is the tokens that a call saves in the prompt cache, so that later calls can read them back at a lower price.

For each number it finds the day of the clearest jump and lists what else changed around that day. It shows what changed at the same time, not what caused it.

## Example

An example report, based on sample data:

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

NO RISE OF 2 TIMES OR MORE in any project with at least 15 active days, from
  15 October to 15 December
  Main session: cache reads per call, output per call, calls per prompt
  Subagents: cache writes per call, cache reads per call, output per call,
    calls per prompt

NO CHANGE OF 25 POINTS OR MORE in any project with at least 15 active days, from
  15 October to 15 December
  Main session, subagents: share of cache writes that last 1 hour
```

Plugins are in neither list here because the example was made with `--logs`, which does not read the installed plugins. A normal run reads them, but can say that they did not change only for days after your first run. "Entry point" is how you used Claude Code, such as the terminal or an editor. "With the same model and effort" is the size of the jump when only days with the same model and effort level are compared. An `Unknown:` line names the effort level or entry point if at least 25% of the calls before or after the jump have none in the logs. For the effort level, the comparison then says "where known". "(used before)" marks a switch to a version used earlier, such as a downgrade.

A change is "confirmed" when the number has at least 60 active days, chance is unlikely to explain the jump, at least two projects (repositories or folders) show it, and the number does not otherwise swing up and down for days at a time, as it can when your kind of work changes. A day is active for a number only if one project has enough use that day, at least 5 calls, so a number can have fewer active days than the header shows.

"No rise in any project with at least 15 active days" means that each of these projects was checked on its own. "Over all projects together" is weaker, because the other projects can hide a rise in one of them. The more projects you have, the more often you get only the weaker one. With a single project, the report names neither.

Other jumps are marked `NOT CONFIRMED`. The three clearest come with figures and the reason, and the rest are named in one `Also not confirmed:` line. `NOT ENOUGH DATA` means there is no change worth showing and a large one cannot be ruled out either.

## Install

You need [Rust](https://rustup.rs) 1.89 or newer and a C compiler.

```sh
cargo install --locked --git https://github.com/mircea-ene/usagedrift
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
| `--json` | report, `versions` | off, see the [format](docs/superpowers/plans/2026-12-27-usagedrift.md#public-interface) |
| `--logs <DIR>` | all, can be repeated | `$CLAUDE_CONFIG_DIR/projects`, otherwise `~/.claude/projects` |
| `--store <FILE>` | all | `usage.db`, see [What is stored](#what-is-stored) |
| `--version` | without a command | |

Options of a command come after it: `usagedrift versions --json`. Both days of `--since` and `--until` are included. The exit code is 0 when the command worked, 1 when it failed, and 2 for wrong options.

A report can name your project folders and plugins. An error message can name a file or folder with its full path. Read both before you paste them into a public issue.

## What it cannot tell you

- **A recent jump, reliably.** We measured this in simulations with 60 active days, a jump of 1.8 or 3 times and no long phases (weeks of one kind of work, then weeks of another). With 12 active days after the jump, 65 to 78% were confirmed; with an earlier jump, 77 to 91%. Run it again some days later.
- **A jump hidden by long phases.** Then a real jump is rarely confirmed. The same happens when one number jumps twice in the period. `--since` and `--until` can separate the two, but each part needs its own 60 active days.
- **That nothing rose at all.** "No rise of 2 times or more" means no lasting change of level between the two days it names. A rise of a few days, one before or after those days, or one in a project with fewer than 15 active days is not ruled out. It can also be wrong, for each number: in the simulations, "in any project" was said in up to 6% of the histories where one of these projects really doubled between those days. "Over all projects together" was said in up to 5% where all projects doubled, but on average in 19 to 40% where only one did.

"Confirmed" can be wrong too. Without long phases, at most 1 in 20 simulated reports confirmed a jump that did not happen, and with them up to 11%. See the [design](docs/superpowers/specs/2026-12-27-usagedrift-design.md).

## Build up history

Claude Code deletes old session logs, by [default after 30 days](https://code.claude.com/docs/en/settings-reference#cleanupperioddays) (it keeps sessions from the desktop app and Cowork longer). usagedrift keeps what it has saved, so run it regularly. A first report from 30 days of logs cannot confirm anything. Later, if the last 90 days hold fewer than 60 active days, start earlier with `--since`.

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
            "command": "/full/path/to/usagedrift sync",
            "async": true
          }
        ]
      }
    ]
  }
}
```

Replace `/full/path/to/usagedrift` with what `command -v usagedrift` prints (in PowerShell, `(Get-Command usagedrift).Source`, written with `/`). The hook can have another `PATH` than your terminal and hides its errors. If the path has spaces, put `\"` before and after it. On Windows without Git Bash, Claude Code runs hooks in PowerShell, which also needs `& ` in front of the first `\"`.

Your session does not wait for the hook. In `claude -p` runs, Claude Code can stop it before it finishes; the next run saves what is missing.

## What is stored

usagedrift never uses the network. It keeps one file:

| System | File |
|---|---|
| macOS | `~/Library/Application Support/usagedrift/usage.db` |
| Linux | `$XDG_DATA_HOME/usagedrift/usage.db`, otherwise `~/.local/share/usagedrift/usage.db` |
| Windows | `%LOCALAPPDATA%\usagedrift\usage.db` |

The file holds totals of calls, prompts and tokens with their day, session and subagent ids, version, model, effort level, entry point and project. A project is stored as its folder name and a hash of its path. The file also holds plugin names and versions, and counts of unreadable entries by conversation, day, version, field and reason. It holds no prompts, answers, file contents or full paths.

To delete it, remove its `usagedrift` folder. History from deleted logs is then gone.

## Unreadable entries

Claude Code can change its log format with any version. usagedrift skips what it cannot read and warns you:

```text
warning: 212 of 9,412 responses could not be read, all from version 2.1.350.
```

The warning goes on with a link and `Include:` lines. Please [open an issue](https://github.com/mircea-ene/usagedrift/issues/new) and paste it. It holds only versions, field names, reasons and counts. If more than 5% of the responses in the period are unreadable, nothing is confirmed or ruled out.

## Build and test

```sh
git clone https://github.com/mircea-ene/usagedrift
cd usagedrift
cargo build
cargo test
```

`cargo run --release --example local_check` checks the method on your own logs. It prints only counts.

## License

[MIT](LICENSE)

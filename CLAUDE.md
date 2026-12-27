# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

usagedrift is a command-line tool, in development, for people who use Claude Code every day and see their usage jump without knowing why. It reads the local session logs, finds the day a usage metric changed, and lists what else changed then, such as the version, model, effort level or plugins. The design in `docs/superpowers/specs/2026-12-27-usagedrift-design.md` is the authority on behaviour.

## Commands

Building needs Rust 1.89 or newer and a C compiler.

| Task | Command |
|---|---|
| Build | `cargo build` |
| All tests | `cargo test` |
| One test | `cargo test --test statistics few_false_alarms_without_long_phases -- --nocapture` |
| Tests of the local check, which `cargo test` does not run | `cargo test --example local_check` |
| Lint | `cargo clippy --all-targets -- -D warnings` |
| Format, and check the format | `cargo fmt`, `cargo fmt --check` |
| Run | `cargo run -- --logs <temporary folder> --store <temporary file>` |
| Local check | `cargo run --release --example local_check` |

`cargo run` without `--logs` and `--store`, and the local check, read the real session logs. Only the person who owns the logs runs them that way.

## Architecture

One package with a library and a small binary. Data flows one way:

```text
log files -> logs -> store -> series -> detect -> context -> report
                          \-> versions
```

`cli` sets the order of the steps. `model.rs` holds the types that the parts share. `report/verdict.rs` turns a finding of `detect` into a status.

## Rules that are easy to break

- `detect` is statistics only. It knows nothing about logs, versions or text.
- An unknown value is `None`, or `null` in JSON, never 0 or a guess.
- The limits in `tests/statistics.rs` come from the design and are never loosened. A limit that cannot be met goes back to the user.
- The JSON output is a public interface, and so is the text of the report.
- The store has a format number in `store/mod.rs`. A store that exists is never deleted or recreated by the program.
- No network access and no `unsafe`. Never print or store prompts, answers, file contents or full paths.
- Tests use made-up data only. A run of the program in a test or by hand has both `--logs` and `--store` pointing to temporary folders: an empty or missing `HOME` falls back to the real home folder.

## How this project is built

The user set these rules. Where a skill named here says something different, these rules win.

### Questions first

Before the design, question the user about the architecture of the system and the code:

- Use `AskUserQuestion`, in rounds of up to four questions. Each is one short sentence with two to four concrete options, your recommendation first.
- Cover what applies: users and platforms, language and main libraries, components and their boundaries, data and storage, public interfaces, behaviour on bad input and failure, performance limits, how correctness is proven, distribution.
- Build each round on the last answers. If an answer conflicts with the brief, with another answer or with something you checked, say so and ask again.
- Look up what the code, the brief or the documentation can answer instead of asking.
- Finish when no open question would change a component, an interface, the data or the technology. Write the smaller choices you made into the design as assumptions.

Then write the design with `superpowers:brainstorming` and get it approved.

### Documentation

Look up every library, framework, command-line tool, API and service in context7 before choosing it, planning with it or writing code for it. If context7 does not have it, use its official documentation. Put this rule into the prompt of every subagent that plans, writes or reviews code.

### Plan

Use `superpowers:writing-plans`, with many small tasks. For the structure, compare proposals from `feature-dev:code-architect` agents, and use `feature-dev:code-explorer` agents when there is code to understand. Give every task a line `Parallel with:` that lists the tasks it can run beside, or "none". The plan states every public interface exactly, with its defaults, such as commands, options and output. Ask the user about each one that the design left open. The execution method is already chosen: subagent-driven. The user approves the plan before work starts.

### Building

Use `superpowers:subagent-driven-development`: a new agent and a review for every task.

Tasks run at the same time when all of these are true:

- They change none of the same files, including manifests and lock files.
- None uses something that another one produces.
- Everything they use is already merged into the feature branch.

This replaces that skill's rule against parallel implementers. Start such tasks together in one message, each in its own git worktree under `.claude/worktrees/`, on a branch made from the current feature branch. Review each branch on its own. Merge the approved ones one at a time and run all tests after each merge. All other tasks run one after another.

For the final review of the whole branch, use three `feature-dev:code-reviewer` agents at the same time: simplicity, bugs, and conventions of the project.

### When something comes up

This replaces the rule of `superpowers:subagent-driven-development` to decide everything alone. Stop and ask the user when a finding:

- contradicts the approved design or plan, or shows that one of its assumptions is wrong
- changes the scope, a dependency, the cost or the security
- changes something users see or a public interface, or needs a decision on one that the design left open
- leaves a task blocked, or still failing its review after the fix rounds

Then:

1. Put the affected task on hold and note it in the ledger. Tasks that do not depend on the answer continue.
2. Send one line with `PushNotification`, if it is available.
3. Write a summary in plain words: what happened, what it affects, what continues meanwhile. End with the question what to do next and two or three options, your recommendation first.
4. Change nothing in the design, the plan or the affected code until the user answers. If other tasks finish before that, repeat the open question.
5. After the answer, update the design and the plan first, then continue.

Decide everything else yourself, note it in the ledger, and list these decisions when the work is finished.

### After the first version

Use the full `feature-dev:feature-dev` workflow for each new feature. The rules for documentation, parallel tasks and things that come up still apply.

### Public repository

Everything here is public, including the design and the plan. Before each push, check that nothing names a client, a private project, a person's data, a secret or a path on the user's machine.

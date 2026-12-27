//! Options, paths, order of steps and exit codes.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{Args, CommandFactory, Parser, Subcommand};
use jiff::{ToSpan, ZonedDateTime};

use crate::Error;
use crate::detect::Settings;
use crate::logs::{self, Source};
use crate::model::{Day, Period};
use crate::report::{self, json, text};
use crate::store::Store;
use crate::versions;

/// Find the day your Claude Code usage changed, and what else changed with it
///
/// Without a command, it saves new numbers and prints the report.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    options: Shown,
}

#[derive(Subcommand)]
enum Command {
    /// Save new numbers and print nothing
    Sync(Files),
    /// Save new numbers and print averages per version
    Versions(Shown),
}

#[derive(Args)]
struct Shown {
    /// First day to include [default: 89 days before --until]
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = day)]
    since: Option<Day>,
    /// Last day to include [default: today]
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = day)]
    until: Option<Day>,
    /// Print JSON
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    files: Files,
}

#[derive(Args)]
struct Files {
    /// Folder with session logs, can be repeated [default: the logs of Claude Code]
    #[arg(long, value_name = "DIR")]
    logs: Vec<PathBuf>,
    /// File that keeps the numbers [default: usage.db in the data folder of the system]
    #[arg(long, value_name = "FILE")]
    store: Option<PathBuf>,
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();
    let now = ZonedDateTime::now();
    let result = match cli.command {
        Some(Command::Sync(files)) => save(files, &now).map(|_| ()),
        Some(Command::Versions(options)) => show(options, &now, true),
        None => show(cli.options, &now, false),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            print_error(&format!("error: {error}\n"));
            ExitCode::FAILURE
        }
    }
}

/// jiff also accepts a time after the day, which would be ignored.
fn day(text: &str) -> Result<Day, &'static str> {
    text.parse()
        .ok()
        .filter(|day: &Day| day.to_string() == text)
        .ok_or("expected a day such as 2026-12-27")
}

fn show(options: Shown, now: &ZonedDateTime, by_version: bool) -> Result<(), Error> {
    let period = period(&options, now.date(), by_version);
    let (store, shared_ids) = save(options.files, now)?;
    let data = store.load(period)?;
    let warnings = report::warnings(&data, shared_ids);
    let output = if by_version {
        let rows = versions::table(&data);
        match options.json {
            false => text::versions(period, &rows, &warnings),
            true => json::versions(period, &rows),
        }
    } else {
        let report = report::build(&data, period, shared_ids, &Settings::default());
        match options.json {
            false => text::report(&report),
            true => json::report(&report),
        }
    };
    print(&output)?;
    print_error(&text::warnings(&warnings));
    Ok(())
}

/// Ends the program if the first day is after the last one.
fn period(options: &Shown, today: Day, by_version: bool) -> Period {
    let until = options.until.unwrap_or(today);
    let since = options
        .since
        .unwrap_or_else(|| until.saturating_sub(89.days()));
    if since > until {
        let end = match options.until {
            Some(until) => format!("--until {until}"),
            None => format!("today, {until}"),
        };
        let message = format!("--since {since} is after {end}");
        let mut cli = Cli::command();
        // Gives the command its full name for the usage line.
        cli.build();
        let command = if by_version {
            cli.find_subcommand_mut("versions")
                .expect("versions is a command")
        } else {
            &mut cli
        };
        command.error(ErrorKind::ValueValidation, message).exit();
    }
    Period { since, until }
}

/// Reads the logs into the store. Also returns the number of responses that
/// appear under two sessions.
fn save(files: Files, now: &ZonedDateTime) -> Result<(Store, u64), Error> {
    let (dirs, installed_plugins) = if files.logs.is_empty() {
        let config = config_folder()?;
        let installed = config.join("plugins").join("installed_plugins.json");
        (vec![config.join("projects")], Some(installed))
    } else {
        (files.logs, None)
    };
    let file = match files.store {
        Some(file) => file,
        None => data_folder()?.join("usagedrift").join("usage.db"),
    };
    // Before the store is opened, because that creates it.
    for dir in &dirs {
        fs::read_dir(dir).map_err(|source| match source.kind() {
            io::ErrorKind::NotFound => Error::NoLogFolder(dir.clone()),
            _ => Error::Io {
                path: dir.clone(),
                source,
            },
        })?;
    }

    let mut store = Store::open(&file)?;
    let source = Source {
        dirs: &dirs,
        installed_plugins: installed_plugins.as_deref(),
        time_zone: now.time_zone(),
        today: now.date(),
    };
    let scan = logs::scan(&source, &store.sessions()?)?;
    store.sync(&scan, now.date())?;
    Ok((store, scan.shared_ids))
}

/// The folder of Claude Code.
fn config_folder() -> Result<PathBuf, Error> {
    match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(folder) if !folder.is_empty() => Ok(folder.into()),
        _ => Ok(home_folder()?.join(".claude")),
    }
}

/// Where programs of this system keep their data.
fn data_folder() -> Result<PathBuf, Error> {
    // The specification of these folders on Linux says to ignore relative paths.
    let folder = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
    };
    let (known, below_home) = if cfg!(windows) {
        (folder("LOCALAPPDATA"), ["AppData", "Local"])
    } else if cfg!(target_os = "macos") {
        (None, ["Library", "Application Support"])
    } else {
        (folder("XDG_DATA_HOME"), [".local", "share"])
    };
    match known {
        Some(folder) => Ok(folder),
        None => Ok(home_folder()?.join(PathBuf::from_iter(below_home))),
    }
}

fn home_folder() -> Result<PathBuf, Error> {
    env::home_dir().ok_or(Error::NoHome)
}

/// `println!` would panic if a program such as `head` closes the output early.
fn print(text: &str) -> Result<(), Error> {
    let mut output = io::stdout().lock();
    let written = output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush());
    match written {
        Err(source) if source.kind() != io::ErrorKind::BrokenPipe => Err(Error::Io {
            path: "standard output".into(),
            source,
        }),
        _ => Ok(()),
    }
}

/// If standard error is closed, there is nobody left to tell.
fn print_error(text: &str) {
    let _ = io::stderr().write_all(text.as_bytes());
}

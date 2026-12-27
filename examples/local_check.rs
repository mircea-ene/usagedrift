//! Checks the statistics on the logs of the person who runs it:
//!
//! ```text
//! cargo run --release --example local_check
//! ```
//!
//! `--logs <DIR>` reads other folders and can be repeated. It prints only
//! counts, nothing else from the logs.
//!
//! It draws whole days at random, with replacement, into histories of 60 days.
//! That keeps the spread of the days and how the numbers of a day go together,
//! but not their order. So the check shows how often jumps are found and
//! falsely confirmed in days like these, but not what trends and long phases do.

use std::collections::BTreeSet;
use std::env;
use std::panic;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use clap::error::ErrorKind;
use jiff::ZonedDateTime;
use jiff::civil::date;

use usagedrift::detect::{self, Cell, FULL_DAYS, Input, Settings};
use usagedrift::logs::{self, Source};
use usagedrift::model::{Metric, Number, Period, Role};
use usagedrift::report::verdict::{Status, verdict};
use usagedrift::series;
use usagedrift::store::Store;

const HISTORIES: u64 = 200;

/// With fewer days, the drawn histories repeat the same few days too often.
const MIN_DAYS: usize = 10;

/// The number that gets the made-up jumps. It is a factor, unlike the share.
const CHANGED: Number = Number {
    role: Role::Main,
    metric: Metric::CacheWrites,
};

#[derive(Parser)]
struct Options {
    /// Folder with session logs, can be repeated [default: the logs of Claude Code]
    #[arg(long, value_name = "DIR")]
    logs: Vec<PathBuf>,
}

/// What the logs hold.
struct History {
    /// Only the days on which the changed number has a value.
    input: Input,
    shared_ids: u64,
    unreadable: u64,
}

fn main() -> ExitCode {
    // Errors and panics can name files and figures of the logs.
    panic::set_hook(Box::new(|_| {
        eprintln!("error: the check stopped unexpectedly")
    }));
    let options = match Options::try_parse() {
        Ok(options) => options,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => error.exit(),
        Err(_) => {
            // clap would repeat the argument, which can be a path.
            eprintln!("usage: local_check [--logs <DIR>]...");
            return ExitCode::from(2);
        }
    };
    match check(options.logs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// The messages are fixed texts and counts, so that they cannot name anything.
fn check(logs: Vec<PathBuf>) -> Result<(), String> {
    let history = read(logs)?;
    let pool = history.input.days;
    if pool < MIN_DAYS {
        return Err(format!(
            "too few active days to draw from: {pool}, at least {MIN_DAYS} are needed"
        ));
    }

    let changed = changed_series();
    let (mut false_alarms, mut found_small, mut found_large) = (0, 0, 0);
    for history_number in 0..HISTORIES {
        let drawn = resample(&history.input, FULL_DAYS, history_number);
        let defaults = Settings::default();
        let settings = Settings {
            // Each shuffle adds its number to the seed, so the seeds are apart.
            seed: defaults.seed + history_number * defaults.shuffles as u64,
            ..defaults
        };
        let confirmed = |input: &Input| -> Vec<bool> {
            Number::ALL
                .iter()
                .zip(detect::analyze(input, &settings))
                .map(|(number, finding)| {
                    verdict(number.metric, &finding, false).0 == Status::Confirmed
                })
                .collect()
        };
        let found = |size: f64| {
            let mut input = drawn.clone();
            add_jump(&mut input, changed, FULL_DAYS / 2, size.ln());
            u32::from(confirmed(&input)[changed])
        };
        false_alarms += u32::from(confirmed(&drawn).contains(&true));
        found_small += found(1.8);
        found_large += found(3.0);
    }

    println!("active days available: {pool}");
    println!("histories: {HISTORIES}");
    println!("false alarms: {false_alarms}");
    println!("jumps of 1.8 times found: {found_small}");
    println!("jumps of 3 times found: {found_large}");
    println!("message ids under two sessions: {}", history.shared_ids);
    println!("unreadable responses: {}", history.unreadable);
    Ok(())
}

/// Reads all days of the logs through a store that is removed again.
fn read(mut dirs: Vec<PathBuf>) -> Result<History, String> {
    if dirs.is_empty() {
        dirs.push(default_logs()?);
    }
    // Declared before the store, so that it is removed after the store closes.
    let folder = tempfile::tempdir().map_err(|_| "cannot create a temporary folder")?;
    let mut store = Store::open(&folder.path().join("usage.db"))
        .map_err(|_| "cannot create the temporary store")?;
    let now = ZonedDateTime::now();
    let source = Source {
        dirs: &dirs,
        installed_plugins: None,
        time_zone: now.time_zone(),
        today: now.date(),
    };
    let scan = logs::scan(&source, &Default::default()).map_err(|_| "cannot read the logs")?;
    store
        .sync(&scan, now.date())
        .map_err(|_| "cannot fill the temporary store")?;
    let data = store
        .load(Period {
            since: date(1, 1, 1),
            until: date(9999, 12, 31),
        })
        .map_err(|_| "cannot read the temporary store")?;

    Ok(History {
        input: keep_days_of(&series::build(&data.rows).input, changed_series()),
        shared_ids: scan.shared_ids,
        unreadable: data.unreadable.iter().map(|entry| entry.count).sum(),
    })
}

/// Where the changed number is in an `Input`.
fn changed_series() -> usize {
    Number::ALL
        .iter()
        .position(|&number| number == CHANGED)
        .expect("every number is in the list")
}

/// The same folder as the program reads without `--logs`.
fn default_logs() -> Result<PathBuf, String> {
    let config = match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder),
        _ => env::home_dir()
            .ok_or("cannot find your home folder")?
            .join(".claude"),
    };
    Ok(config.join("projects"))
}

/// A history of this many days, each drawn from all days of the input.
fn resample(input: &Input, days: usize, seed: u64) -> Input {
    let mut state = seed;
    let drawn: Vec<usize> = (0..days)
        .map(|_| (random(&mut state) % input.days as u64) as usize)
        .collect();
    select(input, &drawn)
}

/// Public domain generator SplitMix64 by Sebastiano Vigna,
/// <https://prng.di.unimi.it/splitmix64.c>.
fn random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The days of the input in this order, with all their cells.
fn select(input: &Input, order: &[usize]) -> Input {
    let series = input.series.iter().map(|cells| {
        let days = order.iter().enumerate();
        days.flat_map(|(day, &from)| {
            let of_day = cells.iter().filter(move |cell| cell.day == from);
            of_day.map(move |&cell| Cell { day, ..cell })
        })
        .collect()
    });
    Input {
        days: order.len(),
        series: series.collect(),
    }
}

/// `size` is on the test scale of the series.
fn add_jump(input: &mut Input, series: usize, first_after: usize, size: f64) {
    for cell in &mut input.series[series] {
        if cell.day >= first_after {
            cell.y += size;
        }
    }
}

/// Without the days on which this series has no value. Otherwise most drawn
/// histories would hold fewer days of it than it takes to confirm a jump.
fn keep_days_of(input: &Input, series: usize) -> Input {
    let days: BTreeSet<usize> = input.series[series].iter().map(|cell| cell.day).collect();
    select(input, &Vec::from_iter(days))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(day: usize, group: usize, y: f64) -> Cell {
        Cell { day, group, y }
    }

    /// The day is visible in every value.
    fn input() -> Input {
        let of = |day: usize, offset: f64| day as f64 + offset;
        Input {
            days: 3,
            series: vec![
                (0..3)
                    .flat_map(|day| [cell(day, 0, of(day, 0.0)), cell(day, 1, of(day, 0.25))])
                    .collect(),
                vec![cell(2, 1, of(2, 0.5))],
            ],
        }
    }

    #[test]
    fn a_drawn_history_keeps_whole_days() {
        let drawn = resample(&input(), 20, 7);

        assert_eq!(drawn.days, 20);
        assert_eq!(drawn.series.len(), 2);
        let mut sources = [0; 3];
        for day in 0..20 {
            let of_day = |series: usize| -> Vec<Cell> {
                let cells = drawn.series[series].iter();
                cells.filter(|c| c.day == day).copied().collect()
            };
            let source = of_day(0)[0].y as usize;
            sources[source] += 1;
            let y = source as f64;
            assert_eq!(of_day(0), [cell(day, 0, y), cell(day, 1, y + 0.25)]);
            let other = (source == 2).then(|| cell(day, 1, 2.5));
            assert_eq!(of_day(1), Vec::from_iter(other));
        }
        // 20 draws from 3 days repeat days.
        assert!(sources.iter().all(|&count| count > 1), "{sources:?}");
    }

    #[test]
    fn the_seed_decides_the_drawn_days() {
        assert_eq!(resample(&input(), 20, 7), resample(&input(), 20, 7));
        assert_ne!(resample(&input(), 20, 7), resample(&input(), 20, 8));
    }

    #[test]
    fn a_jump_changes_only_one_series_from_its_first_day() {
        let mut changed = input();
        add_jump(&mut changed, 0, 1, 10.0);

        let mut expected = input();
        for cell in &mut expected.series[0][2..] {
            cell.y += 10.0;
        }
        assert_eq!(changed, expected);
    }

    #[test]
    fn only_the_days_of_one_series_stay() {
        let kept = keep_days_of(&input(), 1);

        assert_eq!(
            kept,
            Input {
                days: 1,
                series: vec![
                    vec![cell(0, 0, 2.0), cell(0, 1, 2.25)],
                    vec![cell(0, 1, 2.5)],
                ],
            }
        );
    }
}

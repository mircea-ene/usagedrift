//! Error rates of the whole method on made-up histories.

mod support;

use std::f64::consts::LN_2;

use rayon::prelude::*;
use usagedrift::detect::{Cell, Finding, GROUP_DAYS, Input, Settings, analyze};
use usagedrift::model::Number;
use usagedrift::report::verdict::{Reason, Status, verdict};

use support::{DAYS, History, Jump, NUMBERS, Phases, history};

const HISTORIES: u64 = 300;
const SHUFFLES: usize = 200;

const LN_1_8: f64 = 0.587_786_664_902_119;
const LN_3: f64 = 1.098_612_288_668_109_8;

const PROJECTS: [usize; 2] = [2, 6];
/// After 30, 50 and 80% of the days.
const JUMP_DAYS: [usize; 3] = [DAYS * 3 / 10, DAYS / 2, DAYS * 8 / 10];

const STEADY: [History; 2] = [with(0.0, Phases::None), with(0.25, Phases::None)];
const LONG_PHASES: [History; 4] = [
    with(0.2, Phases::PerProject(0.25)),
    with(0.2, Phases::PerProject(0.4)),
    with(0.2, Phases::Shared(0.25)),
    with(0.2, Phases::Shared(0.4)),
];

const fn with(project_spread: f64, phases: Phases) -> History {
    History {
        projects: 2,
        project_spread,
        day_spread: 0.2,
        session_spread: 0.4,
        phases,
        jump: None,
        move_day: None,
    }
}

/// What the report says about each number of one history.
type Judged = Vec<(Status, Vec<Reason>, Finding)>;

fn seed(case: usize, number: u64) -> u64 {
    case as u64 * HISTORIES + number
}

/// Every case has its own histories, and every history its own shuffles.
fn judge(case: usize, settings: &History) -> Vec<Judged> {
    judge_changed(case, settings, |_| ())
}

/// Like `judge`, after changing each history.
fn judge_changed(
    case: usize,
    settings: &History,
    change: impl Fn(&mut Input) + Sync,
) -> Vec<Judged> {
    (0..HISTORIES)
        .into_par_iter()
        .map(|number| {
            let seed = seed(case, number);
            let shuffles = Settings {
                shuffles: SHUFFLES,
                seed: seed * SHUFFLES as u64,
            };
            let mut input = history(settings, seed);
            change(&mut input);
            let findings = analyze(&input, &shuffles);
            findings
                .into_iter()
                .zip(Number::ALL)
                .map(|(finding, number)| {
                    let (status, reasons) = verdict(number.metric, &finding, false);
                    (status, reasons, finding)
                })
                .collect()
        })
        .collect()
}

fn for_all_projects(settings: &[History]) -> Vec<History> {
    let all = |&projects| settings.iter().map(move |&s| History { projects, ..s });
    PROJECTS.iter().flat_map(all).collect()
}

fn with_jumps(settings: &[History], sizes: &[f64]) -> Vec<History> {
    let mut all = Vec::new();
    for settings in for_all_projects(settings) {
        for &size in sizes {
            for first_day in JUMP_DAYS {
                let jump = Some(Jump {
                    first_day,
                    size,
                    project: None,
                });
                all.push(History { jump, ..settings });
            }
        }
    }
    all
}

fn percent(part: usize, whole: usize) -> f64 {
    100.0 * part as f64 / whole as f64
}

fn describe(settings: &History) -> String {
    let jump = settings.jump.map_or(String::new(), |jump| {
        let project = jump.project.map_or("", |_| " in one project");
        format!(
            ", {:.1} times from day {}{project}",
            jump.size.exp(),
            jump.first_day
        )
    });
    let moved = settings.move_day.map_or(String::new(), |day| {
        format!(", all work moves on day {day}")
    });
    format!(
        "{} projects, spread {}, phases {:?}{jump}{moved}",
        settings.projects, settings.project_spread, settings.phases
    )
}

/// Counts the histories in which any number is confirmed, although none jumped.
fn check_false_alarms(first_case: usize, settings: &[History], limit: usize) {
    let mut missed = Vec::new();
    for (i, settings) in for_all_projects(settings).iter().enumerate() {
        let judged = judge(first_case + i, settings);
        let alarms = judged
            .iter()
            .filter(|numbers| numbers.iter().any(|n| n.0 == Status::Confirmed))
            .count();
        let line = format!(
            "false alarms {:5.1}% (at most {limit}%): {}",
            percent(alarms, judged.len()),
            describe(settings)
        );
        println!("{line}");
        if 100 * alarms > limit * judged.len() {
            missed.push(line);
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn few_false_alarms_without_long_phases() {
    check_false_alarms(0, &STEADY, 6);
}

#[test]
fn few_false_alarms_with_long_phases() {
    check_false_alarms(100, &LONG_PHASES, 15);
}

#[test]
fn jumps_are_confirmed_and_their_range_holds_the_day() {
    let mut missed = Vec::new();
    for (i, settings) in with_jumps(&STEADY, &[LN_1_8, LN_3]).iter().enumerate() {
        let day = settings.jump.unwrap().first_day;
        // The last 12 days often do not show the jump in two projects.
        let limit = if day == JUMP_DAYS[2] { 60 } else { 75 };
        let judged = judge(200 + i, settings);
        let holds_day = |finding: &Finding| {
            finding
                .candidate
                .is_some_and(|c| (c.range.0..=c.range.1).contains(&day))
        };
        let confirmed: Vec<&Finding> = judged
            .iter()
            .filter(|numbers| numbers[0].0 == Status::Confirmed)
            .map(|numbers| &numbers[0].2)
            .collect();
        let held = confirmed.iter().filter(|f| holds_day(f)).count();
        let held_in_all = judged.iter().filter(|n| holds_day(&n[0].2)).count();
        let line = format!(
            "confirmed {:5.1}% (at least {limit}%), range holds the day {:5.1}% (at least 88%), \
             in all histories {:5.1}%: {}",
            percent(confirmed.len(), judged.len()),
            percent(held, confirmed.len()),
            percent(held_in_all, judged.len()),
            describe(settings)
        );
        println!("{line}");
        if 100 * confirmed.len() < limit * judged.len() || 100 * held < 88 * confirmed.len() {
            missed.push(line);
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn a_jump_in_one_of_two_projects_is_never_confirmed() {
    let jump = Some(Jump {
        first_day: DAYS / 2,
        size: LN_3,
        project: None,
    });
    let one_project = History {
        // The second one is added below.
        projects: 1,
        jump,
        ..STEADY[0]
    };
    // The second project is used every day and always has the same value.
    let judged = judge_changed(400, &one_project, |input| {
        for cells in &mut input.series {
            cells.extend((0..DAYS).map(|day| Cell {
                day,
                group: 1,
                y: 0.0,
            }));
        }
    });
    assert!(
        judged
            .iter()
            .flatten()
            .all(|number| number.0 != Status::Confirmed)
    );
    let only_reason = judged
        .iter()
        .filter(|numbers| numbers[0].1 == [Reason::OneProject])
        .count();
    println!(
        "jump in one of two projects: one project is the only reason in {:.1}%",
        percent(only_reason, judged.len())
    );
    assert!(only_reason > 0, "another condition hides the rule");
}

#[test]
fn a_doubling_is_rarely_ruled_out() {
    let mut missed = Vec::new();
    let all = [&STEADY[..], &LONG_PHASES[..]].concat();
    let mut settings = with_jumps(&all, &[LN_2]);
    // All work moves to another project on the day of the doubling. This is halfway,
    // because after an earlier or later move only the days on one side of it are judged.
    // The report does not name the day of such a move, but this test would count it, and
    // the share would be above 8%.
    let first_day = DAYS / 2;
    settings.extend(all.iter().map(|&settings| History {
        jump: Some(Jump {
            first_day,
            size: LN_2,
            project: None,
        }),
        move_day: Some(first_day),
        ..settings
    }));
    for (i, settings) in settings.iter().enumerate() {
        let day = settings.jump.unwrap().first_day;
        let judged = judge(300 + i, settings);
        let ruled_out: Vec<&Finding> = judged
            .iter()
            .filter(|numbers| numbers[0].0 == Status::NoLargeChange)
            .map(|numbers| &numbers[0].2)
            .collect();
        // Only for information: the report names the judged days, so a rise outside
        // them does not contradict it.
        let between = ruled_out
            .iter()
            .filter_map(|f| f.bounds)
            .filter(|b| (b.first_day..=b.last_day).contains(&day))
            .count();
        let line = format!(
            "doubling ruled out {:5.1}% (at most 8%), on a judged day {:5.1}%: {}",
            percent(ruled_out.len(), judged.len()),
            percent(between, judged.len()),
            describe(settings)
        );
        println!("{line}");
        if 100 * ruled_out.len() > 8 * judged.len() {
            missed.push(line);
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn a_doubling_in_one_tested_project_is_rarely_ruled_out_for_every_project() {
    let mut missed = Vec::new();
    let mut cases = Vec::new();
    for projects in [2, 3, 6] {
        // The spread between projects does not matter here.
        for settings in [&STEADY[1..], &LONG_PHASES[..]].concat() {
            cases.extend(JUMP_DAYS.map(|first_day| History {
                projects,
                jump: Some(Jump {
                    first_day,
                    size: LN_2,
                    project: Some(0),
                }),
                ..settings
            }));
        }
    }
    for (i, settings) in cases.iter().enumerate() {
        let case = 500 + i;
        let day = settings.jump.unwrap().first_day;
        // The number that doubles and two that do not change. All ten would take
        // three times as long.
        let judged = judge_changed(case, settings, |input| {
            input.series.truncate(3);
            input.limits.truncate(3);
        });

        // The report claims something only about projects with enough days.
        let is_tested = |number| {
            let cells = &history(settings, seed(case, number)).series[0];
            cells.iter().filter(|c| c.group == 0).count() >= GROUP_DAYS
        };
        let tested: Vec<&Finding> = (0..)
            .zip(&judged)
            .filter(|&(number, _)| is_tested(number))
            .map(|(_, numbers)| &numbers[0].2)
            .collect();
        // Also counts histories in which the report shows a jump instead.
        let wrong = tested
            .iter()
            .filter_map(|finding| finding.every_group)
            .filter(|(first, last)| (first..=last).contains(&&day))
            .count();

        let steady = || judged.iter().flat_map(|numbers| &numbers[1..]);
        let given = |every_project: bool| {
            let at_level = steady().filter(|(status, _, finding)| {
                *status == Status::NoLargeChange && finding.every_group.is_some() == every_project
            });
            percent(at_level.count(), steady().count())
        };
        let line = format!(
            "doubling in one of the projects ruled out for every project {:5.1}% (at most 8%) of \
             {} histories, without a change for every project {:5.1}%, only for all together \
             {:5.1}%: {}",
            percent(wrong, tested.len()),
            tested.len(),
            given(true),
            given(false),
            describe(settings)
        );
        println!("{line}");
        // Without tested projects or statements, the limit would prove nothing.
        if 100 * wrong > 8 * tested.len() || tested.is_empty() || given(true) == 0.0 {
            missed.push(line);
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

fn cells(settings: &History) -> Vec<Vec<Vec<Cell>>> {
    let series = |seed| history(settings, seed).series;
    (0..HISTORIES).map(series).collect()
}

/// Two projects and nothing that moves.
const SILENT: History = History {
    day_spread: 0.0,
    session_spread: 0.0,
    ..with(0.0, Phases::None)
};

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0), |(sum, count), v| (sum + v, count + 1));
    sum / count as f64
}

fn part(of: bool) -> f64 {
    if of { 1.0 } else { 0.0 }
}

fn assert_near(what: &str, measured: f64, expected: f64) {
    println!("{what}: {measured:.3}, expected {expected:.3}");
    assert!((measured - expected).abs() <= 0.1 * expected, "{what}");
}

#[test]
fn the_parts_of_a_history_have_the_spread_of_the_settings() {
    // The value of a day is the average of one to five sessions.
    let sessions = ((1.0 + 1.0 / 2.0 + 1.0 / 3.0 + 1.0 / 4.0 + 1.0 / 5.0) / 5.0_f64).sqrt();
    let phases = |phases| History { phases, ..SILENT };
    let projects = History {
        project_spread: 0.25,
        ..SILENT
    };
    let days = History {
        day_spread: 0.2,
        ..SILENT
    };
    let one_session = History {
        session_spread: 0.4,
        ..SILENT
    };
    for (what, settings, expected) in [
        ("projects", projects, 0.25),
        ("days", days, 0.2),
        ("sessions", one_session, 0.4 * sessions),
        ("project phases", phases(Phases::PerProject(0.25)), 0.25),
        ("shared phases", phases(Phases::Shared(0.4)), 0.4),
    ] {
        for settings in for_all_projects(&[settings]) {
            let histories = cells(&settings);
            let squares = histories.iter().flatten().flatten().map(|c| c.y * c.y);
            let what = format!("spread of {what}, {} projects", settings.projects);
            assert_near(&what, mean(squares).sqrt(), expected);
        }
    }
}

#[test]
fn projects_take_turns_as_in_the_settings() {
    for settings in for_all_projects(&[SILENT]) {
        let projects = settings.projects;
        // The main project of a day comes first.
        let days: Vec<Vec<Vec<usize>>> = cells(&settings)
            .iter()
            .map(|series| {
                let groups = |day: &[Cell]| day.iter().map(|c| c.group).collect();
                series[0]
                    .chunk_by(|a, b| a.day == b.day)
                    .map(groups)
                    .collect()
            })
            .collect();
        assert!(days.iter().all(|days| days.len() == DAYS));
        let changes = days.iter().flat_map(|days| days.windows(2));
        assert_near(
            &format!("days with a new main project, {projects} projects"),
            mean(changes.map(|d| part(d[0][0] != d[1][0]))),
            0.2,
        );
        assert_near(
            &format!("days with a second project, {projects} projects"),
            mean(days.iter().flatten().map(|day| part(day.len() == 2))),
            0.5 * (1.0 - 1.0 / projects as f64),
        );
    }
}

#[test]
fn phases_last_and_belong_to_one_project_or_to_all() {
    for (phases, same_in_both_projects) in [
        (Phases::PerProject(0.4), false),
        (Phases::Shared(0.4), true),
    ] {
        let histories = cells(&History { phases, ..SILENT });
        let numbers = || histories.iter().flatten();
        let next_days = numbers()
            .flat_map(|cells| cells.windows(2))
            .filter(|c| c[0].group == c[1].group && c[0].day + 1 == c[1].day);
        assert_near(
            &format!("days with a new level, {phases:?}"),
            mean(next_days.map(|c| part(c[0].y != c[1].y))),
            0.2,
        );
        assert!(
            numbers()
                .flat_map(|cells| cells.windows(2))
                .filter(|c| c[0].day == c[1].day)
                .all(|c| (c[0].y == c[1].y) == same_in_both_projects)
        );
    }
}

#[test]
fn numbers_and_histories_are_independent() {
    let histories = cells(&LONG_PHASES[1]);
    let together = |a: &[Cell], b: &[Cell]| mean(a.iter().zip(b).map(|(a, b)| a.y * b.y));
    let alone = mean(
        histories
            .iter()
            .flatten()
            .map(|cells| together(cells, cells)),
    );
    let numbers = mean(
        histories
            .iter()
            .map(|series| together(&series[0], &series[1])),
    );
    let neighbours = mean(histories.windows(2).map(|h| together(&h[0][0], &h[1][0])));
    for (what, shared) in [("numbers", numbers), ("histories", neighbours)] {
        println!("shared by two {what}: {:.3}", shared / alone);
        assert!(shared.abs() < 0.1 * alone, "{what}");
    }
}

#[test]
fn only_the_first_number_jumps_and_keeps_its_new_level() {
    let settings = with(0.25, Phases::Shared(0.4));
    let jump = Some(Jump {
        first_day: 18,
        size: LN_2,
        project: None,
    });
    let before = history(&settings, 1);
    let after = history(&History { jump, ..settings }, 1);
    assert_eq!(after.days, DAYS);
    assert_eq!(after.series.len(), NUMBERS);
    assert_eq!(after.series[1..], before.series[1..]);
    for (before, after) in before.series[0].iter().zip(&after.series[0]) {
        let expected = if before.day >= 18 { LN_2 } else { 0.0 };
        assert!((after.y - before.y - expected).abs() < 1e-9);
    }
}

#[test]
fn a_jump_can_belong_to_one_project() {
    let settings = with(0.25, Phases::PerProject(0.4));
    let jump = Some(Jump {
        first_day: 18,
        size: LN_2,
        project: Some(1),
    });
    let before = history(&settings, 1);
    let after = history(&History { jump, ..settings }, 1);
    assert_eq!(after.series[1..], before.series[1..]);
    for (before, after) in before.series[0].iter().zip(&after.series[0]) {
        let jumped = before.day >= 18 && before.group == 1;
        let expected = if jumped { LN_2 } else { 0.0 };
        assert!((after.y - before.y - expected).abs() < 1e-9);
    }
}

#[test]
fn the_same_seed_gives_the_same_history() {
    let settings = LONG_PHASES[0];
    assert_eq!(history(&settings, 1), history(&settings, 1));
    assert_ne!(history(&settings, 1), history(&settings, 2));
}

//! Made-up histories with known properties.
//!
//! The settings are those of the design, under "What a simulation showed". Only
//! basic arithmetic and square roots are used, because functions such as `ln`
//! can differ in the last digit between systems.

use usagedrift::detect::{Cell, FULL_DAYS, Input, SplitMix64};
use usagedrift::model::Number;
use usagedrift::series::limits;

pub const DAYS: usize = FULL_DAYS;
pub const NUMBERS: usize = Number::ALL.len();

/// Spreads are standard deviations on a natural log scale.
#[derive(Debug, Clone, Copy)]
pub struct History {
    pub projects: usize,
    pub project_spread: f64,
    pub day_spread: f64,
    pub session_spread: f64,
    pub phases: Phases,
    pub jump: Option<Jump>,
    /// Instead of taking turns, project 0 has all work before this day and
    /// project 1 from this day on.
    pub move_day: Option<usize>,
}

/// Levels that last for several days, with their spread.
#[derive(Debug, Clone, Copy)]
pub enum Phases {
    None,
    /// Every project has its own.
    PerProject(f64),
    /// All projects have the same.
    Shared(f64),
}

/// A lasting change of the first number, from this day on.
#[derive(Debug, Clone, Copy)]
pub struct Jump {
    pub first_day: usize,
    pub size: f64,
    /// Only in this project, otherwise in all.
    pub project: Option<usize>,
}

/// Every day is active. The same settings and seed always give the same history.
pub fn history(settings: &History, seed: u64) -> Input {
    let mut random = Random::new(seed);
    let schedule = match settings.move_day {
        Some(move_day) => (0..DAYS)
            .map(|d| vec![usize::from(d >= move_day)])
            .collect(),
        None => schedule(settings.projects, &mut random),
    };
    let series = (0..NUMBERS)
        .map(|number| {
            let jump = settings.jump.filter(|_| number == 0);
            series(settings, jump, &schedule, &mut random)
        })
        .collect();
    Input {
        days: DAYS,
        series,
        limits: Number::ALL.map(|number| limits(number.metric)).to_vec(),
    }
}

/// The projects of each day, the main one first. The main project changes with
/// a chance of 20% per day, and up to half of the days have a second one.
fn schedule(projects: usize, random: &mut Random) -> Vec<Vec<usize>> {
    let mut main = random.below(projects);
    (0..DAYS)
        .map(|day| {
            if day > 0 && random.chance(0.2) {
                main = (main + 1 + random.below(projects - 1)) % projects;
            }
            let mut today = vec![main];
            if random.chance(0.5) {
                let second = random.below(projects);
                if second != main {
                    today.push(second);
                }
            }
            today
        })
        .collect()
}

/// The values of one number.
fn series(
    settings: &History,
    jump: Option<Jump>,
    schedule: &[Vec<usize>],
    random: &mut Random,
) -> Vec<Cell> {
    let (phase_spread, shared) = match settings.phases {
        Phases::None => (0.0, true),
        Phases::PerProject(spread) => (spread, false),
        Phases::Shared(spread) => (spread, true),
    };
    let levels = |spread: f64, count: usize, random: &mut Random| -> Vec<f64> {
        (0..count).map(|_| spread * random.normal()).collect()
    };
    let project_levels = levels(settings.project_spread, settings.projects, random);
    let mut phases = levels(
        phase_spread,
        if shared { 1 } else { settings.projects },
        random,
    );

    let mut cells = Vec::new();
    for (day, projects) in schedule.iter().enumerate() {
        for phase in &mut phases {
            if day > 0 && random.chance(0.2) {
                *phase = phase_spread * random.normal();
            }
        }
        let day_level = settings.day_spread * random.normal();
        let jumped = jump.filter(|jump| day >= jump.first_day);
        for &project in projects {
            let jumped = jumped.filter(|jump| jump.project.is_none_or(|p| p == project));
            let sessions = 1 + random.below(5);
            let noise = settings.session_spread * random.normal() / (sessions as f64).sqrt();
            cells.push(Cell {
                day,
                group: project,
                y: project_levels[project]
                    + phases[if shared { 0 } else { project }]
                    + day_level
                    + noise
                    + jumped.map_or(0.0, |jump| jump.size),
            });
        }
    }
    cells
}

struct Random(SplitMix64);

impl Random {
    fn new(seed: u64) -> Self {
        // `detect` shuffles with the same generator and small seeds. A start far
        // away from those keeps the data independent of the shuffles.
        Random(SplitMix64(SplitMix64(!seed).next_u64()))
    }

    fn chance(&mut self, chance: f64) -> bool {
        self.0.unit() < chance
    }

    fn below(&mut self, count: usize) -> usize {
        (self.0.unit() * count as f64) as usize
    }

    /// Close to a normal distribution with mean 0 and standard deviation 1: the
    /// sum of twelve even ones, each with a variance of 1/12.
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.0.unit()).sum::<f64>() - 6.0
    }
}

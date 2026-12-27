//! Statistics only. Knows nothing about logs, versions or text.

mod checks;
mod fit;

pub use fit::size_at;

/// The number of active days needed to confirm a jump.
pub const FULL_DAYS: usize = 60;

/// One value of one number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub day: usize,
    pub group: usize,
    /// Already on its test scale.
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub days: usize,
    pub series: Vec<Vec<Cell>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Settings {
    pub shuffles: usize,
    pub seed: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            shuffles: 1999,
            seed: 1,
        }
    }
}

/// The strongest split of one number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub first_after: usize,
    pub range: (usize, usize),
    pub size: f64,
    pub strength: f64,
    pub beats_chance: bool,
    pub two_groups: bool,
    pub steady: bool,
}

/// The largest fall and rise that still fit the data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub low: f64,
    pub high: f64,
    pub last_day: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finding {
    pub active_days: usize,
    pub candidate: Option<Candidate>,
    pub bounds: Option<Bounds>,
}

/// One finding per series, in the same order.
pub fn analyze(input: &Input, settings: &Settings) -> Vec<Finding> {
    todo!()
}

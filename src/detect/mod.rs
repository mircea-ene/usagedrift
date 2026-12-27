//! Statistics only. Knows nothing about logs, versions or text.

mod checks;
mod fit;
mod groups;

use rayon::prelude::*;

use fit::{Prepared, Split};

pub use fit::size_at;

/// The number of active days needed to confirm a jump.
pub const FULL_DAYS: usize = 60;

/// The number of active days needed to rule out a change.
const BOUNDS_DAYS: usize = 30;

/// The number of active days a group needs to be tested on its own.
pub const GROUP_DAYS: usize = 15;

/// One value of one number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub day: usize,
    pub group: usize,
    /// Already on its test scale.
    pub y: f64,
}

/// The changes on the test scale that must not fit the data any more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub low: f64,
    pub high: f64,
}

impl Limits {
    /// Whether all changes from `low` to `high` stay within the limits.
    pub fn contain(&self, low: f64, high: f64) -> bool {
        low > self.low && high < self.high
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub days: usize,
    pub series: Vec<Vec<Cell>>,
    /// In the order of `series`.
    pub limits: Vec<Limits>,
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
    pub first_day: usize,
    pub last_day: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finding {
    pub active_days: usize,
    pub candidate: Option<Candidate>,
    pub bounds: Option<Bounds>,
    /// The first and last day between which a change beyond the limits is ruled
    /// out in every group with at least `GROUP_DAYS` days.
    pub every_group: Option<(usize, usize)>,
}

/// The strongest splits of one series in one order of the days.
struct Maxima {
    /// Over all splits that can be a candidate.
    any: Option<f64>,
    /// Over the splits that are used for the bounds.
    central: Option<f64>,
}

/// One finding per series, in the same order.
pub fn analyze(input: &Input, settings: &Settings) -> Vec<Finding> {
    let all: Vec<Prepared> = input.series.iter().map(|s| fit::prepare(s)).collect();
    let orders: Vec<Vec<usize>> = (0..settings.shuffles as u64)
        .into_par_iter()
        .map(|number| shuffled_days(input.days, settings.seed.wrapping_add(number)))
        .collect();
    // By shuffle, then by series.
    let shuffles: Vec<Vec<Maxima>> = orders
        .par_iter()
        .map(|order| all.iter().map(|p| maxima(p, order)).collect())
        .collect();
    let chance_full = strongest_by_chance(&all, &shuffles, true);
    let chance_short = strongest_by_chance(&all, &shuffles, false);

    let order: Vec<usize> = (0..input.days).collect();
    let splits: Vec<Vec<Split>> = all
        .iter()
        .map(|p| fit::splits(p, &order, min_weight(p)))
        .collect();
    let best: Vec<Option<&Split>> = splits
        .iter()
        .map(|s| {
            s.iter()
                // A jump of 0 is none.
                .filter(|s| s.strength > 0.0)
                .max_by(|a, b| a.strength.total_cmp(&b.strength))
        })
        .collect();
    let waves: Vec<Option<f64>> = all
        .iter()
        .zip(&best)
        .map(|(p, best)| checks::wave(p, *best))
        .collect();
    let known_waves: Vec<f64> = waves.iter().flatten().copied().collect();

    all.iter()
        .enumerate()
        .map(|(i, p)| {
            let active_days = fit::active_days(p);
            let chance = if is_full(p) {
                &chance_full
            } else {
                &chance_short
            };
            let candidate = best[i].map(|best| Candidate {
                first_after: best.first_after,
                range: checks::range(&splits[i], best, p.cells.len()),
                size: best.size,
                strength: best.strength,
                beats_chance: beats_chance(best.strength, chance),
                two_groups: checks::two_groups(p, best),
                steady: checks::steady(waves[i], &known_waves, active_days),
            });
            let bounds = if active_days >= BOUNDS_DAYS {
                let central = shuffles.iter().filter_map(|s| s[i].central).collect();
                cutoff(central).and_then(|cutoff| bounds(p, &order, cutoff))
            } else {
                None
            };
            let limits = input.limits[i];
            let every_group = bounds
                .filter(|b| limits.contain(b.low, b.high))
                .and_then(|b| groups::period(p, &orders, limits, (b.first_day, b.last_day)));
            Finding {
                active_days,
                candidate,
                bounds,
                every_group,
            }
        })
        .collect()
}

fn is_full(p: &Prepared) -> bool {
    fit::active_days(p) >= FULL_DAYS
}

/// Equals 5 days before and 5 after in one group. A short history cannot be
/// confirmed, so there 2 and 2 are enough to show something.
fn min_weight(p: &Prepared) -> f64 {
    if is_full(p) { 2.5 } else { 1.0 }
}

/// All splits but those near the first and the last day.
fn central_splits(p: &Prepared, order: &[usize]) -> Vec<Split> {
    fit::splits(p, order, p.cells.len() as f64 / 9.0)
}

fn maxima(p: &Prepared, order: &[usize]) -> Maxima {
    Maxima {
        any: strongest(&fit::splits(p, order, min_weight(p))),
        central: strongest(&central_splits(p, order)),
    }
}

fn strongest(splits: &[Split]) -> Option<f64> {
    splits.iter().map(|s| s.strength).reduce(f64::max)
}

/// The strongest split of each shuffle, over the full or the short series.
/// They are kept apart, because a few days can produce extreme values.
fn strongest_by_chance(all: &[Prepared], shuffles: &[Vec<Maxima>], full: bool) -> Vec<f64> {
    shuffles
        .iter()
        .map(|by_series| {
            all.iter()
                .zip(by_series)
                .filter(|(p, _)| is_full(p) == full)
                .filter_map(|(_, maxima)| maxima.any)
                .fold(0.0, f64::max)
        })
        .collect()
}

/// At most 5% of all orders, with the real one, have a split this strong.
fn beats_chance(strength: f64, chance: &[f64]) -> bool {
    // The same division of the days in another order can differ in the last digits.
    let tie = strength * (1.0 - 1e-9);
    let as_strong = chance.iter().filter(|&&c| c >= tie).count();
    20 * (1 + as_strong) <= 1 + chance.len()
}

/// The smallest value that at least 95% of the values do not exceed. `None` if
/// there are too few values to leave 5% out.
fn cutoff(mut values: Vec<f64>) -> Option<f64> {
    if values.len() < 19 {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let count = (values.len() * 95).div_ceil(100);
    Some(values[count - 1])
}

/// `None` if nothing can be ruled out.
fn bounds(p: &Prepared, order: &[usize], cutoff: f64) -> Option<Bounds> {
    let splits = central_splits(p, order);
    let first_day = splits.first()?.first_after;
    let last_day = splits.last()?.first_after;
    // When the work moves to another group, there can be days in between on which
    // no group has enough days on both sides. A rise there would not be seen.
    let has_split = |day| splits.iter().any(|s| s.first_after == day);
    let mut between = p.cells.iter().map(|c| c.day);
    if between.any(|day| (first_day..=last_day).contains(&day) && !has_split(day)) {
        return None;
    }
    // Infinite if many orders fit without any rest. Times an error of 0, that
    // is not a number.
    if cutoff.is_infinite() {
        return None;
    }
    let high = splits.iter().map(|s| s.size + cutoff * s.error);
    let low = splits.iter().map(|s| s.size - cutoff * s.error);
    Some(Bounds {
        low: low.fold(f64::INFINITY, f64::min),
        high: high.fold(f64::NEG_INFINITY, f64::max),
        first_day,
        last_day,
    })
}

/// The new position of each day (Fisher-Yates).
fn shuffled_days(days: usize, seed: u64) -> Vec<usize> {
    let mut random = SplitMix64(seed);
    let mut order: Vec<usize> = (0..days).collect();
    for last in (1..days).rev() {
        order.swap(last, random.up_to(last));
    }
    order
}

/// Public domain generator by Sebastiano Vigna, <https://prng.di.unimi.it/splitmix.c>.
/// Public only for the made-up data of the tests and the local check.
#[doc(hidden)]
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 to `max`, all equally likely.
    pub fn up_to(&mut self, max: usize) -> usize {
        let count = max as u64 + 1;
        // The highest numbers would make some results more likely than others.
        let limit = u64::MAX - u64::MAX % count;
        loop {
            let number = self.next_u64();
            if number < limit {
                return (number % count) as usize;
            }
        }
    }

    /// At least 0 and below 1.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use super::*;

    const LN_1_8: f64 = 0.587_786_664_902_119;

    /// Small noise that switches its sign every day.
    fn alternating(day: usize) -> f64 {
        if day.is_multiple_of(2) { 0.05 } else { -0.05 }
    }

    /// Independent noise between 0 and 1 for each day.
    fn noise(day: usize) -> f64 {
        SplitMix64(1000 + day as u64).next_u64() as f64 / u64::MAX as f64
    }

    /// Two groups that share one value per day, apart from their level.
    fn two_groups(days: usize, y: impl Fn(usize) -> f64) -> Vec<Cell> {
        (0..days)
            .flat_map(|day| {
                [0, 1].map(|group| Cell {
                    day,
                    group,
                    y: 3.0 * group as f64 + y(day),
                })
            })
            .collect()
    }

    /// One group with these values on the first days.
    fn one_group(values: &[f64]) -> Vec<Cell> {
        let cell = |(day, &y)| Cell { day, group: 0, y };
        values.iter().enumerate().map(cell).collect()
    }

    /// A rise of 2 times matters in every series.
    fn input(days: usize, series: Vec<Vec<Cell>>) -> Input {
        let rise = Limits {
            low: f64::NEG_INFINITY,
            high: LN_2,
        };
        Input {
            days,
            limits: vec![rise; series.len()],
            series,
        }
    }

    fn jump_on_day_40(day: usize) -> f64 {
        alternating(day) + if day >= 40 { LN_1_8 } else { 0.0 }
    }

    /// Series on 64 days. Only the first one jumps.
    fn one_jump(series: usize) -> Input {
        let mut all = vec![two_groups(64, alternating); series];
        all[0] = two_groups(64, jump_on_day_40);
        input(64, all)
    }

    fn analyze_one(days: usize, cells: Vec<Cell>) -> Finding {
        analyze(&input(days, vec![cells]), &Settings::default())[0]
    }

    #[test]
    fn a_jump_in_one_of_ten_series_passes_every_check() {
        let findings = analyze(&one_jump(10), &Settings::default());
        assert_eq!(findings.len(), 10);
        assert_eq!(findings[0].active_days, 64);
        let jump = findings[0].candidate.unwrap();
        assert!(jump.beats_chance && jump.two_groups && jump.steady);
        assert!((jump.size - LN_1_8).abs() < 0.1, "{}", jump.size);
        assert!((jump.range.0..=jump.range.1).contains(&40));
        for other in &findings[1..] {
            assert!(!other.candidate.unwrap().beats_chance);
        }
    }

    #[test]
    fn a_jump_without_noise_passes_every_check() {
        let share = |day| if day < 32 { 1.0 } else { 0.0 };
        let cells = two_groups(64, share)
            .into_iter()
            .map(|c| Cell {
                y: share(c.day),
                ..c
            })
            .collect();
        let jump = analyze_one(64, cells).candidate.unwrap();
        assert!(jump.beats_chance && jump.two_groups && jump.steady);
        assert_eq!((jump.first_after, jump.range), (32, (32, 32)));
        assert_eq!(jump.size, -1.0);
        assert!(jump.strength.is_infinite());
    }

    #[test]
    fn the_same_input_gives_the_same_findings() {
        let input = one_jump(3);
        let on_threads = |count| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(count)
                .build()
                .unwrap()
                .install(|| analyze(&input, &Settings::default()))
        };
        let findings = on_threads(1);
        assert!(findings[1].every_group.is_some());
        assert_eq!(on_threads(1), findings);
        assert_eq!(on_threads(4), findings);
    }

    #[test]
    fn the_order_of_the_cells_does_not_matter() {
        let input = one_jump(3);
        let mut reversed = input.clone();
        reversed.series.iter_mut().for_each(|cells| cells.reverse());
        let settings = Settings::default();
        assert_eq!(analyze(&reversed, &settings), analyze(&input, &settings));
    }

    #[test]
    fn few_days_give_a_candidate_but_no_bounds() {
        // Two days before the jump weigh 1.8 in one group, less than the 2.5
        // that a longer history needs.
        let finding = analyze_one(
            20,
            one_group(&std::array::from_fn::<_, 20, _>(|day| {
                alternating(day) + if day >= 2 { 1.0 } else { 0.0 }
            })),
        );
        assert_eq!(finding.active_days, 20);
        assert_eq!(finding.candidate.unwrap().first_after, 2);
        assert_eq!(finding.bounds, None);

        assert_eq!(analyze_one(29, two_groups(29, alternating)).bounds, None);
        assert!(
            analyze_one(30, two_groups(30, alternating))
                .bounds
                .is_some()
        );
    }

    #[test]
    fn a_full_history_needs_more_days_on_both_sides() {
        let early_jump = |day| alternating(day) + if day >= 2 { 1.0 } else { 0.0 };
        let first_after = |days| {
            let values: Vec<f64> = (0..days).map(early_jump).collect();
            let candidate = analyze_one(days, one_group(&values)).candidate;
            candidate.unwrap().first_after
        };
        assert_eq!(first_after(59), 2);
        assert!(first_after(60) >= 3);
    }

    #[test]
    fn a_short_series_does_not_hide_jumps_in_the_others() {
        let mut input = one_jump(9);
        let flags = |input: &Input| -> Vec<bool> {
            analyze(input, &Settings::default())[..9]
                .iter()
                .map(|f| f.candidate.unwrap().beats_chance)
                .collect()
        };
        let alone = flags(&input);
        assert!(alone[0]);
        input
            .series
            .push(one_group(&[0.0, 0.0, 0.0, 900.0, 900.0, 900.0]));
        input.limits.push(input.limits[0]);
        assert_eq!(flags(&input), alone);
    }

    #[test]
    fn equal_divisions_of_the_days_count_as_ties() {
        // 2 of the 20 ways to divide six days are the one found, so chance
        // gives a jump as strong in 10% of the shuffles.
        for values in [
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            [0.1, 0.23, 0.37, 1.13, 1.29, 1.31],
        ] {
            let jump = analyze_one(6, one_group(&values)).candidate.unwrap();
            assert_eq!(jump.first_after, 3);
            assert!(!jump.beats_chance, "{values:?}");
        }
        // Here it is 2 of 70.
        let eight = one_group(&[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert!(analyze_one(8, eight).candidate.unwrap().beats_chance);
    }

    #[test]
    fn little_noise_rules_out_a_doubling() {
        let bounds = analyze_one(64, two_groups(64, alternating)).bounds.unwrap();
        assert!(bounds.high > 0.0 && bounds.high < LN_2, "{bounds:?}");
        assert!(bounds.low < 0.0 && bounds.low > -LN_2, "{bounds:?}");
        // 128 / 9 = 14.2, and 9 days at the end of both groups weigh 15.5.
        assert_eq!((bounds.first_day, bounds.last_day), (9, 55));
    }

    #[test]
    fn the_same_value_on_every_day_rules_out_any_change() {
        // 64 / 9 = 7.1, and 9 days on one side weigh 7.7.
        let steady = Finding {
            active_days: 64,
            candidate: None,
            bounds: Some(Bounds {
                low: 0.0,
                high: 0.0,
                first_day: 9,
                last_day: 55,
            }),
            every_group: Some((9, 55)),
        };
        for y in [0.0, 0.1, 1.0] {
            assert_eq!(analyze_one(64, one_group(&[y; 64])), steady, "{y}");
        }
        // 128 / 9 = 14.2 and 64 / 9 = 7.1 give the same days.
        assert_eq!(analyze_one(64, two_groups(64, |_| 1.0)), steady);
    }

    #[test]
    fn bounds_equal_a_calculation_by_hand() {
        // Only day 10 of 30 has a 1, the others have 0. Splits with 4 to 26 days
        // before them are central. A shuffle is strongest if it moves the 1 to
        // the first or last 4 days, which happens in 8 of 30 orders, so this
        // strength is the cutoff: the square root of 728 / 90. The bounds come
        // from the splits on days 4 and 26, with a size of 1/26 and -1/26 and a
        // squared error of 375 / 37856.
        let mut values = [0.0; 30];
        values[10] = 1.0;
        let expected = 1.0 / 26.0 + (25.0_f64 / 312.0).sqrt();

        let constant = one_group(&[1.0; 30]);
        let input = input(30, vec![constant.clone(), one_group(&values), constant]);
        let bounds = analyze(&input, &Settings::default())[1].bounds.unwrap();
        assert!((bounds.high - expected).abs() < 1e-9, "{bounds:?}");
        assert!((bounds.low + expected).abs() < 1e-9, "{bounds:?}");
        assert_eq!((bounds.first_day, bounds.last_day), (4, 26));
    }

    #[test]
    fn all_series_move_with_the_same_days() {
        let series = two_groups(64, noise);
        let alone = analyze_one(64, series.clone());
        let input = input(64, vec![series; 2]);
        assert_eq!(analyze(&input, &Settings::default()), [alone; 2]);
    }

    #[test]
    fn chance_counts_every_series() {
        let constant = one_group(&[1.0; 64]);
        let input = input(64, vec![constant.clone(), two_groups(64, noise), constant]);
        let findings = analyze(&input, &Settings::default());
        assert!(!findings[1].candidate.unwrap().beats_chance);
    }

    #[test]
    fn waves_in_the_other_series_count() {
        let waves = two_groups(64, |day| (day / 8 % 2) as f64 + alternating(day));
        let mut input = one_jump(1);
        let steady = |input: &Input| {
            let jump = analyze(input, &Settings::default())[0].candidate.unwrap();
            jump.steady
        };
        assert!(steady(&input));
        input.series.extend([waves.clone(), waves.clone(), waves]);
        input.limits.extend([input.limits[0]; 3]);
        assert!(!steady(&input));
    }

    #[test]
    fn a_doubling_is_not_ruled_out_if_there_is_one() {
        let doubled = |day| alternating(day) + if day >= 40 { LN_2 } else { 0.0 };
        let bounds = analyze_one(64, two_groups(64, doubled)).bounds.unwrap();
        assert!(bounds.high >= LN_2, "{bounds:?}");
    }

    #[test]
    fn a_doubling_in_one_group_is_ruled_out_only_for_all_groups_together() {
        // The other two thirds of the values hide it.
        let cells = |size: f64| -> Vec<Cell> {
            let days = 0..64;
            days.flat_map(|day| {
                [0, 1, 2].map(|group| {
                    let rise = if group == 0 && day >= 32 { size } else { 0.0 };
                    let y = alternating(day) + rise;
                    Cell { day, group, y }
                })
            })
            .collect()
        };
        let steady = analyze_one(64, cells(0.0));
        assert!(steady.bounds.unwrap().high < LN_2);
        assert_eq!(steady.every_group, Some((9, 55)));

        let doubled = analyze_one(64, cells(LN_2));
        assert!(doubled.bounds.unwrap().high < LN_2);
        assert_eq!(doubled.every_group, None);

        let all_doubled = analyze_one(64, two_groups(64, |day| if day < 32 { 0.0 } else { LN_2 }));
        assert_eq!(all_doubled.every_group, None);
    }

    /// One value per day. All work moves from group 0 to group 1 on this day, and
    /// the number triples.
    fn moved_on(move_day: usize, days: impl Iterator<Item = usize>) -> Vec<Cell> {
        days.map(|day| {
            let moved = day >= move_day;
            let rise = if moved { 3.0_f64.ln() } else { 0.0 };
            Cell {
                day,
                group: usize::from(moved),
                y: alternating(day) + rise,
            }
        })
        .collect()
    }

    #[test]
    fn nothing_is_ruled_out_if_a_day_between_cannot_be_tested() {
        // Each group has enough days on both sides only in its own middle.
        assert_eq!(analyze_one(60, moved_on(30, 0..60)).bounds, None);
    }

    #[test]
    fn days_without_a_value_need_no_test() {
        // Another number has values on every day.
        let bounds = |cells: Vec<Cell>| {
            let input = input(120, vec![cells, two_groups(120, alternating)]);
            analyze(&input, &Settings::default())[0].bounds
        };
        let every_second_day = || (0..120).step_by(2);
        let one_group = every_second_day().map(|day| Cell {
            day,
            group: 0,
            y: alternating(day / 2),
        });
        let found = bounds(one_group.collect()).unwrap();
        // 60 / 9 = 6.7, and 8 of 60 days on one side weigh 6.9.
        assert_eq!((found.first_day, found.last_day), (16, 104));
        // The days with a value still count.
        assert_eq!(bounds(moved_on(60, every_second_day())), None);
    }

    #[test]
    fn a_move_outside_the_tested_days_does_not_matter() {
        // 60 / 9 = 6.7. Group 0 weighs at most 2.5. Group 1 weighs 6.8 with 8 of
        // its 50 days on one side.
        let bounds = analyze_one(60, moved_on(10, 0..60)).bounds.unwrap();
        assert_eq!((bounds.first_day, bounds.last_day), (18, 52));
    }

    #[test]
    fn nothing_to_find_gives_no_candidate() {
        let settings = Settings::default();
        assert_eq!(analyze(&input(0, Vec::new()), &settings), []);

        let input = input(64, vec![Vec::new(), one_group(&[0.0; 64])]);
        let findings = analyze(&input, &settings);
        assert_eq!(findings[0].active_days, 0);
        assert_eq!(findings[0].bounds, None);
        assert!(findings.iter().all(|f| f.candidate.is_none()));
    }

    #[test]
    fn without_shuffles_nothing_is_certain() {
        let settings = Settings {
            shuffles: 0,
            seed: 1,
        };
        let finding = analyze(&one_jump(1), &settings)[0];
        assert!(!finding.candidate.unwrap().beats_chance);
        assert_eq!((finding.bounds, finding.every_group), (None, None));
    }

    #[test]
    fn the_cutoff_is_not_exceeded_by_95_percent() {
        let up_to = |last: usize| (1..=last).rev().map(|v| v as f64).collect();
        assert_eq!(cutoff(up_to(1999)), Some(1900.0));
        assert_eq!(cutoff(up_to(20)), Some(19.0));
        assert_eq!(cutoff(up_to(19)), Some(19.0));
        assert_eq!(cutoff(up_to(18)), None);
        assert_eq!(cutoff(Vec::new()), None);
    }

    #[test]
    fn at_most_5_percent_may_be_as_strong() {
        let as_strong = |count: usize| {
            let mut chance = vec![1.0; 1999];
            chance[..count].fill(2.0);
            chance
        };
        assert!(beats_chance(2.0, &as_strong(99)));
        assert!(!beats_chance(2.0, &as_strong(100)));
        assert!(!beats_chance(2.0 + 1e-12, &as_strong(100)));
        assert!(beats_chance(2.0 + 1e-6, &as_strong(100)));
        assert!(!beats_chance(f64::INFINITY, &[f64::INFINITY; 1999]));
    }

    #[test]
    fn random_numbers_equal_the_reference() {
        let mut random = SplitMix64(1_234_567);
        assert_eq!(random.next_u64(), 6_457_827_717_110_365_317);
        assert_eq!(random.next_u64(), 3_203_168_211_198_807_973);
    }

    #[test]
    fn every_order_is_equally_likely() {
        let mut counts = std::collections::BTreeMap::new();
        for seed in 0..60_000 {
            *counts.entry(shuffled_days(3, seed)).or_insert(0) += 1;
        }
        assert_eq!(counts.len(), 6);
        for (order, count) in counts {
            // 10,000 each, with a standard deviation of 91.
            assert!((9_600..=10_400).contains(&count), "{order:?}: {count}");
        }
    }
}

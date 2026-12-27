//! The two-project check, the wave check and the range of days.

use super::fit::{Prepared, Split};

/// At least two groups with 3 or more days on both sides show the jump in the
/// same direction and with at least half its size.
pub(super) fn two_groups(p: &Prepared, best: &Split) -> bool {
    // A group has at most one value per day, so its values count its days.
    let mut before = vec![(0, 0.0); group_count(p)];
    let mut after = before.clone();
    for cell in &p.cells {
        let side = if cell.day < best.first_after {
            &mut before
        } else {
            &mut after
        };
        let (days, sum) = &mut side[cell.group];
        *days += 1;
        *sum += cell.y;
    }
    let showing = before
        .iter()
        .zip(&after)
        .filter(|((days_before, _), (days_after, _))| *days_before >= 3 && *days_after >= 3)
        .map(|(&before, &after)| average(after) - average(before))
        .filter(|size| size / best.size >= 0.5)
        .count();
    showing >= 2
}

/// How much each active day resembles the previous one after removing the jump
/// (lag-1 autocorrelation). `None` without a jump to remove, with fewer than 3
/// active days, or if nothing is left to compare.
pub(super) fn wave(p: &Prepared, best: Option<&Split>) -> Option<f64> {
    let best = best?;
    let without_jump = |day, y| {
        if day >= best.first_after {
            y - best.size
        } else {
            y
        }
    };

    let mut groups = vec![(0, 0.0); group_count(p)];
    for cell in &p.cells {
        let (count, sum) = &mut groups[cell.group];
        *count += 1;
        *sum += without_jump(cell.day, cell.y);
    }
    let days: Vec<f64> = p
        .cells
        .chunk_by(|a, b| a.day == b.day)
        .map(|cells| {
            let rest = cells
                .iter()
                .map(|c| without_jump(c.day, c.y) - average(groups[c.group]))
                .sum();
            average((cells.len(), rest))
        })
        .collect();
    if days.len() < 3 {
        return None;
    }

    let mean = average((days.len(), days.iter().sum()));
    let squares: f64 = days.iter().map(|d| (d - mean).powi(2)).sum();
    // Below this, the day averages differ only by rounding.
    if best.rss == 0.0 || squares <= 1e-12 * best.rss {
        return None;
    }
    let products: f64 = days.windows(2).map(|w| (w[0] - mean) * (w[1] - mean)).sum();
    Some(products / squares)
}

/// `own` is the wave value of the tested number, `all` has those of all numbers.
/// A number that has none does not move in waves and is not in `all`.
pub(super) fn steady(own: Option<f64>, all: &[f64], active_days: usize) -> bool {
    own.is_none_or(|own| own < 0.8 / (active_days as f64).sqrt())
        && (all.is_empty() || average((all.len(), all.iter().sum())) < 0.0)
}

/// First and last day whose split fits almost as well as the best one.
pub(super) fn range(splits: &[Split], best: &Split, cells: usize) -> (usize, usize) {
    let only_best = (best.first_after, best.first_after);
    if best.rss == 0.0 {
        return only_best;
    }
    splits
        .iter()
        .filter(|s| cells as f64 * (s.rss / best.rss).ln() <= 6.0)
        .fold(only_best, |(first, last), s| {
            (first.min(s.first_after), last.max(s.first_after))
        })
}

fn group_count(p: &Prepared) -> usize {
    p.cells.iter().map(|c| c.group + 1).max().unwrap_or(0)
}

fn average((count, sum): (usize, f64)) -> f64 {
    sum / count as f64
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use super::super::Cell;
    use super::super::fit::{prepare, splits};
    use super::*;

    fn cell(day: usize, group: usize, y: f64) -> Cell {
        Cell { day, group, y }
    }

    /// Small noise that switches its sign every day.
    fn alternating(day: usize) -> f64 {
        if day.is_multiple_of(2) { 0.05 } else { -0.05 }
    }

    /// Independent noise between -0.1 and 0.1 from a small linear congruential
    /// generator.
    fn independent_noise() -> impl FnMut() -> f64 {
        let mut state = 1u64;
        move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 32) as f64 / (1u64 << 32) as f64 * 0.2 - 0.1
        }
    }

    fn strongest(p: &Prepared) -> Split {
        let days = p.cells.last().unwrap().day + 1;
        let order: Vec<usize> = (0..days).collect();
        splits(p, &order, 2.5)
            .into_iter()
            .max_by(|a, b| a.strength.total_cmp(&b.strength))
            .unwrap()
    }

    fn wave_after_strongest(cells: &[Cell]) -> Option<f64> {
        let p = prepare(cells);
        wave(&p, Some(&strongest(&p)))
    }

    fn split(first_after: usize, size: f64, rss: f64) -> Split {
        Split {
            first_after,
            weight: 5.0,
            size,
            rss,
            error: 1.0,
            strength: size.abs(),
        }
    }

    /// Two groups on 20 days. `jumps` has the size of the jump on day 10 by group.
    fn jumps_on_day_10(jumps: [f64; 2]) -> Vec<Cell> {
        (0..20)
            .flat_map(|day| {
                [0, 1].map(|group| {
                    let jump = if day >= 10 { jumps[group] } else { 0.0 };
                    cell(day, group, 3.0 * group as f64 + jump + alternating(day))
                })
            })
            .collect()
    }

    #[test]
    fn two_groups_that_both_jump() {
        for sign in [1.0, -1.0] {
            let p = prepare(&jumps_on_day_10([sign, sign * 0.6]));
            assert!(two_groups(&p, &split(10, sign, 1.0)));
        }
    }

    #[test]
    fn the_second_group_must_show_the_same_jump() {
        for second in [-1.0, 0.0, 0.4] {
            let p = prepare(&jumps_on_day_10([1.0, second]));
            assert!(!two_groups(&p, &split(10, 1.0, 1.0)), "{second}");
        }
    }

    #[test]
    fn each_group_needs_three_days_on_both_sides() {
        let all = jumps_on_day_10([1.0, 1.0]);
        let second_group_on = |from: usize, to: usize| {
            let cells: Vec<Cell> = all
                .iter()
                .filter(|c| c.group == 0 || (from..to).contains(&c.day))
                .copied()
                .collect();
            two_groups(&prepare(&cells), &split(10, 1.0, 1.0))
        };
        assert!(second_group_on(7, 13));
        assert!(!second_group_on(8, 20));
        assert!(!second_group_on(0, 12));
    }

    #[test]
    fn values_that_switch_every_ten_days_are_a_wave() {
        let cells: Vec<Cell> = (0..60)
            .map(|day| cell(day, 0, (day / 10 % 2) as f64 + alternating(day)))
            .collect();
        let value = wave_after_strongest(&cells).unwrap();
        assert!(value > 0.5, "{value}");
    }

    #[test]
    fn a_jump_alone_is_not_a_wave() {
        let cells: Vec<Cell> = (0..60)
            .map(|day| {
                let jump = if day >= 30 { LN_2 } else { 0.0 };
                cell(day, 0, jump + alternating(day))
            })
            .collect();
        let value = wave_after_strongest(&cells).unwrap();
        assert!(value < 0.0, "{value}");
    }

    #[test]
    fn the_jump_is_removed_within_groups() {
        // Group 0 has 30 days before day 30 and 5 after, group 1 has 5 and 30.
        let mut noise = independent_noise();
        let mut value = |day, base| base + if day >= 30 { LN_2 } else { 0.0 } + noise();
        let mut cells: Vec<Cell> = (0..35).map(|day| cell(day, 0, value(day, 0.0))).collect();
        cells.extend((25..60).map(|day| cell(day, 1, value(day, 3.0))));

        let value = wave_after_strongest(&cells).unwrap();
        assert!(value < 0.2, "{value}");
    }

    #[test]
    fn the_wave_value_is_the_lag_1_autocorrelation_of_day_averages() {
        // Without the jump of 1 and the group averages of 1 and 5, group 0 has
        // 1, -1, 1, -1 and group 1 has -2 and 2. The day averages are -0.5, -1,
        // 1, -1 and 2, with a mean of 0.1.
        let cells = [
            cell(0, 0, 2.0),
            cell(1, 0, 0.0),
            cell(4, 0, 3.0),
            cell(6, 0, 1.0),
            cell(0, 1, 3.0),
            cell(7, 1, 8.0),
        ];
        let value = wave(&prepare(&cells), Some(&split(4, 1.0, 12.0))).unwrap();
        assert!((value + 3.41 / 7.2).abs() < 1e-12, "{value}");
    }

    #[test]
    fn no_wave_value_without_enough_to_compare() {
        let two_days = [cell(0, 0, 1.0), cell(0, 1, 5.0), cell(3, 0, 2.0)];
        assert_eq!(
            wave(&prepare(&two_days), Some(&split(3, 1.0, 1.0))),
            None,
            "two active days"
        );

        let noise: Vec<Cell> = (0..10).map(|day| cell(day, 0, alternating(day))).collect();
        assert_eq!(wave(&prepare(&noise), None), None, "no valid split");

        let clean: Vec<Cell> = (0..20)
            .map(|day| cell(day, 0, if day >= 10 { LN_2 } else { 0.1 }))
            .collect();
        assert_eq!(wave_after_strongest(&clean), None, "jump without noise");

        let opposite: Vec<Cell> = (0..20)
            .flat_map(|day| {
                [
                    cell(day, 0, alternating(day)),
                    cell(day, 1, -alternating(day)),
                ]
            })
            .collect();
        assert_eq!(
            wave(&prepare(&opposite), Some(&split(10, 0.0, 0.1))),
            None,
            "the groups cancel each other out"
        );
    }

    #[test]
    fn steady_needs_a_low_own_value_and_a_negative_average() {
        assert!(steady(Some(0.09), &[-0.1, 0.05], 64));
        assert!(!steady(Some(0.11), &[-0.1, 0.05], 64));
        assert!(!steady(Some(0.1), &[-0.1, 0.05], 64));
        assert!(!steady(Some(0.09), &[-0.1, 0.1], 64));
        assert!(!steady(Some(-0.2), &[-0.2, 0.3], 64));
    }

    #[test]
    fn steady_passes_what_has_no_value() {
        assert!(steady(None, &[], 64));
        assert!(steady(None, &[-0.1], 64));
        assert!(!steady(None, &[0.1], 64));
    }

    #[test]
    fn range_holds_the_splits_that_fit_almost_as_well() {
        let cells = 100;
        let at = |day, distance: f64| split(day, 1.0, 2.0 * (distance / cells as f64).exp());
        let best = at(20, 0.0);
        let all = [
            at(17, 6.1),
            at(18, 5.9),
            at(19, 7.0),
            best,
            at(23, 5.9),
            at(24, 6.1),
        ];
        assert_eq!(range(&all, &best, cells), (18, 23));
        assert_eq!(
            range(&[at(19, 6.1), best, at(21, 6.1)], &best, cells),
            (20, 20)
        );
    }

    #[test]
    fn a_perfect_fit_has_a_range_of_one_day() {
        let best = split(20, 1.0, 0.0);
        let all = [split(19, 0.9, 0.1), best, split(21, 0.9, 0.1)];
        assert_eq!(range(&all, &best, 40), (20, 20));
    }
}

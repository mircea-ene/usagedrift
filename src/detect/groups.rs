//! Rules out a change in every group on its own. One common jump for all groups
//! hides a change in only one of them.

use rayon::prelude::*;

use super::fit::{self, Prepared};
use super::{Cell, GROUP_DAYS, Limits, central_splits, cutoff, strongest};

/// The part of `within` in which every group with enough days rules out a change
/// beyond the limits. `None` if one of them does not, if no group has enough
/// days, or if one without enough days is large.
pub(super) fn period(
    p: &Prepared,
    orders: &[Vec<usize>],
    limits: Limits,
    within: (usize, usize),
) -> Option<(usize, usize)> {
    // A group has at most one value per day, so its values count its days.
    let is_tested = |size: usize| size >= GROUP_DAYS;
    let is_large = |size: usize| 5 * size >= p.cells.len();
    let sizes = &p.group_sizes;
    if !sizes.iter().any(|&size| is_tested(size))
        || sizes.iter().any(|&size| !is_tested(size) && is_large(size))
    {
        return None;
    }

    let (mut first, mut last) = within;
    for group in (0..sizes.len()).filter(|&group| is_tested(sizes[group])) {
        let own: Vec<Cell> = p
            .cells
            .iter()
            .filter(|c| c.group == group)
            .copied()
            .collect();
        let own_period = period_of_group(&fit::prepare(&own), orders, limits)?;
        first = first.max(own_period.0);
        last = last.min(own_period.1);
    }
    (first <= last).then_some((first, last))
}

/// Every split in the middle must rule out the change. From there, the period
/// grows on both sides up to the first split that does not.
fn period_of_group(p: &Prepared, orders: &[Vec<usize>], limits: Limits) -> Option<(usize, usize)> {
    let by_chance = orders
        .par_iter()
        .filter_map(|order| strongest(&central_splits(p, order)))
        .collect();
    let cutoff = cutoff(by_chance).filter(|cutoff| cutoff.is_finite())?;

    let order: Vec<usize> = (0..=p.cells.last()?.day).collect();
    let middle = fit::splits(p, &order, p.cells.len() as f64 / 5.0);
    let (start, end) = (middle.first()?.first_after, middle.last()?.first_after);

    let splits = central_splits(p, &order);
    let (before, from_start) = splits.split_at(splits.partition_point(|s| s.first_after < start));
    let is_ruled_out = |s: &&fit::Split| {
        let margin = cutoff * s.error;
        limits.contain(s.size - margin, s.size + margin)
    };
    let last = from_start.iter().take_while(is_ruled_out).last()?;
    let first = before.iter().rev().take_while(is_ruled_out).last();
    (last.first_after >= end).then_some((first.map_or(start, |s| s.first_after), last.first_after))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use super::super::{SplitMix64, shuffled_days};
    use super::*;

    const RISE: Limits = Limits {
        low: f64::NEG_INFINITY,
        high: LN_2,
    };
    const BOTH: Limits = Limits {
        low: -LN_2,
        high: LN_2,
    };
    const DAYS: usize = 60;

    fn noise(day: usize, group: usize) -> f64 {
        0.3 * SplitMix64((100 * day + group) as u64).unit()
    }

    /// The values of one group on these days, with a change of `size` from `jump` on.
    fn group(group: usize, days: impl Iterator<Item = usize>, jump: usize, size: f64) -> Vec<Cell> {
        days.map(|day| Cell {
            day,
            group,
            y: 3.0 * group as f64 + noise(day, group) + if day >= jump { size } else { 0.0 },
        })
        .collect()
    }

    fn steady(number: usize, days: impl Iterator<Item = usize>) -> Vec<Cell> {
        group(number, days, 0, 0.0)
    }

    fn found(groups: &[Vec<Cell>], limits: Limits) -> Option<(usize, usize)> {
        let orders: Vec<_> = (0..199).map(|seed| shuffled_days(DAYS, seed)).collect();
        let p = fit::prepare(&groups.concat());
        period(&p, &orders, limits, (0, DAYS - 1))
    }

    #[test]
    fn a_rise_in_one_of_two_groups_is_not_ruled_out() {
        let other = steady(1, 0..DAYS);
        assert_eq!(
            found(&[group(0, 0..DAYS, 30, LN_2), other.clone()], RISE),
            None
        );
        assert!(found(&[steady(0, 0..DAYS), other], RISE).is_some());
    }

    #[test]
    fn steady_groups_give_the_days_that_all_of_them_and_the_period_share() {
        // 60 / 9 = 6.7, and 8 of 60 days on one side weigh 6.9.
        let first = steady(0, 0..60);
        assert_eq!(found(std::slice::from_ref(&first), RISE), Some((8, 52)));
        // 40 / 9 = 4.4, and 6 of 40 days on one side weigh 5.1.
        let second = steady(1, 10..50);
        assert_eq!(found(&[first.clone(), second], RISE), Some((16, 44)));

        let orders: Vec<_> = (0..199).map(|seed| shuffled_days(DAYS, seed)).collect();
        let p = fit::prepare(&first);
        assert_eq!(period(&p, &orders, RISE, (20, 58)), Some((20, 52)));
        assert_eq!(period(&p, &orders, RISE, (53, 58)), None);
    }

    #[test]
    fn the_period_ends_before_an_outer_split_that_fails() {
        // The last 9 days rise. The middle ends on day 43: 60 / 5 = 12, and 17
        // of 60 days on one side weigh 12.2.
        let (first, last) = found(&[group(0, 0..DAYS, 51, 0.6)], RISE).unwrap();
        assert_eq!(first, 8);
        assert!((43..51).contains(&last), "{last}");

        let (first, last) = found(&[group(0, 0..DAYS, 9, 0.6)], RISE).unwrap();
        assert!((10..=17).contains(&first), "{first}");
        assert_eq!(last, 52);
    }

    #[test]
    fn later_splits_that_pass_do_not_count_after_one_that_fails() {
        // Five high days near the end. The splits before and on them fail, those
        // on days 51 and 52 pass again.
        let mut cells = steady(0, 0..DAYS);
        cells[48..53].iter_mut().for_each(|c| c.y += 1.2);
        assert_eq!(found(&[cells], RISE), Some((8, 44)));
    }

    #[test]
    fn every_split_in_the_middle_must_pass() {
        // The first splits of the middle do not show the rise, those near day 40 do.
        assert_eq!(found(&[group(0, 0..DAYS, 40, 0.6)], RISE), None);
        assert!(found(&[group(0, 0..DAYS, 40, 0.5)], RISE).is_some());
    }

    #[test]
    fn a_group_without_enough_days_counts_from_a_fifth_of_the_values_on() {
        let small = steady(1, 20..34);
        // 14 of 70 values are 20%, 14 of 71 are less.
        assert_eq!(found(&[steady(0, 0..56), small.clone()], RISE), None);
        assert!(found(&[steady(0, 0..57), small], RISE).is_some());
        // With 15 days, the group is tested.
        assert!(found(&[steady(0, 0..56), steady(1, 20..35)], RISE).is_some());
        assert_eq!(
            found(&[steady(0, 0..56), group(1, 20..35, 27, 2.0)], RISE),
            None
        );
        // An untested rise stays unseen.
        let rise = group(1, 20..34, 27, 2.0);
        assert!(found(&[steady(0, 0..57), rise], RISE).is_some());
    }

    #[test]
    fn nothing_is_ruled_out_if_no_group_has_enough_days() {
        let groups = [0, 1, 2, 3, 4, 5].map(|number| steady(number, 10 * number..10 * number + 10));
        assert_eq!(found(&groups, RISE), None);
    }

    #[test]
    fn groups_without_common_days_give_no_period() {
        let (first, second) = (steady(0, 0..30), steady(1, 30..60));
        assert_eq!(found(std::slice::from_ref(&first), RISE), Some((4, 26)));
        assert_eq!(found(std::slice::from_ref(&second), RISE), Some((34, 56)));
        assert_eq!(found(&[first, second], RISE), None);
    }

    #[test]
    fn a_drop_matters_only_with_a_lower_limit() {
        let drop = [group(0, 0..DAYS, 30, -2.0)];
        assert!(found(&drop, RISE).is_some());
        assert_eq!(found(&drop, BOTH), None);
        assert!(found(&[steady(0, 0..DAYS)], BOTH).is_some());
    }

    #[test]
    fn few_shuffles_rule_out_nothing() {
        let orders: Vec<_> = (0..18).map(|seed| shuffled_days(DAYS, seed)).collect();
        let p = fit::prepare(&steady(0, 0..DAYS));
        assert_eq!(period(&p, &orders, RISE, (0, DAYS - 1)), None);
    }
}

//! Sums for every split of the days.

use std::ops::Range;

use super::Cell;

/// Hides rounding in sums of weights, so that a weight of exactly the minimum passes.
const ROUNDING: f64 = 1e-9;

/// A group with cells on both sides weighs at least 1/2, so less than this is rounding.
const NO_WEIGHT: f64 = 0.25;

/// The parts of the fit that stay the same in every order of the days.
#[derive(Debug)]
pub(super) struct Prepared {
    /// Sorted by day.
    pub cells: Vec<Cell>,
    /// Only days with cells.
    days: Vec<DayCells>,
    /// Number of cells by group. A group without cells has 0.
    group_sizes: Vec<usize>,
    /// Sum of the squared residuals without a jump.
    tss: f64,
}

#[derive(Debug)]
struct DayCells {
    day: usize,
    cells: Range<usize>,
    /// Sum of the differences from the group averages.
    residual: f64,
}

/// The fit of one average per group and one common jump.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Split {
    pub first_after: usize,
    pub weight: f64,
    pub size: f64,
    pub rss: f64,
    pub error: f64,
    pub strength: f64,
}

/// The size of a jump on this day, `None` if the weight is below 1. A weight of 1
/// equals 2 days before and 2 after in one group.
pub fn size_at(cells: &[Cell], first_after: usize) -> Option<f64> {
    let p = prepare(cells);
    let mut before = vec![0; p.group_sizes.len()];
    for cell in p.cells.iter().filter(|c| c.day < first_after) {
        before[cell.group] += 1;
    }
    let weight: f64 = before
        .iter()
        .zip(&p.group_sizes)
        .map(|(&before, &size)| group_weight(before, size))
        .sum();
    let after: f64 = p
        .days
        .iter()
        .filter(|d| d.day >= first_after)
        .map(|d| d.residual)
        .sum();
    (weight >= 1.0).then_some(after / weight)
}

pub(super) fn prepare(cells: &[Cell]) -> Prepared {
    let mut cells = cells.to_vec();
    // A complete order, so that the sums do not depend on the order of the input.
    cells.sort_unstable_by(|a, b| {
        (a.day, a.group)
            .cmp(&(b.day, b.group))
            .then(a.y.total_cmp(&b.y))
    });

    let groups = cells.iter().map(|c| c.group + 1).max().unwrap_or(0);
    let mut group_sizes = vec![0; groups];
    // Averages are taken relative to the first value of a group. Equal values
    // then have residuals of exactly 0.
    let mut first = vec![0.0; groups];
    let mut average = vec![0.0; groups];
    for cell in &cells {
        if group_sizes[cell.group] == 0 {
            first[cell.group] = cell.y;
        }
        group_sizes[cell.group] += 1;
        average[cell.group] += cell.y - first[cell.group];
    }
    for (average, &size) in average.iter_mut().zip(&group_sizes) {
        *average /= size.max(1) as f64;
    }

    let mut days = Vec::new();
    let mut tss = 0.0;
    let mut start = 0;
    for day_cells in cells.chunk_by(|a, b| a.day == b.day) {
        let mut residual = 0.0;
        for cell in day_cells {
            let r = cell.y - first[cell.group] - average[cell.group];
            residual += r;
            tss += r * r;
        }
        let end = start + day_cells.len();
        days.push(DayCells {
            day: day_cells[0].day,
            cells: start..end,
            residual,
        });
        start = end;
    }

    Prepared {
        cells,
        days,
        group_sizes,
        tss,
    }
}

pub(super) fn active_days(p: &Prepared) -> usize {
    p.days.len()
}

/// All splits with weight >= min_weight, after moving day d to position order[d].
pub(super) fn splits(p: &Prepared, order: &[usize], min_weight: f64) -> Vec<Split> {
    let groups = p.group_sizes.iter().filter(|&&size| size > 0).count();
    // One average per group and the jump are estimated.
    if p.cells.len() < groups + 2 {
        return Vec::new();
    }
    let freedom = (p.cells.len() - groups - 1) as f64;
    let min_weight = (min_weight - ROUNDING).max(NO_WEIGHT);

    let mut by_position = vec![None; order.len()];
    for day in &p.days {
        by_position[order[day.day]] = Some(day);
    }

    let mut before = vec![0; p.group_sizes.len()];
    let mut weight = 0.0;
    // The residuals of a group add up to 0, so the sum after a split is the
    // negative of the sum before it.
    let mut after = 0.0;
    let mut splits = Vec::with_capacity(p.days.len());
    for (first_after, day) in by_position.iter().enumerate() {
        let Some(day) = day else { continue };
        if weight >= min_weight {
            splits.push(split(first_after, weight, after, p.tss, freedom));
        }
        for cell in &p.cells[day.cells.clone()] {
            let size = p.group_sizes[cell.group];
            let before = &mut before[cell.group];
            weight -= group_weight(*before, size);
            *before += 1;
            weight += group_weight(*before, size);
        }
        after -= day.residual;
    }
    splits
}

fn split(first_after: usize, weight: f64, after: f64, tss: f64, freedom: f64) -> Split {
    let size = after / weight;
    let mut rss = tss - size * size * weight;
    if rss <= 1e-12 * tss {
        rss = 0.0;
    }
    let error = (rss / (freedom * weight)).sqrt();
    // Without a jump there is no strength, also if there is no noise either.
    // With a jump it is infinite if the error is 0.
    let strength = if size == 0.0 { 0.0 } else { size.abs() / error };
    Split {
        first_after,
        weight,
        size,
        rss,
        error,
        strength,
    }
}

/// What one group adds to the weight of a split.
fn group_weight(before: usize, size: usize) -> f64 {
    if size == 0 {
        return 0.0;
    }
    (before * (size - before)) as f64 / size as f64
}

#[cfg(test)]
mod tests {
    use std::f64::consts::LN_2;

    use super::*;

    fn cell(day: usize, group: usize, y: f64) -> Cell {
        Cell { day, group, y }
    }

    fn same_order(days: usize) -> Vec<usize> {
        (0..days).collect()
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{actual} is not {expected}"
        );
    }

    fn assert_same_splits(actual: &[Split], expected: &[Split]) {
        assert_eq!(actual.len(), expected.len());
        for (a, e) in actual.iter().zip(expected) {
            assert_eq!(a.first_after, e.first_after);
            assert_close(a.weight, e.weight);
            assert_close(a.size, e.size);
            assert_close(a.rss, e.rss);
            assert_close(a.error, e.error);
        }
    }

    /// Group 0 has 30 days before day 30 and 5 after, group 1 has 5 and 30.
    fn uneven_groups() -> Vec<Cell> {
        let jump = |day| if day >= 30 { LN_2 } else { 0.0 };
        let first = (0..35).map(|day| cell(day, 0, jump(day)));
        let second = (25..60).map(|day| cell(day, 1, 3.0 + jump(day)));
        first.chain(second).collect()
    }

    /// Small linear congruential generator, enough for made-up data.
    struct Random(u64);

    impl Random {
        fn unit(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 32) as f64 / (1u64 << 32) as f64
        }

        fn below(&mut self, limit: usize) -> usize {
            (self.unit() * limit as f64) as usize
        }
    }

    /// Up to four groups with gaps in their numbers, and days without cells.
    fn random_series(random: &mut Random) -> (usize, Vec<Cell>) {
        let days = 8 + random.below(30);
        let groups = 1 + random.below(4);
        let mut cells = Vec::new();
        for day in 0..days {
            for group in 0..groups {
                if random.unit() < 0.5 {
                    cells.push(cell(day, group * 3, 2.0 * group as f64 + random.unit()));
                }
            }
        }
        (days, cells)
    }

    /// Inverts a matrix with Gauss-Jordan elimination, `None` if it is singular.
    fn invert(mut m: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
        let n = m.len();
        for (i, row) in m.iter_mut().enumerate() {
            row.extend((0..n).map(|j| if i == j { 1.0 } else { 0.0 }));
        }
        for col in 0..n {
            let pivot = (col..n).max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))?;
            if m[pivot][col].abs() < 1e-9 {
                return None;
            }
            m.swap(col, pivot);
            let divisor = m[col][col];
            m[col].iter_mut().for_each(|v| *v /= divisor);
            let pivot_row = m[col].clone();
            for (i, row) in m.iter_mut().enumerate() {
                if i != col {
                    let factor = row[col];
                    for (v, p) in row.iter_mut().zip(&pivot_row) {
                        *v -= factor * p;
                    }
                }
            }
        }
        Some(m.into_iter().map(|row| row[n..].to_vec()).collect())
    }

    /// Size, rss and error of the jump from a fit with one column per group and
    /// one for the jump.
    fn least_squares(cells: &[Cell], first_after: usize) -> Option<(f64, f64, f64)> {
        let mut groups: Vec<usize> = cells.iter().map(|c| c.group).collect();
        groups.sort_unstable();
        groups.dedup();
        let columns = groups.len() + 1;
        let rows: Vec<Vec<f64>> = cells
            .iter()
            .map(|c| {
                let mut row: Vec<f64> = groups
                    .iter()
                    .map(|&g| if g == c.group { 1.0 } else { 0.0 })
                    .collect();
                row.push(if c.day >= first_after { 1.0 } else { 0.0 });
                row
            })
            .collect();
        let normal = (0..columns)
            .map(|i| {
                (0..columns)
                    .map(|j| rows.iter().map(|r| r[i] * r[j]).sum())
                    .collect()
            })
            .collect();
        let inverse = invert(normal)?;
        let xty: Vec<f64> = (0..columns)
            .map(|i| rows.iter().zip(cells).map(|(r, c)| r[i] * c.y).sum())
            .collect();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let coefficients: Vec<f64> = inverse.iter().map(|row| dot(row, &xty)).collect();
        let rss: f64 = rows
            .iter()
            .zip(cells)
            .map(|(row, c)| (c.y - dot(row, &coefficients)).powi(2))
            .sum();
        let jump = columns - 1;
        let freedom = (cells.len() - columns) as f64;
        let error = (rss / freedom * inverse[jump][jump]).sqrt();
        Some((coefficients[jump], rss, error))
    }

    #[test]
    fn size_is_exact_with_uneven_groups() {
        assert_close(size_at(&uneven_groups(), 30).unwrap(), LN_2);
    }

    #[test]
    fn a_jump_without_noise_has_infinite_strength() {
        let splits = splits(&prepare(&uneven_groups()), &same_order(60), 0.0);
        let endless: Vec<&Split> = splits.iter().filter(|s| s.strength.is_infinite()).collect();
        assert_eq!(endless.len(), 1);
        assert_eq!(endless[0].first_after, 30);
        assert_eq!(endless[0].rss, 0.0);
        assert_eq!(endless[0].error, 0.0);
        assert_close(endless[0].size, LN_2);
    }

    #[test]
    fn equals_a_direct_least_squares_fit() {
        let mut random = Random(7);
        let mut compared = 0;
        for _ in 0..50 {
            let (days, cells) = random_series(&mut random);
            let mut found = splits(&prepare(&cells), &same_order(days), 0.0).into_iter();
            for day in (0..days).filter(|&day| cells.iter().any(|c| c.day == day)) {
                let Some((size, rss, error)) = least_squares(&cells, day) else {
                    continue;
                };
                let split = found.next().unwrap();
                assert_eq!(split.first_after, day);
                assert_close(split.size, size);
                assert_close(split.rss, rss);
                assert_close(split.error, error);
                assert_eq!(split.strength, split.size.abs() / split.error);
                match size_at(&cells, day) {
                    Some(same) => assert_close(same, size),
                    None => assert!(split.weight < 1.0),
                }
                compared += 1;
            }
            assert_eq!(found.next(), None);
        }
        assert!(compared > 500, "only {compared} splits compared");
    }

    #[test]
    fn five_days_on_each_side_weigh_two_and_a_half() {
        let cells: Vec<Cell> = (0..10).map(|day| cell(day, 0, (day % 3) as f64)).collect();
        let splits = splits(&prepare(&cells), &same_order(10), 2.5);
        assert_eq!(splits.len(), 1);
        assert_eq!(splits[0].first_after, 5);
        assert_close(splits[0].weight, 2.5);
    }

    #[test]
    fn groups_on_one_side_add_no_weight() {
        let mut cells: Vec<Cell> = (0..10).map(|day| cell(day, 0, (day % 3) as f64)).collect();
        cells.extend((0..5).map(|day| cell(day, 1, 9.0 + (day % 2) as f64)));
        let all = splits(&prepare(&cells), &same_order(10), 0.0);
        let split = all.iter().find(|s| s.first_after == 5).unwrap();
        assert_close(split.weight, 2.5);
        assert_close(
            size_at(&cells, 5).unwrap(),
            size_at(&cells[..10], 5).unwrap(),
        );
    }

    #[test]
    fn no_size_if_every_group_is_on_one_side() {
        let cells: Vec<Cell> = (0..12)
            .map(|day| cell(day, day / 4, (day % 3) as f64))
            .collect();
        for first_after in [0, 4, 8, 12] {
            assert_eq!(size_at(&cells, first_after), None);
        }
        let days: Vec<usize> = splits(&prepare(&cells), &same_order(12), 0.0)
            .iter()
            .map(|s| s.first_after)
            .collect();
        assert_eq!(days, [1, 2, 3, 5, 6, 7, 9, 10, 11]);
    }

    #[test]
    fn equal_values_give_splits_without_a_jump() {
        // 0.1 has no exact binary form, so a careless average leaves a rest.
        for y in [0.0, 0.1] {
            let equal: Vec<Cell> = (0..14).map(|i| cell(i / 2, i % 2, y)).collect();
            let splits = splits(&prepare(&equal), &same_order(7), 0.0);
            let days: Vec<usize> = splits.iter().map(|s| s.first_after).collect();
            assert_eq!(days, [1, 2, 3, 4, 5, 6]);
            for s in splits {
                assert_eq!((s.size, s.rss, s.error, s.strength), (0.0, 0.0, 0.0, 0.0));
            }
            assert_eq!(size_at(&equal, 3), Some(0.0));
        }
    }

    #[test]
    fn too_few_days_give_no_splits() {
        let single = [cell(2, 0, 1.0)];
        assert_eq!(splits(&prepare(&single), &same_order(4), 0.0), []);
        assert_eq!(size_at(&single, 2), None);

        assert_eq!(splits(&prepare(&[]), &same_order(4), 0.0), []);
        assert_eq!(splits(&prepare(&[]), &[], 0.0), []);
        assert_eq!(size_at(&[], 0), None);
    }

    #[test]
    fn too_few_values_for_an_error_give_no_splits() {
        let cells = [cell(0, 0, 1.0), cell(1, 0, 2.0)];
        assert_eq!(splits(&prepare(&cells), &same_order(2), 0.0), []);
    }

    #[test]
    fn a_size_needs_a_weight_of_one() {
        // Two days before and two after weigh exactly 1, one and three weigh 3/4.
        let cells = [0, 1, 2, 3].map(|day| cell(day, 0, if day < 2 { 1.0 } else { 2.0 }));
        assert_eq!(size_at(&cells, 1), None);
        assert_eq!(size_at(&cells, 2), Some(1.0));
        assert_eq!(size_at(&cells, 3), None);

        // One day before and one after weigh 1/2, also if the group has a gap.
        let two = [(0, 0), (1, 0), (0, 1), (3, 1)].map(|(day, group)| cell(day, group, day as f64));
        assert_eq!(size_at(&two[..2], 1), None);
        assert_eq!(size_at(&two, 1), Some(2.0));
    }

    #[test]
    fn days_without_cells_give_no_split() {
        let cells = [0, 1, 6, 7].map(|day| cell(day, 0, (day % 4) as f64));
        let p = prepare(&cells);
        assert_eq!(active_days(&p), 4);
        let days: Vec<usize> = splits(&p, &same_order(9), 0.0)
            .iter()
            .map(|s| s.first_after)
            .collect();
        assert_eq!(days, [1, 6, 7]);
    }

    #[test]
    fn another_order_equals_moving_the_days_by_hand() {
        let mut random = Random(11);
        for _ in 0..20 {
            let (days, cells) = random_series(&mut random);
            let mut order = same_order(days);
            for i in (1..days).rev() {
                order.swap(i, random.below(i + 1));
            }
            let moved: Vec<Cell> = cells
                .iter()
                .map(|c| cell(order[c.day], c.group, c.y))
                .collect();
            assert_same_splits(
                &splits(&prepare(&cells), &order, 1.0),
                &splits(&prepare(&moved), &same_order(days), 1.0),
            );
        }
    }

    #[test]
    fn the_order_of_the_cells_does_not_matter() {
        let (days, cells) = random_series(&mut Random(3));
        let reversed: Vec<Cell> = cells.iter().rev().copied().collect();
        let (a, b) = (prepare(&cells), prepare(&reversed));
        assert_eq!(a.cells, b.cells);
        assert_eq!(
            splits(&a, &same_order(days), 0.0),
            splits(&b, &same_order(days), 0.0)
        );
    }
}

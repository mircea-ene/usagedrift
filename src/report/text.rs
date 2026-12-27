//! Output as plain text.

use std::collections::BTreeMap;

use super::{Item, Jump, Report, UnreadableDetail, Warning, Work};
use crate::context::{Aspect, Change, SameSetup, Unknown};
use crate::detect;
use crate::model::{Day, Metric, Number, Period, Problem, Role};
use crate::report::verdict::{Reason, Status};
use crate::series;
use crate::versions::VersionRow;

/// One less than the limit of 80, so that lines break as in the spec's examples.
const WIDTH: usize = 79;

const NO_RISE: &str = "NO RISE OF 2 TIMES OR MORE";

/// Unconfirmed jumps that are shown with their figures.
const SHOWN_UNCONFIRMED: usize = 3;

pub fn report(r: &Report) -> String {
    if r.calls == 0 {
        return no_responses(r.period, &r.warnings);
    }
    let Period { since, until } = r.period;
    let mut out = Out {
        text: String::new(),
        until,
    };
    out.line(&format!("usagedrift: {}", out.span(since, until, true)), 0);
    out.line(
        &format!(
            "{}, {}, {}",
            count(r.active_days as u64, "active day"),
            count(r.sessions, "session"),
            count(r.calls, "call")
        ),
        0,
    );
    out.jumps(&r.items);
    out.judged(&r.items, r.one_project);
    out.not_enough_data(&r.items);
    if let Some(work) = r.work
        && !r.items.iter().any(is_confirmed_rise)
    {
        let no_rise = !r.items.iter().any(is_rise);
        let explain = no_rise && is_every_rise_ruled_out(&r.items);
        out.work(work, explain, r.one_project);
    }
    out.text
}

pub fn versions(period: Period, rows: &[VersionRow], warnings: &[Warning]) -> String {
    if rows.is_empty() {
        return no_responses(period, warnings);
    }
    let mut text = String::new();
    for (role, heading) in [(Role::Main, "Main session"), (Role::Subagent, "Subagents")] {
        let rows: Vec<&VersionRow> = rows.iter().filter(|row| row.role == role).collect();
        if !rows.is_empty() {
            text += &format!("{heading}, per call\n{}\n", table(&rows));
        }
    }
    text + "These are plain averages, not a test.\n"
}

/// An empty string without warnings.
pub fn warnings(w: &[Warning]) -> String {
    let mut out = Out {
        text: String::new(),
        until: Day::MAX,
    };
    for warning in w {
        match warning {
            Warning::Unreadable {
                count,
                total,
                details,
            } => out.unreadable(*count, *total, details),
            Warning::SharedIds(1) => out.line(
                "warning: 1 response appears under two sessions and was counted once.",
                9,
            ),
            Warning::SharedIds(n) => out.line(
                &format!(
                    "warning: {} responses appear under two sessions and were counted once.",
                    thousands(*n)
                ),
                9,
            ),
        }
    }
    out.text
}

/// Where a large change is ruled out, in the order of the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    /// There is only one project.
    OnlyProject,
    /// In every project with enough active days.
    EveryProject,
    AllTogether,
}

/// The first and last day between which a large change is ruled out.
type Days = (Day, Day);

struct Out {
    text: String,
    /// Days of its year are written without a year.
    until: Day,
}

impl Out {
    fn blank(&mut self) {
        self.text.push('\n');
    }

    /// Adds a line, broken at spaces. Further lines are indented by `hanging`.
    fn line(&mut self, line: &str, hanging: usize) {
        self.words(line.split(' '), hanging, WIDTH);
    }

    /// Adds a line that is broken only between these words.
    fn words<'a>(&mut self, words: impl Iterator<Item = &'a str>, hanging: usize, width: usize) {
        let mut length = 0;
        for (i, word) in words.enumerate() {
            let next = word.chars().count();
            if i > 0 {
                if length + 1 + next > width && !word.is_empty() {
                    self.text.push('\n');
                    self.text += &" ".repeat(hanging);
                    length = hanging;
                } else {
                    self.text.push(' ');
                    length += 1;
                }
            }
            self.text += word;
            length += next;
        }
        self.text.push('\n');
    }

    fn day(&self, day: Day) -> String {
        if day.year() == self.until.year() {
            day.strftime("%-d %B").to_string()
        } else {
            full_date(day)
        }
    }

    /// "11 to 15 December", or both dates in full if the months differ.
    fn span(&self, from: Day, to: Day, with_year: bool) -> String {
        let end = if with_year {
            full_date(to)
        } else {
            self.day(to)
        };
        if from == to {
            end
        } else if (from.year(), from.month()) == (to.year(), to.month()) {
            format!("{} to {end}", from.day())
        } else {
            format!("{} to {end}", self.day(from))
        }
    }

    fn jumps(&mut self, items: &[Item]) {
        let with_status = |status| {
            let mut found: Vec<(&Item, &Jump)> = items
                .iter()
                .filter(|item| item.status == status)
                .filter_map(|item| Some((item, item.jump.as_ref()?)))
                .collect();
            found.sort_by(|a, b| b.1.strength.abs().total_cmp(&a.1.strength.abs()));
            found
        };
        let mut shown = with_status(Status::Confirmed);
        let mut others = with_status(Status::NotConfirmed);
        let rest = others.split_off(others.len().min(SHOWN_UNCONFIRMED));
        shown.append(&mut others);

        for (item, jump) in &shown {
            self.blank();
            self.jump(item, jump);
        }
        if !shown.is_empty() {
            self.blank();
            self.line(
                "  This shows what changed at the same time, not what caused it.",
                2,
            );
        }
        if !rest.is_empty() {
            let names: Vec<String> = rest
                .iter()
                .map(|(item, _)| {
                    let Number { role, metric } = item.number;
                    format!("{} ({})", metric_name(metric), role_name(role))
                })
                .collect();
            self.blank();
            self.line(&format!("Also not confirmed: {}", names.join(", ")), 2);
        }
    }

    fn jump(&mut self, item: &Item, jump: &Jump) {
        let Number { role, metric } = item.number;
        let is_share = metric == Metric::HourShare;
        let status = if item.status == Status::Confirmed {
            "CONFIRMED"
        } else {
            "NOT CONFIRMED"
        };
        let name = capitalized(metric_name(metric));
        let change = if is_share {
            format!("from {} to {}", percent(jump.before), percent(jump.after))
        } else {
            factor(jump.size)
        };
        self.line(
            &format!("{status}  {name}, {}: {change}", role_name(role)),
            2,
        );

        let (first, last) = jump.range;
        let range = if first == last {
            String::new()
        } else {
            format!(" ({})", self.span(first, last, false))
        };
        self.line(&format!("  since about {}{range}", self.day(jump.since)), 2);

        let value: fn(f64) -> String = if is_share { percent } else { figure };
        self.line(
            &format!(
                "  {} before, {} after, over all projects",
                value(jump.before),
                value(jump.after)
            ),
            2,
        );
        self.mix(is_share, jump);
        self.same_setup(is_share, jump);
        if !item.reasons.is_empty() && item.status == Status::NotConfirmed {
            let reasons: Vec<String> = item.reasons.iter().copied().map(reason_text).collect();
            self.line(&format!("  Why not confirmed: {}.", reasons.join(". ")), 2);
        }
        self.changes(jump);
    }

    /// Says why the figures do not show the size of the jump.
    fn mix(&mut self, is_share: bool, jump: &Jump) {
        // Without a value before, there is no ratio to compare with.
        let differs = if is_share {
            ((jump.after - jump.before) - jump.size).abs() > 0.05
        } else if jump.before == 0.0 {
            false
        } else {
            let apart = jump.after / jump.before / jump.size;
            apart.max(apart.recip()) > 1.1
        };
        if differs {
            let size = if is_share {
                points(jump.size)
            } else {
                times(jump.size)
            };
            self.line(
                &format!(
                    "  The averages differ from the {size} because they are taken over all projects, \
                     while the jump is measured within each project."
                ),
                2,
            );
        }
    }

    fn same_setup(&mut self, is_share: bool, jump: &Jump) {
        let text = match jump.same_setup {
            SameSetup::Size(size) => {
                // The direction is only named if it is not that of the jump.
                let size_text = if is_share {
                    let points = points(size);
                    let direction = match (size < 0.0, jump.size < 0.0) {
                        (true, false) => " lower",
                        (false, true) => " higher",
                        _ => "",
                    };
                    let direction = if points == "0 points" { "" } else { direction };
                    format!("{points}{direction}")
                } else if (size < 1.0) == (jump.size < 1.0) || times(size) == "1.0 times" {
                    times(size)
                } else {
                    factor(size)
                };
                let effort_is_unknown = jump.unknown.iter().any(|u| u.aspect == Aspect::Effort);
                let setup = if effort_is_unknown {
                    "With the same model and, where known, the same effort"
                } else {
                    "With the same model and effort"
                };
                format!("{setup}: {size_text}")
            }
            SameSetup::Inseparable => {
                "The model or effort changed at the same time, so the two cannot be separated."
                    .to_string()
            }
            SameSetup::UnknownEffort => {
                "The effort level is unknown for many calls, so its effect cannot be separated."
                    .to_string()
            }
            SameSetup::NotEnoughData => {
                "Not enough data to compare the same model and effort.".to_string()
            }
        };
        self.line(&format!("  {text}"), 2);
    }

    fn changes(&mut self, jump: &Jump) {
        self.blank();
        if jump.unchanged.len() == Aspect::ALL.len() {
            self.line("  Nothing else in the logs changed around that day.", 2);
        }
        if !jump.changes.is_empty() {
            self.line("  Changed around that day:", 2);
            for change in &jump.changes {
                let (label, what) = change_text(change);
                self.line(&format!("    {label:<9} {what}"), 14);
            }
        }
        if !jump.unchanged.is_empty() {
            let names: Vec<&str> = jump.unchanged.iter().copied().map(aspect_name).collect();
            self.line(&format!("  Did not change: {}", names.join(", ")), 4);
        }
        if !jump.unknown.is_empty() {
            let shares: Vec<String> = jump.unknown.iter().map(unknown_text).collect();
            self.line(&format!("  Unknown: {}", shares.join(", ")), 4);
        }
    }

    /// The numbers for which a large change is ruled out, by level and by the days
    /// they are judged between.
    fn judged(&mut self, items: &[Item], one_project: bool) {
        let flat: Vec<(Number, Level, Days)> = items
            .iter()
            .filter(|item| item.status == Status::NoLargeChange)
            .filter_map(|item| {
                let level = match item.every_project? {
                    _ if one_project => Level::OnlyProject,
                    true => Level::EveryProject,
                    false => Level::AllTogether,
                };
                Some((item.number, level, item.judged?))
            })
            .collect();

        if let Some(&(_, level, days)) = flat.first()
            && flat.len() == Number::ALL.len()
            && flat.iter().all(|&(_, l, d)| (l, d) == (level, days))
        {
            let comma = if level == Level::EveryProject {
                ","
            } else {
                ""
            };
            self.judged_heading(
                &format!("{NO_RISE} in any number{comma}"),
                level,
                Some(days),
            );
            if level == Level::AllTogether {
                self.line("  One project alone can still have risen.", 2);
            }
            return;
        }

        for (is_share, heading, changed) in [
            (false, NO_RISE, "risen"),
            (true, "NO CHANGE OF 25 POINTS OR MORE", "changed"),
        ] {
            let mut levels: BTreeMap<Level, BTreeMap<Days, Vec<Number>>> = BTreeMap::new();
            for &(number, level, days) in &flat {
                if (number.metric == Metric::HourShare) == is_share {
                    let by_days = levels.entry(level).or_default();
                    by_days.entry(days).or_default().push(number);
                }
            }
            for (level, by_days) in levels {
                let shared = by_days.keys().next().filter(|_| by_days.len() == 1);
                self.judged_heading(heading, level, shared.copied());
                for (days, numbers) in &by_days {
                    if shared.is_none() {
                        let (first, last) = (self.day(days.0), self.day(days.1));
                        self.line(&format!("  From {first} to {last}"), 4);
                    }
                    let indent = if shared.is_none() { 4 } else { 2 };
                    // Both roles have the same single share, so they fit on one line.
                    if is_share && numbers.len() == 2 {
                        let share = metric_name(Metric::HourShare);
                        self.line(&format!("  Main session, subagents: {share}"), 4);
                    } else {
                        self.by_role(numbers, indent);
                    }
                }
                if level == Level::AllTogether {
                    let line = format!("  One project alone can still have {changed}.");
                    self.line(&line, 2);
                }
            }
        }
    }

    /// The days are left out if the numbers below do not share them.
    fn judged_heading(&mut self, heading: &str, level: Level, days: Option<Days>) {
        let level = match level {
            Level::OnlyProject => String::new(),
            Level::EveryProject => format!(
                " in any project with at least {} active days",
                detect::GROUP_DAYS
            ),
            Level::AllTogether => " over all projects together".to_string(),
        };
        self.blank();
        let Some((first, last)) = days else {
            self.line(&format!("{heading}{level}"), 2);
            return;
        };
        let comma = if level.is_empty() { "" } else { "," };
        let (first, last) = (self.day(first), self.day(last));
        let words = format!("{heading}{level}{comma} from");
        let words = words.split(' ').chain([&*first, "to", &*last]);
        // The longest heading before the days has 80 characters.
        self.words(words, 2, WIDTH + 1);
    }

    fn not_enough_data(&mut self, items: &[Item]) {
        let numbers: Vec<Number> = items
            .iter()
            .filter(|item| item.status == Status::NotEnoughData)
            .map(|item| item.number)
            .collect();
        if !numbers.is_empty() {
            self.blank();
            self.line("NOT ENOUGH DATA", 0);
            self.by_role(&numbers, 2);
        }
    }

    fn by_role(&mut self, numbers: &[Number], indent: usize) {
        for (role, heading) in [(Role::Main, "Main session"), (Role::Subagent, "Subagents")] {
            let names: Vec<&str> = numbers
                .iter()
                .filter(|number| number.role == role)
                .map(|number| metric_name(number.metric))
                .collect();
            if !names.is_empty() {
                let line = format!("{:indent$}{heading}: {}", "", names.join(", "));
                self.line(&line, indent + 2);
            }
        }
    }

    /// The amount of work, with the explanations that are left if a rise is ruled out.
    fn work(&mut self, work: Work, explain: bool, one_project: bool) {
        let (Some(before), Some(after)) = (work.before, work.after) else {
            return;
        };
        let (before, after) = (per_day(before), per_day(after));
        let since = self.day(work.since);
        self.blank();
        if !explain {
            self.line(
                &format!(
                    "Prompts per active day, main session: {before} before {since}, {after} since"
                ),
                2,
            );
            return;
        }
        let number = if one_project { "two" } else { "three" };
        self.line(
            &format!(
                "  If your limit still runs out faster, there are {number} explanations left:"
            ),
            2,
        );
        let prompts = if before == "1" { "prompt" } else { "prompts" };
        self.line(
            &format!(
                "    more work      {before} {prompts} per active day before {since}, {after} since"
            ),
            19,
        );
        if !one_project {
            self.line(
                "    other projects work may have moved to projects that use more per call, or only \
                 one project rose",
                19,
            );
        }
        self.line(
            "    not in these logs, such as another device or how the server counts",
            19,
        );
    }

    fn unreadable(&mut self, unread: u64, total: u64, details: &[UnreadableDetail]) {
        let mut versions: Vec<String> = Vec::new();
        let mut unknown = false;
        for detail in details {
            match detail.version.as_deref().map(clean) {
                Some(version) if !versions.contains(&version) => versions.push(version),
                Some(_) => {}
                None => unknown = true,
            }
        }
        let noun = match versions.len() {
            0 => "",
            1 => "version ",
            _ => "versions ",
        };
        if unknown {
            versions.push("an unknown version".to_string());
        }
        let all = if unread == 1 { "" } else { "all " };
        self.line(
            &format!(
                "warning: {} of {} could not be read, {all}from {noun}{}.",
                thousands(unread),
                count(total, "response"),
                list(&versions)
            ),
            9,
        );
        self.text +=
            "         The log format may have changed. Please open an issue so that it can be
         updated: https://github.com/mircea-ene/usagedrift/issues/new
";
        for detail in details {
            let version = match &detail.version {
                Some(version) => format!("version {}", clean(version)),
                None => "unknown version".to_string(),
            };
            let reason = match detail.problem {
                Problem::Missing => "missing",
                Problem::WrongType => "wrong type",
                Problem::TooLarge => "too large",
                Problem::InvalidJson => "line is not valid JSON",
            };
            let mut include = format!("         Include: {version},");
            if detail.problem != Problem::InvalidJson {
                include += &format!(" field \"{}\"", clean(&detail.field));
            }
            self.words(include.split(' ').chain([reason]), 18, WIDTH);
        }
    }
}

fn table(rows: &[&VersionRow]) -> String {
    let header = [
        "version",
        "sessions",
        "calls",
        "cache reads",
        "cache writes",
        "output",
        "1 h writes",
    ];
    let mut lines = vec![header.map(String::from)];
    lines.extend(rows.iter().map(|row| {
        let average = |metric, show: fn(f64) -> String| {
            series::value(metric, &row.counts).map_or("-".to_string(), show)
        };
        [
            clean(&row.version),
            thousands(row.sessions),
            thousands(row.counts.calls),
            average(Metric::CacheReads, short),
            average(Metric::CacheWrites, short),
            average(Metric::Output, short),
            average(Metric::HourShare, percent),
        ]
    }));
    let widths: [usize; 7] = std::array::from_fn(|i| {
        lines
            .iter()
            .map(|line| line[i].chars().count())
            .max()
            .unwrap_or(0)
    });
    lines
        .iter()
        .map(|line| {
            let mut text = format!("{:<width$}", line[0], width = widths[0]);
            for (cell, width) in line.iter().zip(widths).skip(1) {
                text += &format!("  {cell:>width$}");
            }
            text + "\n"
        })
        .collect()
}

fn no_responses(period: Period, warnings: &[Warning]) -> String {
    let unreadable = warnings
        .iter()
        .any(|w| matches!(w, Warning::Unreadable { .. }));
    let what = if unreadable {
        "readable responses"
    } else {
        "responses"
    };
    let out = Out {
        text: String::new(),
        until: period.until,
    };
    let days = if period.since == period.until {
        format!("on {}", full_date(period.until))
    } else {
        format!(
            "between {} and {}",
            out.day(period.since),
            full_date(period.until)
        )
    };
    format!("No {what} found {days}.\n")
}

fn full_date(day: Day) -> String {
    day.strftime("%-d %B %Y").to_string()
}

/// For every number with data, and at least one. The share of 1-hour cache
/// writes does not count.
fn is_every_rise_ruled_out(items: &[Item]) -> bool {
    let mut with_data = items
        .iter()
        .filter(|item| item.active_days > 0 && item.number.metric != Metric::HourShare)
        .peekable();
    with_data.peek().is_some() && with_data.all(|item| item.status == Status::NoLargeChange)
}

fn is_confirmed_rise(item: &Item) -> bool {
    item.status == Status::Confirmed && is_rise(item)
}

fn is_rise(item: &Item) -> bool {
    item.jump.as_ref().is_some_and(|jump| {
        let no_change = match item.number.metric {
            Metric::HourShare => 0.0,
            _ => 1.0,
        };
        jump.size > no_change
    })
}

/// Names come from log files, so they must not control the terminal or reorder the text.
fn clean(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || is_invisible(c) {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// Format characters and line separators of Unicode, which `is_control` leaves out.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
        | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
        | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
        | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// "a", "a and b" or "a, b and c".
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn count(n: u64, noun: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{} {noun}{plural}", thousands(n))
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Three significant digits.
fn figure(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    // Rounding in exponent form first gets 999.96 right.
    let rounded: f64 = format!("{value:.2e}").parse().unwrap_or(value);
    let decimals = (2 - rounded.abs().log10().floor() as i32).max(0) as usize;
    if decimals == 0 {
        let sign = if rounded < 0.0 { "-" } else { "" };
        format!("{sign}{}", thousands(rounded.abs() as u64))
    } else {
        format!("{rounded:.decimals$}")
    }
}

/// As in the version table: 950, 8.3k, 337k, 1.2M.
fn short(value: f64) -> String {
    if value > 0.0 && value < 0.5 {
        "<1".to_string()
    } else if value < 999.5 {
        format!("{value:.0}")
    } else if value < 99_950.0 {
        format!("{:.1}k", value / 1e3)
    } else if value < 999_500.0 {
        format!("{:.0}k", value / 1e3)
    } else {
        format!("{:.1}M", value / 1e6)
    }
}

fn per_day(prompts: f64) -> String {
    if prompts < 9.95 {
        let text = format!("{prompts:.1}");
        match text.strip_suffix(".0").unwrap_or(&text) {
            "0" if prompts > 0.0 => "<0.1".to_string(),
            text => text.to_string(),
        }
    } else {
        thousands(prompts.round() as u64)
    }
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

fn points(difference: f64) -> String {
    let points = format!("{:.0}", difference.abs() * 100.0);
    let plural = if points == "1" { "" } else { "s" };
    format!("{points} point{plural}")
}

/// A factor without its direction: a drop to a half is "2.0 times" too.
fn times(size: f64) -> String {
    let ratio = format!("{:.1}", size.max(size.recip()));
    match ratio.split_once('.') {
        Some((whole, tenth)) => format!(
            "{}.{tenth} times",
            whole.parse().map_or_else(|_| whole.to_string(), thousands)
        ),
        None => format!("{ratio} times"),
    }
}

fn factor(size: f64) -> String {
    let direction = if size < 1.0 { "lower" } else { "higher" };
    format!("{} {direction}", times(size))
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Main => "main session",
        Role::Subagent => "subagents",
    }
}

fn metric_name(metric: Metric) -> &'static str {
    match metric {
        Metric::CacheWrites => "cache writes per call",
        Metric::CacheReads => "cache reads per call",
        Metric::Output => "output per call",
        Metric::CallsPerPrompt => "calls per prompt",
        Metric::HourShare => "share of cache writes that last 1 hour",
    }
}

fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn aspect_name(aspect: Aspect) -> &'static str {
    match aspect {
        Aspect::Version => "version",
        Aspect::Model => "model",
        Aspect::Effort => "effort",
        Aspect::Plugins => "plugins",
        Aspect::EntryPoint => "entry point",
        Aspect::Projects => "projects",
    }
}

fn unknown_text(unknown: &Unknown) -> String {
    format!(
        "{} (no value for {} of calls before, {} after)",
        aspect_name(unknown.aspect),
        percent(unknown.before),
        percent(unknown.after)
    )
}

/// The label of a changed line and what follows it.
fn change_text(change: &Change) -> (&'static str, String) {
    let cleaned = |names: &[String]| list(&names.iter().map(|n| clean(n)).collect::<Vec<_>>());
    match change {
        Change::Version { from, to, .. } if from.is_empty() => {
            ("version", format!("{} is new", cleaned(to)))
        }
        Change::Version {
            from,
            to,
            used_before,
        } => {
            let mark = if *used_before { " (used before)" } else { "" };
            let what = format!("{} to {}{mark}", cleaned(from), cleaned(to));
            ("version", what)
        }
        Change::PluginAdded(name) => ("plugin", format!("{} added", clean(name))),
        Change::PluginRemoved(name) => ("plugin", format!("{} removed", clean(name))),
        Change::PluginUpdated { name, from, to } => (
            "plugin",
            format!("{} {} to {}", clean(name), clean(from), clean(to)),
        ),
        Change::Share {
            aspect,
            name,
            before,
            after,
        } => {
            let label = match aspect {
                Aspect::Projects => "project",
                Aspect::Plugins => "plugin",
                other => aspect_name(*other),
            };
            let shares = format!(
                "{}: {} of calls before, {} after",
                clean(name),
                percent(*before),
                percent(*after)
            );
            (label, shares)
        }
    }
}

fn reason_text(reason: Reason) -> String {
    match reason {
        Reason::FewDays { have } => format!(
            "{}, {} needed",
            count(have as u64, "active day"),
            detect::FULL_DAYS
        ),
        Reason::Chance => "Chance could produce a jump this big".to_string(),
        Reason::OneProject => "Fewer than two projects show it".to_string(),
        Reason::Waves => "The history moves in waves, so different phases of work cannot be told \
                          apart from a jump"
            .to_string(),
        Reason::Unreadable => "Too many responses could not be read".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::Counts;
    use crate::report::samples::{jump, period};

    const CLOSING: &str = "This shows what changed at the same time, not what caused it.";

    fn item(role: Role, metric: Metric, status: Status) -> Item {
        Item {
            number: Number { role, metric },
            status,
            reasons: vec![],
            active_days: 64,
            judged: (status == Status::NoLargeChange)
                .then(|| (date(2026, 10, 8), date(2026, 12, 17))),
            every_project: (status == Status::NoLargeChange).then_some(false),
            jump: None,
        }
    }

    fn with_jump(status: Status, jump: Jump) -> Item {
        Item {
            jump: Some(jump),
            ..item(Role::Main, Metric::CacheWrites, status)
        }
    }

    fn all(status: Status) -> Vec<Item> {
        Number::ALL
            .into_iter()
            .map(|n| item(n.role, n.metric, status))
            .collect()
    }

    fn sample(items: Vec<Item>) -> Report {
        Report {
            period: period(),
            active_days: 64,
            sessions: 212,
            calls: 9412,
            one_project: false,
            items,
            work: None,
            warnings: vec![],
        }
    }

    fn work(before: Option<f64>, after: Option<f64>) -> Option<Work> {
        Some(Work {
            since: date(2026, 12, 14),
            before,
            after,
        })
    }

    /// The report without its two header lines and the blank line.
    fn body(items: Vec<Item>) -> String {
        report(&sample(items))
            .splitn(4, '\n')
            .nth(3)
            .unwrap()
            .to_string()
    }

    fn jump_text(change: impl FnOnce(&mut Jump)) -> String {
        let mut j = jump();
        change(&mut j);
        body(vec![with_jump(Status::Confirmed, j)])
    }

    fn assert_short_lines(text: &str) {
        for line in text.lines() {
            assert!(line.chars().count() <= 80, "{line}");
        }
    }

    #[test]
    fn confirmed_example() {
        use Metric::*;
        use Role::*;
        use Status::{NoLargeChange as Flat, NotEnoughData};
        let mut items = vec![
            with_jump(Status::Confirmed, jump()),
            item(Main, CacheReads, Flat),
            item(Main, Output, Flat),
            item(Main, CallsPerPrompt, Flat),
            item(Main, HourShare, Flat),
            item(Subagent, CacheWrites, Flat),
            item(Subagent, CacheReads, Flat),
            item(Subagent, Output, Flat),
            item(Subagent, CallsPerPrompt, NotEnoughData),
            item(Subagent, HourShare, Flat),
        ];
        items[2].judged = Some((date(2026, 10, 20), date(2026, 12, 2)));
        for number in [2, 4, 9] {
            items[number].every_project = Some(true);
        }
        let mut r = sample(items);
        r.work = work(Some(31.0), Some(58.0));

        assert_eq!(
            report(&r),
            "\
usagedrift: 29 September to 27 December 2026
64 active days, 212 sessions, 9,412 calls

CONFIRMED  Cache writes per call, main session: 1.8 times higher
  since about 13 December (11 to 15 December)
  7,400 before, 13,300 after, over all projects
  With the same model and effort: 1.7 times

  Changed around that day:
    version   2.1.337 to 2.1.346
  Did not change: model, effort, plugins, entry point, projects

  This shows what changed at the same time, not what caused it.

NO RISE OF 2 TIMES OR MORE in any project with at least 15 active days, from
  20 October to 2 December
  Main session: output per call

NO RISE OF 2 TIMES OR MORE over all projects together, from 8 October to
  17 December
  Main session: cache reads per call, calls per prompt
  Subagents: cache writes per call, cache reads per call, output per call
  One project alone can still have risen.

NO CHANGE OF 25 POINTS OR MORE in any project with at least 15 active days, from
  8 October to 17 December
  Main session, subagents: share of cache writes that last 1 hour

NOT ENOUGH DATA
  Subagents: calls per prompt
"
        );
    }

    #[test]
    fn not_confirmed_example() {
        let mut j = jump();
        j.range = (date(2026, 12, 6), date(2026, 12, 13));
        j.after = 13700.0;
        let mut i = with_jump(Status::NotConfirmed, j);
        i.reasons = vec![Reason::FewDays { have: 14 }, Reason::OneProject];

        assert_eq!(
            body(vec![i]),
            "\
NOT CONFIRMED  Cache writes per call, main session: 1.8 times higher
  since about 13 December (6 to 13 December)
  7,400 before, 13,700 after, over all projects
  With the same model and effort: 1.7 times
  Why not confirmed: 14 active days, 60 needed. Fewer than two projects show
  it.

  Changed around that day:
    version   2.1.337 to 2.1.346
  Did not change: model, effort, plugins, entry point, projects

  This shows what changed at the same time, not what caused it.
"
        );
    }

    #[test]
    fn nothing_rose_example() {
        let mut r = sample(all(Status::NoLargeChange));
        r.work = work(Some(31.0), Some(58.0));

        assert_eq!(
            report(&r),
            "\
usagedrift: 29 September to 27 December 2026
64 active days, 212 sessions, 9,412 calls

NO RISE OF 2 TIMES OR MORE in any number over all projects together, from
  8 October to 17 December
  One project alone can still have risen.

  If your limit still runs out faster, there are three explanations left:
    more work      31 prompts per active day before 14 December, 58 since
    other projects work may have moved to projects that use more per call, or
                   only one project rose
    not in these logs, such as another device or how the server counts
"
        );
    }

    #[test]
    fn versions_example() {
        let row = |role, version: &str, sessions, calls, reads, writes, output, hour| VersionRow {
            role,
            version: version.into(),
            sessions,
            counts: Counts {
                calls,
                prompts: 1,
                writes: writes * calls,
                hour_writes: writes * calls * hour / 100,
                reads: reads * calls,
                output: output * calls,
            },
        };
        let rows = [
            row(Role::Main, "2.1.330", 4, 156, 337_000, 8_300, 1_900, 100),
            row(Role::Main, "2.1.337", 6, 173, 303_000, 7_400, 2_000, 85),
            row(Role::Main, "2.1.346", 2, 550, 490_000, 13_700, 2_100, 69),
            row(Role::Subagent, "2.1.346", 1, 2000, 950, 0, 20, 0),
        ];

        assert_eq!(
            versions(period(), &rows, &[]),
            "\
Main session, per call
version  sessions  calls  cache reads  cache writes  output  1 h writes
2.1.330         4    156         337k          8.3k    1.9k        100%
2.1.337         6    173         303k          7.4k    2.0k         85%
2.1.346         2    550         490k         13.7k    2.1k         69%

Subagents, per call
version  sessions  calls  cache reads  cache writes  output  1 h writes
2.1.346         1  2,000          950             0      20           -

These are plain averages, not a test.
"
        );
        assert_eq!(
            versions(period(), &[], &[]),
            "No responses found between 29 September and 27 December 2026.\n"
        );
    }

    const MISSING: (&str, Problem) = ("model", Problem::Missing);
    const BROKEN: (&str, Problem) = ("line", Problem::InvalidJson);

    fn detail(version: Option<&str>, (field, problem): (&str, Problem)) -> UnreadableDetail {
        UnreadableDetail {
            version: version.map(Into::into),
            field: field.into(),
            problem,
            count: 1,
        }
    }

    fn unreadable(details: &[(Option<&str>, (&str, Problem))]) -> String {
        warnings(&[Warning::Unreadable {
            count: 212,
            total: 9412,
            details: details
                .iter()
                .map(|&(version, field)| detail(version, field))
                .collect(),
        }])
    }

    #[test]
    fn unreadable_example() {
        assert_eq!(
            unreadable(&[(Some("2.1.350"), ("usage.output_tokens", Problem::Missing))]),
            "\
warning: 212 of 9,412 responses could not be read, all from version 2.1.350.
         The log format may have changed. Please open an issue so that it can be
         updated: https://github.com/mircea-ene/usagedrift/issues/new
         Include: version 2.1.350, field \"usage.output_tokens\" missing
"
        );
    }

    #[test]
    fn unreadable_entries_of_several_and_unknown_versions() {
        let text = unreadable(&[
            (Some("2.1.349"), MISSING),
            (Some("2.1.350"), MISSING),
            (Some("2.1.350"), BROKEN),
        ]);
        assert!(text.contains("all from versions 2.1.349\n         and 2.1.350.\n"));
        assert!(text.ends_with(
            "\
         Include: version 2.1.349, field \"model\" missing
         Include: version 2.1.350, field \"model\" missing
         Include: version 2.1.350, line is not valid JSON
"
        ));
        assert_short_lines(&text);

        let text = unreadable(&[(None, BROKEN)]);
        assert!(text.contains("all from an unknown version."));
        assert!(text.contains("Include: unknown version, line is not valid JSON\n"));
    }

    #[test]
    fn unreadable_entries_name_their_problem() {
        let output = |problem| (Some("2.1.350"), ("usage.output_tokens", problem));
        let text = unreadable(&Problem::ALL.map(output));
        assert!(
            text.ends_with(
                "\
         Include: version 2.1.350, field \"usage.output_tokens\" missing
         Include: version 2.1.350, field \"usage.output_tokens\" wrong type
         Include: version 2.1.350, field \"usage.output_tokens\" too large
         Include: version 2.1.350, line is not valid JSON
"
            ),
            "{text}"
        );
    }

    #[test]
    fn shared_ids_and_no_warnings() {
        assert_eq!(
            warnings(&[Warning::SharedIds(3)]),
            "warning: 3 responses appear under two sessions and were counted once.\n"
        );
        assert_eq!(warnings(&[]), "");
    }

    #[test]
    fn a_drop_reads_lower() {
        let text = jump_text(|j| {
            j.size = 1.0 / 1.8;
            (j.before, j.after) = (13300.0, 7400.0);
            j.same_setup = SameSetup::Size(1.0 / 1.7);
        });
        assert!(text.contains("main session: 1.8 times lower\n"));
        assert!(text.contains("With the same model and effort: 1.7 times\n"));
    }

    #[test]
    fn a_same_setup_size_in_the_other_direction_says_so() {
        let text = jump_text(|j| j.same_setup = SameSetup::Size(1.0 / 1.2));
        assert!(text.contains("With the same model and effort: 1.2 times lower\n"));
    }

    #[test]
    fn the_share_reads_from_and_to() {
        let mut j = jump();
        (j.size, j.before, j.after) = (-0.31, 1.0, 0.69);
        j.same_setup = SameSetup::Size(-0.3);
        let mut i = with_jump(Status::Confirmed, j);
        i.number.metric = Metric::HourShare;
        let text = body(vec![i]);
        assert!(text.starts_with(
            "CONFIRMED  Share of cache writes that last 1 hour, main session: from 100% to\n  \
             69%\n"
        ));
        assert!(text.contains("  100% before, 69% after, over all projects\n"));
        assert!(text.contains("With the same model and effort: 30 points\n"));
    }

    #[test]
    fn the_mix_line_needs_averages_that_do_not_match_the_size() {
        let line = "  The averages differ from the 1.8 times because they are taken over all\n  \
                    projects, while the jump is measured within each project.\n";
        let with_after = |after| jump_text(|j| j.after = after);
        assert!(!with_after(7400.0 * 1.8 * 1.09).contains("averages differ"));
        assert!(with_after(7400.0 * 1.8 * 1.11).contains(line));
        assert!(with_after(7400.0 * 1.8 / 1.11).contains(line));
        assert!(!jump_text(|j| j.before = 0.0).contains("averages differ"));
    }

    #[test]
    fn the_mix_line_of_the_share_needs_more_than_5_points() {
        let text = |after| {
            let mut j = jump();
            (j.size, j.before, j.after) = (0.3, 0.5, after);
            let mut i = with_jump(Status::Confirmed, j);
            i.number.metric = Metric::HourShare;
            body(vec![i])
        };
        assert!(!text(0.84).contains("averages differ"));
        assert!(text(0.86).contains("The averages differ from the 30 points because"));
    }

    #[test]
    fn same_setup_without_a_size() {
        let text = jump_text(|j| j.same_setup = SameSetup::Inseparable);
        assert!(text.contains(
            "  The model or effort changed at the same time, so the two cannot be separated.\n"
        ));
        let text = jump_text(|j| j.same_setup = SameSetup::UnknownEffort);
        assert!(text.contains(
            "  The effort level is unknown for many calls, so its effect cannot be\n  separated.\n"
        ));
        let text = jump_text(|j| j.same_setup = SameSetup::NotEnoughData);
        assert!(text.contains("  Not enough data to compare the same model and effort.\n"));
    }

    #[test]
    fn no_changes_say_so_if_every_aspect_was_checked() {
        let text = jump_text(|j| {
            j.changes.clear();
            j.unchanged = Aspect::ALL.into();
        });
        assert!(text.contains(
            "\n\n  Nothing else in the logs changed around that day.\n  \
             Did not change: version, model,"
        ));
        assert!(!text.contains("Changed around that day"));

        // The version is in neither list.
        let text = jump_text(|j| j.changes.clear());
        assert!(text.contains("1.7 times\n\n  Did not change: model,"));
        assert!(!text.contains("changed around that day"));
    }

    fn unknown(aspect: Aspect, before: f64, after: f64) -> Unknown {
        Unknown {
            aspect,
            before,
            after,
        }
    }

    #[test]
    fn unknown_effort_and_older_version_example() {
        let text = jump_text(|j| {
            j.changes = vec![Change::Version {
                from: vec!["2.1.346".into()],
                to: vec!["2.1.337".into()],
                used_before: true,
            }];
            j.unchanged = vec![Aspect::Model, Aspect::Plugins, Aspect::Projects];
            j.unknown = vec![unknown(Aspect::Effort, 0.4, 1.0)];
        });
        assert!(
            text.contains(
                "
  With the same model and, where known, the same effort: 1.7 times

  Changed around that day:
    version   2.1.346 to 2.1.337 (used before)
  Did not change: model, plugins, projects
  Unknown: effort (no value for 40% of calls before, 100% after)

"
            ),
            "{text}"
        );
    }

    #[test]
    fn an_unknown_entry_point_leaves_the_same_effort_as_it_is() {
        let text = jump_text(|j| j.unknown = vec![unknown(Aspect::EntryPoint, 0.0, 0.25)]);
        assert!(text.contains("  With the same model and effort: 1.7 times\n"));
        assert!(
            text.contains("  Unknown: entry point (no value for 0% of calls before, 25% after)\n")
        );
    }

    #[test]
    fn several_unknown_aspects_form_one_list() {
        let text = jump_text(|j| {
            j.unknown = vec![
                unknown(Aspect::Effort, 0.4, 1.0),
                unknown(Aspect::EntryPoint, 1.0, 1.0),
            ];
        });
        assert!(
            text.contains(
                "
  Unknown: effort (no value for 40% of calls before, 100% after), entry point
    (no value for 100% of calls before, 100% after)
"
            ),
            "{text}"
        );
        assert_short_lines(&text);
    }

    #[test]
    fn every_kind_of_change() {
        let share = |aspect, name: &str| Change::Share {
            aspect,
            name: name.into(),
            before: 0.1,
            after: 0.36,
        };
        let text = jump_text(|j| {
            j.changes = vec![
                Change::Version {
                    from: vec!["1".into(), "2".into()],
                    to: vec!["3".into()],
                    used_before: false,
                },
                share(Aspect::Model, "opus"),
                share(Aspect::Effort, "high"),
                Change::PluginAdded("a".into()),
                Change::PluginRemoved("b".into()),
                Change::PluginUpdated {
                    name: "c".into(),
                    from: "1.0".into(),
                    to: "1.1".into(),
                },
                share(Aspect::EntryPoint, "cli"),
                share(Aspect::Projects, "app"),
            ];
            j.unchanged.clear();
        });
        assert!(text.contains(
            "  Changed around that day:
    version   1 and 2 to 3
    model     opus: 10% of calls before, 36% after
    effort    high: 10% of calls before, 36% after
    plugin    a added
    plugin    b removed
    plugin    c 1.0 to 1.1
    entry point cli: 10% of calls before, 36% after
    project   app: 10% of calls before, 36% after

"
        ));
        assert!(!text.contains("Did not change"));
    }

    #[test]
    fn three_strongest_unconfirmed_jumps_keep_their_figures() {
        let metrics = [
            Metric::CacheWrites,
            Metric::CacheReads,
            Metric::Output,
            Metric::CallsPerPrompt,
            Metric::HourShare,
        ];
        let items = metrics
            .into_iter()
            .zip([1.0, 5.0, 2.0, 4.0, 3.0])
            .map(|(metric, strength)| {
                let mut j = jump();
                j.strength = strength;
                let mut i = with_jump(Status::NotConfirmed, j);
                i.number.metric = metric;
                i.reasons = vec![Reason::Chance];
                i
            })
            .collect();
        let text = body(items);

        let headings: Vec<_> = text
            .lines()
            .filter(|l| l.starts_with("NOT CONFIRMED"))
            .collect();
        assert_eq!(headings.len(), 3);
        assert!(headings[0].contains("Cache reads"));
        assert!(headings[1].contains("Calls per prompt"));
        assert!(headings[2].contains("Share of cache"));
        assert_eq!(text.matches(CLOSING).count(), 1);
        assert!(text.ends_with(&format!(
            "  {CLOSING}\n\nAlso not confirmed: output per call (main session), \
             cache writes per call (main\n  session)\n"
        )));
        assert_short_lines(&text);
    }

    #[test]
    fn every_reason() {
        let mut i = with_jump(Status::NotConfirmed, jump());
        i.reasons = vec![Reason::Chance, Reason::Waves, Reason::Unreadable];
        let text = body(vec![i]).replace("\n  ", " ");
        assert!(text.contains(
            "Why not confirmed: Chance could produce a jump this big. The history moves in \
             waves, so different phases of work cannot be told apart from a jump. Too many \
             responses could not be read."
        ));
    }

    /// Every number is judged between the same days.
    fn all_judged(every_project: bool) -> Vec<Item> {
        let mut items = all(Status::NoLargeChange);
        for item in &mut items {
            item.every_project = Some(every_project);
        }
        items
    }

    #[test]
    fn no_rise_in_any_number_in_any_project() {
        assert_eq!(
            body(all_judged(true)),
            "\
NO RISE OF 2 TIMES OR MORE in any number, in any project with at least 15 active
  days, from 8 October to 17 December
"
        );
    }

    #[test]
    fn one_project_has_only_one_level() {
        let one_project = |items| {
            let mut r = sample(items);
            r.one_project = true;
            let text = report(&r);
            text.splitn(4, '\n').nth(3).unwrap().to_string()
        };
        for every_project in [true, false] {
            let mut items = all_judged(every_project);
            assert_eq!(
                one_project(items.clone()),
                "NO RISE OF 2 TIMES OR MORE in any number from 8 October to 17 December\n"
            );
            items.drain(1..9);
            assert_eq!(
                one_project(items),
                "\
NO RISE OF 2 TIMES OR MORE from 8 October to 17 December
  Main session: cache writes per call

NO CHANGE OF 25 POINTS OR MORE from 8 October to 17 December
  Subagents: share of cache writes that last 1 hour
"
            );
        }
    }

    #[test]
    fn different_days_stand_below_one_heading_per_level_and_kind() {
        let mut items = all(Status::NoLargeChange);
        let late = (date(2026, 10, 8), date(2026, 12, 20));
        let early = (date(2025, 12, 30), date(2026, 12, 17));
        // The strong level: cache writes and output of both roles, and one share.
        for index in [0, 2, 4, 5, 7] {
            items[index].every_project = Some(true);
        }
        items[0].judged = Some(late);
        items[2].judged = Some(early);
        items[6].judged = Some(late);
        assert_eq!(
            body(items),
            "\
NO RISE OF 2 TIMES OR MORE in any project with at least 15 active days
  From 30 December 2025 to 17 December
    Main session: output per call
  From 8 October to 17 December
    Subagents: cache writes per call, output per call
  From 8 October to 20 December
    Main session: cache writes per call

NO RISE OF 2 TIMES OR MORE over all projects together
  From 8 October to 17 December
    Main session: cache reads per call, calls per prompt
    Subagents: calls per prompt
  From 8 October to 20 December
    Subagents: cache reads per call
  One project alone can still have risen.

NO CHANGE OF 25 POINTS OR MORE in any project with at least 15 active days, from
  8 October to 17 December
  Main session: share of cache writes that last 1 hour

NO CHANGE OF 25 POINTS OR MORE over all projects together, from 8 October to
  17 December
  Subagents: share of cache writes that last 1 hour
  One project alone can still have changed.
"
        );
    }

    #[test]
    fn different_days_of_the_share_and_of_one_project() {
        let mut items = all(Status::NoLargeChange);
        for item in &mut items[5..] {
            item.judged = Some((date(2026, 10, 9), date(2026, 12, 17)));
        }
        let mut r = sample(items);
        r.one_project = true;
        let text = report(&r);
        assert_eq!(
            text.splitn(4, '\n').nth(3).unwrap(),
            "\
NO RISE OF 2 TIMES OR MORE
  From 8 October to 17 December
    Main session: cache writes per call, cache reads per call, output per call,
      calls per prompt
  From 9 October to 17 December
    Subagents: cache writes per call, cache reads per call, output per call,
      calls per prompt

NO CHANGE OF 25 POINTS OR MORE
  From 8 October to 17 December
    Main session: share of cache writes that last 1 hour
  From 9 October to 17 December
    Subagents: share of cache writes that last 1 hour
"
        );
        r.one_project = false;
        assert!(report(&r).ends_with(
            "
NO CHANGE OF 25 POINTS OR MORE over all projects together
  From 8 October to 17 December
    Main session: share of cache writes that last 1 hour
  From 9 October to 17 December
    Subagents: share of cache writes that last 1 hour
  One project alone can still have changed.
"
        ));
    }

    #[test]
    fn one_project_leaves_two_explanations() {
        let mut r = sample(all(Status::NoLargeChange));
        r.one_project = true;
        r.work = work(Some(31.0), Some(58.0));
        assert!(report(&r).ends_with(
            "
  If your limit still runs out faster, there are two explanations left:
    more work      31 prompts per active day before 14 December, 58 since
    not in these logs, such as another device or how the server counts
"
        ));
    }

    #[test]
    fn a_line_break_does_not_split_the_reason_of_an_unreadable_entry() {
        // The first word of the reason alone would still fit on the first line.
        let field = "usage.cache_creation.ephemeral";
        for (problem, reason) in [
            (Problem::TooLarge, "too large"),
            (Problem::WrongType, "wrong type"),
        ] {
            let text = unreadable(&[(Some("2.1.350"), (field, problem))]);
            let include = format!(
                "         Include: version 2.1.350, field \"{field}\"\n                  {reason}\n"
            );
            assert!(text.ends_with(&include), "{text}");
        }
    }

    #[test]
    fn a_one_day_range_shows_no_range() {
        let day = date(2026, 12, 13);
        let text = jump_text(|j| j.range = (day, day));
        assert!(text.contains("  since about 13 December\n"));
    }

    #[test]
    fn days_of_another_year_include_the_year() {
        let mut r = sample(vec![with_jump(
            Status::Confirmed,
            Jump {
                since: date(2026, 1, 2),
                range: (date(2025, 12, 30), date(2026, 1, 3)),
                ..jump()
            },
        )]);
        r.period = Period {
            since: date(2025, 12, 1),
            until: date(2026, 2, 1),
        };
        let text = report(&r);
        assert!(text.starts_with("usagedrift: 1 December 2025 to 1 February 2026\n"));
        assert!(text.contains("since about 2 January (30 December 2025 to 3 January)\n"));
    }

    fn with_work(items: Vec<Item>, w: Option<Work>) -> String {
        let mut r = sample(items);
        r.work = w;
        report(&r)
    }

    const EXPLANATIONS: &str = "three explanations left";
    const PROMPTS: &str =
        "\nPrompts per active day, main session: 31 before 14 December, 58 since\n";

    #[test]
    fn the_explanations_need_a_ruled_out_rise_in_every_number_with_data() {
        let both = work(Some(31.0), Some(58.0));
        let flat = || item(Role::Main, Metric::Output, Status::NoLargeChange);
        let drop = || Jump {
            size: 0.5,
            ..jump()
        };
        let unclear = |metric| item(Role::Main, metric, Status::NotEnoughData);
        let without_data = Item {
            active_days: 0,
            ..unclear(Metric::CacheReads)
        };
        for items in [
            vec![flat()],
            vec![flat(), without_data.clone()],
            vec![flat(), unclear(Metric::HourShare)],
        ] {
            let text = with_work(items, both);
            assert!(text.contains(EXPLANATIONS), "{text}");
            assert!(!text.contains("Prompts per active day"), "{text}");
        }

        let share = item(Role::Main, Metric::HourShare, Status::NoLargeChange);
        for items in [
            vec![share],
            vec![without_data],
            all(Status::NotEnoughData),
            vec![flat(), unclear(Metric::CacheReads)],
            // The report does not say that a rise is ruled out for these.
            vec![flat(), with_jump(Status::Confirmed, drop())],
            vec![flat(), with_jump(Status::NotConfirmed, drop())],
            vec![flat(), with_jump(Status::NotConfirmed, jump())],
        ] {
            let text = with_work(items, both);
            assert!(!text.contains(EXPLANATIONS), "{text}");
            assert!(text.ends_with(PROMPTS), "{text}");
        }
    }

    #[test]
    fn a_rise_named_without_figures_is_still_a_rise() {
        let mut items = vec![item(Role::Main, Metric::Output, Status::NoLargeChange)];
        for strength in [4.0, 3.0, 2.0] {
            let drop = Jump {
                size: 0.5,
                strength,
                ..jump()
            };
            items.push(with_jump(Status::NotConfirmed, drop));
        }
        let rise = Jump {
            strength: 1.0,
            ..jump()
        };
        items.push(with_jump(Status::NotConfirmed, rise));
        let text = with_work(items, work(Some(31.0), Some(58.0)));
        assert!(!text.contains(EXPLANATIONS), "{text}");
    }

    #[test]
    fn work_is_left_out_after_a_confirmed_rise_or_without_both_figures() {
        let has_work = |items, w| with_work(items, w).contains("per active day");
        let rise = vec![with_jump(Status::Confirmed, jump())];
        assert!(!has_work(rise, work(Some(31.0), Some(58.0))));
        for items in [all(Status::NoLargeChange), all(Status::NotEnoughData)] {
            assert!(!has_work(items.clone(), work(None, Some(58.0))));
            assert!(!has_work(items, work(Some(31.0), None)));
        }
    }

    #[test]
    fn a_size_that_rounds_to_no_change_has_no_direction() {
        let text = jump_text(|j| j.same_setup = SameSetup::Size(0.97));
        assert!(text.contains("With the same model and effort: 1.0 times\n"));

        for size in [-0.001, 0.001] {
            let mut j = jump();
            (j.size, j.before, j.after) = (if size < 0.0 { 0.3 } else { -0.3 }, 0.5, 0.8);
            j.same_setup = SameSetup::Size(size);
            let mut i = with_jump(Status::Confirmed, j);
            i.number.metric = Metric::HourShare;
            assert!(body(vec![i]).contains("With the same model and effort: 0 points\n"));
        }
    }

    #[test]
    fn unreadable_entries_of_known_and_unknown_versions_form_one_list() {
        let text = unreadable(&[(Some("1"), MISSING), (None, MISSING), (Some("2"), MISSING)]);
        assert!(
            text.replace("\n         ", " ")
                .contains("all from versions 1, 2 and an unknown version.")
        );
        assert!(text.contains("Include: unknown version, field \"model\" missing\n"));
    }

    #[test]
    fn one_unreadable_response_is_not_all() {
        let text = warnings(&[Warning::Unreadable {
            count: 1,
            total: 9412,
            details: vec![detail(Some("2.1.350"), MISSING)],
        }]);
        assert!(text.starts_with(
            "warning: 1 of 9,412 responses could not be read, from version 2.1.350.\n"
        ));
    }

    #[test]
    fn no_readable_calls() {
        let mut r = sample(all(Status::NotEnoughData));
        r.calls = 0;
        r.warnings = vec![
            Warning::SharedIds(1),
            Warning::Unreadable {
                count: 2,
                total: 2,
                details: vec![],
            },
        ];
        assert_eq!(
            report(&r),
            "No readable responses found between 29 September and 27 December 2026.\n"
        );
    }

    #[test]
    fn a_period_of_one_day_shows_the_day_once() {
        let day = date(2026, 12, 27);
        let mut r = sample(vec![]);
        r.period = Period {
            since: day,
            until: day,
        };
        assert!(report(&r).starts_with("usagedrift: 27 December 2026\n"));
        r.calls = 0;
        assert_eq!(report(&r), "No responses found on 27 December 2026.\n");
    }

    #[test]
    fn no_calls() {
        let mut r = sample(all(Status::NotEnoughData));
        r.calls = 0;
        assert_eq!(
            report(&r),
            "No responses found between 29 September and 27 December 2026.\n"
        );
    }

    #[test]
    fn control_characters_in_names_are_replaced() {
        let text = jump_text(|j| j.changes = vec![Change::PluginAdded("a\u{1b}[2J\nb".into())]);
        assert!(text.contains("plugin    a?[2J?b added\n"));
        let text = jump_text(|j| {
            j.changes = vec![Change::PluginAdded("a\u{202e}b\u{200b}c\u{2028}d".into())]
        });
        assert!(text.contains("plugin    a?b?c?d added\n"));
        let text = unreadable(&[(Some("1\r"), ("a\tb", Problem::Missing))]);
        assert!(text.contains("version 1?, field \"a?b\""));
    }

    #[test]
    fn figures_have_three_significant_digits() {
        for (value, expected) in [
            (0.0, "0"),
            (8.5, "8.50"),
            (12.34, "12.3"),
            (999.96, "1,000"),
            (7400.0, "7,400"),
            (337_421.0, "337,000"),
            (1_234_567.0, "1,230,000"),
        ] {
            assert_eq!(figure(value), expected);
        }
    }

    #[test]
    fn large_ratios_have_thousands_separators() {
        assert_eq!(times(1234.56), "1,234.6 times");
        assert_eq!(times(1.0 / 2000.0), "2,000.0 times");
    }

    #[test]
    fn small_values_are_not_shown_as_zero() {
        for (value, expected) in [(0.0, "0"), (0.2, "<1"), (0.6, "1")] {
            assert_eq!(short(value), expected);
        }
        for (value, expected) in [(0.0, "0"), (0.02, "<0.1"), (0.06, "0.1")] {
            assert_eq!(per_day(value), expected);
        }
    }

    #[test]
    fn the_short_form_of_the_version_table() {
        for (value, expected) in [
            (950.0, "950"),
            (999.6, "1.0k"),
            (8_300.0, "8.3k"),
            (99_960.0, "100k"),
            (337_421.0, "337k"),
            (999_600.0, "1.0M"),
        ] {
            assert_eq!(short(value), expected);
        }
    }

    #[test]
    fn a_day_is_written_without_a_leading_zero() {
        let day: Day = date(2026, 3, 5);
        assert_eq!(full_date(day), "5 March 2026");
    }
}

//! Plain types shared by the parts.

use std::collections::BTreeMap;
use std::ops::AddAssign;

/// A calendar day in the time zone of the system.
pub type Day = jiff::civil::Date;

/// The days a report covers. Both are included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Period {
    pub since: Day,
    pub until: Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Main,
    Subagent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Metric {
    CacheWrites,
    CacheReads,
    Output,
    CallsPerPrompt,
    HourShare,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Number {
    pub role: Role,
    pub metric: Metric,
}

impl Number {
    /// Every number, main session first, in the order of `Metric`.
    pub const ALL: [Number; 10] = [
        number(Role::Main, Metric::CacheWrites),
        number(Role::Main, Metric::CacheReads),
        number(Role::Main, Metric::Output),
        number(Role::Main, Metric::CallsPerPrompt),
        number(Role::Main, Metric::HourShare),
        number(Role::Subagent, Metric::CacheWrites),
        number(Role::Subagent, Metric::CacheReads),
        number(Role::Subagent, Metric::Output),
        number(Role::Subagent, Metric::CallsPerPrompt),
        number(Role::Subagent, Metric::HourShare),
    ];
}

const fn number(role: Role, metric: Metric) -> Number {
    Number { role, metric }
}

/// The main session, or one subagent of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversationId {
    pub session: String,
    pub agent: Option<String>,
}

impl ConversationId {
    pub fn role(&self) -> Role {
        match self.agent {
            Some(_) => Role::Subagent,
            None => Role::Main,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Setup {
    pub version: String,
    pub model: String,
    pub effort: Option<String>,
    pub entry_point: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Counts {
    pub calls: u64,
    pub prompts: u64,
    pub writes: u64,
    pub hour_writes: u64,
    pub reads: u64,
    pub output: u64,
}

impl AddAssign for Counts {
    fn add_assign(&mut self, other: Counts) {
        self.calls += other.calls;
        self.prompts += other.prompts;
        self.writes += other.writes;
        self.hour_writes += other.hour_writes;
        self.reads += other.reads;
        self.output += other.output;
    }
}

/// Why a field of a response could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Problem {
    /// Not there, or `null`.
    Missing,
    WrongType,
    /// A number of tokens that no response can have.
    TooLarge,
    /// The whole line is broken. The field is `line`.
    InvalidJson,
}

impl Problem {
    pub const ALL: [Problem; 4] = [
        Problem::Missing,
        Problem::WrongType,
        Problem::TooLarge,
        Problem::InvalidJson,
    ];

    /// The name in the store and in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Problem::Missing => "missing",
            Problem::WrongType => "wrong_type",
            Problem::TooLarge => "too_large",
            Problem::InvalidJson => "invalid_json",
        }
    }

    pub fn from_name(name: &str) -> Option<Problem> {
        Problem::ALL
            .into_iter()
            .find(|problem| problem.name() == name)
    }
}

/// Responses that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Unreadable {
    pub day: Day,
    pub version: Option<String>,
    pub field: String,
    pub problem: Problem,
    pub count: u64,
}

/// The stored totals of one conversation on one day with one setup.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Row {
    pub id: ConversationId,
    pub day: Day,
    pub project: i64,
    pub setup: Setup,
    pub counts: Counts,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginSeen {
    pub day: Day,
    pub session: String,
    pub plugin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginVersion {
    pub day: Day,
    pub plugin: String,
    pub version: Option<String>,
}

/// Everything the store holds about a period.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Data {
    pub rows: Vec<Row>,
    pub unreadable: Vec<Unreadable>,
    pub project_names: BTreeMap<i64, String>,
    /// Taken from the whole history, not only the period.
    pub version_first_day: BTreeMap<String, Day>,
    pub plugins_seen: Vec<PluginSeen>,
    pub plugin_versions: Vec<PluginVersion>,
}

impl Data {
    pub fn calls(&self) -> u64 {
        self.rows.iter().map(|row| row.counts.calls).sum()
    }

    /// Responses that could not be read.
    pub fn unreadable_count(&self) -> u64 {
        self.unreadable.iter().map(|entry| entry.count).sum()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_numbers_are_different_and_start_with_main_cache_writes() {
        assert_eq!(Number::ALL.iter().collect::<HashSet<_>>().len(), 10);
        assert_eq!(
            Number::ALL[0],
            Number {
                role: Role::Main,
                metric: Metric::CacheWrites
            }
        );
    }

    #[test]
    fn conversation_with_an_agent_is_a_subagent() {
        let mut id = ConversationId {
            session: "s".into(),
            agent: Some("a".into()),
        };
        assert_eq!(id.role(), Role::Subagent);
        id.agent = None;
        assert_eq!(id.role(), Role::Main);
    }

    #[test]
    fn adding_counts_adds_every_field() {
        let mut sum = Counts {
            calls: 1,
            prompts: 2,
            writes: 3,
            hour_writes: 4,
            reads: 5,
            output: 6,
        };
        sum += Counts {
            calls: 10,
            prompts: 20,
            writes: 30,
            hour_writes: 40,
            reads: 50,
            output: 60,
        };
        assert_eq!(
            sum,
            Counts {
                calls: 11,
                prompts: 22,
                writes: 33,
                hour_writes: 44,
                reads: 55,
                output: 66,
            }
        );
    }
}

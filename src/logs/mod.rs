//! Finds log files, removes duplicates and builds conversations.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use jiff::tz::TimeZone;

use crate::Error;
use crate::model::{ConversationId, Counts, Day, Setup, Unreadable};

pub mod entry;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub day: Day,
    pub cwd: PathBuf,
    pub setup: Setup,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Conversation {
    pub id: ConversationId,
    pub totals: BTreeMap<Key, Counts>,
    pub plugins: BTreeSet<(Day, String)>,
    pub unreadable: Vec<Unreadable>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scan {
    /// Sorted by id.
    pub conversations: Vec<Conversation>,
    pub installed: Vec<(String, Option<String>)>,
    pub shared_ids: u64,
}

/// Where and how to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
    pub dirs: &'a [PathBuf],
    pub installed_plugins: Option<&'a Path>,
    pub time_zone: &'a TimeZone,
    pub today: Day,
}

pub fn scan(source: &Source, stored_sessions: &HashSet<String>) -> Result<Scan, Error> {
    todo!()
}

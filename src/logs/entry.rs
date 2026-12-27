//! One log line to one `Entry`.

use std::path::PathBuf;

use jiff::Timestamp;

use crate::model::{ConversationId, Setup};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Response {
    pub message_id: String,
    pub id: ConversationId,
    pub time: Timestamp,
    pub cwd: PathBuf,
    pub setup: Setup,
    pub writes: u64,
    pub hour_writes: u64,
    pub reads: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Prompt {
    pub entry_id: String,
    pub session: String,
    pub time: Timestamp,
}

/// A response that could not be read, with what is still known about it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BadResponse {
    pub id: Option<ConversationId>,
    pub message_id: Option<String>,
    pub time: Option<Timestamp>,
    pub version: Option<String>,
    pub field: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Entry {
    Response(Response),
    Prompt(Prompt),
    Bad(BadResponse),
    Other,
    Plugins {
        session: String,
        time: Timestamp,
        names: Vec<String>,
    },
}

pub fn parse(line: &[u8]) -> Entry {
    todo!()
}

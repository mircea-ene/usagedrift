//! usagedrift finds the day a Claude Code usage number changed.

// Removed in Task 17.
#![allow(dead_code, unused_variables)]

use std::path::PathBuf;

pub mod cli;
pub mod context;
pub mod detect;
pub mod logs;
pub mod model;
pub mod project;
pub mod report;
pub mod series;
pub mod store;
pub mod versions;

/// Everything that makes a command fail.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot access {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the log folder {} does not exist", .0.display())]
    NoLogFolder(PathBuf),
    #[error("cannot find your home folder")]
    NoHome,
    #[error("cannot use the store: {0}")]
    Store(#[from] rusqlite::Error),
    #[error("the store is in use by another run of usagedrift; try again")]
    StoreBusy,
    #[error(
        "the store has format {found}, but this version of usagedrift only knows format {known}; please update usagedrift"
    )]
    NewerStore { found: i64, known: i64 },
    #[error(
        "{}: This file is not a usagedrift store. Choose another one with --store.", .0.display()
    )]
    NotAStore(PathBuf),
}

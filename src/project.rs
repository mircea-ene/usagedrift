//! Working folder to project.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
}

pub fn resolve(cwd: &Path) -> Project {
    todo!()
}

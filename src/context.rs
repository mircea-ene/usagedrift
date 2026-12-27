//! What changed around a day.

use crate::model::{Data, Day, Number};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Aspect {
    Version,
    Model,
    Effort,
    Plugins,
    EntryPoint,
    Projects,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Version {
        from: Vec<String>,
        to: Vec<String>,
    },
    PluginAdded(String),
    PluginRemoved(String),
    PluginUpdated {
        name: String,
        from: String,
        to: String,
    },
    Share {
        aspect: Aspect,
        name: String,
        before: f64,
        after: f64,
    },
}

/// The size of the jump with the same model and effort.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SameSetup {
    /// On the test scale.
    Size(f64),
    Inseparable,
    NotEnoughData,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Changes {
    pub changes: Vec<Change>,
    pub unchanged: Vec<Aspect>,
    pub same_setup: SameSetup,
}

pub fn changes(data: &Data, number: Number, first_after: Day, range: (Day, Day)) -> Changes {
    todo!()
}

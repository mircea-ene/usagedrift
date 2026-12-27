//! Made-up values for the tests of both outputs.

use jiff::civil::date;

use super::Jump;
use crate::context::{Aspect, Change, SameSetup};
use crate::model::Period;

pub fn period() -> Period {
    Period {
        since: date(2026, 9, 29),
        until: date(2026, 12, 27),
    }
}

pub fn jump() -> Jump {
    Jump {
        since: date(2026, 12, 13),
        range: (date(2026, 12, 11), date(2026, 12, 15)),
        size: 1.8,
        strength: 9.0,
        before: 7400.0,
        after: 13300.0,
        same_setup: SameSetup::Size(1.7),
        changes: vec![Change::Version {
            from: vec!["2.1.337".into()],
            to: vec!["2.1.346".into()],
            used_before: false,
        }],
        unchanged: vec![
            Aspect::Model,
            Aspect::Effort,
            Aspect::Plugins,
            Aspect::EntryPoint,
            Aspect::Projects,
        ],
        unknown: vec![],
    }
}

//! The SQLite file: schema, opening and sync.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::Connection;

use crate::Error;
use crate::logs::Scan;
use crate::model::Day;

mod query;

#[derive(Debug)]
pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(file: &Path) -> Result<Store, Error> {
        todo!()
    }

    pub fn sessions(&self) -> Result<HashSet<String>, Error> {
        todo!()
    }

    pub fn sync(&mut self, scan: &Scan, today: Day) -> Result<(), Error> {
        todo!()
    }
}

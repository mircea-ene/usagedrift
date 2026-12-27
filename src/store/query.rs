//! Reading a period from the store.

use super::Store;
use crate::Error;
use crate::model::{Data, Period};

impl Store {
    pub fn load(&self, period: Period) -> Result<Data, Error> {
        todo!()
    }
}

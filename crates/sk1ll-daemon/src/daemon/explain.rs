use super::*;

use crate::error::{Error, Result};
use crate::local_api::{ExplainQuery, Explanation};

impl Daemon {
    /// A reader: no engine mutex.
    pub(crate) fn explain(&self, _q: &ExplainQuery) -> Result<Explanation> {
        Err(Error::BadRequest("not implemented".into()))
    }
}

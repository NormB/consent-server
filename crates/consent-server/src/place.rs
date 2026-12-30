// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Where something is in the journal, for whatever leaves the database.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::Error;

/// A place in the journal. After a restore a journal goes on from an entry from which another one
/// went on too, so a number alone is a place in each of them. The epoch says in which one: a new
/// one begins before the first entry after a restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Place {
    epoch: String,
    number: u64,
}

impl Place {
    pub(crate) const fn new(epoch: String, number: u64) -> Self {
        Self { epoch, number }
    }

    /// The place of an entry of this journal.
    pub(crate) fn of(db: &Connection, number: u64) -> Result<Self, Error> {
        let sql = "SELECT id FROM epoch WHERE since <= ?1 ORDER BY since DESC LIMIT 1";
        let epoch = db.prepare_cached(sql)?.query_row([number], |row| row.get(0))?;
        Ok(Self { epoch, number })
    }

    /// The number of this entry in the journal of this database. `None` if it is not one of it: then
    /// it comes from after the copy that this database is, or from another journal.
    pub(crate) fn find(&self, db: &Connection) -> Result<Option<u64>, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM epoch e WHERE e.id = ?1 AND ?2 >= e.since
            AND ?2 < coalesce((SELECT min(n.since) FROM epoch n WHERE n.since > e.since),
                (SELECT coalesce(max(seq), 0) + 1 FROM event)))";
        let is_here = db
            .prepare_cached(sql)?
            .query_row(params![self.epoch, self.number], |row| row.get::<_, bool>(0))?;
        Ok(is_here.then_some(self.number))
    }

    /// Always as long, so that one can be written over another in one piece.
    pub(crate) fn to_text(&self) -> String {
        format!("{} {:020}", self.epoch, self.number)
    }

    pub(crate) fn read(text: &str) -> Option<Self> {
        let (epoch, number) = text.split_once(' ')?;
        Some(Self { epoch: epoch.to_owned(), number: number.parse().ok()? })
    }
}

/// A table of this database can keep a place of another journal, as its text.
impl FromSql for Place {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::read(value.as_str()?).ok_or(FromSqlError::InvalidType)
    }
}

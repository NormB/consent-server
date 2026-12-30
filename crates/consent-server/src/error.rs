// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use std::fmt;
use std::io;
use std::path::Path;

use serde_json::Value;

/// Why the program cannot start or go on. The text is for the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// An error of the file `path`.
    pub(crate) fn file(path: &Path) -> impl Fn(io::Error) -> Self {
        let path = path.display().to_string();
        move |error| Self(format!("{path}: {error}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self(format!("database: {error}"))
    }
}

/// Why a request is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) status: u16,
    /// A fixed name, for programs.
    pub(crate) code: &'static str,
    pub(crate) detail: String,
    /// What a good request would have got, if a stop was filed beside the refusal.
    pub(crate) filed: Option<Value>,
}

impl Refusal {
    pub(crate) fn new(status: u16, code: &'static str, detail: impl Into<String>) -> Self {
        Self { status, code, detail: detail.into(), filed: None }
    }

    /// The same refusal beside a stop that was filed. `filed` is the answer of a good request, so
    /// nobody has to guess whom the stop reached.
    pub(crate) fn beside(mut self, what: &str, filed: Value) -> Self {
        self.detail.push_str(". ");
        self.detail.push_str(what);
        if filed["reached"] == "conversation" {
            self.detail.push_str(
                ". It reaches only this call: for all calls, say it again on the line of a call \
                 that is still on file, or tell the operator",
            );
        }
        self.filed = Some(filed);
        self
    }
}

/// The storage failed: what is on the disk is not known, so the service stops
/// saying yes.
impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        eprintln!("consent-server: {error}");
        Self::new(500, "storage-failed", "the storage of the server failed")
    }
}

impl From<rusqlite::Error> for Refusal {
    fn from(error: rusqlite::Error) -> Self {
        Error::from(error).into()
    }
}

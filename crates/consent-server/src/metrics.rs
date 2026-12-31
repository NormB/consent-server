// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Numbers about the server for its operator, in the text format of
//! [Prometheus](https://prometheus.io/docs/instrumenting/exposition_formats/). No person, no
//! number, no call and no name of a program is in them.

use std::collections::BTreeMap;
use std::fmt::{Display, Write as _};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use serde_json::Value;

use crate::store::NotReady;
use crate::tls::Ends;

/// How often something with one of our own words came.
#[derive(Debug, Default)]
struct Words(Mutex<BTreeMap<String, u64>>);

impl Words {
    fn add(&self, word: &str) {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(word) {
            *count += 1;
        } else {
            counts.insert(word.to_owned(), 1);
        }
    }

    fn lines(&self, label: &str) -> Vec<(String, String)> {
        let counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let line =
            |(word, count): (&String, &u64)| (format!("{{{label}=\"{word}\"}}"), count.to_string());
        counts.iter().map(line).collect()
    }
}

/// What the server has answered since its start, and until when its certificates are good.
#[derive(Debug, Default)]
pub(crate) struct Numbers {
    yes: AtomicU64,
    no: AtomicU64,
    reasons: Words,
    refusals: Words,
    read_errors: AtomicU64,
    ends: Mutex<Ends>,
}

/// What waits in the database.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) disputes: u64,
    pub(crate) holds: u64,
    /// Since when the oldest of both is there, in milliseconds since 1970.
    pub(crate) oldest: Option<u64>,
    /// Calls that are to be deleted, and that something keeps.
    pub(crate) deletions: u64,
    /// Stops that are in the database alone.
    pub(crate) uncopied: u64,
    /// Deletions and erasures that the recorder of the call has not confirmed, and those of which
    /// nobody knows who recorded them.
    pub(crate) unconfirmed: u64,
    pub(crate) unrecorded: u64,
}

impl Numbers {
    /// An answer to "may I?".
    pub(crate) fn count(&self, answer: &Value) {
        if answer["allow"] == true {
            self.yes.fetch_add(1, Relaxed);
            return;
        }
        self.no.fetch_add(1, Relaxed);
        let reasons = answer["reasons"].as_array().into_iter().flatten();
        let mut words: Vec<_> = reasons.filter_map(|one| one["code"].as_str()).collect();
        // Each line of a call can have the same one.
        words.sort_unstable();
        words.dedup();
        for word in words {
            self.reasons.add(word);
        }
    }

    pub(crate) fn refuse(&self, code: &str) {
        self.refusals.add(code);
    }

    pub(crate) fn set_ends(&self, ends: Ends) {
        *self.ends.lock().unwrap_or_else(PoisonError::into_inner) = ends;
    }

    pub(crate) fn ends(&self) -> Ends {
        self.ends.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The text, with `None` for what waits if it cannot be read.
    pub(crate) fn text(&self, not_ready: Option<NotReady>, waiting: Option<Waiting>) -> String {
        if waiting.is_none() {
            self.read_errors.fetch_add(1, Relaxed);
        }
        let mut text = Text::default();
        let version = (format!("{{version=\"{}\"}}", env!("CARGO_PKG_VERSION")), "1".to_owned());
        text.metric("build_info", "gauge", "The version of the program.", &[version]);
        let reasons = NotReady::ALL.map(|why| {
            let is_so = u8::from(not_ready == Some(why));
            (format!("{{reason=\"{}\"}}", why.word()), is_so.to_string())
        });
        text.metric("not_ready", "gauge", "1 if every answer is no, by the reason.", &reasons);
        let answers = [("yes", &self.yes), ("no", &self.no)].map(|(word, count)| {
            (format!("{{answer=\"{word}\"}}"), count.load(Relaxed).to_string())
        });
        let help = "Answers to the question whether something is allowed.";
        text.metric("answers_total", "counter", help, &answers);
        let help = "Answers no, by each reason that they have.";
        text.metric("no_reasons_total", "counter", help, &self.reasons.lines("reason"));
        let help = "Requests that were refused, by the code of the error.";
        text.metric("refusals_total", "counter", help, &self.refusals.lines("code"));
        if let Some(waiting) = waiting {
            text.one(
                "open_disputes",
                "gauge",
                "Disputes that staff have to close.",
                waiting.disputes,
            );
            text.one("holds", "gauge", "Calls on hold.", waiting.holds);
            let help =
                "Since when the oldest open dispute or hold is there, in seconds since 1970, or 0.";
            let oldest = waiting.oldest.unwrap_or_default() / 1000;
            text.one("oldest_hold_timestamp_seconds", "gauge", help, oldest);
            let help = "Calls that somebody wants deleted, and that something keeps.";
            text.one("deletions_waiting", "gauge", help, waiting.deletions);
            let help = "Stops that are in the database and not in the stop log.";
            text.one("stops_not_copied", "gauge", help, waiting.uncopied);
            let help = "Deletions and erasures of calls that nobody has confirmed for the files, by \
                        whether it is known who has these.";
            let counts = [("yes", waiting.unconfirmed), ("no", waiting.unrecorded)];
            let counts = counts.map(|(word, n)| (format!("{{named=\"{word}\"}}"), n.to_string()));
            text.metric("recordings_unconfirmed", "gauge", help, &counts);
        }
        let help = "Attempts to read these numbers from the database that failed.";
        text.one("metrics_read_errors_total", "counter", help, self.read_errors.load(Relaxed));
        let line =
            |(kind, end): &(&str, u64)| (format!("{{certificate=\"{kind}\"}}"), end.to_string());
        let ends: Vec<_> = self.ends().iter().map(line).collect();
        if !ends.is_empty() {
            let help =
                "When a certificate of the server or one of its chain ends, in seconds since 1970.";
            text.metric("tls_certificate_end_timestamp_seconds", "gauge", help, &ends);
        }
        text.0
    }
}

/// One metric after the other.
#[derive(Default)]
struct Text(String);

impl Text {
    fn metric(&mut self, name: &str, kind: &str, help: &str, lines: &[(String, String)]) {
        // Writing to a string does not fail.
        let _ = writeln!(self.0, "# HELP consent_{name} {help}\n# TYPE consent_{name} {kind}");
        for (labels, value) in lines {
            let _ = writeln!(self.0, "consent_{name}{labels} {value}");
        }
    }

    fn one(&mut self, name: &str, kind: &str, help: &str, value: impl Display) {
        self.metric(name, kind, help, &[(String::new(), value.to_string())]);
    }
}

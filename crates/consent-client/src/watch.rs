// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Tells the program that keeps recordings what has to happen with them. The list of the server is a
//! hint: before a file goes, the server is asked about this call. In doubt nothing goes.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread;
use std::time::Duration;

use consent_client::{Client, Error, boot_time};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Between two looks at the list.
const PAUSE: Duration = Duration::from_secs(5);
/// What could not be done is tried again after this time.
const AGAIN: Duration = Duration::from_secs(60);
/// How often it is looked at whether the program has to end.
const STEP: Duration = Duration::from_millis(100);

pub(crate) struct Options {
    /// The name that the server has to have.
    pub(crate) server: String,
    pub(crate) recorder: String,
    pub(crate) purpose: String,
    pub(crate) state: PathBuf,
    pub(crate) from_start: bool,
    /// The epoch after a restore of the server at which somebody has looked: the list may be read from
    /// its beginning.
    pub(crate) after_restore: Option<String>,
    pub(crate) once: bool,
    pub(crate) on_erased: Option<PathBuf>,
    pub(crate) command: Vec<OsString>,
}

/// What is kept from one run to the next.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    /// The furthest place in the journal that the server has shown.
    seen: Option<Position>,
    /// How far the list was read.
    next: Option<String>,
    /// What is not done yet, by the session.
    waiting: BTreeMap<String, Task>,
}

/// Where the journal of the server is. A new epoch begins with each restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Position {
    epoch: String,
    seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    state: String,
    place: String,
    /// After an erasure nobody here can do, the other command was told to look at the call.
    #[serde(default)]
    is_checked: bool,
}

struct Watch<'a> {
    client: &'a Client,
    options: &'a Options,
    state: State,
    /// When each one that failed is tried again.
    later: BTreeMap<String, Duration>,
}

/// The name that a server gives a call. It becomes an argument of a command and part of an address.
fn is_session(name: &str) -> bool {
    let is_good = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    name.strip_prefix("ses_").is_some_and(|rest| rest.len() == 22 && rest.bytes().all(is_good))
}

fn log(text: &str) {
    eprintln!("consent-client: {text}");
}

/// For a part of an address.
fn escaped(text: &str) -> String {
    let is_plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-_.~:".contains(byte);
    text.bytes()
        .map(|byte| if is_plain(&byte) { char::from(byte).into() } else { format!("%{byte:02X}") })
        .collect()
}

/// Whether the server says now that the files of this call have to go.
fn is_to_go(answer: &Value, server: &str, seen: &Position) -> bool {
    answer["state"] == "deleted" && is_sure(answer, server, seen)
}

/// Whether this answer comes from the server with this name, knows all that it has shown before, and
/// says that nothing keeps the call.
fn is_sure(answer: &Value, server: &str, seen: &Position) -> bool {
    let is_held = !matches!(answer["held"], Value::Null | Value::Bool(false));
    let is_as_new =
        Position::of(answer).is_some_and(|now| now.epoch == seen.epoch && now.seq >= seen.seq);
    answer["server"] == server && is_as_new && !is_held
}

impl Position {
    fn of(answer: &Value) -> Option<Self> {
        Self::deserialize(&answer["position"]).ok()
    }
}

impl State {
    fn read(path: &Path) -> Result<Self, String> {
        let of_file = |error: String| format!("{}: {error}", path.display());
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| of_file(error.to_string())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(of_file(error.to_string())),
        }
    }

    /// Writes it beside the old one, and then puts it in its place.
    fn write(&self, path: &Path) -> Result<(), String> {
        let mut new = path.as_os_str().to_owned();
        new.push(".new");
        let new = PathBuf::from(new);
        let write = || -> std::io::Result<()> {
            let mut options = OpenOptions::new();
            let mut file =
                options.write(true).create(true).truncate(true).mode(0o600).open(&new)?;
            file.write_all(json!(self).to_string().as_bytes())?;
            file.sync_all()?;
            fs::rename(&new, path)?;
            let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty());
            fs::File::open(folder.unwrap_or(Path::new(".")))?.sync_all()
        };
        write().map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Takes one page of the list of the server with this name. Returns whether there is more. If a
    /// restore came in between, it is taken only if somebody has `looked` at this epoch.
    fn take(&mut self, page: &Value, name: &str, looked: Option<&str>) -> Result<bool, String> {
        let server = page["server"].as_str().ok_or("the server does not say its name")?;
        if name != server {
            return Err(format!(
                "this is the server {server:?}, and --server says {name:?}. Nothing is done at its word"
            ));
        }
        let now = Position::of(page).ok_or("the list is not whole")?;
        match &self.seen {
            Some(seen) if seen.epoch != now.epoch => {
                if looked != Some(&now.epoch) {
                    return Err(format!(
                        "the database of the server was restored, or it is another one. Nothing is \
                         done until somebody has looked and starts this with --after-restore={}",
                        now.epoch
                    ));
                }
                // The list says all of it anew.
                self.waiting.clear();
            }
            Some(seen) if seen.seq > now.seq => {
                return Err(format!(
                    "the server is at entry {} of its journal, and it was at {} before: it is an \
                     older copy. Nothing is done at its word",
                    now.seq, seen.seq
                ));
            }
            _ => {}
        }
        self.seen = Some(now);
        for one in page["changes"].as_array().ok_or("the list is not whole")? {
            let text = |name: &str| one[name].as_str().unwrap_or_default().to_owned();
            let (session, state, place) = (text("session"), text("state"), text("place"));
            if !is_session(&session) {
                log("the list has a name that is none of a call, and it is left out");
                continue;
            }
            self.waiting.insert(session, Task { state, place, is_checked: false });
        }
        self.next = Some(page["next"].as_str().ok_or("the list is not whole")?.to_owned());
        Ok(page["more"] == true)
    }
}

impl Watch<'_> {
    /// Reads what is new in the list.
    fn look(&mut self) -> Result<(), Failed> {
        loop {
            let recorder = escaped(&self.options.recorder);
            let mut path = format!("/v1/recordings/changes?recorder={recorder}");
            if let Some(next) = &self.state.next {
                path.push_str("&after=");
                path.push_str(&escaped(next));
            }
            let page = self.client.request("GET", &path, &Value::Null)?;
            if !self.client.takes(&page) {
                return Err(Failed::ForGood("the server is one for tests".to_owned()));
            }
            let taken =
                self.state.take(&page, &self.options.server, self.options.after_restore.as_deref());
            let has_more = taken.map_err(Failed::ForGood)?;
            self.state.write(&self.options.state).map_err(Failed::ForGood)?;
            if !has_more {
                return Ok(());
            }
        }
    }

    /// Does what waits, but for what failed a short time ago.
    fn work(&mut self, ends: &AtomicBool) -> Result<(), Failed> {
        let now = boot_time();
        self.later.retain(|_, at| *at > now);
        let tasks: Vec<_> = self
            .state
            .waiting
            .iter()
            .filter(|(session, _)| !self.later.contains_key(*session))
            .map(|(session, task)| (session.clone(), task.clone()))
            .collect();
        for (session, task) in tasks {
            if ends.load(SeqCst) {
                break;
            }
            let done = match task.state.as_str() {
                "deleted" => self.delete(&session, &task),
                "erased" => self.erased(&session, &task),
                "held" | "check" => self.tell(&task.state, &session),
                // A later server can know more. Nothing goes for a word that is not known here.
                other => Err(format!("the word {other:?} is not known")),
            };
            match done {
                Ok(true) => _ = self.state.waiting.remove(&session),
                Ok(false) => _ = self.later.insert(session, now + AGAIN),
                Err(why) => {
                    log(&format!("{session}: {why}. It is tried again"));
                    self.later.insert(session, now + AGAIN);
                }
            }
            self.state.write(&self.options.state).map_err(Failed::ForGood)?;
        }
        Ok(())
    }

    fn agreed(&self, session: &str) -> Result<Value, String> {
        let path = format!("/v1/sessions/{session}/agreed");
        let body = json!({"purpose": self.options.purpose});
        let answer = self.client.request("POST", &path, &body).map_err(|e| e.to_string())?;
        if self.client.takes(&answer) { Ok(answer) } else { Err("a server for tests".to_owned()) }
    }

    /// The files of this call go, if the server says so once more.
    fn delete(&self, session: &str, task: &Task) -> Result<bool, String> {
        let answer = self.agreed(session)?;
        let is_sure = |seen| is_to_go(&answer, &self.options.server, seen);
        if !self.state.seen.as_ref().is_some_and(is_sure) {
            return Err("the server does not say any more that it has to go".to_owned());
        }
        self.tell("deleted", session)?;
        self.confirm("deleted", session, task)
    }

    /// Somebody in this call was erased. What that means for the file is not decided here.
    fn erased(&mut self, session: &str, task: &Task) -> Result<bool, String> {
        if let Some(program) = &self.options.on_erased {
            let answer = self.agreed(session)?;
            let is_sure = |seen| is_sure(&answer, &self.options.server, seen);
            if !self.state.seen.as_ref().is_some_and(is_sure) || !answer["erased"].is_array() {
                return Err("the server does not say any more who was erased".to_owned());
            }
            let text = json!({
                "session": session, "state": answer["state"], "intervals": answer["intervals"],
                "erased": answer["erased"],
            });
            self.run(Command::new(program).arg(session), Some(&text))?;
            return self.confirm("erased", session, task);
        }
        if !task.is_checked {
            // Somebody else in it can have said no since.
            self.tell("check", session)?;
            log(&format!(
                "{session}: somebody in it was erased. Look at the file, and then tell the server"
            ));
            if let Some(task) = self.state.waiting.get_mut(session) {
                task.is_checked = true;
            }
        }
        Ok(false)
    }

    fn tell(&self, word: &str, session: &str) -> Result<bool, String> {
        let [program, arguments @ ..] = &self.options.command[..] else {
            return Err("there is no command".to_owned());
        };
        self.run(Command::new(program).args(arguments).args([word, session]), None)
    }

    fn run(&self, command: &mut Command, input: Option<&Value>) -> Result<bool, String> {
        let input_of = if input.is_some() { Stdio::piped() } else { Stdio::null() };
        let command = command.env("CONSENT_SERVER", &self.options.server).stdin(input_of);
        let failed = |error: std::io::Error| format!("the command: {error}");
        let mut child = command.spawn().map_err(failed)?;
        if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
            // Whoever does not read it says by its status whether it is done.
            let _ = pipe.write_all(input.to_string().as_bytes());
        }
        let status = child.wait().map_err(failed)?;
        if status.success() { Ok(true) } else { Err(format!("the command ended with {status}")) }
    }

    fn confirm(&self, what: &str, session: &str, task: &Task) -> Result<bool, String> {
        let path = format!("/v1/recordings/{session}/done");
        let body = json!({"what": what, "place": task.place});
        match self.client.request("POST", &path, &body) {
            Ok(_) => Ok(true),
            // Something came in between, and the list has it once more.
            Err(Error::Refused { code, .. }) if code == "changed" => Ok(true),
            Err(error) => Err(format!("it is done, and the server did not take that: {error}")),
        }
    }
}

enum Failed {
    /// It can be better at the next try.
    ForNow(Error),
    ForGood(String),
}

impl From<Error> for Failed {
    fn from(error: Error) -> Self {
        match &error {
            Error::Refused { status: 503, .. } | Error::NoAnswer(_) => Self::ForNow(error),
            Error::Refused { code, .. } if code == "not-found" => Self::ForGood(
                "the server has no list for recorders: it has to be 0.5 or later".to_owned(),
            ),
            _ => Self::ForGood(error.to_string()),
        }
    }
}

/// Watches until it is told to end, or looks once. Then what is left is an error.
pub(crate) fn run(client: &Client, options: &Options, ends: &AtomicBool) -> Result<(), String> {
    let mut state = State::read(&options.state)?;
    if options.from_start {
        state.next = None;
    }
    let mut watch = Watch { client, options, state, later: BTreeMap::new() };
    loop {
        match watch.look().and_then(|()| watch.work(ends)) {
            Ok(()) => {}
            Err(Failed::ForNow(error)) if !options.once => log(&error.to_string()),
            Err(Failed::ForNow(error)) => return Err(error.to_string()),
            Err(Failed::ForGood(text)) => return Err(text),
        }
        if options.once {
            let left = watch.state.waiting.len();
            return if left == 0 { Ok(()) } else { Err(format!("{left} calls are not done")) };
        }
        let until = boot_time() + PAUSE;
        while boot_time() < until {
            if ends.load(SeqCst) {
                return Ok(());
            }
            thread::sleep(STEP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "ses_v1o8Qx6gp1dJtmX_SCHl7Q";

    fn page(server: &str, state: &str, (epoch, seq): (&str, u64)) -> Value {
        json!({
            "server": server, "more": false, "next": format!("{epoch}:7:{SESSION}"),
            "position": {"epoch": epoch, "seq": seq},
            "changes": [
                {"session": SESSION, "state": state, "place": format!("{epoch}:7:{SESSION}")},
            ],
        })
    }

    /// Each of these alone keeps the file.
    #[test]
    fn a_file_goes_only_if_the_same_server_says_so_now() {
        let good = json!({
            "state": "deleted", "server": "main", "position": {"epoch": "epo", "seq": 9},
            "intervals": [],
        });
        let seen = Position { epoch: "epo".to_owned(), seq: 9 };
        assert!(is_to_go(&good, "main", &seen));
        for (name, value) in [
            ("state", json!("ok")),
            ("state", json!("not-ready")),
            ("state", json!("disputed")),
            ("server", json!("copy")),
            ("server", Value::Null),
            ("position", json!({"epoch": "new", "seq": 9})),
            ("position", json!({"epoch": "epo", "seq": 8})),
            ("position", Value::Null),
            ("held", json!(true)),
            ("held", json!("legal-hold")),
        ] {
            let mut answer = good.clone();
            answer[name] = value;
            assert!(!is_to_go(&answer, "main", &seen), "{answer}");
        }
    }

    /// The first answer has no say in which server it is.
    #[test]
    fn a_list_of_another_server_is_not_taken() {
        let mut state = State::default();
        assert!(state.take(&page("copy", "deleted", ("epo", 9)), "main", Some("epo")).is_err());
        assert_eq!(state, State::default());
        assert_eq!(state.take(&page("main", "deleted", ("epo", 9)), "main", None), Ok(false));
        assert_eq!(state.waiting.len(), 1);
    }

    #[test]
    fn a_list_of_an_older_copy_is_not_taken() {
        let mut state = State::default();
        state.take(&page("main", "check", ("epo", 9)), "main", None).expect("taken");
        let before = state.clone();
        assert!(state.take(&page("main", "deleted", ("epo", 8)), "main", Some("epo")).is_err());
        assert_eq!(state, before);
        state.take(&page("main", "deleted", ("epo", 9)), "main", None).expect("nothing new");
    }

    /// Also if it is read from its beginning. What waited is of a time that is gone, and the list says
    /// it once more if it is still so.
    #[test]
    fn after_a_restore_nothing_is_done_until_somebody_has_looked() {
        let mut state = State::default();
        state.take(&page("main", "deleted", ("epo", 9)), "main", None).expect("taken");
        state.next = None;
        let before = state.clone();
        let mut again = page("main", "check", ("new", 3));
        again["changes"] = json!([]);
        assert!(state.take(&again, "main", None).is_err());
        assert_eq!(state, before);
        assert!(state.take(&again, "main", Some("epo")).is_err(), "another restore");
        state.take(&again, "main", Some("new")).expect("taken");
        assert!(state.waiting.is_empty());
        state.take(&again, "main", None).expect("the time of now");
    }

    #[test]
    fn only_a_name_of_a_call_becomes_an_argument() {
        assert!(is_session(SESSION));
        for name in ["", "ses_", "ses_../../../../etc/pass", "-rf", "ses_v1o8Qx6gp1dJtmX_SCHl7;"] {
            assert!(!is_session(name), "{name}");
            let mut page = page("main", "deleted", ("epo", 9));
            page["changes"][0]["session"] = name.into();
            let mut state = State::default();
            state.take(&page, "main", None).expect("the rest is taken");
            assert!(state.waiting.is_empty(), "{name}");
        }
    }
}

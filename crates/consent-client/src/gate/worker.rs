// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The part of the gate that asks.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use consent_client::{Answer, Client, Error, HeldYes, Question, boot_time};
use serde::Deserialize;
use serde_json::Value;

use super::ng::Rtpengine;
use super::stretch::{Handed, Places, Started, Stretch, wall};
use super::{BEAT, Options, log};

/// Between two looks at which calls there are.
const POLL: Duration = Duration::from_millis(500);
/// After a no, or while rtpengine does not have the call yet, it is asked again after
/// this time even if nothing has changed.
const AGAIN: Duration = Duration::from_secs(2);
/// What waits in the closed folder is looked at again after this time.
const LATER: Duration = Duration::from_secs(10);
/// How many questions are open at a time.
const THREADS: usize = 8;
/// A yes that lives shorter cannot be renewed in time.
const SHORTEST_S: u64 = 5;

/// A call that this gate is to look after.
#[derive(Debug, Clone, Deserialize)]
struct Recording {
    session: String,
    call_ids: Vec<String>,
    /// Another number when something about the call has changed.
    changed: u64,
    deleted: bool,
}

/// A call that is recorded.
struct Active {
    yes: HeldYes,
    decision: String,
    max_age: Duration,
    changed: u64,
    /// The time of day at which it was last asked for a list in which no other session has one
    /// of its Call-IDs.
    own_at: u64,
    stretches: Vec<Stretch>,
}

struct Worker {
    client: Client,
    rtpengine: Rtpengine,
    places: Places,
    options: Options,
    active: Mutex<BTreeMap<String, Active>>,
    /// Stretches of which rtpengine has not said yet that they are stopped.
    stopping: Mutex<Vec<Stretch>>,
    /// For calls that are not recorded: at which change it was asked, and when.
    asked: Mutex<BTreeMap<String, (u64, Duration)>>,
}

/// Tells the supervisor that this process is well.
fn beat() {
    let _ = io::stdout().write_all(b".").and_then(|()| io::stdout().flush());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn run(client: Client, options: Options, end: &AtomicBool) -> Result<(), String> {
    let worker = Worker {
        client,
        rtpengine: Rtpengine::new(options.rtpengine),
        places: Places::open(&options)?,
        options,
        active: Mutex::default(),
        stopping: Mutex::default(),
        asked: Mutex::default(),
    };
    let alone = AtomicBool::new(false);
    thread::scope(|scope| {
        // The supervisor never writes. When it is gone, however that happened, this
        // reads the end.
        thread::Builder::new()
            .spawn_scoped(scope, || {
                let mut byte = [0];
                while io::stdin().read(&mut byte).is_ok_and(|len| len > 0) {}
                alone.store(true, SeqCst);
            })
            .map_err(|error| error.to_string())?;
        scope.spawn(|| worker.ask_for_ever());
        scope.spawn(|| worker.hand_over_for_ever());
        worker.enforce(|| end.load(SeqCst) || alone.load(SeqCst));
        // The others may wait for an answer. Nothing is recorded any more.
        std::process::exit(0)
    })
}

impl Worker {
    /// Stops each recording whose yes has ended. This asks nobody, and waits for nobody
    /// but rtpengine. It tells the supervisor that it is well.
    fn enforce(&self, ends: impl Fn() -> bool) {
        loop {
            let is_end = ends();
            let now = boot_time();
            {
                let mut active = lock(&self.active);
                let ended: Vec<_> = active
                    .iter()
                    .filter(|(_, one)| is_end || one.yes.left(now).is_zero())
                    .map(|(session, _)| session.clone())
                    .collect();
                for session in ended {
                    if let Some(one) = active.remove(&session) {
                        log(&format!("{session}: the yes has ended"));
                        lock(&self.stopping).extend(one.stretches);
                    }
                }
            }
            // They stay in the list until rtpengine has said so: nothing new begins for
            // their calls before.
            let stopping = lock(&self.stopping).clone();
            for stretch in stopping {
                match self.places.stop(&self.rtpengine, stretch.clone()) {
                    Ok(_) => lock(&self.stopping).retain(|one| one.id != stretch.id),
                    Err(error) => log(&error),
                }
                // Each one can take a while, and there can be many.
                beat();
            }
            if is_end {
                return;
            }
            beat();
            thread::sleep(BEAT);
        }
    }

    /// Ends a recording now.
    fn stop(&self, session: &str, why: &str) {
        let one = lock(&self.active).remove(session);
        if let Some(one) = one {
            log(&format!("{session}: stops: {why}"));
            for stretch in one.stretches {
                if let Err(error) = self.places.stop(&self.rtpengine, stretch.clone()) {
                    log(&error);
                    lock(&self.stopping).push(stretch);
                }
            }
            let _ = self.client.end(&one.decision);
        }
    }

    fn ask_for_ever(&self) {
        let mut reachable = true;
        loop {
            let asked_at = wall();
            match self.recordings() {
                Ok(recordings) => {
                    reachable = true;
                    self.look_at(&recordings, asked_at);
                }
                Err(error) => {
                    if reachable {
                        log(&format!("{error}. Each recording stops when its yes ends"));
                    }
                    reachable = false;
                }
            }
            thread::sleep(POLL);
        }
    }

    fn recordings(&self) -> Result<Vec<Recording>, Error> {
        let path = format!("/v1/recordings?recorder={}", self.options.recorder);
        let mut answer = self.client.request("GET", &path, &Value::Null)?;
        serde_json::from_value(answer["recordings"].take())
            .map_err(|_| Error::NoAnswer("the list of recordings is not good".to_owned()))
    }

    /// The Call-IDs of which each is of one session only. rtpengine knows a call by nothing else,
    /// so of any other one it would record both calls on the yes of one.
    fn own_calls(recordings: &[Recording]) -> BTreeMap<&str, &str> {
        let mut own: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        for one in recordings {
            for call_id in &one.call_ids {
                own.entry(call_id)
                    .and_modify(|session| *session = session.filter(|name| *name == one.session))
                    .or_insert(Some(&one.session));
            }
        }
        own.into_iter().filter_map(|(call_id, session)| Some((call_id, session?))).collect()
    }

    /// Stops what is recorded of a call whose Call-ID another session has too. What came after
    /// the last look at which it had not is never handed on.
    fn stop_shared(&self, own: &BTreeMap<&str, &str>, asked_at: u64) {
        let mut shared = Vec::new();
        for (session, one) in lock(&self.active).iter_mut() {
            let is_own =
                |stretch: &Stretch| own.get(stretch.call_id.as_str()) == Some(&session.as_str());
            if one.stretches.iter().all(is_own) {
                one.own_at = asked_at;
            } else {
                for stretch in &mut one.stretches {
                    stretch.own_until = Some(one.own_at);
                }
                shared.push(session.clone());
            }
        }
        for session in shared {
            self.stop(&session, "another session has the same Call-ID");
        }
    }

    fn look_at(&self, recordings: &[Recording], asked_at: u64) {
        let there: HashSet<&str> = recordings.iter().map(|one| one.session.as_str()).collect();
        let is_there = |session: &String| there.contains(session.as_str());
        let gone: Vec<_> =
            lock(&self.active).keys().filter(|session| !is_there(session)).cloned().collect();
        for session in gone {
            self.stop(&session, "the call is over");
        }
        lock(&self.asked).retain(|session, _| is_there(session));
        let own = Self::own_calls(recordings);
        self.stop_shared(&own, asked_at);

        let now = boot_time();
        let due: Vec<_> = recordings.iter().filter(|one| self.is_due(one, now)).collect();
        for some in due.chunks(THREADS) {
            thread::scope(|scope| {
                for recording in some {
                    scope.spawn(|| self.look_at_one(recording, &own, asked_at));
                }
            });
        }
    }

    fn is_due(&self, recording: &Recording, now: Duration) -> bool {
        if lock(&self.stopping).iter().any(|stretch| stretch.session == recording.session) {
            return false;
        }
        if let Some(one) = lock(&self.active).get(&recording.session) {
            return one.changed != recording.changed || one.yes.left(now) < one.max_age / 2;
        }
        !recording.deleted
            && lock(&self.asked).get(&recording.session).is_none_or(|(changed, time)| {
                *changed != recording.changed || now.saturating_sub(*time) >= AGAIN
            })
    }

    fn look_at_one(&self, recording: &Recording, own: &BTreeMap<&str, &str>, asked_at: u64) {
        let session = &recording.session;
        let decision = lock(&self.active).get(session).map(|one| one.decision.clone());
        match decision {
            Some(decision) => match self.client.renew(&decision) {
                Ok((answer, sent)) => {
                    let mut active = lock(&self.active);
                    if let Some(one) = active.get_mut(session) {
                        one.yes.renew(&answer, sent);
                        one.changed = recording.changed;
                    }
                    drop(active);
                    if let Answer::No(no) = answer {
                        self.stop(session, &no.reasons.join(", "));
                    }
                }
                // It lives to its end.
                Err(Error::NoAnswer(_)) => {}
                Err(error) => self.stop(session, &error.to_string()),
            },
            None => self.begin(recording, own, asked_at),
        }
    }

    /// Asks for a call that is not recorded, and records it if the answer is yes.
    fn begin(&self, recording: &Recording, own: &BTreeMap<&str, &str>, asked_at: u64) {
        let session = &recording.session;
        // Each yes is an entry in the journal of the server, so none is asked for that
        // could not be used.
        let has = |id: &String| self.rtpengine.has(id).unwrap_or(false);
        let is_own = |id: &&String| own.get(id.as_str()) == Some(&session.as_str());
        let calls: Vec<_> = recording.call_ids.iter().filter(is_own).filter(|id| has(id)).collect();
        if calls.is_empty() {
            lock(&self.asked).insert(session.clone(), (recording.changed, boot_time()));
            return;
        }
        let used_by = format!("gate/{}", self.options.recorder);
        let question = Question::new(&self.options.purpose, session, &used_by);
        let asked = self.client.ask(&question);
        lock(&self.asked).insert(session.clone(), (recording.changed, boot_time()));
        let (Answer::Yes(given), sent) = (match asked {
            Ok(answer) => answer,
            Err(error) => return log(&format!("{session}: {error}")),
        }) else {
            return;
        };
        if given.max_age_s < SHORTEST_S {
            let _ = self.client.end(&given.decision);
            return log(&format!(
                "{session}: not recorded: the rule for {} has max_age_s = {}, and a recording \
                 needs {SHORTEST_S} or more",
                self.options.purpose, given.max_age_s
            ));
        }
        let max_age = Duration::from_secs(given.max_age_s);
        let decision = given.decision.clone();
        let Some(mut yes) = HeldYes::new(&Answer::Yes(given), sent) else { return };
        let mut stretches = Vec::new();
        for call_id in calls {
            // Right before the act.
            if !yes.may_use(boot_time()) {
                break;
            }
            match self.places.start(&self.rtpengine, session, call_id) {
                Ok(Started::Yes(stretch)) => stretches.push(stretch),
                Ok(Started::No) => {}
                Ok(Started::Unsure(stretch)) => lock(&self.stopping).push(stretch),
                Err(error) => log(&format!("{session}: {error}")),
            }
        }
        if stretches.is_empty() {
            let _ = self.client.end(&decision);
            return;
        }
        log(&format!("{session}: is recorded"));
        let changed = recording.changed;
        let one = Active { yes, decision, max_age, changed, own_at: asked_at, stretches };
        lock(&self.active).insert(session.clone(), one);
    }

    /// Empties the closed folder.
    fn hand_over_for_ever(&self) {
        let mut later: BTreeMap<String, Duration> = BTreeMap::new();
        loop {
            let waiting = self.places.waiting();
            later.retain(|id, _| waiting.iter().any(|stretch| stretch.id == *id));
            for stretch in waiting {
                let now = boot_time();
                if later.get(&stretch.id).is_some_and(|time| now < *time) {
                    continue;
                }
                match self.places.hand_over(&self.client, &self.options.purpose, &stretch) {
                    Ok(Handed::Done) => {}
                    Ok(Handed::Later) => {
                        later.insert(stretch.id, now + LATER);
                    }
                    Err(error) => {
                        log(&format!("stays in the closed folder: {error}"));
                        later.insert(stretch.id, now + LATER);
                    }
                }
            }
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_id_is_nobodys_own_if_two_sessions_have_it() {
        let recording = |session: &str, call_ids: &[&str]| Recording {
            session: session.to_owned(),
            call_ids: call_ids.iter().map(|id| (*id).to_owned()).collect(),
            changed: 1,
            deleted: false,
        };
        let list = [
            recording("one", &["a", "b", "b"]),
            recording("two", &["c", "a"]),
            recording("three", &["a"]),
        ];
        assert_eq!(Worker::own_calls(&list), BTreeMap::from([("b", "one"), ("c", "two")]));
    }
}

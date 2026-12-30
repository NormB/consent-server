// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! One continuous piece of a recording, and the folder that no recording leaves before
//! the server has said for which time everybody had agreed.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use consent_client::{Client, Error, boot_time, is_on_hold};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ng::{NgError, Rtpengine};
use super::{Options, log, pcap};

/// How often to ask for the intervals until the answer comes in `FAST_MS`, and how slow
/// it can be at most.
const TRIES: u32 = 5;
const FAST_MS: u64 = 50;
const SLOW_MS: u64 = 500;

/// A stretch, as it is on the disk from before it begins.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Stretch {
    pub(super) id: String,
    pub(super) session: String,
    pub(super) call_id: String,
    stopped: bool,
    /// The files that it left, in the closed folder.
    files: Vec<String>,
    /// Another session had the same Call-ID later than this, in milliseconds since 1970 as this
    /// machine counts them. What came after that can be of the other call.
    #[serde(default)]
    pub(super) own_until: Option<u64>,
}

/// The time of day of this machine, which the packets have, in milliseconds since 1970.
pub(super) fn wall() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
}

/// What became of the beginning of a stretch.
pub(super) enum Started {
    Yes(Stretch),
    /// rtpengine has no such call, or does not record it.
    No,
    /// It did not answer, not even to the order to stop. Perhaps it records, so it has to
    /// be told to stop until it answers.
    Unsure(Stretch),
}

/// What became of a stretch.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Handed {
    /// What was agreed to has left the closed folder, and the rest is deleted.
    Done,
    /// The server does not say yet. It stays where it is.
    Later,
}

/// The directories.
#[derive(Debug, Clone)]
pub(super) struct Places {
    /// Where rtpengine writes.
    pcaps: PathBuf,
    metadata: PathBuf,
    /// The closed folder, on the same volume.
    closed: PathBuf,
    /// A file for each stretch.
    stretches: PathBuf,
    out: PathBuf,
}

fn of_file(path: &Path) -> impl Fn(io::Error) -> String {
    let path = path.display().to_string();
    move |error| format!("{path}: {error}")
}

fn sync(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

/// Writes a file as a whole or not at all.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut options = OpenOptions::new();
    let mut file = options.write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    path.parent().map_or(Ok(()), sync)
}

/// The Call-ID in the name of a file of rtpengine, which has `%` and two digits in the
/// place of some characters, and ends with `-`, 16 digits and `.pcap`.
fn call_id_of(name: &str) -> Option<Vec<u8>> {
    let name = name.strip_suffix(".pcap")?;
    let (call_id, random) = name.rsplit_once('-')?;
    if random.len() != 16 || !random.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut found = Vec::new();
    let mut bytes = call_id.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            found.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            found.push(byte);
        }
    }
    Some(found)
}

impl Places {
    pub(super) fn open(options: &Options) -> Result<Self, String> {
        let own = options.recording_dir.join("consent-gate");
        let places = Self {
            pcaps: options.recording_dir.join("pcaps"),
            metadata: options.recording_dir.join("metadata"),
            closed: own.join("closed"),
            stretches: own.join("stretches"),
            out: options.out.clone(),
        };
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700);
        for path in [&places.closed, &places.stretches] {
            builder.create(path).map_err(of_file(path))?;
        }
        if !places.out.is_dir() {
            return Err(format!("{}: there is no such directory", places.out.display()));
        }
        Ok(places)
    }

    pub(super) fn lock(&self) -> Result<File, String> {
        let path = self.stretches.join("lock");
        let file = File::create(&path).map_err(of_file(&path))?;
        rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .map_err(|_| "another gate looks after this directory".to_owned())?;
        Ok(file)
    }

    fn path(&self, id: &str) -> PathBuf {
        self.stretches.join(format!("{id}.json"))
    }

    fn store(&self, stretch: &Stretch) -> io::Result<()> {
        write(&self.path(&stretch.id), &json!(stretch).to_string())
    }

    fn all(&self) -> Vec<Stretch> {
        let read = |path: PathBuf| serde_json::from_str(&fs::read_to_string(path).ok()?).ok();
        let Ok(entries) = self.stretches.read_dir() else { return Vec::new() };
        let paths = entries.filter_map(|entry| Some(entry.ok()?.path()));
        let mut found: Vec<Stretch> = paths
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .filter_map(read)
            .collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found
    }

    /// Those that may still be recorded.
    pub(super) fn open_stretches(&self) -> Vec<Stretch> {
        self.all().into_iter().filter(|stretch| !stretch.stopped).collect()
    }

    /// Those that wait in the closed folder.
    pub(super) fn waiting(&self) -> Vec<Stretch> {
        self.all().into_iter().filter(|stretch| stretch.stopped).collect()
    }

    /// Begins to record. It is on the disk first, so that whoever comes after a crash
    /// knows what to stop.
    pub(super) fn start(
        &self,
        rtpengine: &Rtpengine,
        session: &str,
        call_id: &str,
    ) -> Result<Started, String> {
        let stretch = Stretch {
            id: format!("{session}-{}-{}", wall(), boot_time().as_nanos() % 1_000_000),
            session: session.to_owned(),
            call_id: call_id.to_owned(),
            stopped: false,
            files: Vec::new(),
            own_until: None,
        };
        self.store(&stretch).map_err(of_file(&self.path(&stretch.id)))?;
        match rtpengine.start(call_id) {
            Ok(()) => Ok(Started::Yes(stretch)),
            Err(error) => {
                if !matches!(error, NgError::NoAnswer(_)) {
                    let _ = fs::remove_file(self.path(&stretch.id));
                    return if matches!(error, NgError::UnknownCall) {
                        Ok(Started::No)
                    } else {
                        Err(error.to_string())
                    };
                }
                // Perhaps it records and only its answer was lost.
                log(&format!("{error}. The recording is stopped again"));
                Ok(match self.stop(rtpengine, stretch.clone()) {
                    Ok(_) => Started::No,
                    Err(error) => {
                        log(&error);
                        Started::Unsure(stretch)
                    }
                })
            }
        }
    }

    /// Stops to record, and puts what was written into the closed folder: the next
    /// recording of this call would write over it.
    pub(super) fn stop(
        &self,
        rtpengine: &Rtpengine,
        mut stretch: Stretch,
    ) -> Result<Stretch, String> {
        match rtpengine.stop(&stretch.call_id) {
            // A call that is gone is not recorded.
            Ok(()) | Err(NgError::UnknownCall) => {}
            Err(error) => return Err(format!("{}: {error}", stretch.session)),
        }
        let id = stretch.id.clone();
        let failed = |error: io::Error| format!("{id}: {error}");
        // Somebody who was ended in the middle of this may have moved some already.
        stretch.files = self.moved(&stretch.id).map_err(failed)?;
        for (from, name) in self.written(&stretch).map_err(failed)? {
            fs::rename(from, self.closed.join(&name)).map_err(failed)?;
            stretch.files.push(name);
        }
        sync(&self.closed).map_err(failed)?;
        stretch.stopped = true;
        self.store(&stretch).map_err(failed)?;
        Ok(stretch)
    }

    /// The files of a stretch that are in the closed folder.
    fn moved(&self, id: &str) -> io::Result<Vec<String>> {
        let mut found = Vec::new();
        for entry in self.closed.read_dir()? {
            let name = entry?.file_name();
            let number = |name: &str| {
                let rest = name.strip_prefix(id)?.strip_prefix('-')?;
                rest.strip_suffix(".pcap")?.parse::<usize>().ok()
            };
            if let Some(name) = name.to_str().filter(|name| number(name).is_some()) {
                found.push(name.to_owned());
            }
        }
        found.sort_unstable();
        Ok(found)
    }

    /// What rtpengine wrote for the call of a stretch, and its names in the closed
    /// folder. What it wrote about the call besides is deleted.
    fn written(&self, stretch: &Stretch) -> io::Result<Vec<(PathBuf, String)>> {
        let mut found = Vec::new();
        for entry in self.pcaps.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if call_id_of(name).is_some_and(|id| id == stretch.call_id.as_bytes()) {
                let number = stretch.files.len() + found.len();
                found.push((entry.path(), format!("{}-{number}.pcap", stretch.id)));
                let about = name.replace(".pcap", ".txt");
                let _ = fs::remove_file(self.metadata.join(format!("rtpengine-meta-{about}")));
            }
        }
        Ok(found)
    }

    /// Asks the server for which time everybody had agreed, hands on what lies in it,
    /// and deletes the rest.
    pub(super) fn hand_over(
        &self,
        client: &Client,
        purpose: &str,
        stretch: &Stretch,
    ) -> Result<Handed, String> {
        let path = format!("/v1/sessions/{}/agreed", stretch.session);
        // What the network takes is cut off at both ends of an interval, so the answer
        // that came fastest is taken.
        let mut best: Option<(Value, u64, u64)> = None;
        for _ in 0..TRIES {
            let sent = wall();
            match client.request("POST", &path, &json!({"purpose": purpose})) {
                Ok(answer) => {
                    let received = wall();
                    let took = |sent: u64, received: u64| received.saturating_sub(sent);
                    let is_better = best
                        .as_ref()
                        .is_none_or(|(_, first, last)| took(sent, received) < took(*first, *last));
                    if is_better {
                        best = Some((answer, sent, received));
                    }
                    if took(sent, received) <= FAST_MS {
                        break;
                    }
                }
                Err(Error::NoAnswer(_)) => return Ok(Handed::Later),
                Err(error) => return Err(error.to_string()),
            }
        }
        let Some((answer, sent, received)) = best else { return Ok(Handed::Later) };
        if received.saturating_sub(sent) > SLOW_MS {
            return Ok(Handed::Later);
        }
        if !client.takes(&answer) {
            // An emulation can hand nothing on.
            return Ok(Handed::Later);
        }
        if is_on_hold(&answer) {
            // Nothing is removed. What was agreed to is handed on when the hold has ended.
            return Ok(Handed::Later);
        }
        match answer["state"].as_str() {
            Some("ok") => {
                let wrong = || "the server gave intervals that cannot be read".to_owned();
                let clock =
                    Clock { server: time(&answer["now"]).ok_or_else(wrong)?, sent, received };
                let mut keep = Vec::new();
                for one in answer["intervals"].as_array().ok_or_else(wrong)? {
                    let from = time(&one["from"]).ok_or_else(wrong)?;
                    let until = match &one["until"] {
                        Value::Null => clock.server,
                        until => time(until).ok_or_else(wrong)?,
                    };
                    let (from, until) = clock.here(from, until);
                    keep.push((from, stretch.own_until.map_or(until, |own| own.min(until))));
                }
                self.hand_on(stretch, &keep).map_err(|error| format!("{}: {error}", stretch.id))?;
            }
            Some("deleted") => log(&format!("{}: deleted, as somebody asked", stretch.session)),
            // Disputed, or the server is not sure of itself.
            _ => return Ok(Handed::Later),
        }
        for name in &stretch.files {
            let path = self.closed.join(name);
            fs::remove_file(&path).map_err(of_file(&path))?;
        }
        let path = self.path(&stretch.id);
        fs::remove_file(&path).map_err(of_file(&path))?;
        Ok(Handed::Done)
    }

    /// Writes one file for each interval that has a packet.
    fn hand_on(&self, stretch: &Stretch, keep: &[(u64, u64)]) -> io::Result<()> {
        for (file, name) in stretch.files.iter().enumerate() {
            for (number, interval) in keep.iter().enumerate() {
                let mut from = BufReader::new(File::open(self.closed.join(name))?);
                let new = self.closed.join(format!("{}.part", stretch.id));
                let mut options = OpenOptions::new();
                let options = options.write(true).create(true).truncate(true).mode(0o640);
                let mut to = BufWriter::new(options.open(&new)?);
                let kept = pcap::cut(&mut from, &mut to, *interval)?;
                to.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
                if kept > 0 {
                    let name = format!("{}-{file}-{number}.pcap", stretch.id);
                    move_file(&new, &self.out.join(name))?;
                } else {
                    fs::remove_file(&new)?;
                }
            }
        }
        sync(&self.out)
    }
}

/// Moves a file, also to another volume. Under its name it is always whole.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let new = to.with_extension("part");
    fs::copy(from, &new)?;
    File::open(&new)?.sync_all()?;
    fs::rename(&new, to)?;
    fs::remove_file(from)
}

/// The clock of the server beside the one of this machine, which has the times of the
/// packets. The server looked at its own between `sent` and `received`.
struct Clock {
    server: u64,
    sent: u64,
    received: u64,
}

impl Clock {
    /// An interval of the server in the time of this machine, never too long.
    fn here(&self, from: u64, until: u64) -> (u64, u64) {
        let shift = |time: u64, now: u64| (time + now).saturating_sub(self.server);
        (shift(from, self.received), shift(until, self.sent))
    }
}

/// A time as RFC 3339 has it in UTC, in milliseconds since 1970. This is what the
/// server writes: `2026-12-23T14:02:31Z`, or with a fraction.
fn time(value: &Value) -> Option<u64> {
    let text = value.as_str()?.strip_suffix('Z')?;
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let parts: Vec<u64> =
        whole.split(['-', 'T', ':']).map(str::parse).collect::<Result<_, _>>().ok()?;
    let [year, month, day, hour, minute, second] = parts[..] else { return None };
    if year < 1970 || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    // Counted from 1 March, so that a leap day is the last of its year.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day - 1;
    let seconds = (days - 719_468) * 86_400 + hour * 3600 + minute * 60 + second;
    let digits: String = fraction.chars().chain("000".chars()).take(3).collect();
    Some(seconds * 1000 + digits.parse::<u64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_rtpengine_names_its_call() {
        let id = |name: &str| call_id_of(name).map(|id| String::from_utf8(id).expect("a text"));
        let name = "a%20b%2Fc%40x-cc2a7b20788e111e.pcap";
        assert_eq!(id(name).as_deref(), Some("a b/c@x"));
        assert_eq!(id("a-b-cc2a7b20788e111e.pcap").as_deref(), Some("a-b"));
        for other in ["a-b.pcap", "a-cc2a7b20788e111e.txt", "a%2-cc2a7b20788e111e.pcap"] {
            assert_eq!(id(other), None, "{other}");
        }
    }

    #[test]
    fn a_stop_that_was_broken_off_leaves_no_file_behind() {
        let place = std::env::temp_dir().join(format!("consent-stretch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        for name in ["pcaps", "metadata", "out"] {
            fs::create_dir_all(place.join(name)).expect("a directory");
        }
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("a port");
        let rtpengine = socket.local_addr().expect("an address");
        std::thread::spawn(move || {
            let mut buffer = [0; 1024];
            while let Ok((len, from)) = socket.recv_from(&mut buffer) {
                let cookie = buffer[..len].split(|byte| *byte == b' ').next().expect("a cookie");
                let answer = [cookie, b" d6:result2:oke"].concat();
                socket.send_to(&answer, from).expect("sent");
            }
        });
        let options = Options {
            rtpengine,
            recording_dir: place.clone(),
            out: place.join("out"),
            recorder: "x".to_owned(),
            purpose: "record".to_owned(),
        };
        let places = Places::open(&options).expect("the directories");
        let rtpengine = Rtpengine::new(rtpengine);
        let started = places.start(&rtpengine, "ses_1", "call").expect("an answer");
        let Started::Yes(stretch) = started else { panic!("it answered") };
        // The file was moved, and then the process was ended.
        let first = format!("{}-0.pcap", stretch.id);
        fs::write(places.closed.join(&first), "one").expect("written");
        fs::write(places.closed.join("ses_1-other-0.pcap"), "not mine").expect("written");
        fs::write(places.pcaps.join("call-cc2a7b20788e111e.pcap"), "two").expect("written");
        assert_eq!(places.open_stretches().len(), 1);
        let stopped = places.stop(&rtpengine, stretch).expect("stopped");
        assert_eq!(stopped.files, [first, format!("{}-1.pcap", stopped.id)]);
        assert_eq!(places.waiting()[0].files, stopped.files);
        for (name, text) in stopped.files.iter().zip(["one", "two"]) {
            assert_eq!(fs::read_to_string(places.closed.join(name)).expect("a file"), text);
        }
        fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn a_time_of_the_server_is_read() {
        assert_eq!(time(&json!("2026-12-23T14:02:31Z")), Some(1_798_034_551_000));
        assert_eq!(time(&json!("2026-12-23T14:02:31.25Z")), Some(1_798_034_551_250));
        assert_eq!(time(&json!("2028-02-29T00:00:00Z")), Some(1_835_395_200_000));
        for wrong in ["2026-12-23", "2026-12-23T14:02:31+01:00", "x"] {
            assert_eq!(time(&json!(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn an_interval_is_never_longer_here_than_at_the_server() {
        // The server is 5 seconds ahead, and nobody knows when in 200 ms it looked.
        let clock = Clock { server: 25_100, sent: 20_000, received: 20_200 };
        assert_eq!(clock.here(15_000, 25_100), (10_100, 20_000));
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The second store, on another volume than the database: every act that ends a
//! yes, the checkpoints, which no was said again, and how far the database had come. With it a
//! start finds out that the database is an older copy, and what it lacks.

use std::fs::{File, OpenOptions};
use std::io::Read as _;
use std::os::unix::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::crypto::{Hash, base64url, from_base64url, hash, is_equal, mac};
use crate::model::Hearings;
use crate::place::Place;
use crate::{Error, files};

const STOPS: &str = "stops.log";
const CHECKPOINTS: &str = "checkpoints.log";
const POSITION: &str = "position";
/// The noes that were said again. The last line of each counts, so this file can be written anew
/// with one line for each, and it grows no further than that.
const REPEATED: &str = "repeated.log";
/// So many lines are there before it is written anew, and twice as many as there are noes.
const MAX_REPEATED: usize = 1000;

/// One act, sealed, with the code that chains it to those before it. The chain is over a
/// hash of the act, so that an erasure can blank the act and the chain still holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) number: u64,
    /// `None`: it named somebody who was erased.
    pub(crate) act: Option<Vec<u8>>,
    pub(crate) hash: Hash,
    pub(crate) mac: Hash,
}

/// The code of the line after the one with the code `before`.
fn chain(key: &Hash, before: &Hash, number: u64, hash: &Hash) -> Hash {
    mac(key, &[before, &number.to_be_bytes(), hash])
}

impl Line {
    /// The line after the one with the code `before`.
    pub(crate) fn new(key: &Hash, before: &Hash, number: u64, act: Vec<u8>) -> Self {
        let hash = hash(&[&act]);
        Self { number, act: Some(act), hash, mac: chain(key, before, number, &hash) }
    }

    fn to_text(&self) -> String {
        let act = self.act.as_ref().map_or("-".to_owned(), |act| base64url(act));
        format!("{} {act} {} {}\n", self.number, base64url(&self.hash), base64url(&self.mac))
    }

    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split(' ');
        let number = parts.next()?.parse().ok()?;
        let act = match parts.next()? {
            "-" => None,
            act => Some(from_base64url(act)?),
        };
        let found = Self {
            number,
            act,
            hash: from_base64url(parts.next()?)?.try_into().ok()?,
            mac: from_base64url(parts.next()?)?.try_into().ok()?,
        };
        let fits = found.act.as_ref().is_none_or(|act| hash(&[act]) == found.hash);
        (parts.next().is_none() && fits).then_some(found)
    }

    fn follows(&self, key: &Hash, before: &Hash, number: u64) -> bool {
        self.number == number && is_equal(&self.mac, &chain(key, before, number, &self.hash))
    }
}

/// A no that was said again, which made no new record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Again {
    /// The name of its record. It says nothing about anybody.
    pub(crate) handle: String,
    /// The last entry of the journal at that time.
    pub(crate) place: Place,
    /// When it was said, without the code of a call.
    pub(crate) heard: Hearings,
}

impl Again {
    fn when(&self) -> String {
        format!("{} {}", self.place.to_text(), json!(self.heard))
    }

    fn code(&self, key: &Hash) -> Hash {
        mac(key, &[b"said again", self.when().as_bytes(), self.handle.as_bytes()])
    }

    fn to_text(&self, key: &Hash) -> String {
        format!("{} {} {}\n", self.handle, base64url(&self.code(key)), self.when())
    }

    fn read(key: &Hash, text: &str) -> Option<Self> {
        let mut parts = text.splitn(5, ' ');
        let (handle, code) = (parts.next()?.to_owned(), parts.next()?);
        let place = Place::new(parts.next()?.to_owned(), parts.next()?.parse().ok()?);
        let heard = serde_json::from_str(parts.next()?).ok()?;
        let found = Self { handle, place, heard };
        let code: Hash = from_base64url(code)?.try_into().ok()?;
        is_equal(&code, &found.code(key)).then_some(found)
    }
}

/// What the directory holds, as it was found.
#[derive(Debug)]
pub(crate) struct Found {
    pub(crate) lines: Vec<Line>,
    /// The last entry of the database when it was last written.
    pub(crate) mark: Place,
    /// The newest checkpoint, signed.
    pub(crate) checkpoint: Option<String>,
    /// The noes that were said again, in their order. `None` if there is no such file, as before
    /// 0.4. If it is damaged, how.
    pub(crate) repeated: Result<Option<Vec<Again>>, String>,
}

impl Found {
    /// The noes that were said again, taken out, and why the file of them cannot be used.
    pub(crate) fn take_again(&mut self) -> (Vec<Again>, Option<String>) {
        match &mut self.repeated {
            Ok(again) => (again.as_mut().map(std::mem::take).unwrap_or_default(), None),
            Err(why) => (Vec::new(), Some(why.clone())),
        }
    }
}

/// Why the files cannot be used, and the acts from before the first one that is damaged.
#[derive(Debug, Default)]
pub(crate) struct Damaged {
    pub(crate) why: String,
    pub(crate) lines: Vec<Line>,
}

impl From<String> for Damaged {
    fn from(why: String) -> Self {
        Self { why, lines: Vec::new() }
    }
}

#[derive(Debug)]
pub(crate) struct StopLog {
    directory: PathBuf,
    /// `None` after the files were found missing or damaged.
    open: Option<Open>,
    /// Until it is, the mark stays as it was found. It can prove that the database is a backup.
    is_settled: bool,
    _lock: files::Lock,
}

#[derive(Debug)]
struct Open {
    stops: File,
    /// The bytes of whole lines.
    len: u64,
    /// The number of the last act.
    last: u64,
    checkpoints: File,
    position: File,
    repeated: Option<Repeated>,
}

#[derive(Debug)]
struct Repeated {
    file: File,
    /// The bytes of whole lines, and how many these are.
    len: u64,
    lines: usize,
    /// How many were there when it was last written anew.
    kept: usize,
}

fn append(path: &Path, new: bool) -> Result<File, Error> {
    let mut options = OpenOptions::new();
    let options = options.read(true).write(true).create_new(new).mode(0o600);
    options.open(path).map_err(Error::file(path))
}

impl StopLog {
    /// Makes the files in a new or empty directory.
    pub(crate) fn create(directory: &Path, mark: &Place) -> Result<(), Error> {
        files::create_directory(directory)?;
        Self::write_files(directory, &[], mark, None)
    }

    fn write_files(
        directory: &Path,
        lines: &[Line],
        mark: &Place,
        checkpoint: Option<&str>,
    ) -> Result<(), Error> {
        let stops: String = lines.iter().map(Line::to_text).collect();
        let checkpoint = checkpoint.map(|text| format!("{text}\n")).unwrap_or_default();
        files::write_new(&directory.join(STOPS), &stops, 0o600)?;
        files::write_new(&directory.join(CHECKPOINTS), &checkpoint, 0o600)?;
        files::write_new(&directory.join(POSITION), &format!("{}\n", mark.to_text()), 0o600)?;
        files::write_new(&directory.join(REPEATED), "", 0o600)?;
        files::sync_directory(directory)
    }

    /// Opens the files. If one is missing or damaged, that is the second part of the
    /// result, and nothing can be written until [`replace`](Self::replace).
    pub(crate) fn open(
        directory: &Path,
        key: &Hash,
    ) -> Result<(Self, Result<Found, Damaged>), Error> {
        let lock = files::lock(directory)?;
        let mut log =
            Self { directory: directory.to_owned(), open: None, is_settled: false, _lock: lock };
        let found = log.read(key);
        Ok((log, found))
    }

    /// The mark and the last checkpoint, if they can be read, whatever is wrong with the others.
    pub(crate) fn marks(&self) -> (Option<Place>, Option<String>) {
        let text = |name: &str| std::fs::read_to_string(self.directory.join(name)).ok();
        let mark = text(POSITION).and_then(|text| Place::read(text.trim_end()));
        let checkpoint = text(CHECKPOINTS).and_then(|text| {
            let last = text.split_inclusive('\n').rfind(|one| one.ends_with('\n'))?;
            Some(last.trim_end().to_owned())
        });
        (mark, checkpoint)
    }

    /// Reads the files as they are now. What is open stays so.
    pub(crate) fn look(&mut self, key: &Hash) -> Result<Found, Damaged> {
        let open = self.open.take();
        let found = self.read(key);
        self.open = open;
        found
    }

    fn read(&mut self, key: &Hash) -> Result<Found, Damaged> {
        let open = |name: &str| {
            let mut file =
                append(&self.directory.join(name), false).map_err(|error| error.to_string())?;
            let mut text = String::new();
            file.read_to_string(&mut text).map_err(|error| format!("{name}: {error}"))?;
            Ok::<_, String>((file, text))
        };
        let (stops, text) = open(STOPS)?;
        let mut lines: Vec<Line> = Vec::new();
        let (mut len, mut before) = (0, [0; 48]);
        // What comes after the last end of a line was never finished, so nobody was
        // told that it is there.
        for one in text.split_inclusive('\n').filter(|one| one.ends_with('\n')) {
            let number = lines.len() as u64 + 1;
            let line = Line::read(one.trim_end_matches('\n'))
                .filter(|line| line.follows(key, &before, number));
            let Some(line) = line else {
                return Err(Damaged { why: format!("{STOPS}: line {number} is damaged"), lines });
            };
            before = line.mac;
            len += one.len() as u64;
            lines.push(line);
        }
        let others = || Ok::<_, String>((open(CHECKPOINTS)?, open(POSITION)?));
        let ((checkpoints, text), (position, mark)) = match others() {
            Ok(others) => others,
            Err(why) => return Err(Damaged { why, lines }),
        };
        let checkpoint = text.split_inclusive('\n').rfind(|one| one.ends_with('\n'));
        let checkpoint = checkpoint.map(|one| one.trim_end().to_owned());
        let Some(mark) = Place::read(mark.trim_end()) else {
            return Err(Damaged { why: format!("{POSITION}: it is damaged"), lines });
        };
        let read_again = || {
            let (file, text) = open(REPEATED)?;
            let whole = text.split_inclusive('\n').filter(|one| one.ends_with('\n'));
            let again = whole.enumerate().map(|(number, one)| {
                Again::read(key, one.trim_end_matches('\n'))
                    .ok_or_else(|| format!("{REPEATED}: line {} is damaged", number + 1))
            });
            let again = again.collect::<Result<Vec<_>, String>>()?;
            let len = text.rfind('\n').map_or(0, |end| end as u64 + 1);
            Ok((Repeated { file, len, lines: again.len(), kept: 0 }, again))
        };
        let is_there = self.directory.join(REPEATED).symlink_metadata().is_ok();
        let (file, repeated) = match is_there.then(read_again).transpose() {
            Ok(found) => {
                let (file, again) = found.unzip();
                (file, Ok(again))
            }
            Err(why) => (None, Err(why)),
        };
        // The good acts can still be used if the file beside them is damaged, and nothing can be
        // written.
        self.open = repeated.is_ok().then_some(Open {
            stops,
            len,
            last: lines.len() as u64,
            checkpoints,
            position,
            repeated: file,
        });
        Ok(Found { lines, mark, checkpoint, repeated })
    }

    /// The number of the last act that is there.
    pub(crate) fn last(&self) -> Option<u64> {
        self.open.as_ref().map(|open| open.last)
    }

    /// The act of this number as the file has it now.
    pub(crate) fn find(&self, number: u64) -> Option<Line> {
        let text = std::fs::read_to_string(self.directory.join(STOPS)).ok()?;
        let first = format!("{number} ");
        Line::read(text.lines().find(|line| line.starts_with(&first))?)
    }

    /// Adds lines, and returns when they are on the disk. After an error none of
    /// them is there. Each has the number after the one before it: with one that is there twice, or
    /// after a gap, nobody could read the file any more.
    pub(crate) fn add(&mut self, lines: &[Line]) -> Result<(), Error> {
        let path = self.directory.join(STOPS);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
        if !lines.iter().zip(open.last + 1..).all(|(line, number)| line.number == number) {
            return Err(Error::new(format!("{}: these are not the next acts", path.display())));
        }
        let text: String = lines.iter().map(Line::to_text).collect();
        let written = open.stops.set_len(open.len).and_then(|()| {
            open.stops.write_all_at(text.as_bytes(), open.len)?;
            open.stops.sync_all()
        });
        if let Err(error) = written {
            // If this fails too, the next one begins at the same place.
            let _ = open.stops.set_len(open.len);
            return Err(Error::file(&path)(error));
        }
        open.len += text.len() as u64;
        open.last += lines.len() as u64;
        Ok(())
    }

    /// Adds noes that were said again, and returns when they are on the disk.
    pub(crate) fn add_again(&mut self, key: &Hash, again: &[Again]) -> Result<(), Error> {
        let path = self.directory.join(REPEATED);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
        let Some(repeated) = &mut open.repeated else { return self.rewrite_again(key, again) };
        let text: String = again.iter().map(|one| one.to_text(key)).collect();
        // What an error left behind the whole lines is written over.
        let file = &repeated.file;
        file.set_len(repeated.len)
            .and_then(|()| file.write_all_at(text.as_bytes(), repeated.len))
            .and_then(|()| file.sync_all())
            .map_err(Error::file(&path))?;
        repeated.len += text.len() as u64;
        repeated.lines += again.len();
        Ok(())
    }

    /// Whether the file of the noes that were said again is there.
    pub(crate) fn has_again(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.repeated.is_some())
    }

    /// Whether most lines about noes that were said again are of no use any more.
    pub(crate) fn is_again_long(&self) -> bool {
        let repeated = self.open.as_ref().and_then(|open| open.repeated.as_ref());
        repeated.is_some_and(|one| one.lines > MAX_REPEATED.max(one.kept.saturating_mul(2)))
    }

    /// Writes the file of the noes that were said again anew, with these alone.
    pub(crate) fn rewrite_again(&mut self, key: &Hash, again: &[Again]) -> Result<(), Error> {
        let path = self.directory.join(REPEATED);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
        let text: String = again.iter().map(|one| one.to_text(key)).collect();
        let new = self.directory.join("repeated.new");
        let _ = std::fs::remove_file(&new);
        files::write_new(&new, &text, 0o600)?;
        std::fs::rename(&new, &path).map_err(Error::file(&path))?;
        let (len, lines) = (text.len() as u64, again.len());
        open.repeated = Some(Repeated { file: append(&path, false)?, len, lines, kept: lines });
        files::sync_directory(&self.directory)
    }

    /// The database was compared with the files, and is the one that belongs to them.
    pub(crate) fn settle(&mut self, mark: &Place) -> Result<(), Error> {
        self.is_settled = true;
        self.mark(mark, true)
    }

    /// Says how far the database is. Without `sync` a crash of the machine can lose
    /// that, and a crash of the program cannot.
    pub(crate) fn mark(&self, mark: &Place, sync: bool) -> Result<(), Error> {
        let Some(open) = self.open.as_ref().filter(|_| self.is_settled) else { return Ok(()) };
        let written = open.position.write_all_at(format!("{}\n", mark.to_text()).as_bytes(), 0);
        written
            .and_then(|()| if sync { open.position.sync_all() } else { Ok(()) })
            .map_err(Error::file(&self.directory.join(POSITION)))
    }

    pub(crate) fn add_checkpoint(&mut self, signed: &str) -> Result<(), Error> {
        let path = self.directory.join(CHECKPOINTS);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
        let end = open.checkpoints.metadata().map_err(Error::file(&path))?.len();
        open.checkpoints
            .write_all_at(format!("{signed}\n").as_bytes(), end)
            .and_then(|()| open.checkpoints.sync_all())
            .map_err(Error::file(&path))
    }

    /// Writes the files anew. The old ones stay, with `-before-` and the time in
    /// their names.
    pub(crate) fn replace(
        &mut self,
        key: &Hash,
        lines: &[Line],
        mark: &Place,
        checkpoint: Option<&str>,
        now: u64,
    ) -> Result<(), Error> {
        self.open = None;
        for name in [STOPS, CHECKPOINTS, POSITION, REPEATED] {
            let path = self.directory.join(name);
            if path.symlink_metadata().is_ok() {
                let old = self.directory.join(format!("{name}-before-{now}"));
                std::fs::rename(&path, old).map_err(Error::file(&path))?;
            }
        }
        Self::write_files(&self.directory, lines, mark, checkpoint)?;
        self.is_settled = true;
        self.read(key).map(|_| ()).map_err(|damaged| Error::new(damaged.why))
    }

    /// Writes the acts anew, after an erasure has blanked some, and removes older copies
    /// of them and of what was said again.
    pub(crate) fn rewrite(&mut self, lines: &[Line]) -> Result<(), Error> {
        let path = self.directory.join(STOPS);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
        let text: String = lines.iter().map(Line::to_text).collect();
        let new = self.directory.join("stops.new");
        let _ = std::fs::remove_file(&new);
        files::write_new(&new, &text, 0o600)?;
        std::fs::rename(&new, &path).map_err(Error::file(&path))?;
        open.stops = append(&path, false)?;
        (open.len, open.last) = (text.len() as u64, lines.len() as u64);
        for entry in self.directory.read_dir().map_err(Error::file(&self.directory))? {
            let entry = entry.map_err(Error::file(&self.directory))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if [STOPS, REPEATED].iter().any(|one| name.starts_with(&format!("{one}-before-"))) {
                std::fs::remove_file(entry.path()).map_err(Error::file(&entry.path()))?;
            }
        }
        files::sync_directory(&self.directory)
    }

    /// Whether both directories are on one volume, so that one broken disk or one
    /// restored backup takes both.
    pub(crate) fn shares_volume(&self, data: &Path) -> Result<bool, Error> {
        let of = |path: &Path| path.metadata().map(|found| found.dev()).map_err(Error::file(path));
        Ok(of(&self.directory)? == of(data)?)
    }
}

/// A write that a test makes fail.
#[cfg(test)]
impl StopLog {
    pub(crate) fn break_for_test(&mut self) {
        self.open = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_was_not_finished_is_left_out_and_a_changed_one_is_found() {
        let place = std::env::temp_dir().join(format!("consent-stop-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        let mark = Place::new("e".to_owned(), 7);
        let key = [1; 48];
        StopLog::create(&place, &mark).expect("a stop log");
        let line =
            |number, before: &Hash, act: &[u8]| Line::new(&key, before, number, act.to_vec());
        let first = line(1, &[0; 48], b"one");
        let second = line(2, &first.mac, b"two");
        let (mut log, found) = StopLog::open(&place, &key).expect("the directory");
        assert_eq!(found.expect("good").lines, []);
        log.add(&[first.clone(), second.clone()]).expect("written");
        drop(log);

        let path = place.join(STOPS);
        let whole = std::fs::read_to_string(&path).expect("the file");
        std::fs::write(&path, format!("{whole}3 abc")).expect("written");
        let (mut log, found) = StopLog::open(&place, &key).expect("the directory");
        let found = found.expect("good");
        assert_eq!((found.lines, found.mark), (vec![first, second.clone()], mark));
        let third = line(3, &second.mac, b"three");
        log.add(std::slice::from_ref(&third)).expect("written");
        drop(log);
        let (log, found) = StopLog::open(&place, &key).expect("the directory");
        let found = found.expect("good");
        assert_eq!(found.lines.last(), Some(&third));

        // One act is blanked, and the chain still holds.
        let mut lines = found.lines;
        lines[1].act = None;
        let mut log = log;
        log.rewrite(&lines).expect("written");
        let fourth = line(4, &third.mac, b"four");
        log.add(std::slice::from_ref(&fourth)).expect("written");
        drop(log);
        lines.push(fourth);
        let (log, found) = StopLog::open(&place, &key).expect("the directory");
        assert_eq!(found.expect("good").lines, lines);
        drop(log);

        // One without its first line, and one with a changed act.
        let whole = std::fs::read_to_string(&path).expect("the file");
        let cut = whole.split_once('\n').expect("a line").1.to_owned();
        for wrong in [cut, whole.replacen("b25l", "b25m", 1)] {
            std::fs::write(&path, wrong).expect("written");
            let (_log, found) = StopLog::open(&place, &key).expect("the directory");
            assert!(found.expect_err("damaged").why.contains("line 1"));
        }
        // Staff read which file is missing.
        std::fs::remove_file(&path).expect("removed");
        let (_log, found) = StopLog::open(&place, &key).expect("the directory");
        assert!(found.expect_err("missing").why.contains(STOPS));
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn a_no_that_is_said_again_and_again_makes_no_long_file() {
        let place = std::env::temp_dir().join(format!("consent-repeated-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        let mark = Place::new("e".to_owned(), 7);
        let key = [1; 48];
        StopLog::create(&place, &mark).expect("a stop log");
        let read = || StopLog::open(&place, &key).expect("the directory");
        let at = |number| Place::new("e".to_owned(), number);
        let again = |number| Again {
            handle: "rec_a".to_owned(),
            place: at(number),
            heard: Hearings::old(number),
        };
        // One of 0.3 has no such file.
        std::fs::remove_file(place.join(REPEATED)).expect("removed");
        let (mut log, found) = read();
        assert_eq!(found.expect("good").repeated, Ok(None));
        for number in 0..=1000 {
            assert!(!log.is_again_long(), "{number}");
            log.add_again(&key, &[again(number)]).expect("written");
        }
        assert!(log.is_again_long());
        drop(log);
        let (mut log, found) = read();
        let found = found.expect("good").repeated.expect("good").expect("the file");
        assert_eq!((found.len(), found.last()), (1001, Some(&again(1000))));
        assert!(log.is_again_long());
        log.rewrite_again(&key, &[again(1000)]).expect("written");
        assert!(!log.is_again_long());
        log.add_again(&key, &[again(1001)]).expect("written");
        drop(log);

        // The end of a line that was not finished is no line, and the next one takes its place.
        let path = place.join(REPEATED);
        let whole = std::fs::read_to_string(&path).expect("the file");
        std::fs::write(&path, format!("{whole}rec_a 1002")).expect("written");
        let (mut log, found) = read();
        assert_eq!(found.expect("good").repeated, Ok(Some(vec![again(1000), again(1001)])));
        log.add_again(&key, &[again(1003)]).expect("written");
        drop(log);
        let (log, found) = read();
        let all = vec![again(1000), again(1001), again(1003)];
        assert_eq!(found.expect("good").repeated, Ok(Some(all)));
        drop(log);
        std::fs::write(&path, whole.replacen(":1001}", ":1002}", 1)).expect("written");
        let (_log, found) = read();
        let why = "repeated.log: line 2 is damaged".to_owned();
        assert_eq!(found.expect("the acts are good").repeated, Err(why));
        std::fs::remove_dir_all(&place).expect("removed");
    }
}

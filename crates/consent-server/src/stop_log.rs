// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The second store, on another volume than the database: every act that ends a
//! yes, the checkpoints, and how far the database had come. With it a start finds
//! out that the database is an older copy, and what it lacks.

use std::fs::{File, OpenOptions};
use std::io::Read as _;
use std::os::unix::fs::{FileExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use crate::crypto::{Hash, base64url, from_base64url, hash, is_equal, mac};
use crate::{Error, files};

const STOPS: &str = "stops.log";
const CHECKPOINTS: &str = "checkpoints.log";
const POSITION: &str = "position";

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

/// How far the database had come: its epoch and its last number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) epoch: String,
    pub(crate) seq: u64,
}

impl Mark {
    /// Always as long, so that it is written over in one piece.
    fn to_text(&self) -> String {
        format!("{} {:020}\n", self.epoch, self.seq)
    }

    fn read(text: &str) -> Option<Self> {
        let (epoch, seq) = text.trim_end().split_once(' ')?;
        Some(Self { epoch: epoch.to_owned(), seq: seq.parse().ok()? })
    }
}

/// What the directory holds, as it was found.
#[derive(Debug)]
pub(crate) struct Found {
    pub(crate) lines: Vec<Line>,
    pub(crate) mark: Mark,
    /// The newest checkpoint, signed.
    pub(crate) checkpoint: Option<String>,
}

#[derive(Debug)]
pub(crate) struct StopLog {
    directory: PathBuf,
    /// `None` after the files were found missing or damaged.
    open: Option<Open>,
    _lock: File,
}

#[derive(Debug)]
struct Open {
    stops: File,
    /// The bytes of whole lines.
    len: u64,
    checkpoints: File,
    position: File,
}

fn append(path: &Path, new: bool) -> Result<File, Error> {
    let mut options = OpenOptions::new();
    let options = options.read(true).write(true).create_new(new).mode(0o600);
    options.open(path).map_err(Error::file(path))
}

impl StopLog {
    /// Makes the files in a new or empty directory.
    pub(crate) fn create(directory: &Path, mark: &Mark) -> Result<(), Error> {
        files::create_directory(directory)?;
        Self::write_files(directory, &[], mark, None)
    }

    fn write_files(
        directory: &Path,
        lines: &[Line],
        mark: &Mark,
        checkpoint: Option<&str>,
    ) -> Result<(), Error> {
        let stops: String = lines.iter().map(Line::to_text).collect();
        let checkpoint = checkpoint.map(|text| format!("{text}\n")).unwrap_or_default();
        files::write_new(&directory.join(STOPS), &stops, 0o600)?;
        files::write_new(&directory.join(CHECKPOINTS), &checkpoint, 0o600)?;
        files::write_new(&directory.join(POSITION), &mark.to_text(), 0o600)?;
        files::sync_directory(directory)
    }

    /// Opens the files. If one is missing or damaged, that is the second part of the
    /// result, and nothing can be written until [`replace`](Self::replace).
    pub(crate) fn open(
        directory: &Path,
        key: &Hash,
    ) -> Result<(Self, Result<Found, String>), Error> {
        let lock = files::lock(directory)?;
        let mut log = Self { directory: directory.to_owned(), open: None, _lock: lock };
        let found = log.read(key);
        Ok((log, found))
    }

    fn read(&mut self, key: &Hash) -> Result<Found, String> {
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
                .filter(|line| line.follows(key, &before, number))
                .ok_or_else(|| format!("{STOPS}: line {number} is damaged"))?;
            before = line.mac;
            len += one.len() as u64;
            lines.push(line);
        }
        let (checkpoints, text) = open(CHECKPOINTS)?;
        let checkpoint = text.split_inclusive('\n').rfind(|one| one.ends_with('\n'));
        let checkpoint = checkpoint.map(|one| one.trim_end().to_owned());
        let (position, text) = open(POSITION)?;
        let mark = Mark::read(&text).ok_or_else(|| format!("{POSITION}: it is damaged"))?;
        self.open = Some(Open { stops, len, checkpoints, position });
        Ok(Found { lines, mark, checkpoint })
    }

    /// Adds lines, and returns when they are on the disk. After an error none of
    /// them is there.
    pub(crate) fn add(&mut self, lines: &[Line]) -> Result<(), Error> {
        let path = self.directory.join(STOPS);
        let Some(open) = &mut self.open else {
            return Err(Error::new(format!("{}: it cannot be used", path.display())));
        };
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
        Ok(())
    }

    /// Says how far the database is. Without `sync` a crash of the machine can lose
    /// that, and a crash of the program cannot.
    pub(crate) fn mark(&self, mark: &Mark, sync: bool) -> Result<(), Error> {
        let Some(open) = &self.open else { return Ok(()) };
        let written = open.position.write_all_at(mark.to_text().as_bytes(), 0);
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
        mark: &Mark,
        checkpoint: Option<&str>,
        now: u64,
    ) -> Result<(), Error> {
        self.open = None;
        for name in [STOPS, CHECKPOINTS, POSITION] {
            let path = self.directory.join(name);
            if path.symlink_metadata().is_ok() {
                let old = self.directory.join(format!("{name}-before-{now}"));
                std::fs::rename(&path, old).map_err(Error::file(&path))?;
            }
        }
        Self::write_files(&self.directory, lines, mark, checkpoint)?;
        self.read(key).map(|_| ()).map_err(Error::new)
    }

    /// Writes the acts anew, after an erasure has blanked some, and removes older copies
    /// of them.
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
        open.len = text.len() as u64;
        for entry in self.directory.read_dir().map_err(Error::file(&self.directory))? {
            let entry = entry.map_err(Error::file(&self.directory))?;
            if entry.file_name().to_string_lossy().starts_with("stops.log-before-") {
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
        let mark = Mark { epoch: "e".to_owned(), seq: 7 };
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
            assert!(found.expect_err("damaged").contains("line 1"));
        }
        std::fs::remove_dir_all(&place).expect("removed");
    }
}

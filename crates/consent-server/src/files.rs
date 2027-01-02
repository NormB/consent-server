// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Files with secrets, and the directory of the server.

use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use rustls::pki_types::pem;

use crate::Error;

/// The most bytes of a file with a secret or with settings.
const MAX_LEN: u64 = 1 << 20;

/// Makes a directory that only this user can enter. One that is there must be
/// empty, and is made private too.
pub(crate) fn create_directory(path: &Path) -> Result<(), Error> {
    if path.is_dir() {
        if path.read_dir().map_err(Error::file(path))?.next().is_some() {
            return Err(Error::new(format!("{}: the directory is not empty", path.display())));
        }
        let private = std::fs::Permissions::from_mode(0o700);
        return std::fs::set_permissions(path, private).map_err(Error::file(path));
    }
    DirBuilder::new().mode(0o700).create(path).map_err(Error::file(path))?;
    sync_directory(parent(path))
}

/// The directory that has the name of `path` in it.
pub(crate) fn parent(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    }
}

/// Writes the names in a directory to the disk.
pub(crate) fn sync_directory(path: &Path) -> Result<(), Error> {
    File::open(path).and_then(|directory| directory.sync_all()).map_err(Error::file(path))
}

/// Writes a new file with these rights. A file that is there stays.
pub(crate) fn write_new(path: &Path, text: &str, mode: u32) -> Result<(), Error> {
    let mut options = OpenOptions::new();
    let options = options.write(true).create_new(true).mode(mode);
    let written = options.open(path).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    written.map_err(Error::file(path))
}

pub(crate) fn read(path: &Path) -> Result<String, Error> {
    let mut text = String::new();
    let file = File::open(path).map_err(Error::file(path))?;
    file.take(MAX_LEN).read_to_string(&mut text).map_err(Error::file(path))?;
    Ok(text)
}

/// Reads a file that nobody but its owner can read or write.
pub(crate) fn read_private(path: &Path) -> Result<String, Error> {
    let mode = path.metadata().map_err(Error::file(path))?.permissions().mode();
    if mode & 0o077 != 0 {
        let path = path.display();
        return Err(Error::new(format!(
            "{path}: others than its owner can use this secret: chmod 600 {path}"
        )));
    }
    read(path)
}

/// The kind of the fault in a PEM file.
pub(crate) fn pem_error(error: &pem::Error) -> String {
    match error {
        pem::Error::Io(error) => error.to_string(),
        pem::Error::NoItemsFound => "there is nothing in it of the kind that is needed".to_owned(),
        _ => "this is no PEM that can be read".to_owned(),
    }
}

/// The kind of the fault in a TOML file, and its line.
pub(crate) fn toml_error(text: &str, error: &toml::de::Error) -> String {
    let before = error.span().and_then(|span| text.get(..span.start)).unwrap_or_default();
    let message = error.message();
    let what = match message.rsplit_once(", expected ") {
        Some((_, expected))
            if message.starts_with("invalid ") || message.starts_with("unknown variant ") =>
        {
            format!("a value is not good here, expected {expected}")
        }
        _ => message.to_owned(),
    };
    format!("line {}: {what}", before.matches('\n').count() + 1)
}

/// The right to write to a directory.
#[derive(Debug)]
pub(crate) struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // A child that starts right now has the file too, until its own program runs.
        let _ = self.0.unlock();
    }
}

/// Takes the right to write to a directory, which one process has at a time. The
/// system takes it back when the process ends, however that happens.
pub(crate) fn lock(directory: &Path) -> Result<Lock, Error> {
    let path = directory.join("lock");
    let mut options = OpenOptions::new();
    let options = options.write(true).create(true).truncate(false).mode(0o600);
    let file = options.open(&path).map_err(Error::file(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock(file)),
        Err(TryLockError::WouldBlock) => {
            Err(Error::new(format!("{}: another process uses it", directory.display())))
        }
        Err(TryLockError::Error(error)) => Err(Error::file(&path)(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_ends_also_if_a_child_still_has_the_file() {
        let place = std::env::temp_dir().join(format!("consent-lock-{}", std::process::id()));
        std::fs::create_dir_all(&place).expect("a directory");
        let held = lock(&place).expect("free");
        assert!(lock(&place).is_err(), "one at a time");
        let of_child = held.0.try_clone().expect("the same file");
        drop(held);
        lock(&place).expect("free again");
        drop(of_child);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}

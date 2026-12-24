// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The gate for rtpengine: it records only while the server says yes.
//!
//! There are two processes. The worker asks the server and tells rtpengine to start and
//! to stop. The supervisor does nothing but watch it: if the worker ends or hangs, the
//! supervisor stops every open recording and begins a new worker. If the supervisor
//! ends, the worker stops every open recording and ends too.

mod ng;
mod pcap;
mod stretch;
mod worker;

use std::io::Read;
use std::net::SocketAddr;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::thread;
use std::time::Duration;

use consent_client::{Client, boot_time};
use signal_hook::consts::{SIGINT, SIGTERM};

use ng::Rtpengine;
use stretch::Places;

/// This in the environment makes a process the worker of another one.
const WORKER: &str = "CONSENT_CLIENT_GATE_WORKER";
/// The worker says that it is well at least this often. After `HANGS` without a word
/// it is ended.
const BEAT: Duration = Duration::from_millis(100);
const HANGS: Duration = Duration::from_secs(3);
/// How long a worker that is told to end can take.
const END: Duration = Duration::from_secs(5);

/// What the gate does.
#[derive(Debug)]
pub(crate) struct Options {
    pub(crate) rtpengine: SocketAddr,
    /// The `recording-dir` of rtpengine.
    pub(crate) recording_dir: PathBuf,
    /// Where recordings go of which every packet was agreed to.
    pub(crate) out: PathBuf,
    /// The name of this gate, as the switchboard gives it with each call.
    pub(crate) recorder: String,
    pub(crate) purpose: String,
}

fn log(text: &str) {
    eprintln!("consent-client: gate: {text}");
}

/// Set when the process is told to end.
fn told_to_end() -> Result<Arc<AtomicBool>, String> {
    let flag = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&flag)).map_err(|e| e.to_string())?;
    }
    Ok(flag)
}

/// Runs until the process is told to end.
pub(crate) fn run(client: Client, options: Options) -> Result<(), String> {
    let end = told_to_end()?;
    if std::env::var_os(WORKER).is_some() {
        return worker::run(client, options, &end);
    }
    let rtpengine = Rtpengine::new(options.rtpengine);
    let places = Places::open(&options)?;
    // One gate at a time looks after a directory.
    let _lock = places.lock()?;
    if let Err(error) = rtpengine.ping() {
        log(&format!("{error}. Nothing is recorded until it does"));
    }
    while !end.load(SeqCst) {
        stop_all(&rtpengine, &places, &end);
        if end.load(SeqCst) {
            break;
        }
        log("a worker begins");
        let why = watch(&end)?;
        log(&format!("{why}: every open recording is stopped"));
        stop_all(&rtpengine, &places, &end);
        thread::sleep(Duration::from_millis(500));
    }
    stop_all(&rtpengine, &places, &end);
    Ok(())
}

/// Stops what an earlier gate left open, and nothing else. For a service manager, after
/// the gate has ended in whatever way.
pub(crate) fn stop_only(options: &Options) -> Result<(), String> {
    let places = Places::open(options)?;
    let _lock = places.lock()?;
    stop_all(&Rtpengine::new(options.rtpengine), &places, &AtomicBool::new(false));
    Ok(())
}

/// Stops every recording that is open. It goes on until rtpengine has said so for each
/// one: an rtpengine that does not answer may still record.
fn stop_all(rtpengine: &Rtpengine, places: &Places, end: &AtomicBool) {
    let mut silent = 0;
    loop {
        let open = places.open_stretches();
        let mut left = 0;
        for stretch in open {
            if let Err(error) = places.stop(rtpengine, stretch) {
                left += 1;
                if silent == 0 {
                    log(&error);
                }
            }
        }
        silent += 1;
        // At an end, somebody waits for it. The next start tries again.
        if left == 0 || (end.load(SeqCst) && silent >= 3) {
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// Starts a worker and returns why it is gone.
fn watch(end: &AtomicBool) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("the worker cannot be started: {error}");
    let program = std::env::current_exe().map_err(failed)?;
    let mut worker = Command::new(program)
        .args(std::env::args_os().skip(1))
        .env(WORKER, "1")
        // When this process is gone, the worker reads the end of it.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // A signal of the terminal is for the supervisor.
        .process_group(0)
        .spawn()
        .map_err(failed)?;
    let input = worker.stdin.take();
    let beat = Arc::new(AtomicU64::new(millis()));
    if let Some(mut output) = worker.stdout.take() {
        let beat = Arc::clone(&beat);
        thread::spawn(move || {
            let mut buffer = [0; 256];
            while output.read(&mut buffer).is_ok_and(|len| len > 0) {
                beat.store(millis(), SeqCst);
            }
        });
    }
    let why = loop {
        thread::sleep(BEAT);
        if let Ok(Some(status)) = worker.try_wait() {
            break format!("the worker ended ({status})");
        }
        if end.load(SeqCst) {
            drop(input);
            finish(&mut worker);
            return Ok("the gate ends".to_owned());
        }
        let silent = millis().saturating_sub(beat.load(SeqCst));
        if u128::from(silent) > HANGS.as_millis() {
            break format!("the worker said nothing for {silent} ms");
        }
    };
    let _ = worker.kill();
    let _ = worker.wait();
    Ok(why)
}

/// Lets a worker end by itself, but not for ever.
fn finish(worker: &mut Child) {
    let end = boot_time() + END;
    while boot_time() < end {
        if let Ok(Some(_)) = worker.try_wait() {
            return;
        }
        thread::sleep(BEAT);
    }
    let _ = worker.kill();
    let _ = worker.wait();
}

fn millis() -> u64 {
    u64::try_from(boot_time().as_millis()).unwrap_or(u64::MAX)
}

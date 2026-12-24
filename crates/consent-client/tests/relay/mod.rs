// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the gate tells to record: a real rtpengine if `CONSENT_TEST_RTPENGINE` names one
//! (scripts/check-rtpengine.sh does), and otherwise a small one of the test, which does
//! with its files what the real one was seen to do.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write as _;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The time between two packets of a voice.
const PACKET: Duration = Duration::from_millis(20);

pub struct Relay {
    pub address: SocketAddr,
    pub recording_dir: PathBuf,
    end: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// The calls of the small relay, with the file of each that is recorded.
    calls: Arc<Mutex<BTreeMap<String, Option<File>>>>,
    pub real: bool,
    /// The small one does what it is told to start, says nothing, and ignores the rest.
    pub silent: Arc<AtomicBool>,
}

impl Relay {
    /// `place` is for the files of the small one.
    pub fn new(place: &Path) -> Self {
        let (end, calls) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let silent = Arc::default();
        if let Ok(real) = std::env::var("CONSENT_TEST_RTPENGINE") {
            // Its address and its recording-dir.
            let (address, directory) = real.split_once(' ').expect("an address and a directory");
            let address = address.parse().expect("an address");
            let recording_dir = PathBuf::from(directory);
            let _ = fs::remove_dir_all(recording_dir.join("consent-gate"));
            return Self {
                address,
                recording_dir,
                end,
                threads: Vec::new(),
                calls,
                real: true,
                silent,
            };
        }
        let recording_dir = place.join("recordings");
        for name in ["pcaps", "metadata"] {
            fs::create_dir_all(recording_dir.join(name)).expect("a directory");
        }
        let socket = UdpSocket::bind("127.0.0.1:0").expect("a port");
        let address = socket.local_addr().expect("an address");
        let mut relay =
            Self { address, recording_dir, end, threads: Vec::new(), calls, real: false, silent };
        relay.answer(socket);
        relay.write();
        relay
    }

    /// Answers the control protocol.
    fn answer(&mut self, socket: UdpSocket) {
        socket.set_read_timeout(Some(PACKET)).expect("a time");
        let (end, calls) = (Arc::clone(&self.end), Arc::clone(&self.calls));
        let silent = Arc::clone(&self.silent);
        let directory = self.recording_dir.join("pcaps");
        self.threads.push(std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while !end.load(SeqCst) {
                let Ok((len, from)) = socket.recv_from(&mut buffer) else { continue };
                let text = std::str::from_utf8(&buffer[..len]).expect("a text");
                let (cookie, text) = text.split_once(' ').expect("a cookie");
                let field = |name: &str| {
                    let rest = text.split_once(name)?.1;
                    let (len, rest) = rest.split_once(':')?;
                    rest.get(..len.parse().ok()?)
                };
                let is_silent = silent.load(SeqCst);
                if is_silent && field("7:command") != Some("start recording") {
                    // But for the question whether it has the call.
                    if field("7:command") != Some("query") {
                        continue;
                    }
                }
                let mut calls = calls.lock().expect("the calls");
                let answer = match (field("7:command"), field("7:call-id")) {
                    (Some("ping"), _) => "d6:result4:ponge",
                    (Some(command), Some(id)) if calls.contains_key(id) => {
                        let call = calls.get_mut(id).expect("the call");
                        match command {
                            "start recording" if call.is_none() => {
                                *call = Some(new_file(&directory, id));
                            }
                            "stop recording" => *call = None,
                            _ => {}
                        }
                        "d6:result2:oke"
                    }
                    _ => "d12:error-reason15:Unknown call-id6:result5:errore",
                };
                drop(calls);
                if is_silent && field("7:command") == Some("start recording") {
                    continue;
                }
                let answer = format!("{cookie} {answer}");
                socket.send_to(answer.as_bytes(), from).expect("sent");
            }
        }));
    }

    /// Writes a packet to each file that is open.
    fn write(&mut self) {
        let (end, calls) = (Arc::clone(&self.end), Arc::clone(&self.calls));
        self.threads.push(std::thread::spawn(move || {
            while !end.load(SeqCst) {
                for file in calls.lock().expect("the calls").values_mut().flatten() {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("a time");
                    let seconds = u32::try_from(now.as_secs()).expect("a time");
                    let mut packet = Vec::new();
                    for number in [seconds, now.subsec_micros(), 4, 4, 7] {
                        packet.extend(number.to_le_bytes());
                    }
                    file.write_all(&packet).expect("written");
                }
                std::thread::sleep(PACKET);
            }
        }));
    }

    /// Two people talk, and the relay passes it on.
    pub fn call(&mut self, id: &str) {
        if !self.real {
            self.calls.lock().expect("the calls").insert(id.to_owned(), None);
            return;
        }
        let sockets = [(); 2].map(|()| UdpSocket::bind("0.0.0.0:0").expect("a port"));
        let port = |socket: &UdpSocket| socket.local_addr().expect("an address").port();
        let control = UdpSocket::bind("0.0.0.0:0").expect("a port");
        control.connect(self.address).expect("an address");
        control.set_read_timeout(Some(Duration::from_secs(5))).expect("a time");
        // The address of this machine as the container sees it.
        let us = std::env::var("CONSENT_TEST_HOST").unwrap_or("127.0.0.1".to_owned());
        let mut targets = Vec::new();
        for (number, (command, socket)) in ["offer", "answer"].iter().zip(&sockets).enumerate() {
            let sdp = format!(
                "v=0\r\no=- 1 1 IN IP4 {us}\r\ns=-\r\nc=IN IP4 {us}\r\nt=0 0\r\nm=audio {} RTP/AVP \
                 0\r\n",
                port(socket)
            );
            let text =
                |name: &str, value: &str| format!("{}:{name}{}:{value}", name.len(), value.len());
            let mut message = format!("{}_{number}_{} d", std::process::id(), port(socket));
            message += &text("call-id", id);
            message += &text("command", command);
            message += &text("from-tag", "one");
            message += &text("sdp", &sdp);
            if *command == "answer" {
                message += &text("to-tag", "two");
            }
            message.push('e');
            control.send(message.as_bytes()).expect("sent");
            let mut buffer = [0; 4096];
            let len = control.recv(&mut buffer).expect("rtpengine answers");
            let answer = String::from_utf8_lossy(&buffer[..len]).into_owned();
            let after = |mark: &str| {
                let rest = answer.split_once(mark).unwrap_or_else(|| panic!("{answer}")).1;
                rest.split([' ', '\r', '\n']).next().expect("a word").to_owned()
            };
            targets.push(format!("{}:{}", after("c=IN IP4 "), after("m=audio ")));
        }
        // What one sends goes to the port that the other was told.
        targets.reverse();
        let end = Arc::clone(&self.end);
        self.threads.push(std::thread::spawn(move || {
            let mut number: u16 = 0;
            while !end.load(SeqCst) {
                number = number.wrapping_add(1);
                let mut packet = vec![0x80, 0];
                packet.extend(number.to_be_bytes());
                packet.extend((u32::from(number) * 160).to_be_bytes());
                packet.extend([0, 0, 0, 1]);
                packet.extend([0xff; 160]);
                for (socket, target) in sockets.iter().zip(&targets) {
                    let _ = socket.send_to(&packet, target);
                }
                std::thread::sleep(PACKET);
            }
        }));
    }

    /// The files that the relay is writing. The gate takes away those that are stopped.
    pub fn files(&self) -> Vec<PathBuf> {
        let entries = self.recording_dir.join("pcaps").read_dir().expect("a directory");
        entries.map(|entry| entry.expect("an entry").path()).collect()
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.end.store(true, SeqCst);
        self.threads.drain(..).for_each(|thread| drop(thread.join()));
    }
}

/// A file as rtpengine names it. A second one for the same call has the same name, so
/// the first is written over.
fn new_file(directory: &Path, call_id: &str) -> File {
    let mut name = String::new();
    for byte in call_id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            name.push(char::from(byte));
        } else {
            let _ = write!(name, "%{byte:02X}");
        }
    }
    let path = directory.join(format!("{name}-cc2a7b20788e111e.pcap"));
    let mut file = File::create(path).expect("a file");
    file.write_all(&0xa1b2_c3d4_u32.to_le_bytes()).expect("written");
    file.write_all(&[0; 20]).expect("written");
    file
}

/// The times of the packets in a file, in milliseconds since 1970.
pub fn times(path: &Path) -> Vec<u64> {
    let bytes = fs::read(path).expect("a file");
    let number = |place: usize| {
        let bytes = bytes[place..place + 4].try_into().expect("4 bytes");
        u64::from(u32::from_le_bytes(bytes))
    };
    let (mut place, mut times) = (24, Vec::new());
    while place + 16 <= bytes.len() {
        times.push(number(place) * 1000 + number(place + 4) / 1000);
        place += 16 + usize::try_from(number(place + 8)).expect("a length");
    }
    times
}

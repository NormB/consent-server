# consent-client

For programs that ask
[consent-server](https://github.com/NormB/consent-server) before they record, use,
share or keep a conversation: a library, a command, and a gate for the media relay
[rtpengine](https://github.com/sipwise/rtpengine).

**State: first version.** No independent audit has been made. A yes does not make an act
lawful: it says that consent of the quality you asked for is on file.

## Install

```bash
cargo install --locked consent-client
```

From 0.4.2 on, each [release on GitHub](https://github.com/NormB/consent-server/releases) also has the
program for Linux on `x86_64` and `aarch64`, which needs no compiler and no library of the system: an archive,
and a package for Debian and Ubuntu.

```bash
arch=$(dpkg --print-architecture)
gh release download consent-client-v0.5.0 --repo NormB/consent-server
sha256sum -c --ignore-missing SHA256SUMS
sudo apt install "./consent-client_0.5.0-1_$arch.deb"
```

The library alone, without the command: `cargo add consent-client --no-default-features`.

## The command

```sh
consent-client --help > /dev/null
```

| Command | What it does |
|---|---|
| `ask` | Asks "may I?" and prints the answer. Exit status 0 is a yes, 1 a no, 3 no answer |
| `run ... -- COMMAND` | Starts a command only after a yes. If the yes has an age limit, it is renewed, and the command is ended when the yes ends. It is told to end up to 5 seconds before. It also ends when `consent-client` itself is ended, in whatever way, and what it leaves behind ends with it. A process that begins a process group of its own is not reached |
| `gate` | Lets rtpengine record only while there is a yes |
| `watch ... -- COMMAND` | Starts a command for each call whose files have to go, stay or be looked at: [the page about it](https://consent-server.com/docs/files/) |
| `withdraw` | Takes back what was agreed to, for a line or with a reference |
| `ready` | Says whether the server can answer yes to anybody. Exit status 0 if so, 1 if every answer is no, 3 no answer |
| `request` | Sends any request of the [interface](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#the-interface) |

Each needs `--url` and, but for `ready`, `--token-file`, and `--ca` for a server with a certificate of its own.
The connection has TLS 1.3 with ML-KEM (FIPS 203). `--require-post-quantum-certificate` takes
only certificates with ML-DSA (FIPS 204). `--allow-classical-tls` and `--allow-http` allow
less, and warn. A yes of a server that
[emulates signed numbers](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#an-emulation-for-tests)
is a no with the reason `test`, unless `--allow-test` is given. The
[README of the server](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#try-it)
goes through a call step by step.

## The gate for rtpengine

rtpengine records with its method `pcap` into a directory of the same machine. The switchboard
does **not** start the recording. The token of the gate needs the rights `ask` and `record`. It names the gate when it tells the server of a call:
`"recorder": "relay-1"`, with the Call-IDs of SIP.

```text
consent-client gate --url https://consent.example:8445 --token-file recorder.token \
  --recorder relay-1 --rtpengine 127.0.0.1:2223 \
  --recording-dir /var/spool/rtpengine --out /srv/recordings
```

- **Nothing before the yes.** The gate tells rtpengine to start only when it holds a yes.
- **It ends by itself.** Without a renewed yes the recording stops, also if the server cannot be
  reached. Nobody has to tell the gate anything.
- **Two processes.** One asks, and the other one watches it. If the first ends or says nothing
  for 3 seconds, the second stops every open recording. If the second ends, the first does.
- **Stop and start,** never pause. Each stretch is a file of its own. rtpengine writes over its
  own file when the same call is recorded again, so the gate takes it away first.
- **A closed folder.** A stretch stays in `consent-gate/closed` below the recording directory until
  the server has said in which intervals the consent that the rule needs was there. Only the packets of these
  intervals go to `--out`. The rest is deleted.

**What remains:**

- If both processes are killed in the same moment, rtpengine records on until somebody stops it.
  The next start of the gate does that, and so does `gate --stop-only`: let the service manager run
  it after the gate has ended, with systemd as `ExecStopPost=`. Of what was written meanwhile,
  only the packets of these intervals leave the closed folder.
- Between a no and the end of the recording lies up to about a second. These packets do not leave the
  closed folder either.
- A dispute keeps a stretch in the closed folder until a member of staff has closed it, and a hold until
  it has ended. Nothing of it is handed on before.
- The rule for the purpose needs a `max_age_s` of 5 or more.
- rtpengine knows a call by its Call-ID alone. If two sessions that have not ended have the same one,
  the gate records neither.
- The clocks of this machine and of the server may differ: the gate compares them. But this
  machine and rtpengine have to have the same one.
- Whoever reaches the control port of rtpengine can start a recording without the gate. The
  protocol has no protection, so keep it on a loopback address.

The tests run with rtpengine as it is on its branch `master` that day, without its kernel module.

## The library

Somebody can take a yes back at any moment. So each yes has an age limit, and the
program asks again before it is reached. The time counts from when the question was
**sent**. The server decided after that, so the yes ends less than its limit after
a withdrawal, however slow the network was.

```rust,no_run
use consent_client::{Client, Error, HeldYes, Question, Settings, boot_time};

/// Records as long as it may.
fn record(session: &str, mut write: impl FnMut()) -> Result<(), Error> {
    let client = Client::new("https://consent.example:8445", "cst_...", &Settings::default())?;
    let (answer, sent) = client.ask(&Question::new("record", session, "my recorder"))?;
    let Some(mut yes) = HeldYes::new(&answer, sent) else { return Ok(()) };
    while yes.may_use(boot_time()) {
        write();
    }
    Ok(())
}
```

- A yes for one act (`max_age_s` is 0) is good once, for an act that begins within 10
  seconds of the question.
- An error is never a yes. A program that cannot reach the server uses the yes that it holds to
  its end, and then stops.
- Each answer names an epoch. A new one means that the database of the server was restored, and
  every yes from before has ended: `HeldYes::see_epoch`.

### What may be kept of a call

Who called, when and for how long is data about people too. `may_keep` asks for the purpose
`call-data`, and a program that has a time limit of its own gives it along:

```rust,no_run
use std::time::Duration;
use consent_client::{Client, Error, Field, MayKeep, boot_time};

/// Stores what it may, each for its days.
fn archive(
    client: &Client, session: &str, store: impl Fn(&[Field], Option<u32>),
) -> Result<(), Error> {
    match client.may_keep(session, "my archive", Duration::from_secs(2))? {
        // Everybody agreed.
        MayKeep::Full(mut agreed) => {
            if agreed.held.may_use(boot_time()) {
                store(&agreed.fields, None);
                store(&agreed.party_fields, None);
            }
        }
        // Somebody did not answer: nothing about who they are.
        MayKeep::Part(mut agreed) => {
            if agreed.held.may_use(boot_time()) {
                store(&agreed.fields, None);
            }
        }
        // Nobody did, and the operator has other reasons.
        MayKeep::Fields(bases) => {
            for basis in &bases {
                store(&basis.fields, Some(basis.days));
            }
        }
        // The same, and what is stored of the call already must not be removed yet.
        MayKeep::Held(bases) => {
            for basis in &bases {
                store(&basis.fields, Some(basis.days));
            }
        }
        // Nothing, and what a later version may add.
        _ => {}
    }
    Ok(())
}
```

- **Only what is listed may be kept.** The library leaves out a field that it does not know, and a
  [basis](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#call-data-without-a-yes)
  that is not whole.
- `Full` means that each place of the call agreed or is a program. With `parties = "one"` a yes can
  be `Part`. A program that sees more people in the call than `places` says treats `Full` as
  `Part`.
- Each basis has its own fields and its own days. Do not put them together: what is kept for 30 days for
  one reason is not kept for 180 days for another.
- `Held` means that somebody has to keep the call: a lawsuit, a dispute or an open bill. Keep what you
  have of it, use it for nothing, and ask again. It allows nothing new. The server does not say
  why. Beside a yes the same is in `on_hold`. If a call has
  more than one session and one of them is on hold, remove nothing of the whole call.
- An error allows nothing. A server that is not ready or that emulates signed numbers gives
  `NotSure`, which allows nothing either.
- **An error and `NotSure` do not end a hold.** Remove nothing because of them, and ask again.

## License

MIT or Apache-2.0, at your option.

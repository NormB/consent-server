# consent-client

For programs that ask
[consent-server](https://github.com/NormB/consent-server) before they record, use,
share or keep a conversation.

**State: in design.** Nothing is published. This crate has one part today: how long
a yes may be used. The part that sends the question does not exist, and neither does
a server that could answer.

## Why a program may not keep a yes

Somebody can take a yes back at any moment. So each yes has an age limit, and the
program asks again before it is reached. The time counts from when the question was
**sent**. The server decided after that, so the yes ends less than its limit after
a withdrawal, however slow the network was.

```rust
use std::time::Duration;

use consent::Decision;
use consent_client::HeldYes;

/// Records as long as it may. `boot_time` reads a clock that goes on while the
/// machine sleeps, and `ask` sends the question.
fn record(boot_time: impl Fn() -> Duration, ask: impl Fn() -> Decision, mut write: impl FnMut()) {
    let sent = boot_time();
    let Some(mut yes) = HeldYes::new(&ask(), sent) else { return };
    while yes.may_use(boot_time()) {
        write();
    }
}
```

A yes for one act (`max_age_s` is 0) is good once, for an act that begins within 10
seconds of the question.

## License

MIT or Apache-2.0, at your option.

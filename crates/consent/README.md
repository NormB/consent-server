# consent

The model and the decision of
[consent-server](https://github.com/NormB/consent-server): who agreed, to what,
until when, and how surely it was them.

[consent-server](https://crates.io/crates/consent-server) decides with it. A program that
only asks needs [consent-client](https://crates.io/crates/consent-client) instead.

`may_i` answers one question: may this be done, with this conversation, now? It says
yes only if enough of the people in the call have agreed: all of them, or just one
where the law asks for no more and you have set it so. It must also have been checked
well enough who they are, and nobody may have said no or taken it back. If it does not
know, the answer is no. Every no has its reasons.

How many have to agree is a setting for each purpose. `Parties::All` is the default.
`Parties::One` is for places where the consent of one person is enough. The caller
chooses: the library does not guess the law.

- **A yes** means that consent of the required quality is on file. It does not
  mean that the act is lawful.
- **A no** means that it is not on file. It does not mean that the act is
  unlawful.

A purpose can be made from another one, as a transcript is from a recording: `PurposeRule::from`. Then a
no to the source is a no to this too, until a yes to this in a later answer, and a yes holds only while
that to the source does. With `PurposeRule::needs_source` it also needs a yes to the source, as a
transcript does. The records need `given_in` for that: which of them were one answer.

The library opens no file and no socket, and has no clock: the caller gives it the
records and the time. The caller also says what was checked. It checks no
signature and sends no message itself.

## Example

Jane calls and says that she is John. She agrees that the call is recorded and
that John's history is shared.

```rust
use std::collections::BTreeMap;

use consent::{
    About, Answer, Conversation, ConversationId, Decision, Detail, Evidence, Party, PartyKind,
    PersonId, Purpose, PurposeRule, Question, Record, Rules, Scope, Subject, Time, may_i,
};

let record: Purpose = "record".parse()?;
let share: Purpose = "share".parse()?;
// Recording needs the yes of the line, level 0. Sharing needs that of the
// person, level 2. These are the defaults.
let rules = Rules::new(1, BTreeMap::from([
    (record.clone(), PurposeRule::new(About::Participant)),
    (share.clone(), PurposeRule::new(About::Person)),
]))?;

let now = Time::from_unix(1_800_000_000);
let id = ConversationId::new("call-1");
let john = PersonId::new("per_5Kd");
// She says that she is John. Nothing was checked.
let caller = Party::new(PartyKind::Human, now).taken_for(john.clone(), vec![Evidence::Claim]);
let call = Conversation::new(id.clone(), now, vec![caller]);

let yes = Answer::Given { detail: Detail::Full, from: now, until: Time::from_unix(1_800_086_400) };
let line = Subject::Participant { conversation: id.clone(), party: 0 };
let person = Subject::Person { person: john, scope: Scope::One(id) };
let records = [
    Record::new(1, line, record.clone(), yes),
    Record::new(2, person, share.clone(), yes),
];

// The call may be recorded: the yes covers the line that she is on.
assert!(may_i(&rules, &Question::new(&record, &call), &records, now).is_yes());

// Nothing of John's may be shared.
let Decision::No(no) = may_i(&rules, &Question::new(&share, &call), &records, now) else {
    panic!("Jane is not John");
};
assert_eq!(no.reasons[0].code.as_str(), "level-too-low");
# Ok::<(), Box<dyn std::error::Error>>(())
```

The [specification](https://github.com/NormB/consent-server/blob/main/docs/spec.md)
has each rule with its test.

## License

MIT or Apache-2.0, at your option.

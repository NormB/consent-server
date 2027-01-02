# Design of consent-server

State: 25 December 2026. **Version 0.4 is built**: levels 0, 1 and 2, and one recorder. What is
for later is a plan, and says so. This document says how it works and why. The exact
rules are in [spec.md](spec.md); where the two differ, the specification holds.

How to read the claims: a linked statement about a standard or a law was read at that
source on 23 December 2026. **Own choice** means that no standard asks for it. Nothing
here is legal advice.

| Word | Meaning |
|---|---|
| Operator | Who runs the server and is responsible for the recordings |
| Line | One end of one call. One or more people may speak on it |
| Participant | Whoever is on one line of one call. We may not know who it is |
| Person | Somebody the operator knew **before** the call, with a contact on file |
| Purpose | One use: `record`, `transcribe`, `share`, `train`, `keep` |
| Evidence | What was seen or checked: a key press, a signed number, a confirmed code |
| Level | 0 to 3: how sure we are that a participant **is** a person |
| Decision | The answer yes or no, with reasons and an age limit |
| vCon | A file that holds one conversation: parties, recording, attachments ([core draft 05][core]) |
| STIR/SHAKEN | A signature by a telephone company on the calling number ([RFC 8224][rfc8224], [RFC 8588][rfc8588]) |

## 1. The question, and what this is not

**"May I do this, with this conversation, now?"** The server answers yes only if enough
of the people have agreed to that purpose, all or one as the operator has set it, the evidence reaches the level the
operator set, and nobody has withdrawn or disputed it. Otherwise it answers no.

It is designed beside three other projects, and each has a question of its own:

| Project | Its question |
|---|---|
| [sipnab](https://sipnab.com/) | What happened on the network? |
| [vcon-server](https://vcon-server.com/) | Where is the conversation, and who read it? |
| **consent-server** | **May I?** |
| [scitt-server](https://scitt-server.com/) | Can I show later what was recorded, and that it has not changed? |

**It is not:**

- **A judge of the law.** Yes means "consent of the required quality is on file". No
  means "it is not on file". It does not mean that the act is unlawful.
- **A register of other legal grounds.** Consent is one of six bases that the
  [lawful basis draft][lb] lists. Who *must* record under a law does not ask this
  server.
- **An identity provider**, a customer database, a cookie banner or a marketing tool.
- **A lie detector.** It says how a claim was checked, never that a person is honest.

**What the drafts leave open.** The [vCon core draft][core] (section 4.4.7) says that
STIR, a login or possession of a device "is often not sufficient proof of the identity of
the person at the other end", and has a parameter `validation` for how a party was
checked. The [lawful basis draft][lb] asks whether a specific person gave the basis,
but neither uses that parameter nor has a level of its own. That gap is this project.

**It is not the first consent service.** [OpenFGC][ofgc] (Apache-2.0, in Go) has
purposes, expiry, revocation and audit, and its server component is called
`consent-server` too. In its documentation we found no call or line, no assurance
level and no age limit on an answer, and these are the hard part here. We read its
documentation and did not run it. The two projects have nothing to do with each
other.

## 2. Model

### Two subjects, never mixed

- **The participant.** If Jane says yes to recording, that is a yes for *the line she
  is on, in this call*, whatever name she gives. The server cannot tell voices apart,
  so it covers whoever speaks on that line. The prompt should say so: "you and anyone
  with you on this line".
- **The person** is John. Nothing counts for John unless evidence links him, at the level
  that the purpose needs.

| `about` | Purposes | Default level |
|---|---|---|
| `participant` | `record`, `transcribe` | 0: no name is needed |
| `person` | `share`, `train`, `keep`, and any yes for future calls | 2 |

What was said is one thing, as sound or as text. So the rule for `transcribe`, which is also the
purpose for captions, summaries and notes, may not be weaker than that for `record`.

**What is made from a recording ends with it.** A purpose can name its source with `from`. A no to the
source is a no to it, until a yes to it in a later answer. Each record has a random word for the
answer in which it was given, because an order in time alone would let one answer say no to
the sound and yes to its text. In doubt the no wins. A transcript needs a yes to the recording that holds,
beside its own: whoever keeps what was said, as sound or as text, has asked for both.

**The last word says for how much.** A yes counts narrowly: for its line, its recipient and its
calls. What it is less for counts widely, as a no does, because whoever says "a summary only" does not
think of an earlier yes for all calls. If nobody can tell which of two came last, the one for less holds.

**Another reason in law is not consent.** What an operator keeps of a call for an invoice stands in
`other_basis`, beside `allow: false`. So a program that does not know the field keeps nothing. It is for call
data alone, from a closed list of fields, and an objection ends what rests on an interest of
the operator.

**Four rules keep Jane's yes from becoming John's:**

1. **A conversation is one of John's only if, in that conversation, the participant was
   linked to John** at the level that the purpose needs. If not, no yes of John for "all my
   calls" reaches it. So John's later yes to `train` does not cover the call in which Jane
   used his name.
2. **A standing yes to `record` never replaces asking the line**, unless this participant was
   linked to the person at level 2. John's standing yes does not record Jane on his telephone.
3. **A purpose about a person at level 0 is refused at the start**, unless its rule says
   `allow_weak`. Then it is named at each start.
4. **A claimed name is never written as a fact**, for example as the name of a party in a vCon.

### The record

| Part | Content |
|---|---|
| **Handle** | A random number of its own. The signed record has only a code with a salt over whom it is about, and an erasure removes the link |
| **Who** | A participant, or a person |
| **Purpose** | One token: 1 to 64 of `a-z 0-9 _ . -` |
| **Scope** | This conversation, or this person's conversations from a date on; `summary` or `full`; for sharing, the named recipient |
| **What was asked** | Id, version and language of the exact text |
| **Answer** | Given, refused, withdrawn |
| **Evidence** | What was seen, when, who reported it, what the server checked itself, and **for exactly what** |
| **Level** | Worked out by the server from the evidence. No client can send one |
| **Validity** | From, until. There is no "for ever": the default end is 12 months (own choice) |

Nothing is overwritten. A new answer is a new record that names the old one.

The parts can be mapped to the consent record of ISO/IEC TS 27560 with the
[guide of the W3C community group][dpvg].

### How long the yes of a participant lives

- It covers **only the data of that conversation**, for the uses and the period that the text
  names. It never joins a person's file. The default period is 90 days, at most 12 months (own
  choice).
- `record` includes storing the recording and reading it for that period. `keep` means longer
  than that, and needs the person.
- **The participant gets a withdrawal reference**: ten random digits, spoken in the call.
  Without it, somebody with no name and no contact on file could never take anything back.
  With it and the date of the call, anyone can stop the use of that conversation and have it
  deleted, at level 0. It reaches nothing else, and tries are limited.
- The record also remembers which person was **claimed**. When the real John disputes, the calls
  made in his name are found.

### All parties of a call

- **Everybody has to agree**, by default: `parties = "all"`. The operator may set
  `parties = "one"` for a purpose, where the consent of one person is enough. Laws differ: US federal law accepts the consent of [one party][usc2511], under
  conditions; others ask for all. The operator chooses; the server does not guess.
- **One no is a no for the whole.** A mixed recording cannot be split safely.
- **Somebody joins:** with `parties = "all"` the answer changes to no until they have agreed. With
  `"one"` it stays as it is, unless they say no.
- **Somebody leaves:** what is recorded from then on is without them, so it needs no yes of theirs. They
  are in what was recorded before, so every other use still does. Their no stays a no for the call,
  until the same person says yes on another line and a contact of theirs has confirmed both.
- **Staff** are a party too. A standing record of theirs counts when the switchboard reports
  that they are logged in on that line.
- **A program** is marked `machine`. It needs no consent and can give none.
- **Several people on one line:** the server cannot know. The prompt should ask.
- **A program hears too.** Where an AI agent or its provider gets the audio, the operator can
  add a purpose for that, such as `assist`, which is asked before the agent is connected.
- **A stated child:** no, for every purpose. Nobody can agree for somebody else in the first
  versions. Nothing guesses an age from a voice.

### Withdrawal and dispute

GDPR [article 7(3)][gdpr7]: withdrawal must be possible at any time and as easy as giving
consent, and what was done before stays lawful.

| What it does | Withdrawal: "I no longer agree" | Dispute: "That was not me" |
|---|---|---|
| Meaning | The yes was good until now | The yes may never have existed |
| Effect | All new use stops | The same, also if nothing is on file for this line and one party is enough |
| Earlier decisions | Listed | Listed **and marked doubtful** |
| Ends by | A new yes | A member of staff closes it, with a reason |

Each stop is filed for the line on which it was said, and for the person if it reaches them. A name can be
wrong or go: what was said on the line stays with it.

**Stopping is cheap, deleting is checked.** A false stop costs the operator some use of data;
a refused true stop costs a person their right.

| Who says stop, at level 0 | Reaches |
|---|---|
| Somebody on a line | This conversation, and the records of the one person whom *this line* was taken for |
| Somebody with a reference | That conversation, and its deletion |
| Anybody who names a member of staff | Nothing. Staff stop their own record after a login |

So Jane can pause John's consent, but she cannot destroy his data. Deleting a person's data
needs level 2.

## 3. Assurance levels

| Level | Evidence | Shows | Does **not** show |
|---|---|---|---|
| **0 claimed** | The person said a name, or nothing | Somebody on this line said it | Who |
| **1 number attested** | A valid STIR/SHAKEN signature with attestation **A**, and a personal number that was on this person's file **before** the call | A telephone company says that its customer may use this number | That the customer is on the phone |
| **2 contact confirmed** | A code spoken in this call comes back from a contact known **before** the call, together with a word from the message to it | Whoever holds John's contact was in touch with *this caller* and approved *this request* | That the caller is John. That John read it with care |
| **3 identity checked** (later) | A login with a passkey, or a digital identity document, over the shown request | Control of an account or document bound to John | That he was free to choose |

- These are not the levels of [NIST SP 800-63A-4][nist63a], which has its own for checked
  identities. A telephone number alone reaches none of those.
- **Each decision names the method as well as the level**, because two methods of one
  level fail in different ways.
- **Evidence counts only for what it showed:** these purposes, this scope, this recipient, this
  version of the text. It never raises the participant for anything else in the call.
  "Treat this call as yours" is a request of its own.

### Contacts

A number says something about a person only if it is that person's alone.

| Contact | Counts for |
|---|---|
| Personal mobile number or app | Levels 1 and 2 |
| Landline, household, company, or a number on the file of two people | Nothing |
| Changed in the last 7 days before the call, or given during it (own choice) | Nothing |
| Not confirmed for 12 months (own choice). Numbers are given to new owners | Nothing |
| Email | Nothing |

### Level 1 in detail

The [SHAKEN standard][atis74] (section 5.2.4) defines three values. Only **A** says that the
company knows its customer **and** the customer's right to the number. B, C, a missing,
bad, old or copied signature give level 0, and so does a forwarded call.

- **"A" is about a customer, not a person**, and no mark of honesty. In
  [November 2026][tn], one vendor saw 33.2 % of calls arrive with A, and 65 % of the calls
  signed by the ten most prolific signers of robocalls had it.
- [RFC 8588][rfc8588] (section 10) expects these tokens to be removed before calls leave
  the network of the telephone companies. So the first question to a carrier is: "Do you
  pass the Identity header?"

### Level 2 in detail

1. The switchboard speaks a code of six digits to the caller.
2. The server writes to John's known contact, with a word that is only in this message:
   "Example Bank: somebody on the phone with us wants to share this recording with Acme Ltd,
   as you. If this is you, reply K7QX and the six digits you hear in the call. If not, reply
   NO."
3. The word and the code together confirm this one request. NO opens a dispute at once.

In a call back to the contact, the request is read out, and the person keys in the code. No
word is needed, because the operator dials.

- **Why the code from the call:** it ties the reply to this caller. Without it, a John who
  approves by habit would let Jane through. [NIST SP 800-63B-4][nist63b] (section 3.1.3) no
  longer accepts a mere approval on the second device.
- **Why the word from the message:** it shows that the message arrived there. Without it, Jane
  hears the code and sends it herself, in a text with John's number as a false sender.
- One use, 10 minutes, five tries. The standard asks for one use and at most 10 minutes.
- The server sends nothing itself: a program of the operator does. The texts are in English in
  version 0.1.
- An app is better than a text message: NIST calls codes over the telephone network
  *restricted*. **Email gives no level.** The same section forbids it.
- The same telephone for the call and for the message adds little more than its screen lock.
  The method is then `same-number`, and a rule can refuse it.
- STOP, QUIT and other words with which people end text messages mean: not confirmed, and no
  more messages. They are no withdrawal, and our texts do not offer them as an answer.

### John and Jane, step by step

Jane calls and says: "I am John. Yes, you may record. Yes, share my history with Acme."

| The purpose needs | What happens | Result |
|---|---|---|
| **0, about the participant** (`record`) | She hears the text and presses 1 | **Yes**, for this line in this call. John's file is untouched, and she gets a reference |
| John later agrees to `train` for all his calls | This call was never linked to him | **Not covered** |
| **0, about the person**, if an operator allows it | Her word links her to John | **Jane wins.** The rule needs a named option, and each start warns |
| **1**, from her own telephone | Her number is not on John's file | **No** |
| **1**, with John's number faked | There is no signature with A | **No**. If a careless company signs, **Jane wins** |
| **1**, from John's telephone | The number matches | **Jane wins** |
| **2**, from any telephone | John's contact shows the request. John replies NO, or nothing | **No**, and John learns of the attempt |
| **2**, John approves by habit | He does not have the code | **No** |
| **2**, with a false sender | She sends the code in John's name, but lacks the word | **No** |
| **2**, on the landline of a household, or with an office number | The contact is not John's alone | **No** |
| **2**, a number that a stranger has by now | Not confirmed for 12 months, or the stranger lacks the code | **No**, but the stranger may read the request |
| **2**, with John's unlocked telephone | She sends the code herself | **Jane wins** |
| **2**, John is talked into it | She rings John on another line and reads him the code | **Jane wins.** The shown request is the only defence |
| **3**, with John's telephone | The passkey asks for his finger, face or PIN | **No**, unless she can unlock that too |
| **3**, John is forced | He logs in under threat | **Yes.** No technology here sees this. He can withdraw later |

### Voices

**A voice match is never proof and never raises a level.** The server has no voice check and
stores no voiceprint.

- [NIST SP 800-63B-4][nist63b] (section 3.2.3) does not allow the comparison of voices for
  authentication.
- Detecting fakes is not solved. In the [ASVspoof 5 challenge][asv1], the best system had
  an equal error rate of 2.59 %, with outside training data, in the laboratory.
- A voiceprint is itself sensitive data. One would need consent to take the voiceprint with
  which one wants to check the consent.

A warning from outside, such as "this may be a synthetic voice", could later *lower* trust.
Against a clone, a code to a known contact works, because the clone does not have John's
telephone.

## 4. Rules and decisions

- **Default deny.** Unknown purpose, unknown party, no record, too low, too old, server
  not sure: no. There is no setting for the opposite.
- **A purpose about a person below level 2 is refused** unless a named option allows it.
  Then it is warned about at each start.
- Raising a level takes effect at once, also for old records: their evidence is judged
  again.
- Rules have a version, and each decision names it.

The first check that fails gives the main reason; all reasons are listed. The
[specification](spec.md) has the order.

```json
{
  "allow": true,
  "agreed_since": "2026-12-23T14:02:31Z",
  "max_age_s": 60,
  "basis": [{"party": 0, "level": 0, "method": "claim"}],
  "rules": 14,
  "position": {"epoch": "b71f...", "seq": 48213}
}
```

- `allow` is only true or false. "Ask for a code" can be a hint beside a no, so no program can
  mistake it for half a yes.
- **`agreed_since`** is the moment from which the needed consent was there: with `parties = "all"`
  that of everybody who is there now, with `"one"` that of the first who agreed. Nothing taken
  before it is covered. For a finished call, the server gives the intervals.

### How long a yes may be used

**The bound: after something that ends a yes is stored, no correct client starts a new act, or
a new piece of a long act, later than `max_age` after that moment, or 10 seconds where
`max_age` is 0.** A withdrawal ends a yes, and so do a dispute, somebody who joins, a level
that falls and a new rule.

- The client counts from when it **sent** the question. The server decided after that, so
  no two clocks have to agree.
- The client uses a clock that goes on while the machine sleeps.
- `max_age` is at most 15 minutes. The defaults are 60 seconds for a purpose about a
  participant, and 0 for one about a person.
- With 0, a yes covers the start of one act. A long act is cut into pieces that each ask.
- A running recording renews its yes every 30 seconds.
- If the clock of the server is earlier than its last entry, every answer is no: otherwise ended
  consents would look good.

**If the server cannot be reached,** a held yes lives to its end, then it is no. There is no
setting to go on. So one server without a second one means that an outage ends every
recording that depends on it within a minute. That is the price of "if in doubt, no".

**What the bound does not cover:** copies that were handed out, programs that ignore the
rule, and an act that is already finished.

### A restored backup

An old copy of the database brings back withdrawn yeses, closed disputes, old contacts and
erased people, and the server cannot see from the file that it is old. So:

1. **A stop log.** Each act that ends a yes is also written to a second file, on another volume
   that is not part of the backup: a refusal, a withdrawal, a dispute, a change of a contact,
   somebody who joins or leaves, a stated child, a yes for less than the one before, and whom a line
   is taken for. An erasure and a hold are there too, and end no yes. It is sealed. An erasure
   blanks the acts that name the person, and the chain over their hashes still holds. "Done" is
   said when both are on disk. Beside it is a mark that says how far the database had come, and
   a file that says which no was said again, and when.
2. **At each start** the database is compared with the stop log, the mark and the last checkpoint.
   If it is behind, the missing acts are done again before the first answer. A yes that was lost
   stays lost, which is safe. If it was for less than an earlier one, that is an act, and the
   earlier one ends too: for one call, the server files a no in the place of the lost yes.
3. **If the stop log is missing or too short**, the server stays closed until a named member of
   staff releases it. The release is an entry of its own. First it does what the good part of the
   stop log has. If that is not enough, staff say whether this is the database that was in use or a
   backup, and of a backup each yes ends.
4. **A position is an epoch and a number.** Each restore begins a new random epoch, and a client
   that sees a new epoch drops every yes that it holds.

Somebody who restores all files together to one old moment is not noticed, unless a checkpoint
is kept elsewhere, for example with scitt-server.

## 5. With the other projects

**Today none of the three asks this server anything.** The plan:

| Program | Would send | Would ask |
|---|---|---|
| A recorder or voice gateway | Start of the call, parties, key presses, who joins | `record`, before it records and again and again |
| sipnab | What it saw of the call | Later: "no yes, no content" |
| vcon-server | Which copies it gave out | The purpose of each read or export |
| scitt-server | Receipts | Nothing. It gets only hashes, never a person |

**A server that nobody asks stops nothing.** So version 0.1 has one point of control: a
*gate* for the media relay [rtpengine](https://github.com/sipwise/rtpengine). Its tests run with a
real rtpengine, built from its branch `master`, and with calls that the tests make. Nobody has used it in
production.

```text
switchboard              consent-server              gate                   rtpengine
 | plays the text           |                         |                        |
 | key press 1  ----------->| files the yes           |                        |
 |                          |<---- may I record? -----|                        |
 |                          |----- yes, 60 s -------->|--- start recording --->|
 |                          |<---- renew, each 30 s --|                        |
 | caller presses 0 ------->| withdrawn               |                        |
 |                          |----- no --------------->|--- stop recording ---->|
```

- **Nothing before the yes.** The recording does not start when the call is answered.
- **Stop and start**, never pause and resume. Each stretch is a file of its own.
- **It ends by itself.** Without a renewed yes the gate stops the stretch. No message has to
  arrive, and nobody has to do anything.
- **If the gate dies or hangs**, a supervisor on the same machine stops all open stretches. If both
  are killed in one moment, the recording goes on until the next start of the gate, or until the
  service manager runs `gate --stop-only`. Of what was written meanwhile, only what lies in
  the intervals leaves the closed folder.
- **A second lock:** stretches go to a closed folder. The gate hands on only what lies in the
  intervals that the server confirms.
- **The switchboard reports the key press**, not the AI agent, which can be talked into things.

For other uses, a command of the client starts a program only after a yes, and ends it when the
yes ends.

Later:

- sipnab only observes. A no can keep it from storing content. A yes can never make it
  store more than its own rules allow.
- vcon-server keeps its own check and works without this server.

**What goes into a vCon** is a snapshot: a `lawful_basis` attachment after the
[draft][lb], with subject, level and method. It cannot change when John withdraws, so
readers have to ask the server. A claimed name is never written as the name of a party.

## 6. Checking a signed number

This is level 1. **It was verified against our own test authority, and not yet on a carrier's
line.** The server checks the
signature itself; others pass the raw header on. The checks follow
[ATIS-1000074][atis74] (section 5.3.1) and [RFC 8224][rfc8224] (section 6.2).

- The list of trusted certificate authorities for the United States is public
  ([ATIS-1000084][atis84], section 7.1). We found no licence text for it, so no copy will
  be shipped: each installation fetches its own.
- Such a list is good for about a day. If it is too old and cannot be fetched, the result is
  "unknown", which is level 0.
- The address of a certificate comes from outside, so it is fetched only over https, from a
  host that the operator named, at a public address, without redirects.
- A token is good for 60 seconds around the arrival of the call (own choice). One that appears in
  a second call counts in neither.

- For tests there is an emulation: an authority of our own, with test calls. It is loaded by an
  option of its own, every answer and record is marked, and no yes of it counts for a server
  without that option.

These signatures are classical (ES256): the standard fixes that. They are not post-quantum.

## 7. Protecting the store itself

This store knows who agreed to what, with contacts. It is worth stealing.

| Kept | Not kept |
|---|---|
| Opaque person id, contacts, a claimed name if the operator wants it | Address, birthday, documents |
| What was checked, when, and the result | Audio, transcript, voiceprint |
| Id of the text, key pressed, time | The vCon |

| Subject | Choice |
|---|---|
| Traffic | HTTPS only, TLS 1.3 with ML-KEM ([FIPS 203][fips203]) by default. Anything weaker is an option with a name |
| Disk | Contacts, Call-IDs and names of staff are sealed with AES-256-GCM, contacts under a key for each person. The file as a whole is not encrypted: ids of people, times and purposes can be read in it, so the disk should be |
| Finding a number | HMAC-SHA-384 with a secret key. A plain hash of a telephone number is found by trying all numbers |
| Own signatures | Each record and each checkpoint: ML-DSA-65, or ML-DSA-87 ([FIPS 204][fips204]), as a JWS with the names of [RFC 9964][rfc9964]. There is no classical choice |
| Certificates | With ML-DSA for clients that can check it, and a classical one for others. No public authority that we know issues the first |
| Rights | A token of its own for each task. None can both report what happens in a call and change contacts or deliver replies: whoever can do both can invent a John |
| Programs with AI | May ask and may stop. They can never agree, add evidence, see a code or change a contact |

### Erasure and proof

They contradict each other: John may ask for deletion, and the operator may have to show that
somebody agreed. So:

- The contacts of a person have a key of their own. An erasure destroys it, and removes every link
  from a record to John.
- An event has the random handle of its record, purpose, level, method, text and time. It has no
  name, number, person id, Call-ID or vCon uuid.
- A journal holds `HMAC-SHA-384(salt, event)` for each event, over canonical JSON
  ([RFC 8785][rfc8785]). A kept event can still be opened after an erasure.
- One signed checkpoint for each interval, with one random dummy entry in it, so that quiet times do
  not show.
- Later, scitt-server gets the hash of a list, never a name, a number, a person id or a plain hash of
  one. The [European Data Protection Board][edpb] writes, for blockchains, that hashes of
  personal data are in general personal data too.
- What stays after an erasure shows that *somebody* agreed. **It is no evidence about John.**
- By default an erasure removes the entries too, and only their codes stay. The operator can keep
  them. Whether it may stay is a legal question.

## 8. Threats, and what remains

| Threat | Defence | What remains |
|---|---|---|
| **Jane says that she is John** | Participant and person apart; the four rules of section 2; the code of the call from the known contact | Jane with John's unlocked telephone; John talked into it |
| Jane **clones John's voice** | Voices count for nothing | As above |
| A **false sender** answers for John | The word that is only in the message | Somebody who can read John's messages |
| A **shared or passed-on number** | Kinds of contacts, two files, 12 months | Wrong data of the operator |
| Jane has John's contact **changed first** | A right of its own; 7 days; a message to the **old** contact | A clerk who is fooled |
| Jane **withdraws** as John | It stops use only and deletes nothing | Nuisance |
| **John is forced** | Quiet withdrawal later | Real, and unsolved |
| **The operator presses** ("agree or we hang up") | The version of the text is on file | The server cannot judge if consent was free |
| A recording of John's "yes" is **played** | A yes belongs to one call and one text; key press before speech | Purposes at level 0 |
| **Stolen telephone, SIM swap** | An app before text messages; level 3 later | Level 2 falls. John can dispute on another way |
| A caller tells an AI agent **"the customer has agreed"** | Nothing takes a level; the switchboard reports key presses, not the agent | A spoken yes that the agent reports, if the operator allows speech |
| A **false switchboard** sends key presses | A token for each one, limits | A stolen token can invent them |
| The **recorder runs on** | It ends by itself, supervisor, closed folder | Some seconds of audio in the closed folder |
| **An old backup** is restored | Stop log, checkpoint, epoch (section 4) | All files restored together |
| **Flooding John** with messages | 3 messages an hour (own choice), then a warning | - |
| The **server is switched off** | Then every answer is no | Whoever can stop the server can stop recordings |

**The operator is trusted.** Somebody who owns the server, the recorder and all keys can make
up a consent. A log such as scitt-server makes it hard to do so *afterwards*. It shows when
something was written, not whether it was true.

## 9. What we may say

- Never "compliant", "legally valid consent", "proves consent" or "FIPS validated".
- Say: records what was asked, what was answered, and how the person was checked.
- A level is a technical statement. We know of no law that uses these levels.
- A long list of forced yeses still looks good on paper. The server cannot see that.

## 10. Versions

| Version | Content |
|---|---|
| **0.1**, built | The server with levels 0 and 2, messages through a program of the operator, withdrawal, dispute and the withdrawal reference, "who relied on it", journal and stop log, and one recorder that really stops |
| **0.2**, built | Level 1: the check of signed numbers, with the lists of the United States, and an emulation for tests |
| **0.3**, built | What is made from a recording ends with it; what a text asks for; the end of stored data by age, deletion with a receipt, and holds; what is kept of a call without a yes, and objections |
| **0.4**, built | A yes of a person says on which line it was asked, and a call can go on without somebody who has left |
| After that | Questions from vcon-server and sipnab; what a store reports after a deletion ([SRV-171](spec.md#9-what-a-store-reports-after-a-deletion)); a page where people see and stop their consents; tools for AI agents that may ask and stop; level 3; representatives; a second server |

No dates are promised. Shape: a library without network, files or clock (`consent`), one
server program with one SQLite file in which what names a person is encrypted, and a client library that holds the rule on the
age of a yes, so that nobody has to write it again.

## 11. Open

- The gate, the stop log and the journal have been tested by us and used by nobody. Each can turn out
  differently in use.
- For every use but the recording, somebody who has left a conversation still has to have agreed: the
  server does not know which part of it is without them.
- Somebody who says no, is cut off, dials in again and says yes is not recorded in that call, unless a
  contact of theirs confirms both lines. Without that nobody knows that it is the same person.
- One database, one writer: how many calls at a time it can serve was not measured.
- The split between participant and person at level 0 is our own idea. Whether a law accepts
  consent for a line without a name, and whether 90 days are right, are questions for a lawyer.
- 7 days, 10 minutes, 15 minutes, 90 days and 12 months are choices, not measurements.

Decided: one server for each company that is responsible, not one for several.

An objection to any of this is welcome:
[open an issue](https://github.com/NormB/consent-server/issues).

[core]: https://datatracker.ietf.org/doc/html/draft-ietf-vcon-vcon-core-05
[lb]: https://datatracker.ietf.org/doc/html/draft-howe-vcon-lawful-basis-03
[rfc8224]: https://www.rfc-editor.org/rfc/rfc8224.html
[rfc8588]: https://www.rfc-editor.org/rfc/rfc8588.html
[atis74]: https://cstga.ca/wp-content/uploads/2025/11/ATIS-1000074.v003-SHAKEN.pdf
[atis84]: https://access.atis.org/higherlogic/ws/public/download/86574/ATIS-1000084.v004.pdf
[tn]: https://transnexus.com/blog/2026/shaken-statistics-november/
[nist63a]: https://pages.nist.gov/800-63-4/sp800-63a.html
[nist63b]: https://pages.nist.gov/800-63-4/sp800-63b.html
[rfc9964]: https://www.rfc-editor.org/rfc/rfc9964.html
[fips203]: https://csrc.nist.gov/pubs/fips/203/final
[fips204]: https://csrc.nist.gov/pubs/fips/204/final
[asv1]: https://arxiv.org/abs/2408.08739
[gdpr7]: https://gdpr-info.eu/art-7-gdpr/
[rfc8785]: https://www.rfc-editor.org/rfc/rfc8785.html
[edpb]: https://www.edpb.europa.eu/documents/guideline/guidelines-022025-on-processing-of-personal-data-through-blockchain_en
[usc2511]: https://www.law.cornell.edu/uscode/text/18/2511
[dpvg]: https://w3c-cg.github.io/dpv/guides/consent-27560.html
[ofgc]: https://github.com/wso2/openfgc

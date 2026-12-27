# Changelog

Changes that somebody who uses the project would notice. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions will
follow [Semantic Versioning](https://semver.org/). Each crate has its own
versions. An entry says what changed, then the effect, what to do, the limits and
where to read more.

## [Unreleased]

### Added

- **Website: a page lists the standards and drafts, each with its status.**
  - Effect: It says who wrote a document, whether it has expired, and what is used here. A weekly check reports what changed.
  - Docs: [Standards and drafts](https://consent-server.com/docs/standards/)
- **Website: the pages describe the first version instead of a plan.**
  - Effect: [Status](https://consent-server.com/docs/status/) says how to install it, what is built and what is not.
- **Website: it says that one person's consent can be enough.**
  - Was: The front page said that everybody has to agree, which is the default and not the law everywhere.
  - Effect: `parties` is named beside the first sentence, with both of its values.
  - Docs: [What a yes means](https://consent-server.com/docs/what-a-yes-means/)

## [consent-server 0.3.3] - 2026-12-26

### Security

- **`consent-server`: a no stays with a line when the name on it goes.**
  - Was: With `parties = "one"`, an erasure or a dispute closed as `other-person` could end a no of a line without a yes.
  - Effect: Each no is filed for the line too, and an erasure leaves all that reached it, with its time.
  - Do: With `parties = "one"`, look at calls of erased people and closed disputes. A no can have two handles in `records`.
  - Limit: What was lost with an earlier version cannot be found again. After an erasure, `record_days` begins anew for its calls.
- **`consent-server`: a restore keeps the name of whoever joined.**
  - Was: The stop log lacked a name given while joining, and one not on file in the copy was dropped. Their no missed the line.
  - Effect: The name is there after a restore, with each no and each dispute of this person.
  - Do: Make a new backup after the update. Names given while joining before it are only in the database.
- **`consent-server`: a stop that is said again reaches a line that is named later.**
  - Was: It was not filed if no yes of this person was known. A line named later could then count as a yes.
  - Effect: It is filed again if a line without a name agreed in between, or somebody agreed for all of their calls.
  - Limit: A no repeated on a named line is not filed again for another's yes. If either line later gets the other's name, that yes counts.
- **`consent-server`: only a release opens a server that is closed.**
  - Was: After a deletion or an erasure, the next start could open it. Stops that only the stop log had were lost.
  - Effect: The deletion counts at once. It is written to the stop log with the release.
- **`consent-server`: a NO to a message counts also after the call was deleted.**
  - Was: The answer was `nothing-asked`, and a yes for all calls from that call stayed.
  - Effect: For a day it opens a dispute about all that is in this name.
  - Do: Close it with `other-person` and without `calls`. Then such a yes never counts again.
- **`consent-server`: closing a dispute holds after a restore, and a wrong call is refused.**
  - Was: A closing about a line of staff could be lost. With a mistyped call, the disputed yes counted again.
  - Effect: The closing says whom it was about. A call without this person gives 404, and the dispute stays open.
- **`consent-server`: a no and a name count whatever else is wrong.**
  - Was: A wrong `by`, `scope`, answer or unknown member dropped each no beside it. A wrong `kind` or `staff_login` dropped the name.
  - Effect: The error still comes, and the no and the name are in force.
- **`consent-server`: an objection is filed for the line too.**
  - Was: If the line turned out to be somebody else, the objection of whoever spoke there ended.
  - Effect: It stays with the line. Whoever overrules the first one overrules both, as long as the line has the name.
  - Limit: An objection from before the update has none for its line.
- **`consent-server`: time after the end of a session is looked at too.**
  - Was: A call with the same Call-ID that began later was not seen, although a gate can still record then.
  - Effect: `/agreed` leaves that time out as well.
  - Limit: If the Call-IDs are gone, by `call_days`, an erasure or a deletion, a shared time is not known.

### Fixed

- **`consent-server`: an erasure is done also beside a damaged record.**
  - Was: It failed with 500 each time.
  - Effect: What cannot be read is a no for its line.
- **`consent-server`: `second_copy` is right also for what was said before.**
  - Was: A repeated no or name said true, also if the stop log had not taken the first one.
  - Effect: It is tried again, and the answer says whether both have it.

## [consent-server 0.3.2] - 2026-12-26

### Security

- **`consent-server`: an open dispute is a no also where one party is enough.**
  - Was: With `parties = "one"`, a disputed line without an answer did not stop the yes of another line.
  - Effect: The answer is `disputed`, and nothing of the recording is handed on, until a member of staff has closed it.
  - Do: If you use `parties = "one"`, look at recordings of calls with a dispute.
- **`consent-server`: a dispute about a call reaches each line of the person.**
  - Was: Only the first line taken for the person was reached. A person named on a disputed line kept their yes.
  - Effect: Each such line is `disputed`. If it was somebody else, what was filed for this person in the call never counts again.
- **`consent-server`: a call with more than 64 parties stays a no.**
  - Was: When the last party became known, the answer could be yes, although later ones were not counted.
  - Effect: The answer is `parties-not-known`. To say what the 65th party is gives 409 with `too-many`.
  - Limit: Whoever has left counts too. For more than 64, begin a new session.
- **`consent-server`: a no is filed also with a wrong time or text beside it.**
  - Was: A mistake in `at`, `prompt`, `recipient`, `detail` or `days` dropped it.
  - Effect: The error still comes, and the no is in force. Without a good `recipient` it is a no to all.
  - Do: Nothing. A no needs neither `at` nor `prompt` any more.
- **`consent-server`: a time in which two sessions had one Call-ID is not agreed.**
  - Was: If the gate had not seen both in one list, it could hand that time on.
  - Effect: `/agreed` leaves it out, also for sessions in which somebody was erased. The gate needs no update from 0.3.1.
  - Do: End each session when its call is over. One that nobody ended counts for a day.
  - Limit: Of a session whose data was deleted, nobody knows the time any more.
- **`consent-server`: a stop counts also if another record is damaged.**
  - Was: One record that did not fit its signature made a withdrawal fail with 500, also for another purpose.
  - Effect: The stop is filed. A yes that rests on such a record still gives an error.
- **`consent-server`: a deletion holds after a restore, also when a dispute followed it.**
  - Was: Since 0.3.0, that dispute kept the data in the old copy, if the call still ran at the backup. The answer stayed `deleted`.
  - Effect: The data is removed at the start. The same holds for calls that `record_days` had removed.
  - Do: If you restored a backup with 0.3.0 or 0.3.1, close open disputes. Then the data goes.
  - Limit: In a restored copy, a dispute no longer keeps an old call that only a hold had kept, once the hold ends.
- **`consent-server`: noes that change nothing add nothing to the database.**
  - Was: Each repeated no, and each withdrawal for another recipient or an unknown purpose, added entries.
  - Effect: A repeated no names the entry that is there. After 64 withdrawals of single things, the next one withdraws everything.
  - Do: Let your web page pass on only purposes and recipients that you have.

## [consent 0.3.2] - 2026-12-26

### Security

- **`consent`: a party can be disputed without a record.**
  - Was: Only a record could be. With `Parties::One`, a disputed participant who had not answered stopped nothing.
  - Effect: With the new field `Party::disputed`, every answer is no.
  - Do: If you use the library without the server, set it while a dispute about this participant or person is open.

## [consent-server 0.3.1] - 2026-12-25

### Security

- **`consent-server`: one person's yes no longer counts for a second line in their name.**
  - Was: With `about = "person"`, a yes to one call counted for each line that was taken for this person.
  - Effect: If there is more than one such line, each needs evidence of its own. The reason is `not-linked`.
  - Do: For each such line, ask for a confirmation with `"link": true`.
  - Limit: Somebody who was on two lines, also one after the other, confirms for each. For one that has left, that works only during the call.
  - Docs: [Two lines of one person](crates/consent-server/README.md#two-lines-of-one-person)
- **`consent-server`: a no with `"scope": "all"` counts for all calls.**
  - Was: It was refused on a line without evidence, and otherwise counted for this call only.
  - Effect: It reaches what a withdrawal on this line reaches. `reached` in the answer says what that is.
- **`consent-server`: a no is filed also beside something that is refused.**
  - Was: An unknown purpose in the same answer, or another mistake in a report about a child, dropped it.
  - Effect: The answer still names the mistake. What says no is in force.
- **`consent-server`: whoever joins is in the call, even if the report is refused.**
  - Was: With an unknown person or a wrong number, nobody was added, and the answer stayed yes.
  - Effect: The error still comes, and names the place. With `parties = "all"`, the answer is no until they agree.
  - Do: Do not report them again. Send what is known to `/v1/sessions/ID/parties/PLACE`.
- **`consent-server`: an open dispute also covers what is filed after it.**
  - Was: Without an earlier record for the purpose, a later yes counted.
  - Effect: The answer is `disputed` until a member of staff has closed it, in every later call of this person too.
  - Do: Close disputes soon, because they reach further now.
- **`consent-server`: the same stop again adds nothing to the database.**
  - Was: Each withdrawal with a valid reference added entries, and later answers became slower.
  - Effect: Without a yes since the last one, the answer is `done` and nothing is filed.
- **`consent-server`: one address can have 256 of the 1024 connections over HTTPS.**
  - Effect: More are closed at once, so others still get through.
  - Do: Behind a proxy that passes TLS on, limit each client there.
- **`consent-server`: a Call-ID in two open sessions is listed for no recorder.**
  - Was: A recorder could take both calls for one, and record them with the yes of one.
  - Effect: Such a Call-ID is missing in `/v1/recordings` until only one of the sessions is open.
  - Do: Update the gate too. End each session when its call is over.

### Added

- **`consent-server`: each answer for `call-data` says how many parties the call has.**
  - Was: With `parties = "one"`, a yes did not show that somebody had not answered.
  - Effect: `places` is the number of parties, and `programs` names the places of programs.
  - Docs: [Call data without a yes](crates/consent-server/README.md#call-data-without-a-yes)

## [consent-client 0.3.1] - 2026-12-25

### Security

- **`consent-client`: the gate records no call whose Call-ID two sessions have.**
  - Was: It could record both calls with the yes of one.
  - Effect: It stops, and hands on nothing from the time in which there were two.
  - Do: Update the server too, which also sees the sessions of other recorders.
- **`consent-client`: `run` ends its command in time when the server does not answer.**
  - Was: It could go on for some seconds after the yes had ended.
  - Effect: The command is told to end up to 5 seconds before that, and is gone then.
- **`consent-client`: the gate refuses an answer of rtpengine with very many levels.**
  - Was: One could end the gate.

### Added

- **`consent-client`: `may_keep` says which data about a call may be kept.**
  - Effect: A Rust program gets the fields of a yes, or those of each basis with its days. It gives a time limit of its own.
  - Do: Keep only what is listed. An error allows nothing.
  - Limit: The command `consent-client` prints the whole answer, as before. An older server never gives `Full`.
  - Docs: [What may be kept of a call](crates/consent-client/README.md#what-may-be-kept-of-a-call)

## [consent 0.3.1] - 2026-12-25

### Security

- **`consent`: one person's yes no longer counts for a second line in their name.**
  - Was: With `About::Person`, a yes to one conversation counted for each participant that was linked to this person.
  - Effect: If there is more than one, each needs evidence of its own. The reason is `NotLinked`.
  - Do: Nothing. If you use the library without the server, put into each link what speaks for it.

## [consent-server 0.3.0] - 2026-12-25

### Changed

- **`consent-server`: the database has a new format.**
  - Effect: A database of 0.1 or 0.2 gets it at the first start. Its records still count, and can still be checked.
  - Do: Back up the data and the stop log before: 0.2 refuses the new format. That start also begins the deletions asked for earlier.
- **`consent-server`: `cert create` writes both certificates into one pair of files.**
  - Was: The one with ML-DSA was in `ml-dsa-cert.pem` and `ml-dsa-key.pem`.
  - Effect: `cert.pem` and `key.pem` hold both, the classical one first. With `--algorithm ml-dsa-65` they hold that one alone.
  - Do: For new files, give `--tls-cert cert.pem --tls-key key.pem` once. Files made before still work.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: what is not one certificate of each kind with its key stops the start.**
  - Effect: Refused are two of one kind, a key without its certificate, and a certificate of no key and no chain. The message says where.
  - Do: Of two classical ones, such as ECDSA and RSA, keep one. Take out certificates that are in no chain.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: `transcribe` may not be easier to get than `record`.**
  - Was: Each had a rule of its own, and the one for the text could be weaker.
  - Effect: What was said is one thing, as sound or as text. A weaker rule, or one without `record`, stops the start.
  - Do: Make `transcribe` at least as strict as `record`, and raise `version`. `check-rules` names what is weaker.
  - Docs: [A transcript is like the recording](crates/consent-server/README.md#a-transcript-is-like-the-recording)
- **`consent-server`: with `[keep]`, a silence of more than 7 days needs one confirmation.**
  - Was: Every later time counted. Now a clock that is wrong could end what is stored for good.
  - Effect: The server is `not-ready`: nothing ends and no yes is given, but each stop counts. Without `[keep]` nothing changes.
  - Do: If the clock is right, a member of staff sends `POST /v1/release` once.
  - Docs: [How long it is kept](crates/consent-server/README.md#how-long-it-is-kept)
- **`consent-server`: a dispute that was closed stays closed after a restore.**
  - Was: The stop log had only the dispute, so a restore opened it again.
  - Effect: The closing is in the stop log too, and the answer says so in `second_copy`.
- **`consent-server`: a person with an open dispute cannot be erased.**
  - Was: The erasure went through, and the lines stayed disputed.
  - Effect: The answer is 409 `held`, as for a hold. The open dispute is what somebody still has to look at.
  - Do: Close the dispute, then erase.
- **`consent-server`: a rule for `voiceprint` is refused.**
  - Was: It was a purpose like any other.
  - Effect: A yes in a call is not enough for a print of somebody's voice, so the start stops.
  - Do: Take the rule out.
- **`consent-server`: a signed record says less about the call and the contact.**
  - Was: It had the start of the call from which it counts, and the age of the contact in seconds.
  - Effect: It says only "at least 7 days" and "within a year". The start is in the database alone, covered by a code.
  - Limit: Records that were signed before keep what they have, and count as before. An older version cannot open the database.
- **`consent-server`: a deletion removes the data of the call here too.**
  - Was: It marked the call, so that every answer was no and a recorder deleted its files.
  - Effect: Call-IDs, codes, answers and signed records of the call go, in the stop log too. `own_data` says whether it is done.
  - Do: Back up before the first start. It also does 1000 of the deletions asked for before, and each checkpoint 1000 more.
  - Docs: [A deletion, and what is left of a yes](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)

### Added

- **`consent-server`: one pair of files can hold an ML-DSA certificate and a classical one.**
  - Was: Only the first certificate was served, and nothing said so.
  - Effect: Each client gets the one that it can check. The order does not matter, and a SIGHUP reads both again.
  - Limit: A client with ML-DSA has to trust the authority of that certificate.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: `cert create` makes a certificate with ML-DSA-87 too.**
  - Effect: `--algorithm ml-dsa-87` makes one alone. `--days` takes up to 825 days, as in vcon-server.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: the rules can say which purposes each text names.**
  - Was: A yes counted for each purpose that the switchboard sent, whatever the text asked for.
  - Effect: With a list of texts, a yes for another purpose is refused. A no always counts.
  - Do: Add a `[[prompt]]` with `id`, `version` and `purposes` for each text. Without any, each start warns.
  - Limit: The server cannot hear the text. It relies on your list.
  - Docs: [Which text asks for what](crates/consent-server/README.md#which-text-asks-for-what)
- **`consent-server`: what is stored can end by age.**
  - Was: Nothing ended by age.
  - Effect: `[keep]` has `call_days` for Call-IDs and codes of numbers, and `record_days` for all else about a call.
  - Do: Choose both. Without them everything stays, and each start warns.
  - Limit: A person's file ends with an erasure, and not by age. Backups are yours to remove.
  - Docs: [How long it is kept](crates/consent-server/README.md#how-long-it-is-kept)
- **`consent-server`: a hold keeps a conversation, also from a deletion.**
  - Effect: `POST /v1/sessions/ID/hold` goes before a deletion, age and an erasure. Whoever asks gets one of three words as the reason.
  - Limit: Answers for all calls of its persons stay too. It holds only what this server has. A store of recordings has holds of its own.
  - Docs: [A deletion, and what is left of a yes](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)
- **`consent-server`: after a deletion a signed receipt can still answer for a yes.**
  - Effect: It has the text, its version, the day and salted codes. `POST /v1/receipts` finds it by any reference or number, at most 100 at once.
  - Docs: [A deletion, and what is left of a yes](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)
- **`consent-server`: a no to the recording ends what is made from it.**
  - Was: Each purpose stood alone. After a no to `record`, a yes to `transcribe` still counted.
  - Effect: `from` in a rule names the source. A yes also names the records of its sources.
  - Do: Add `from = "record"` to `share` and `train`. `transcribe` has it already. Each start names a rule without it.
  - Limit: Of answers before this version, a no to the recording wins over a yes to the transcript.
  - Docs: [What is made from a recording](crates/consent-server/README.md#what-is-made-from-a-recording)
- **`consent-server`: call data that is kept without a yes is named, beside the no.**
  - Effect: `[basis]` names the reason, the fields and the days. The answer to `call-data` has them in `other_basis`, and stays `allow: false`.
  - Limit: The server does not check whether your reason is a good one, or what your programs keep.
  - Docs: [Call data without a yes](crates/consent-server/README.md#call-data-without-a-yes)
- **`consent-server`: somebody can object to what is kept without a yes.**
  - Effect: `POST /v1/objections` ends each basis of `legitimate_interests` for a call or a person. Staff can overrule it, with a fixed reason.
  - Docs: [Call data without a yes](crates/consent-server/README.md#call-data-without-a-yes)

## [consent-client 0.3.0] - 2026-12-25

### Changed

- **`consent-client`: the version that goes with `consent-server` 0.3.0.**
  - Effect: Its commands and its library are those of 0.2.1. `ask` prints a no with all that the server sends, so also `other_basis`.
  - Limit: No command acts on `other_basis`: `run` and the gate take it for the no that it stands beside.

## [consent 0.3.0] - 2026-12-25

### Added

- **`consent`: a purpose can be made from another one.**
  - Effect: `PurposeRule::from` names the source. A no to it is a no here, and both have to hold.
  - Do: Set `given_in` in each record, one word for each answer. Without it a no to the source wins.
  - Docs: [consent](crates/consent/README.md)

### Changed

- **`consent`: `PurposeRule` can be cloned, and is no longer copied by itself.**
  - Effect: It has a name in it now, that of its source.
  - Do: Write `.clone()` where a rule is used twice.

## [consent-server 0.2.1] - 2026-12-25

### Changed

- **`consent-server`: messages name the file or option and the kind of fault.**
  - Effect: A PEM file that cannot be read is named. Rules, tokens and JSON have the line of the fault.

## [consent-client 0.2.1] - 2026-12-25

### Changed

- **`consent-client`: messages name the option and the kind of fault.**
  - Effect: A wrong value has the name of its option, and a wrong address is named as the address of the server.

## [consent-server 0.2.0] - 2026-12-23

### Added

- **`consent-server`: signed calling numbers (STIR/SHAKEN) give level 1.**
  - Effect: A token with attestation A counts if every check passes and the number is on the file of this person alone.
  - Do: Start with `--stir-trust` and `--stir-cert-host`, fetch the lists daily, and pass on the `Identity` header.
  - Limit: Verified against our own test authority, not yet on a carrier's line. The signatures are ES256, which is classical.
  - Docs: [Signed numbers](crates/consent-server/README.md#signed-numbers)
- **`consent-server`: `stir-test` emulates signed calls for tests.**
  - Effect: It makes an authority of our own and tokens: good, expired, unknown, taken back, or with a broken signature.
  - Limit: Every answer and record is marked as a test. No yes of it counts for a server without `--stir-test-trust`.
  - Docs: [An emulation](crates/consent-server/README.md#an-emulation-for-tests)

### Changed

- **`consent-server`: a rule can ask for level 1.**
  - Was: Only levels 0 and 2.
  - Effect: About a person it needs `allow_weak`, because whoever has the telephone of a person can agree for them.
- **`consent-server`: the database has a new format.**
  - Effect: A database of 0.1 gets it at the first start.
  - Do: Make a backup before: 0.1 refuses a database with the new format.

### Fixed

- **`consent-server`: with `parties = "one"`, `agreed_since` is when the first person agreed.**
  - Was: It moved to when the last person joined, although nobody else had to agree.
  - Limit: The intervals of a recording were right before.
- **`consent-server`: the page says that one person's consent can be enough.**
  - Effect: `parties` is a setting for each purpose. All is the default, and one is for places where that is enough.
  - Docs: [The file of rules](crates/consent-server/README.md#the-file-of-rules)

## [consent-client 0.2.0] - 2026-12-23

### Added

- **`consent-client`: a yes from an emulation of signed numbers is a no.**
  - Effect: The answers of such a server are marked. The command, the library and the gate refuse its yes with the reason `test`.
  - Do: For a test, start with `--allow-test`, or set `Settings::allow_test`. Each start warns.
  - Docs: [The command](crates/consent-client/README.md#the-command)

### Changed

- **`consent-client`: the page and the help speak of the needed consent.**
  - Was: They said that everybody had agreed, which is so only with `parties = "all"`.
  - Effect: The program does the same as before.

## [consent 0.2.0] - 2026-12-23

### Changed

- **`consent`: rules can ask for level 1.**
  - Was: Levels 1 and 3 were refused.
  - Effect: A rule about a person at level 1 needs `allow_weak`, as at level 0, and `Rules::weak` names it.

### Fixed

- **`consent`: with `Parties::One`, `agreed_since` is when the first person agreed.**
  - Was: It moved to when the last person joined, although nobody else had to agree.
  - Effect: A no that a yes replaced still counts: nothing before that yes is covered.

## [consent-server 0.1.0] - 2026-12-23

### Added

- **`consent-server`: `serve` answers "may I?" over HTTPS.**
  - Effect: A yes needs a rule, everybody's consent at the level of the rule, and no withdrawal or dispute. In doubt it is a no.
  - Limit: It has levels 0 and 2. Signed numbers come with 0.2. A yes does not make an act lawful.
  - Docs: [Try it](crates/consent-server/README.md#try-it)
- **`consent-server`: a code through a known contact gives level 2.**
  - Effect: The code of the call and the word of the message have to come back from a contact that was known for 7 days.
  - Do: Name a program that sends messages with `--message-command`.
  - Limit: The texts are in English. After the first import of contacts nobody reaches level 2 for a week.
  - Docs: [A code through a known contact](crates/consent-server/README.md#a-code-through-a-known-contact)
- **`consent-server`: consent can be withdrawn and disputed, by callers without a name too.**
  - Effect: Ten digits stop one conversation later. A dispute finds the calls in somebody's name, and who relied on them.
  - Docs: [The interface](crates/consent-server/README.md#the-interface)
- **`consent-server`: a restored backup does not bring back what was withdrawn.**
  - Effect: A second file has each act that ends a yes. A start does what the database lacks, or stays closed.
  - Do: Put `--stop-log` on another volume, outside of the backup.
  - Limit: Whoever restores both to one old moment is not noticed.
  - Docs: [Backups](crates/consent-server/README.md#backups-and-a-restored-database)
- **`consent-server`: connections and signatures are post-quantum by default.**
  - Effect: TLS 1.3 with ML-KEM (FIPS 203) only, and each record is signed with ML-DSA-65 (FIPS 204).
  - Do: For other clients, start with `--allow-classical-tls`.
  - Limit: The database file as a whole is not encrypted.
  - Docs: [What is protected](crates/consent-server/README.md#what-is-protected-and-how)

### Changed

- **`consent-server`: it needs Rust 1.89 to build, and a C compiler.**
  - Was: Rust 1.85.

## [consent-client 0.1.0] - 2026-12-23

### Added

- **`consent-client`: `gate` lets rtpengine record only while there is a yes.**
  - Effect: Nothing is recorded before the yes. Recording stops when the yes ends, and when the gate ends or hangs.
  - Limit: If both of its processes are killed at once, recording goes on until the next start, or `gate --stop-only`.
  - Docs: [The gate for rtpengine](crates/consent-client/README.md#the-gate-for-rtpengine)
- **`consent-client`: a command asks, and starts a program only after a yes.**
  - Effect: `ask`, `run`, `withdraw` and `request` talk to the server over TLS with ML-KEM (FIPS 203).
  - Docs: [The command](crates/consent-client/README.md#the-command)
- **`consent-client`: the library sends the question.**
  - Effect: `Client::ask` and `renew` give an answer with the time at which it was asked, and `boot_time` reads the clock.
  - Docs: [The library](crates/consent-client/README.md#the-library)

### Changed

- **`consent-client`: `HeldYes` takes the new type `Answer`.**
  - Was: It took a `Decision` of the crate `consent`.
  - Effect: A yes of another epoch, after the server was restored, ends every yes that is held.

## [consent 0.1.0] - 2026-12-23

### Changed

- **`consent`: the version that the first server uses.**
  - Effect: Nothing is different from 0.0.1. From now on a change that breaks a caller needs 0.2.0.

## [consent 0.0.1] - 2026-12-23

### Added

- **`consent`: the question "may I?" and its answer.**
  - Effect: `may_i` says yes only if everybody who has to agree has agreed, at the level that the rules ask for.
  - Limit: The caller gives it the records and says what was checked. It stores nothing and checks no signature.
  - Docs: [consent](crates/consent/README.md)

## [consent-client 0.0.1] - 2026-12-23

### Added

- **`consent-client`: how long a yes may be used.**
  - Effect: `HeldYes` counts from when the question was sent, so a yes ends in time after a withdrawal.
  - Limit: Nothing sends the question yet.
  - Docs: [consent-client](crates/consent-client/README.md)

## [consent-server 0.0.1] - 2026-12-23

### Added

- **`consent-server`: `check-rules` reads a file of rules.**
  - Effect: It says what each purpose asks for, and refuses what cannot work.
  - Limit: This is no server yet: it opens no port and stores nothing.
  - Docs: [The file of rules](crates/consent-server/README.md#the-file-of-rules)

[Unreleased]: https://github.com/NormB/consent-server/commits/main

# Changelog

Changes that somebody who uses the project would notice. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions will
follow [Semantic Versioning](https://semver.org/). Each crate has its own
versions. An entry says what changed, then the effect, what to do, the limits and
where to read more.

## [Unreleased]

### Added

- **A voice bot can ask before it listens and before it records.**
  - Effect: One file for Python, `examples/consent_bot.py`, takes the key and says whether the voice may be used. `examples/livekit` has a whole bot.
  - Do: Play the question as a sound file, and never let the AI decide what is a yes.
  - Limit: It was not tried with a real telephone, nor with a real speech service.
  - Docs: [Voice bots](https://consent-server.com/docs/voice-bots/)
- **Website: a page lists the standards and drafts, each with its status.**
  - Effect: It says who wrote a document, whether it has expired, and what is used here. A weekly check reports what changed.
  - Docs: [Standards and drafts](https://consent-server.com/docs/standards/)
- **Website: the pages describe the first version instead of a plan.**
  - Effect: [Status](https://consent-server.com/docs/status/) says how to install it, what is built and what is not.
- **Website: it says that one person's consent can be enough.**
  - Effect: `parties` is named beside the first sentence, with both of its values.
  - Docs: [What a yes means](https://consent-server.com/docs/what-a-yes-means/)
- **Website: a page plays a call on your own machine, without a telephone system.**
  - Effect: The script `try.sh` starts a trial server, and you ask and answer. You see a no, a yes and a new no.
  - Docs: [Get started](https://consent-server.com/docs/getting-started/)
- **Website: a page explains the first errors and each reason of a no.**
  - Effect: It says what happened, why, and what to do. A glossary explains the words.
  - Docs: [When something goes wrong](https://consent-server.com/docs/errors/), [glossary](https://consent-server.com/docs/glossary/)
- **Website: three pages say how to ask, record and connect a telephone system.**
  - Effect: Each step has a command to try, for the text, the answer, a recorder that stops, and rtpengine.
  - Docs: [Ask people](https://consent-server.com/docs/asking/), [recorder](https://consent-server.com/docs/recorder/), [telephone system](https://consent-server.com/docs/connect/)
- **Website: four pages say how to stop, delete, erase and restore.**
  - Effect: Each step has a command to try, also for "that was not me" and for a broken disk.
  - Do: Read the two words `current` and `restored` before you need them.
  - Docs: [Stop](https://consent-server.com/docs/stop/), [disputes](https://consent-server.com/docs/disputes/), [erase](https://consent-server.com/docs/erase/), [restore](https://consent-server.com/docs/restore/)
- **Website: five pages say how to run a server and confirm a person.**
  - Effect: A unit for systemd, certificates, tokens, rules, and a message to a person's own telephone, each with commands.
  - Docs: [Service](https://consent-server.com/docs/service/), [certificates](https://consent-server.com/docs/tls/), [tokens](https://consent-server.com/docs/tokens/), [rules](https://consent-server.com/docs/rules/), [confirm](https://consent-server.com/docs/confirm/)
- **Website: a reference of all requests, error codes, commands and options.**
  - Effect: Each request has an example, each code says what to do, and a page has the update from 0.3 to 0.4.
  - Docs: [Requests](https://consent-server.com/docs/requests/), [codes](https://consent-server.com/docs/codes/), [commands](https://consent-server.com/docs/commands/), [update](https://consent-server.com/docs/update/)
- **Website: pages about a restore with two stories, and about the clock.**
  - Effect: Each number of `409 two-stories` is explained, and what a wrong clock does to the calls of that time.
  - Docs: [Two stories](https://consent-server.com/docs/two-stories/), [the clock](https://consent-server.com/docs/service/#clock)
- **Website: guides for Asterisk, and for Kamailio and OpenSIPS with rtpengine.**
  - Effect: Both people of a call hear a text and press a key, and the call is recorded after a yes.
  - Limit: They were tried with test calls and development versions, not with real telephones or released versions.
  - Docs: [Kamailio](https://consent-server.com/docs/kamailio/), [OpenSIPS](https://consent-server.com/docs/opensips/), [Asterisk](https://consent-server.com/docs/asterisk/)

## [consent-server 0.5.1] - 2027-01-02

This release contains security fixes. Install it.

### Fixed

- **`consent-server`: after a restore, a corrected name brings no older yes into that call.**
  - Effect: The line can have agreed to less. Older yeses of the right person do not count in that call, on any line.
  - Do: Ask the person again in that call, or in a new one.
  - Limit: A release and a crash count as a restore. It also holds if nothing was lost, and if the name was corrected before it.
  - Docs: [Restore](https://consent-server.com/docs/restore/), [disputes](https://consent-server.com/docs/disputes/)
- **`consent-server`: a refused yes for less counts, whatever was said in another call.**
  - Effect: A no to another call alone, a moment before, does not keep the yes for more in this call.
- **`consent-server`: after a restore, a line that waits for a person always gets the name.**
  - Effect: It gets it when they are on file again, also if the copy had noes in their name. A no on it reaches all calls.
  - Do: At `409 ask-again`, also for a later name or one more party, put the person on file and begin a new call.
- **`consent-server`: an orderly stop frees the directories at once.**
  - Effect: A start right after it works, also if the program for messages was starting at that moment.
  - Limit: After a kill the start can say for a moment that another process uses them. Start again then.

## [consent-server 0.5.0] - 2027-01-02

This release contains security fixes. Install it.

### Changed

- **`consent-server`: the first start changes the format of the database, and 0.4 cannot open it.**
  - Effect: The start prints how many more contacts get no messages, because a STOP holds for the number.
  - Do: Stop the server and copy the data, the stop log and the tokens together before the update.
  - Limit: The way back is all three copies. What was taken back since then has to be sent again.
  - Docs: [Update to 0.5](https://consent-server.com/docs/update-0-5/)
- **`consent-server`: a transcript needs a yes to the recording too.**
  - Effect: Without it the reason is `source-missing`, also for captions that nobody stores and for what is made from a transcript.
  - Do: Let each text that names `transcribe` name `record` too, before the update. Each start names those that do not.
  - Limit: Calls from before the update keep the old rule for each yes of then, with `old_rule` in the answer.
  - Docs: [A transcript](crates/consent-server/README.md#a-transcript-is-like-the-recording), [the update](crates/consent-server/README.md#before-an-update-to-05)
- **`consent-server`: a STOP holds for the number, whoever has it, until START comes from it.**
  - Effect: `POST /v1/replies` can answer `started` and `not-stopped`. `PUT /v1/people/ID` says in `stopped` which contacts get no messages.
  - Do: Tell people that START allows messages again. Staff cannot end a STOP.
  - Limit: It also ends when the last person who had the number is erased.
  - Docs: [Put a person on file](https://consent-server.com/docs/requests/)
- **`consent-server`: calls that 0.4 deleted wait for your staff after the update.**
  - Effect: `GET /v1/holds` has them in `unconfirmed`, because 0.4 did not keep who recorded them. The first start says how many.
  - Do: Look once for their files, and confirm each call.
  - Docs: [Files of old deletions](https://consent-server.com/docs/update-0-5/#6-look-for-the-files-of-old-deletions)
- **`consent-server`: a report of a new call can be sent twice, with a `key`.**
  - Effect: The same report within a minute gets the same session, with `already`. Else the answer is `key-used` or `bad-key`.
  - Do: Make a random key for each call, and never from the Call-ID. Update the server first: 0.4 refuses the member.
  - Limit: After an answer or any other request about the call, the key is used.
  - Docs: [A call begins](https://consent-server.com/docs/requests/#new-session)
- **`consent-server`: an erasure says which calls the person had.**
  - Effect: `calls` has each session, its recorder and who was told yes. The `reason` and `note` of your staff go with the person.
  - Do: Look for files of these calls in your other systems. Afterwards the server cannot name them.
  - Docs: [Erase a person](https://consent-server.com/docs/erase/)
- **`consent-server`: staff can delete a call without the ten digits.**
  - Effect: `POST /v1/sessions/ID/delete` with `by` and `reason`. It needs the right `resolve`.
  - Limit: It waits for a hold, a dispute and the end of the call, as with the digits.
  - Docs: [Delete a call](https://consent-server.com/docs/requests/#delete-call)
- **`consent-server`: a yes for less that is refused ends the yes for more.**
  - Effect: After "a summary only" that came too late, the call is a no. The refusal names the noes in `records`.
  - Do: Ask again after each refused yes. After `late`, wait more than 10 seconds.
  - Limit: For all calls it reaches this one and later ones, and no older one.
  - Docs: [Which came first](crates/consent-server/README.md#which-came-first-a-yes-or-a-no)
- **`consent-server`: a yes for less to a recording limits the transcript after a restore too.**
  - Effect: It ends a yes for more to the transcript, and to each purpose with `from`. So does such a yes that is refused.
  - Do: Ask for both again if you need more than a summary.
  - Limit: When staff confirm the clock, such a yes for more can end for all calls. Then ask again.
- **`consent-server`: each NO from another call holds as long after an erasure as before.**
  - Effect: A yes on a line without a name has to be later than each of them. Else the answer is 409 `said-before`.
- **`consent-server`: an erasure leaves the same in an older copy as in the live one.**
  - Effect: Also on a line that had no name when the copy was made: no number, no Call-ID, and each objection stays.
- **`consent-server`: a yes for all calls counts for its own call and later ones only.**
  - Effect: Also if an earlier call began in the same second.
- **`consent-server`: a yes for less reaches a line that gets the name later.**
  - Effect: If it is for all calls, it limits what the line agreed to before, also when it was refused.
- **`consent-server`: with `record_days`, a copy without a yes for less keeps its call.**
  - Effect: If the stop log has that yes, the call ends there on the same day as in use, and then gets 404.
  - Limit: The call can end earlier if the yes is missing there, as one for a single call can be, or if staff found somebody else.
- **`consent-server`: an act leaves the stop log by the day it was filed.**
  - Effect: With `record_days`, that is these days and a year later. What came with a restore, a release or the update stays longer.
  - Limit: So a backup may not be older than these days and a year. The server does not notice it.
- **`consent-server`: an erasure leaves a line alone on which staff found somebody else.**
  - Effect: The line keeps its number, and no recorder is asked to erase it.
- **`consent-server`: after two stories, a NO or STOP waits for each person with this number.**
  - Effect: Also if somebody else has the number on file. It is done for each of them who is put on file again.
  - Docs: [Two stories](crates/consent-server/README.md#two-stories)
- **`consent-server`: after two stories, a line gets the name that was refused with `ask-again`.**
  - Effect: It comes with `PUT /v1/people/ID`. Their no counts from when it was said, for `/agreed` too.
  - Limit: A line that has another name by then keeps that. A no of 0.4 without a time counts from the request.
  - Docs: [Two stories](https://consent-server.com/docs/two-stories/)
- **`consent-server`: after two stories, a dispute that staff closed stays closed.**
  - Effect: `PUT /v1/people/ID` opens one again only if one about everything that this person said was still open.
  - Limit: If you close one without a name while they are off file, it opens once more. Then close it for good.
  - Docs: [Two stories](https://consent-server.com/docs/two-stories/)
- **`consent-server`: after `restored`, a new file is as unsure as an old one.**
  - Effect: Somebody whom the backup knew gets no basis to which they can object, also after an erasure. Their calls get none after it either.
  - Docs: [Restore](https://consent-server.com/docs/restore/)
- **`consent-server`: a no at the time of a yes stays when a name goes.**
  - Effect: No interval begins with that yes after an erasure or the close of a dispute.
- **`consent-server`: a release is quick also if somebody said no very often before it.**
  - Effect: Each other line of that person gets the first and the last of these noes, and not all of them.
  - Limit: With 20 calls and 2,000 noes of one person an erasure can take longer than a client waits. Ask again then.
- **`consent-server`: a request sent again after a power cut does all of it.**
  - Effect: This holds for a file of a person, the close of a dispute, and a yes for less.
  - Do: If a request got no answer, send the same one again.
  - Limit: Who closed a dispute, and the message about an old contact, can be missing.
- **`consent-server`: a closed server says if it kept nothing of a no.**
  - Effect: If it lacks the call, the line or the reference, the answer is 503 `not-ready`, and not 404.
  - Do: Send the request again after the release. For a call that began since the backup, say it on another line of that person.
  - Docs: [Restore](https://consent-server.com/docs/restore/)
- **`consent-server`: a name that a closed server does not know waits for its person.**
  - Effect: After the release the line gets it if the stop log knows them, else when they are on file. Their no then counts.
  - Limit: If two names came for one line, the call can be no for good, and `GET /v1/holds` has it.
  - Docs: [Restore](https://consent-server.com/docs/restore/)
- **`consent-server`: after a restore, a dispute about an older call stops each earlier yes.**
  - Effect: Until staff close it, no yes counts that the same person gave before the restore. A crash can count as one.
  - Limit: It stops more than before the restore. Where such a yes reaches a call, a newer one does not count either.
  - Docs: [If a dispute is open](https://consent-server.com/docs/restore/#dispute-after-restore)
- **`consent-server`: a dispute about all calls keeps each call with the person's name.**
  - Effect: A deletion waits until staff close the dispute, also if nobody said anything in the call, and after a restore.
  - Limit: A call in which nothing of theirs is stored still goes when it is too old (`record_days`), and no recorder can confirm a deletion meanwhile.
  - Docs: [Disputes](https://consent-server.com/docs/disputes/)
- **`consent-server`: after a release that loses acts, calls deleted since then are on hold.**
  - Effect: `GET /v1/holds` has them with the reason `can-be-lost`, and calls with an erasure that no recorder confirmed. Also after a backup.
  - Do: Look at each. Leave the hold on if the recording has to be kept, and end it with this reason if not.
  - Docs: [Two stories](https://consent-server.com/docs/two-stories/)

### Added

- **`consent-server`: the unit takes more options from `CONSENT_OPTIONS`.**
  - Effect: `--name` needs two lines in a file of your own, and no copy of the whole command.
  - Docs: [The unit](https://consent-server.com/docs/service/#4-the-unit)
- **`consent-server`: a recorder hears which files have to go after the call.**
  - Effect: `consent-client watch` starts your command with `deleted`, `held` or `check`, and tells the server when a file is gone.
  - Do: Start the server with `--name`, make a token with `--recorder`, and name the recorder in each report. After a restore, `--after-restore`.
  - Limit: What an erasure means for a file you decide. Without `watch` each deletion waits for your staff in `unconfirmed` of `/v1/holds`.
  - Docs: [Delete the files afterwards](https://consent-server.com/docs/files/)

## [consent-client 0.5.0] - 2027-01-02

### Added

- **`consent-client`: `watch` has files deleted whose call was deleted.**
  - Effect: It starts your command with `deleted`, `held` or `check`, and tells the server when a file is gone.
  - Do: Give it a token made with `--recorder`, and the name of the server. After a restore, look first, then `--after-restore`.
  - Limit: It needs a server from 0.5.0 with `--name`. What an erasure means for a file you decide.
  - Docs: [Delete the files afterwards](https://consent-server.com/docs/files/)

## [consent 0.5.0] - 2027-01-02

### Changed

- **`consent`: `PurposeRule::needs_source` asks for a yes to the source.**
  - Effect: The new reason is `Code::SourceMissing`. `Question::old_until` leaves out each yes up to a number.
  - Docs: [`PurposeRule`](https://docs.rs/consent/latest/consent/struct.PurposeRule.html)

## [consent-server 0.4.3] - 2027-01-01

This release contains security fixes. Install it.

### Fixed

- **`consent-server`: a closed server lets no call go on with a name it lacks.**
  - Effect: If it hears the name of somebody unknown there, or another name than the line has, each answer about this call is no.
  - Do: End the hold `two-stories` that `GET /v1/holds` names. Until then the call keeps its data, and nobody in it can be erased.
  - Docs: [Restore](https://consent-server.com/docs/restore/)

## [consent-server 0.4.2] - 2027-01-01

This release contains security fixes. Install it.

### Changed

- **`consent-server`: an error names the wrong member and those that can stand there.**
  - Effect: `partys` gets the answer that `parties` was expected. A value is never repeated, because it can be about a person.
  - Docs: [`400 bad-request`](https://consent-server.com/docs/errors/#bad-request)

### Fixed

- **`consent-server`: after an erasure, a line keeps each no that a restore filed again.**
  - Effect: `/agreed` ends at it, also if another copy of the database comes back later.
  - Limit: Only for an erasure from this version on. For a yes that only the other copy had, `/agreed` can say less than was agreed.
- **`consent-server`: a release keeps the data that a dispute or a hold needs.**
  - Effect: A deletion that waits for the end of one takes nothing away, whatever the closed server heard about the call.
  - Docs: [Restore](https://consent-server.com/docs/restore/)
- **`consent-server`: a yes that nobody can place still says for how much.**
  - Effect: It was given in a deleted call, and staff then found somebody else. It is no yes, and a longer one ends no later.
  - Limit: For a dispute that staff close from this version on.

### Added

- **`consent-server`: `GET /ready` says whether an answer can be yes.**
  - Effect: The status is 503 with the reason while every answer is no. It needs no token.
  - Do: Let your monitoring ask it. A load balancer asks `/health`, which stays 200, because a stop counts on a closed server too.
  - Docs: [Monitoring](crates/consent-server/README.md#monitoring)
- **`consent-server`: `serve --metrics` gives numbers for Prometheus.**
  - Effect: Whether every answer is no, answers and errors, open disputes and holds, stops without a second copy, and the end of certificates.
  - Limit: On a loopback address only, over plain HTTP. No person and no call is in them.
  - Docs: [Monitoring](crates/consent-server/README.md#monitoring)
- **`consent-server`: the log warns from 30 days before a certificate ends.**
  - Effect: The line begins with `CERTIFICATE ENDS:`, at each start, after a reload and once a day, also for one that vouches for it.
  - Docs: [Monitoring](crates/consent-server/README.md#monitoring)
- **`consent-server`: staff see who set a hold and who closed a dispute.**
  - Effect: `GET /v1/holds` has `by` and `note`, and `GET /v1/disputes/ID` has `by`, `reason` and `outcome`, for the right `audit`.
  - Do: Write no name of a person into `reason` and `note`: an erasure leaves what was written about a closed dispute.
  - Limit: They are `null` if a restore lost them.
  - Docs: [The interface](crates/consent-server/README.md#the-interface)
- **`consent-server`: an OpenAPI description of the interface, and a recorder in Python.**
  - Effect: `contract/openapi.json` is compared with the answers of the server in the tests. `examples/ask.py` needs no package.
  - Limit: The example needs a Python with OpenSSL 3.5 or later.
  - Docs: [The interface](crates/consent-server/README.md#the-interface)
- **`consent-server`: programs to download, which need no compiler.**
  - Effect: Static ones for Linux on x86_64 and aarch64, as archives and Debian packages, with checksums, an attestation and an SBOM.
  - Limit: On other systems, such as macOS, `cargo install` stays the way.
  - Docs: [Without a compiler](crates/consent-server/README.md#without-a-compiler)
- **`consent-server`: the Debian package makes the user, two directories and a unit.**
  - Effect: It starts nothing, and an update does not restart a server that runs. Your data stay when the package is removed.
  - Do: Make a backup before each update, and restart the server yourself. Remove a program and a unit that you installed by hand.
  - Docs: [Without a compiler](crates/consent-server/README.md#without-a-compiler)
- **`consent-server`: a container image, `ghcr.io/normb/consent-server`.**
  - Effect: For amd64 and arm64, without a shell, not as root. It works with a read-only file system and no capabilities.
  - Do: Give the stop log a volume on another disk, and `serve` the option `--metrics 127.0.0.1:9095`, where the health check asks.
  - Limit: There is no tag `latest`.
  - Docs: [Without a compiler](crates/consent-server/README.md#without-a-compiler)

## [consent-client 0.4.2] - 2027-01-01

### Added

- **`consent-client`: `ready` says whether the server can answer yes.**
  - Effect: It ends with 1 and the reason while every answer is no. It needs no token.
  - Limit: It needs a server from 0.4.2.
  - Docs: [Monitoring](crates/consent-server/README.md#monitoring)
- **`consent-client`: programs to download, which need no compiler.**
  - Effect: Static ones for Linux on x86_64 and aarch64, as archives and Debian packages, with checksums, an attestation and an SBOM.
  - Limit: On other systems, such as macOS, `cargo install` stays the way.
  - Docs: [Without a compiler](crates/consent-client/README.md)

## [consent-server 0.4.1] - 2026-12-31

This release contains security fixes. Install it.

### Changed

- **`consent-server`: the last yes says for how much, wherever a no would count.**
  - Effect: After "a summary only" the whole is a no, also beside a yes for all calls. That holds for each yes on file too.
  - Do: Before the first start of 0.4.1, follow the four steps in the README.
  - Limit: `/agreed` for the whole then ends at that answer. A recorder can remove what came after it, unless the call is on hold.
  - Docs: [Before an update to 0.4.1](crates/consent-server/README.md#before-an-update-to-041), [for how much](crates/consent-server/README.md#for-how-much)
- **`consent-server`: after a no, "a summary" ends it for a summary only.**
  - Effect: For the whole the no stays, also after a yes to all of it in between, and also with `parties = "one"`.
- **`consent-server`: a yes without a recipient limits those that name one.**
  - Effect: After "a summary" without a name, Acme gets a summary. One for Acme limits a question without a recipient, and not Globex.
- **`consent-server`: a yes for fewer days ends the earlier ones that it reaches.**
  - Effect: "Acme, 365 days", then a yes without recipient and days: Acme's ends after 90 days, the default of a line.
  - Do: Send `days` with each yes.
- **`consent-server`: the name on a line is enough for a yes to limit others.**
  - Effect: "A summary" on a line taken for John limits his yes for all calls there, without a proof. It can get the name later.
- **`consent-server`: for how much a line agreed stays with it when the name goes.**
  - Effect: That is so if it was somebody else. After an erasure the line has a no from the time of the yes for less.
  - Limit: Also after a yes for fewer days, so what was recorded in those days has no yes then.
- **`consent-server`: of two yeses within 10 seconds, the one for less holds.**
  - Effect: From two calls it is 20 seconds. The answer is 200, and a decision can say `not-covered`, or after a no `withdrawn` or `refused`.
  - Do: Ask again.
- **`consent-server`: "a summary" of the recording limits its transcript wherever a no would.**
  - Effect: Also for fewer days, and below the rule's level. A later yes to everything without a name leaves Acme's summary.
- **`consent-server`: after a restore, a line whose lost yes was for less has none.**
  - Effect: It is a no in that call, with `parties = "one"` for everybody in it. Other calls go on.
  - Do: Ask again in that call.
- **`consent-server`: a line keeps the first no of a person for each newer copy too.**
  - Effect: When the name goes, `/agreed` ends at the no that was said first, also if a newer copy is put back afterwards.
- **`consent-server`: nobody is added to a call whose data was removed.**
  - Effect: Such a call stays empty when staff open the server after a restore, with an older or a newer copy.
- **`consent-server`: the README says which lines to name again after a release.**
  - Effect: A name that got `ask-again` is not kept, also after the person is on file again.
  - Do: Put the person on file, and then name the line again.
  - Limit: Until then a no for all calls on that line reaches only that call. Its answer says so.
  - Docs: [Two stories](crates/consent-server/README.md#two-stories)
- **`consent-server`: an answer checks the signature of each record once, not each time.**
  - Effect: A renewed yes with 22 records took 0.27 ms in place of 1.56. A record changed in the database is still an error.
  - Limit: The first question after a start checks all of them.
- **`consent-server`: a start with a long stop log and many deletions is faster.**
  - Effect: With 88,000 acts, 16,000 of them deleted, this check takes 0.09 seconds in place of 0.9. `verify` does it too.

## [consent 0.4.1] - 2026-12-31

This release contains security fixes. Install it.

### Changed

- **`consent`: the last yes says for how much, wherever a no would count.**
  - Effect: A later yes for a summary, or one that ends sooner, limits each earlier one that it reaches. So a no ends only that far.
- **`consent`: a record can say which other yeses it limits.**
  - Effect: `Record::limits_until` is new, and without it the numbers decide. With `Record::only_limits` a yes that ended still limits.

## [consent-server 0.4.0] - 2026-12-30

This release contains security fixes. Install it.

### Changed

- **`consent-server`: the first start of 0.4.0 changes the format of the database.**
  - Effect: It is done whole or not at all, and allows nothing by itself. Deletions asked for before 0.3 begin.
  - Do: Stop the server, and back up the database and the stop log's directory in one go. 0.3 reads neither after the update.
  - Limit: The way back is the backup of both. Stops since the update are not in it, so send them again.
  - Docs: [Before an update](crates/consent-server/README.md#before-an-update-to-04)
- **`consent-server`: the new rules end some yeses that are on file.**
  - Effect: A no on a program's line, or on another line in the same name, now counts against them.
  - Do: Ask those people again.
- **`consent-server`: a yes has to be said after each no, not only filed after it.**
  - Effect: It gets 409 `said-before`. Against a no from elsewhere, it has to be more than 10 seconds later, from another call 20.
  - Do: Ask again after this answer. The same yes counts if it is said again.
  - Docs: [Which came first](crates/consent-server/README.md#which-came-first-a-yes-or-a-no)
- **`consent-server`: a release without a good stop log asks which database this is.**
  - Effect: The answer is 409 `which-database`. With `restored`, each yes on file ends, and contacts have to be put on file again.
  - Do: Send `database` with `current` or `restored`.
  - Limit: If the files prove that it is a backup, `current` gets 409 `older-database`. What they cannot prove, staff have to know.
  - Docs: [Without a good stop log](crates/consent-server/README.md#without-a-good-stop-log)
- **`consent-server`: a closed server removes nothing.**
  - Effect: An erasure or a change of a person gets 503 until the release. A deletion counts at once, and is done after it.
  - Do: Send what got 503 again after the release.
  - Docs: [Without a good stop log](crates/consent-server/README.md#without-a-good-stop-log)
- **`consent-server`: a release says if the database and the stop log contradict each other.**
  - Effect: The answer is 409 `two-stories` with four numbers. After that those calls are no for good, and on hold if the server has their data.
  - Do: Stop the server, copy the database, start it, and send the numbers back in `two_stories`. Then put everybody on file again.
  - Limit: Whoever is taken off file by it has to be asked again.
  - Docs: [Two stories](crates/consent-server/README.md#two-stories)
- **`consent-server`: a call is gone as soon as its `record_days` are over.**
  - Effect: Each question about it gets 404 from that moment. A call on hold or in an open dispute keeps its answers.
- **`consent-server`: a no for all calls does not end by its age.**
  - Effect: It stays until the person says yes later to that purpose, or is erased.
  - Do: Ask people again whose no for all calls is older than that, if you know of any. What was removed does not come back.
  - Docs: [How long it is kept](crates/consent-server/README.md#how-long-it-is-kept)
- **`consent-server`: what a person said for all calls ends together.**
  - Effect: All answers of a person for all calls are removed together, after the last of them has ended.
- **`consent-server`: what is said twice stands already.**
  - Effect: The same answer has the same records. A second leaving or dispute has `already`, and a second closing gets 409.
  - Limit: Two different yeses with the same `at` for the same calls count only for what both allow.
- **`consent-server`: a person's yes counts for the line on which they were asked.**
  - Effect: The first line keeps it. The second one needs a confirmation with `"link": true`.
  - Limit: A yes from before 0.4 does not say its line, so both lines need one.
  - Docs: [Two lines of one person](crates/consent-server/README.md#two-lines-of-one-person)
- **`consent-server`: a stop said again counts from then on, whoever is on the line.**
  - Effect: The old record gets the new place, also in the stop log. On the same line nothing new is filed.
  - Do: Copy all of the stop log's directory. Without its new file `repeated.log` every answer is no until a release.
- **`consent-server`: a dispute about one line leaves a yes given on another.**
  - Effect: If it was somebody else, only what was said on this line ends.
- **`consent-server`: closing a dispute asks which line it was.**
  - Effect: The answer is 409 `which-lines` with their places, and nothing is closed yet.
  - Do: Send `lines` too, each with `session` and `party`.
- **`consent-server`: a deletion says that a yes for all calls still counts.**
  - Effect: `own_data` has `all_calls` with `still-agreed`, and says in `withdraw` how to take it back.
- **`consent-server`: a NO to a message counts after a restore too.**
  - Effect: For a day it opens a dispute about all in this person's name. The answer has `reached`.
  - Do: Let staff look at it and close it.
- **`consent-server`: a stop that no copy can read closes the server.**
  - Effect: One that only the database cannot read comes back from the stop log. Otherwise every answer is no, and `unread_acts` counts them.
  - Do: Restore a good copy. Without one, the release has to name in `give_up` the numbers that its 409 `unread-acts` says.
- **`consent-server`: a stop counts, whatever else is wrong with the request.**
  - Effect: It is still refused with 400, and stops what it named, or everything. The same holds for a dispute and an objection.
  - Do: Send each `POST /v1/withdrawals` again that got 400 before the update. `reached` in the answer says what it stopped.
- **`consent-server`: a NO counts for each question of the last day.**
  - Effect: Each of them gets a dispute, for everybody with this contact, also after an earlier one was closed.
- **`consent-server`: an agreed interval ends when the no was said.**
  - Effect: `/agreed` and the record of a no have the `at` of the request, if that is earlier. A leaving can have `at` too.
  - Limit: An answer from before a late no came cannot be taken back.
  - Docs: [The interface](crates/consent-server/README.md#the-interface)
- **`consent-server`: confirming the clock puts calls of a clock ahead in doubt.**
  - Effect: These calls have no yes and are on hold. A yes for all calls and an open question from then end.
  - Do: Ask again. End each hold when staff have looked. `in_doubt` in the answer of the release names the calls.
  - Limit: A clock that was behind is not found, nor one that nobody confirmed. Treat its calls as calls without a yes.
  - Docs: [How long it is kept](crates/consent-server/README.md#how-long-it-is-kept)
- **`consent-server`: noes are kept when copies are restored one after the other.**
  - Effect: Each no from between the two is later than each yes of the newer copy.
  - Do: If you restored more than one copy with an earlier version, ask again whoever said no between them.
  - Limit: A later yes in the newer copy ends too. Nobody can tell which of the two came first.

### Added

- **`consent-server`: a call can go on without somebody who has left.**
  - Effect: `POST /v1/sessions/ID/parties/PLACE/left` says so. What is recorded from then on needs no yes of theirs.
  - Do: Let the switchboard send it. Whoever comes back is a new party.
  - Limit: Every other use still needs their yes. Their no stays, until a contact of theirs confirms both lines.
  - Docs: [Somebody leaves the call](crates/consent-server/README.md#somebody-leaves-the-call)
- **`consent-server`: a report of somebody who joined can say since when, and which line.**
  - Effect: The time from `since` on is not agreed. With the same `leg`, a second report adds nobody.
  - Do: Let the switchboard send `since` when it reports late.
  - Docs: [The interface](crates/consent-server/README.md#the-interface)
- **`consent-server`: a recorder that asks about a call on hold is told so.**
  - Effect: Each yes, each no and the answer of `/agreed` has `held: true`, and not why.
  - Do: Let each store keep its files while it is there, and ask again.
  - Docs: [A deletion](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)
- **`consent-server`: `GET /v1/holds` lists open disputes and holds.**
  - Effect: The answer has their number and the oldest 1000, with since when. Each start names the numbers.
  - Do: Let somebody of the staff look at it each day. It needs the right `audit`.
  - Docs: [A deletion](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)

## [consent-client 0.4.0] - 2026-12-30

This release contains security fixes. Install it.

### Changed

- **`consent-client`: the gate deletes and hands on nothing of a call on hold.**
  - Effect: The recording stays in the closed folder until the hold has ended. This needs a server from 0.4.0.
- **`consent-client`: `run` asks again soon when one question gets no answer.**
  - Effect: With a yes of a minute, there are three tries before the command is told to end.
- **`consent-client`: the command of `run` ends with the program that asks for it.**
  - Effect: It ends with it, also after a `SIGKILL`. What the command leaves behind when it ends is ended too.
  - Limit: A command that begins a process group of its own is not reached.
- **`consent-client`: `Error::Refused` has `filed`, for a stop beside the refusal.**
  - Effect: It says whom the stop reached, and whether the stop log has it.
  - Do: End a pattern of this variant with `..`.

### Added

- **`consent-client`: `on_hold` and `MayKeep::Held` say that a call is on hold.**
  - Effect: A program keeps what it has of the call until a later answer is without it. It allows nothing by itself.
  - Do: Handle `Held` in each `match` on `MayKeep`. It can have other reasons, as `Fields` has.
- **`consent-client`: `MayKeep::NotSure` says that the server is not sure of itself.**
  - Effect: Nothing new is allowed. What is stored stays until there is another answer.
- **`consent-client`: `renew_within` renews a yes with a time limit of your own.**
  - Effect: A program that got no answer has time to ask again before its yes ends.

## [consent 0.4.0] - 2026-12-30

This release contains security fixes. Install it.

### Changed

- **`consent`: a yes counts for the line on which the person was asked.**
  - Effect: With the new field `Record::line`, that participant keeps it. A yes without it counts as before.
  - Do: Set it for each yes of a person to one conversation.
- **`consent`: a no counts also on the line of a program.**
  - Effect: It is a no for the conversation, as on the line of a person.
- **`consent`: between a yes and a no with the same number, the no wins.**
  - Effect: A no that is said again can get the number of the last record, and needs no new one.

### Added

- **`consent`: a participant can have left.**
  - Effect: Set `Party::left`, and `Question::is_from_now_on` for a recording that goes on. It then needs no yes of theirs.
  - Limit: Their no counts until they agree on another line, if both are surely theirs.

## [consent-server 0.3.3] - 2026-12-26

This release contains security fixes. Install it.

### Changed

- **`consent-server`: make a new backup after the update.**
  - Effect: The stop log has more about each line, and a restore uses it.
- **`consent-server`: one no can have two handles in `records`.**
  - Effect: One is for the line, and one for the person.
- **`consent-server`: `second_copy` is there for a repeated no or name too.**
  - Effect: It says whether the stop log has it. What the stop log lacks is tried again.

## [consent-server 0.3.2] - 2026-12-26

This release contains security fixes. Install it.

### Changed

- **`consent-server`: a call can have at most 64 parties.**
  - Effect: With more, the answer is `parties-not-known`. To say what the 65th party is gives 409 with `too-many`.
  - Do: For more than 64, begin a new session.
  - Limit: Whoever has left counts too.
- **`consent-server`: a no needs neither `at` nor `prompt`.**
  - Effect: It is filed without them.
- **`consent-server`: a repeated no names the entry that is there.**
  - Effect: After 64 withdrawals of single things, the next one withdraws everything.
  - Do: Let your web page pass on only purposes and recipients that you have.
- **`consent-server`: it works with the gate of `consent-client` 0.3.1.**
  - Effect: The gate needs no update.
  - Do: End each session when its call is over. One that nobody ended counts for a day.

## [consent 0.3.2] - 2026-12-26

This release contains security fixes. Install it.

### Added

- **`consent`: the new field `Party::disputed` says that a dispute is open.**
  - Effect: With it, every answer is no.
  - Do: If you use the library without the server, set it while a dispute about this participant or person is open.

## [consent-server 0.3.1] - 2026-12-25

This release contains security fixes. Install it.

### Changed

- **`consent-server`: if one person has two lines, each needs evidence of its own.**
  - Effect: Without it, the reason is `not-linked`.
  - Do: For each such line, ask for a confirmation with `"link": true`.
  - Limit: Somebody who was on two lines, also one after the other, confirms for each. For one that has left, that works only during the call.
  - Docs: [Two lines of one person](crates/consent-server/README.md#two-lines-of-one-person)
- **`consent-server`: the answer to a no with `"scope": "all"` has `reached`.**
  - Effect: It says what the no reached.
- **`consent-server`: an error about who joins names the place of this party.**
  - Effect: The party is in the call at this place.
  - Do: Do not report them again. Send what is known to `/v1/sessions/ID/parties/PLACE`.
- **`consent-server`: a dispute reaches later calls of the person too.**
  - Effect: The answer is `disputed` until a member of staff has closed it.
  - Do: Close disputes soon.
- **`consent-server`: one address can have 256 of the 1024 connections over HTTPS.**
  - Effect: More are closed at once.
  - Do: Behind a proxy that passes TLS on, limit each client there.
- **`consent-server`: `/v1/recordings` lists a Call-ID that one open session has.**
  - Effect: One that two open sessions have is not in the list.
  - Do: Update the gate too. End each session when its call is over.

### Added

- **`consent-server`: each answer for `call-data` says how many parties the call has.**
  - Effect: `places` is the number of parties, and `programs` names the places of programs.
  - Docs: [Call data without a yes](crates/consent-server/README.md#call-data-without-a-yes)

## [consent-client 0.3.1] - 2026-12-25

This release contains security fixes. Install it.

### Changed

- **`consent-client`: this gate goes with `consent-server` 0.3.1.**
  - Effect: The server also sees the sessions of other recorders.
  - Do: Update the server too.
- **`consent-client`: `run` tells its command to end before the yes ends.**
  - Effect: That is up to 5 seconds before, and the command is gone when the yes has ended.

### Added

- **`consent-client`: `may_keep` says which data about a call may be kept.**
  - Effect: A Rust program gets the fields of a yes, or those of each basis with its days. It gives a time limit of its own.
  - Do: Keep only what is listed. An error allows nothing.
  - Limit: The command `consent-client` prints the whole answer, as before. An older server never gives `Full`.
  - Docs: [What may be kept of a call](crates/consent-client/README.md#what-may-be-kept-of-a-call)

## [consent 0.3.1] - 2026-12-25

This release contains security fixes. Install it.

### Changed

- **`consent`: if one person has two participants, each needs evidence of its own.**
  - Effect: Without it, the reason is `NotLinked`.
  - Do: If you use the library without the server, put into each link what speaks for it.

## [consent-server 0.3.0] - 2026-12-25

### Changed

- **`consent-server`: the database has a new format.**
  - Effect: A database of 0.1 or 0.2 gets it at the first start. Its records still count, and can still be checked.
  - Do: Back up the data and the stop log before: 0.2 refuses the new format. That start also begins the deletions asked for earlier.
- **`consent-server`: `cert create` writes both certificates into one pair of files.**
  - Effect: `cert.pem` and `key.pem` hold both, the classical one first. With `--algorithm ml-dsa-65` they hold that one alone.
  - Do: For new files, give `--tls-cert cert.pem --tls-key key.pem` once. Files made before still work.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: what is not one certificate of each kind with its key stops the start.**
  - Effect: Refused are two of one kind, a key without its certificate, and a certificate of no key and no chain. The message says where.
  - Do: Of two classical ones, such as ECDSA and RSA, keep one. Take out certificates that are in no chain.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: `transcribe` may not be easier to get than `record`.**
  - Effect: What was said is one thing, as sound or as text. A weaker rule, or one without `record`, stops the start.
  - Do: Make `transcribe` at least as strict as `record`, and raise `version`. `check-rules` names what is weaker.
  - Docs: [A transcript is like the recording](crates/consent-server/README.md#a-transcript-is-like-the-recording)
- **`consent-server`: with `[keep]`, a silence of more than 7 days needs one confirmation.**
  - Effect: The server is `not-ready`: nothing ends and no yes is given, but each stop counts. Without `[keep]` nothing changes.
  - Do: If the clock is right, a member of staff sends `POST /v1/release` once.
  - Docs: [How long it is kept](crates/consent-server/README.md#how-long-it-is-kept)
- **`consent-server`: the closing of a dispute is in the stop log too.**
  - Effect: It holds after a restore, and the answer says so in `second_copy`.
- **`consent-server`: a person with an open dispute cannot be erased.**
  - Effect: The answer is 409 `held`, as for a hold. The open dispute is what somebody still has to look at.
  - Do: Close the dispute, then erase.
- **`consent-server`: a rule for `voiceprint` is refused.**
  - Effect: A yes in a call is not enough for a print of somebody's voice, so the start stops.
  - Do: Take the rule out.
- **`consent-server`: a signed record says less about the call and the contact.**
  - Effect: It says only "at least 7 days" and "within a year". The start is in the database alone, covered by a code.
  - Limit: Records that were signed before keep what they have, and count as before. An older version cannot open the database.
- **`consent-server`: a deletion removes the data of the call here too.**
  - Effect: Call-IDs, codes, answers and signed records of the call go, in the stop log too. `own_data` says whether it is done.
  - Do: Back up before the first start. It also does 1000 of the deletions asked for before, and each checkpoint 1000 more.
  - Docs: [A deletion, and what is left of a yes](crates/consent-server/README.md#a-deletion-and-what-is-left-of-a-yes)

### Added

- **`consent-server`: one pair of files can hold an ML-DSA certificate and a classical one.**
  - Effect: Each client gets the one that it can check. The order does not matter, and a SIGHUP reads both again.
  - Limit: A client with ML-DSA has to trust the authority of that certificate.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: `cert create` makes a certificate with ML-DSA-87 too.**
  - Effect: `--algorithm ml-dsa-87` makes one alone. `--days` takes up to 825 days, as in vcon-server.
  - Docs: [Certificates](crates/consent-server/README.md#certificates)
- **`consent-server`: the rules can say which purposes each text names.**
  - Effect: With a list of texts, a yes for another purpose is refused. A no always counts.
  - Do: Add a `[[prompt]]` with `id`, `version` and `purposes` for each text. Without any, each start warns.
  - Limit: The server cannot hear the text. It relies on your list.
  - Docs: [Which text asks for what](crates/consent-server/README.md#which-text-asks-for-what)
- **`consent-server`: what is stored can end by age.**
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
  - Effect: About a person it needs `allow_weak`, because whoever has the telephone of a person can agree for them.
- **`consent-server`: the database has a new format.**
  - Effect: A database of 0.1 gets it at the first start.
  - Do: Make a backup before: 0.1 refuses a database with the new format.

### Fixed

- **`consent-server`: with `parties = "one"`, `agreed_since` is when the first person agreed.**
  - Effect: A no that a yes replaced still counts: nothing before that yes is covered.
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
  - Effect: The program does the same as before.

## [consent 0.2.0] - 2026-12-23

### Changed

- **`consent`: rules can ask for level 1.**
  - Effect: A rule about a person at level 1 needs `allow_weak`, as at level 0, and `Rules::weak` names it.

### Fixed

- **`consent`: with `Parties::One`, `agreed_since` is when the first person agreed.**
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
  - Effect: An older Rust does not build it.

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

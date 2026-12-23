# Specification of consent-server, version 1

State: 23 December 2026. **Most of this is not built.** The rules for the model, the
decision and the age of a yes are built, and each names its test. The rules for the
server are what it will have to do. The reasons are in [design.md](design.md).

## 1. Conventions

- MUST, MUST NOT, SHOULD and MAY have the meaning of
  [BCP 14](https://www.rfc-editor.org/info/bcp14) when in capitals.
- Each rule has a number that is never used again for another one: `LIB-` for the library
  `consent`, `CLI-` for programs that ask, `SRV-` for the server, `REC-` for a recorder.
- **Test** names the test of a rule that is built. *0.1* or *0.2* names the version in
  which a rule is planned. Such a rule can still change.
- Levels, participants, persons and purposes are explained in the [design](design.md#2-model).

## 2. The model

| No. | Rule | Test |
|---|---|---|
| LIB-101 | A purpose MUST be 1 to 64 of the characters `a-z`, `0-9`, `_`, `.` and `-`. | `a_purpose_has_1_to_64_characters_of_a_small_set` |
| LIB-102 | A record MUST be about one purpose, and about either a participant or a person. A yes of a participant MUST NOT count for a purpose about a person. | `a_yes_of_the_line_is_no_yes_of_the_person` |
| LIB-103 | A record about a participant MUST count only in its own conversation. | `a_yes_of_a_line_is_for_its_own_conversation` |
| LIB-104 | A yes about a person MUST count only in the one conversation that it names, or in those that began at its date or later. The second kind is called a standing yes. | `a_yes_of_a_person_covers_its_conversations_only` |
| LIB-105 | A yes MUST have an end. It counts from its beginning until just before its end. | `a_yes_holds_from_its_beginning_until_just_before_its_end` |
| LIB-106 | A yes to a summary MUST NOT count for the whole. A yes that names an earlier one takes its place. | `a_yes_to_a_summary_is_no_yes_to_all_and_takes_its_place` |
| SRV-201 | The end of a yes of a participant is 90 days after it unless the text says otherwise, and at most 12 months after it. | *0.1* |

## 3. Evidence and levels

| No. | Rule | Test |
|---|---|---|
| LIB-201 | The levels are 0 claimed, 1 number attested, 2 contact confirmed, 3 identity checked. | `levels_have_the_numbers_0_to_3` |
| LIB-202 | A level MUST be worked out from evidence. The strongest counts, and none at all is level 0. | `the_strongest_evidence_counts_and_none_is_a_claim` |
| LIB-203 | A contact MUST NOT give a level unless it is the person's alone, had been on file, unchanged, for 7 days when the call began, and was confirmed in the last 365 days. | `a_contact_is_neither_too_new_nor_too_old` |
| LIB-204 | A number that is shared, or that was not on file, MUST NOT give a level: a household, a landline, a company, or a number on the files of two people. | `a_confirmation_needs_a_personal_contact` |
| LIB-205 | A confirmation gives level 2 only if both came back from the contact: the code that was spoken in this call, and the word that was only in the message. A contact that the operator dialled needs no word. | `a_confirmation_needs_the_code_of_the_call_and_the_word_of_the_message` |
| LIB-206 | A confirmation MUST count only for the purpose, the recipient and the conversations that were shown. | `a_confirmation_counts_for_what_was_shown_and_for_nothing_else` |
| LIB-207 | An email MUST NOT give a level. | `email_gives_no_level` |
| LIB-208 | A member of staff who is logged in on the line has level 2. | `staff_who_are_logged_in_have_level_2` |
| LIB-209 | A signed number gives level 1 only with attestation A, all checks passed, and a contact that LIB-203 lets count. The word of the carrier that it checked counts in the same way, and only on a trunk that the operator listed. | `only_a_checked_full_attestation_of_a_personal_number_gives_level_1` |
| LIB-210 | A call of the operator to such a contact gives level 1. | `a_call_to_a_personal_number_gives_level_1` |

LIB-209 says what a checked signature is worth. The check itself is part of 0.2 (SRV-116).
There is no evidence of the kind "the voice matches", and there will be none.

## 4. The operator's rules

| No. | Rule | Test |
|---|---|---|
| LIB-301 | Each purpose has a rule: whom it is about, the level, how many have to agree, and the longest age of a yes. The defaults: all parties; about a participant level 0 and 60 seconds; about a person level 2 and 0 seconds. | `what_is_left_out_has_the_default` |
| LIB-302 | A rule that asks for level 1 or 3, or for an age of more than 900 seconds, MUST be refused. Level 1 comes with 0.2. | `a_level_out_of_reach_and_a_long_life_are_refused` |
| LIB-303 | A rule about a person at level 0 MUST be refused unless it says `allow_weak`. | `a_purpose_about_a_person_at_level_0_has_to_be_meant` |
| LIB-304 | If the contact is the number that is calling, the method is `same-number`, and a rule can refuse it. | `a_rule_can_refuse_the_number_that_is_calling` |
| SRV-301 | The program MUST name each rule that LIB-303 let through. | `good_rules_are_described_and_weak_ones_named` |
| SRV-302 | A file of rules with an unknown name, an unknown value or a missing one that is required MUST be refused, and the message MUST name it. | `a_wrong_file_is_refused_and_the_message_says_what_is_wrong` |
| SRV-303 | If the rules are refused, the exit status MUST be 1 and no rule is printed. | `refused_rules_have_exit_status_1_and_print_no_rule` |
| SRV-304 | There MUST NOT be a setting that turns a missing, unknown or late answer into a yes. | *0.1* |

## 5. The decision

A decision is made for one purpose, one conversation with its parties as they are now, one
recipient or none, one amount (summary or full), and one moment.

| No. | Rule | Test |
|---|---|---|
| LIB-401 | Without a rule for the purpose, or without a record, the answer MUST be no. | `an_empty_store_says_no_to_everything` |
| LIB-402 | If a party is not known to be a person or a program, or if there is no person, the answer MUST be no. A program needs no consent. | `everybody_has_to_be_known_and_one_has_to_be_a_person` |
| LIB-403 | Each participant who is a person MUST have agreed. When somebody joins, the answer is no until they have. | `everybody_has_to_agree` |
| LIB-404 | With `parties = "one"` one yes is enough, and a refusal, withdrawal or dispute of any other MUST still give no. | `where_one_is_enough_a_no_of_another_still_counts` |
| LIB-405 | A standing yes MUST NOT count unless, in this conversation, the participant was linked to the person at the level that the rule asks for. | `jane_cannot_use_the_yes_that_john_gave_earlier` |
| LIB-406 | A person's yes MUST NOT count for a purpose about participants, such as `record`, unless this participant was linked to the person at level 2. | `a_standing_yes_to_record_counts_only_for_a_line_that_is_surely_theirs` |
| LIB-407 | A standing yes that LIB-405 leaves out MUST NOT hide a yes for this conversation. | `an_unlinked_standing_yes_does_not_hide_one_for_this_call` |
| LIB-408 | If the level is below that of the rule, the answer MUST be no, and it names both levels. | `jane_cannot_agree_for_john_without_his_phone` |
| LIB-409 | The rules of now MUST apply to old records too. | `a_higher_level_in_the_rules_holds_for_old_records_too` |
| LIB-410 | A refusal and a withdrawal MUST count at any level, from the participant and from the person, until a newer yes. The order is that in which records were filed. | `a_stop_needs_no_level_and_a_new_yes_ends_it` |
| LIB-411 | An open dispute MUST give no, even after a newer yes. | `a_dispute_stops_until_it_is_closed_even_after_a_new_yes` |
| LIB-412 | A yes MUST name the recipient that is asked about. A no without a recipient reaches all of them, and a question without one is reached by each no. | `a_no_reaches_further_than_a_yes` |
| LIB-413 | For a stated child the answer MUST be no, for every purpose. | `a_stated_child_is_a_no_for_every_purpose` |
| LIB-414 | A no MUST have at least one reason, and a yes none. All reasons are listed, in the order of the table below. | `the_reasons_are_in_the_order_of_the_checks` |
| LIB-415 | A yes MUST name, for each party who agreed, the record, the level and the method, and the version of the rules. | `jane_can_agree_for_the_line_she_is_on` |
| LIB-416 | A yes MUST say from when on everybody who is there now had agreed. | `an_answer_says_from_when_on_everybody_had_agreed` |
| LIB-417 | The age limit of a yes MUST NOT reach beyond the end of a record that it rests on. | `an_answer_does_not_outlive_the_yes_it_rests_on` |
| LIB-418 | Each single thing that a yes needs MUST be enough for a no when it is missing, alone and together with any other. | `one_missing_thing_is_a_no` |

| Order | Reason | Meaning |
|---|---|---|
| 1 | `purpose-not-configured` | The rules do not name the purpose |
| 2 | `parties-not-known` | LIB-402 |
| 3 | `refused` | The last answer is no |
| 4 | `withdrawn` | A yes was taken back |
| 5 | `disputed` | Somebody said "that was not me" |
| 6 | `no-person` | The purpose is about a person, and nobody said who this is |
| 7 | `no-record` | Nothing is on file |
| 8 | `expired` | The yes has ended |
| 9 | `not-yet-valid` | The yes has not begun |
| 10 | `not-covered` | There is a yes, but for less, for another conversation or another recipient |
| 11 | `not-linked` | LIB-405 |
| 12 | `level-too-low` | LIB-408 |
| 13 | `stated-child` | LIB-413 |

If a party said no or has a dispute, only that is named for this party, and that it is a child.

## 6. How long a yes may be used

| No. | Rule | Test |
|---|---|---|
| CLI-101 | A program MUST count the age of a yes from when it sent the question, and MUST NOT use it once the age has reached the limit. A clock that went back gives no. | `a_yes_ends_max_age_after_the_question_was_sent` |
| CLI-102 | With a limit of 0, a yes is for the start of one act, within 10 seconds of the question. | `a_yes_with_age_0_is_for_one_act_within_10_seconds` |
| CLI-103 | A long act with a limit of 0 is cut into pieces, and each MUST have a yes of its own. | `a_yes_for_one_act_can_be_renewed_for_the_next_piece` |
| CLI-104 | After a withdrawal is stored, no use begins or goes on later than the limit, or 10 seconds where the limit is 0, whatever the delays. | `no_use_later_than_max_age_after_a_withdrawal` |
| CLI-105 | A no MUST NOT be kept as something that can be used. | `a_no_cannot_be_held` |
| CLI-106 | A renewed yes gives new time. A no ends the yes at once and for good, and a late answer to an earlier question changes nothing. | `a_new_yes_gives_new_time_and_a_no_ends_it_for_good` |
| CLI-107 | The clock MUST go on while the machine sleeps. | *0.1* |
| CLI-108 | If the server cannot be reached, a program MUST treat the answer as no once the yes that it holds has ended. | *0.1* |
| CLI-109 | A program that sees a new epoch MUST drop every yes that it holds. | *0.1* |

## 7. The server

| No. | Rule | Test |
|---|---|---|
| SRV-101 | The server MUST speak HTTPS only, on its own machine too. | *0.1* |
| SRV-102 | It MUST ask for TLS 1.3 with ML-KEM unless an option by name allows less. | *0.1* |
| SRV-103 | It MUST refuse a request that states a level. | *0.1* |
| SRV-104 | It MUST set the time of each record itself. Evidence whose reported time is more than 10 seconds away is late, and MUST NOT start a recording. | *0.1* |
| SRV-105 | If its clock is earlier than its last entry, every answer MUST be no. | *0.1* |
| SRV-106 | It MUST NOT make a token that can report what happens in a call and also change contacts or deliver replies. | *0.1* |
| SRV-107 | It MUST choose the contact for a confirmation itself. The program that asks for it gets the code to speak, and MUST NOT get the contact, the word or the reply. | *0.1* |
| SRV-108 | A code has six random digits and a word has four characters of 32. They are good once, for 10 minutes and five tries, and only for what the message showed. | *0.1* |
| SRV-109 | The reply NO MUST open a dispute. STOP, QUIT, END, REVOKE, OPT OUT, CANCEL and UNSUBSCRIBE mean: not confirmed, no more messages to this contact, and it gives no level. They MUST NOT count as a withdrawal. | *0.1* |
| SRV-110 | A person MUST NOT get more than 3 messages an hour. | *0.1* |
| SRV-111 | A participant who agrees MUST get a reference of ten random digits. With it and the date of the call, that conversation MUST be stopped, and deleted on request, and no other. Tries are limited. | *0.1* |
| SRV-112 | A stop at level 0 MUST reach only this conversation and the person whom this line was taken for. It MUST NOT reach a member of staff. | *0.1* |
| SRV-113 | When a person disputes, the calls in which their name was claimed MUST be found. | *0.1* |
| SRV-114 | It MUST have stored a withdrawal or dispute durably before it confirms it. After a crash it is either not confirmed or in force. | *0.1* |
| SRV-115 | It MUST be able to list, for each record, every program that got a yes from it. Where the limit is 0, a yes MUST be on disk before it is sent. Renewing a yes makes no new entry. | *0.1* |
| SRV-116 | It MUST check a signed number itself, from the raw header, and fetch certificates only over https, from public addresses, without redirects. | *0.2* |
| SRV-117 | A signature that appears in two calls MUST count in neither. | *0.2* |
| SRV-118 | For a finished call it MUST be able to give the intervals in which everybody present had agreed. | *0.1* |
| SRV-119 | Each withdrawal, dispute, erasure and change of a contact MUST also be in a stop log on another volume before the answer "done". If only that copy fails, the stop holds and the answer says so. | *0.1* |
| SRV-120 | At each start it MUST compare its database, the stop log, the last checkpoint and the clock. If something is behind or unclear, every answer is no until the missing entries are replayed or a named member of staff releases it. | *0.1* |
| SRV-121 | A position MUST be an epoch and a number, and each restore begins a new random epoch. | *0.1* |
| SRV-122 | An entry of the journal MUST NOT hold a name, a number, a person id, a Call-ID or the uuid of a vCon, or a plain hash of one. | *0.1* |

## 8. The recorder

| No. | Rule | Test |
|---|---|---|
| REC-101 | It MUST NOT begin a recording before it holds a yes. | *0.1* |
| REC-102 | It MUST stop by itself when the yes that it holds has ended, without being told. | *0.1* |
| REC-103 | Each stretch MUST be a file of its own. A recording is stopped and started, not paused. | *0.1* |
| REC-104 | If the program that asks ends or hangs, all open stretches MUST be stopped. | *0.1* |
| REC-105 | Only what lies in the intervals of SRV-118 may leave the folder of the recorder. | *0.1* |
| REC-106 | A key press MUST be reported by the switchboard, not by an AI agent. | *0.1* |

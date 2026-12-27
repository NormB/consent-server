# Specification of consent-server, version 1

State: 25 December 2026. **Version 0.3 is built**: each rule names its test. The rules for
signed numbers were tested with an authority of our own, and not yet on a carrier's line. The
reasons are in [design.md](design.md).

## 1. Conventions

- MUST, MUST NOT, SHOULD and MAY have the meaning of
  [BCP 14](https://www.rfc-editor.org/info/bcp14) when in capitals.
- Each rule has a number that is never used again for another one: `LIB-` for the library
  `consent`, `CLI-` for programs that ask, `SRV-` for the server, `REC-` for a recorder.
- **Test** names the test of a rule.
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
| SRV-201 | The end of a yes of a participant is 90 days after it unless the text says otherwise, and at most 12 months after it. | `the_yes_of_a_line_lasts_90_days_and_a_year_at_most` |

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

LIB-209 says what a checked signature is worth. The rules from SRV-116 on say how it is checked. The
server does not take the word of a carrier yet, only a token that it checked itself.
There is no evidence of the kind "the voice matches", and there will be none.

## 4. The operator's rules

| No. | Rule | Test |
|---|---|---|
| LIB-301 | Each purpose has a rule: whom it is about, the level, how many have to agree, and the longest age of a yes. The defaults: all parties; about a participant level 0 and 60 seconds; about a person level 2 and 0 seconds. | `what_is_left_out_has_the_default` |
| LIB-302 | A rule that asks for level 3, or for an age of more than 900 seconds, MUST be refused. | `a_level_out_of_reach_and_a_long_life_are_refused` |
| LIB-303 | A rule about a person below level 2 MUST be refused unless it says `allow_weak`. | `a_purpose_about_a_person_below_level_2_has_to_be_meant` |
| LIB-304 | If the contact is the number that is calling, the method is `same-number`, and a rule can refuse it. | `a_rule_can_refuse_the_number_that_is_calling` |
| LIB-305 | A purpose can be made `from` another one, its source. The rule MUST be refused if it is weaker than that of the source in anything: about a participant and not a person, a lower level, one party and not all, a longer age, or a confirmation by the number that is calling. (SRV-161) | `what_is_made_from_something_is_never_easier_to_get` |
| LIB-306 | A source without a rule, and a purpose that is made from itself by way of others or not, MUST be refused. | `a_source_needs_a_rule_and_leads_to_no_circle` |
| SRV-301 | The program MUST name each rule that LIB-303 let through. | `good_rules_are_described_and_weak_ones_named` |
| SRV-302 | A file of rules with an unknown name, an unknown value or a missing one that is required MUST be refused, and the message MUST name it. | `a_wrong_file_is_refused_and_the_message_says_what_is_wrong` |
| SRV-303 | If the rules are refused, the exit status MUST be 1 and no rule is printed. | `refused_rules_have_exit_status_1_and_print_no_rule` |
| SRV-304 | There MUST NOT be a setting that turns a missing, unknown or late answer into a yes. | `there_is_no_setting_for_a_yes_in_doubt` |
| SRV-160 | What was said is one thing, as sound or as text. A rule for `transcribe` MUST be refused if there is none for `record`, or if it is weaker in anything: about a participant and not a person, a lower level, one party and not all, a longer age, or a confirmation by the number that is calling. | `a_transcript_is_never_easier_to_get_than_the_recording` |
| SRV-163 | A rule for `voiceprint` MUST be refused: a yes in a call is not enough for one. | `a_voice_print_has_no_rule` |
| SRV-161 | `transcribe` MUST be made from `record`, whatever its rule says (LIB-420). A purpose `share`, `train` or `analyze` whose rule names no source MUST be named at each start, if there is a rule for one. | `a_use_without_its_source_is_named_at_each_start` |
| SRV-162 | A withdrawal of the recording MUST end every use that is made from it, and a yes MUST name the records of its sources. | `a_no_to_the_recording_ends_its_transcript_and_what_is_made_from_that` |
| SRV-164 | A `[basis]` MUST be refused if anything is missing in it, if it is one of consent, or without a rule for `call-data`. Its fields are a closed list. | `a_basis_has_no_gap_and_is_not_consent` |
| SRV-175 | Keys that were pressed, a location, the Identity token, names, free text and anything that was said MUST be refused by name as a field of a basis. | `what_was_said_is_never_a_field_of_a_basis` |

## 5. The decision

A decision is made for one purpose, one conversation with its parties as they are now, one
recipient or none, one amount (summary or full), and one moment.

| No. | Rule | Test |
|---|---|---|
| LIB-401 | Without a rule for the purpose, or without a record, the answer MUST be no. | `an_empty_store_says_no_to_everything` |
| LIB-402 | If a party is not known to be a person or a program, or if there is no person, the answer MUST be no. A program needs no consent. | `everybody_has_to_be_known_and_one_has_to_be_a_person` |
| LIB-403 | With `parties = "all"`, the default, each participant who is a person MUST have agreed. When somebody joins, the answer is no until they have. | `everybody_has_to_agree` |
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
| LIB-416 | A yes MUST say from when on the consent that the rule needs was there. With `parties = "all"` that is when everybody who is there now had agreed. | `an_answer_says_from_when_on_everybody_had_agreed` |
| LIB-417 | The age limit of a yes MUST NOT reach beyond the end of a record that it rests on. | `an_answer_does_not_outlive_the_yes_it_rests_on` |
| LIB-418 | Each single thing that a yes needs MUST be enough for a no when it is missing, alone and together with any other. | `one_missing_thing_is_a_no` |
| LIB-419 | With `parties = "one"` it is when the first of them agreed, but not before a no of anybody was replaced by a yes. | `where_one_is_enough_the_consent_counts_from_the_first_yes` |
| LIB-420 | A no to the source, or its withdrawal, MUST be a no to what is made from it, and to what is made from that, until a yes to this one in a later answer. In one answer the no wins. (SRV-161) | `a_no_to_the_source_is_a_no_until_a_yes_in_a_later_answer` |
| LIB-421 | If a record does not say in which answer it was given, a no to the source MUST win. | `records_that_do_not_name_their_answer_are_a_no_in_doubt` |
| LIB-422 | If a party also agreed to the source, the time that was agreed to MUST be that in which both held, and it ends with the source. Nobody has to be asked for the source. (SRV-162) | `what_is_made_from_a_source_is_agreed_while_both_hold` |
| LIB-423 | With `parties = "one"`, a no of any other to the source MUST still give no. | `where_one_is_enough_a_no_of_another_to_the_source_still_counts` |
| LIB-424 | If more than one line of a conversation is taken for the same person, their yes to this conversation MUST count only for a line that is surely theirs, at the level of the rule and at level 1 at least. | `a_yes_of_a_person_counts_for_one_line_only` |
| LIB-425 | Somebody who joins and was not asked, a refusal and a dispute MUST NOT give a yes, whatever is on file. With `parties = "all"` the first two are a no. | `nobody_who_joins_and_no_stop_ever_gives_a_yes` |
| LIB-426 | A participant with an open dispute MUST give no for every purpose, also without a record of theirs, whatever kind they are and however many have to agree. | `a_disputed_party_without_a_record_is_a_no_for_every_purpose` |

| Order | Reason | Meaning |
|---|---|---|
| 1 | `purpose-not-configured` | The rules do not name the purpose |
| 2 | `parties-not-known` | LIB-402 |
| 3 | `refused` | The last answer is no |
| 4 | `withdrawn` | A yes was taken back |
| 5 | `disputed` | Somebody said "that was not me" |
| 6 | `source-refused` | LIB-420: the last answer to what this is made from is no |
| 7 | `source-withdrawn` | LIB-420: a yes to what this is made from was taken back |
| 8 | `source-disputed` | An answer to what this is made from is disputed |
| 9 | `no-person` | The purpose is about a person, and nobody said who this is |
| 10 | `no-record` | Nothing is on file |
| 11 | `expired` | The yes has ended |
| 12 | `source-expired` | LIB-422: the yes to what this is made from has ended |
| 13 | `not-yet-valid` | The yes has not begun |
| 14 | `not-covered` | There is a yes, but for less, for another conversation or another recipient |
| 15 | `not-linked` | LIB-405 |
| 16 | `level-too-low` | LIB-408 |
| 17 | `stated-child` | LIB-413 |

If a party said no or has a dispute, only that is named for this party, what it said to the sources,
and that it is a child.

The server itself adds three, each alone: `not-ready` when it is not sure of itself (SRV-105,
SRV-120), `deleted` when somebody asked for the deletion of the conversation, and `ended` for a
decision that got a no before.

## 6. How long a yes may be used

| No. | Rule | Test |
|---|---|---|
| CLI-101 | A program MUST count the age of a yes from when it sent the question, and MUST NOT use it once the age has reached the limit. A clock that went back gives no. | `a_yes_ends_max_age_after_the_question_was_sent` |
| CLI-102 | With a limit of 0, a yes is for the start of one act, within 10 seconds of the question. | `a_yes_with_age_0_is_for_one_act_within_10_seconds` |
| CLI-103 | A long act with a limit of 0 is cut into pieces, and each MUST have a yes of its own. | `a_yes_for_one_act_can_be_renewed_for_the_next_piece` |
| CLI-104 | After a withdrawal is stored, no use begins or goes on later than the limit, or 10 seconds where the limit is 0, whatever the delays. | `no_use_later_than_max_age_after_a_withdrawal` |
| CLI-105 | A no MUST NOT be kept as something that can be used. | `a_no_cannot_be_held` |
| CLI-106 | A renewed yes gives new time. A no ends the yes at once and for good, and a late answer to an earlier question changes nothing. | `a_new_yes_gives_new_time_and_a_no_ends_it_for_good` |
| CLI-107 | The clock MUST go on while the machine sleeps. | `the_clock_goes_on_while_the_machine_sleeps` |
| CLI-108 | If the server cannot be reached, a program MUST treat the answer as no once the yes that it holds has ended. | `without_the_server_a_yes_lives_to_its_end_and_no_longer` |
| CLI-109 | A program that sees a new epoch MUST drop every yes that it holds. | `a_new_epoch_ends_every_yes` |
| CLI-110 | A program MUST take a yes that is marked `test` for a no, unless it was started with an option for it, and then each start warns. | `a_yes_of_an_emulation_is_a_no_unless_it_is_asked_for` |
| CLI-114 | Of the data about a call, a program MUST keep only the fields that a basis lists beside a no, for its days, or those that a yes names. What is about a person needs a yes of this person: a program that cannot tell the people apart keeps it only if each place of the call agreed or is a program (SRV-190). A field that it does not know, a basis that is not whole, a server that is not ready and an error allow nothing. (SRV-165) | `a_program_keeps_only_what_a_basis_or_a_yes_lists` |
| CLI-115 | A program that ends an act MUST have ended it when the yes has ended, also while it waits for an answer of the server. | `a_command_ends_in_time_when_the_server_accepts_and_does_not_answer` |

## 7. The server

| No. | Rule | Test |
|---|---|---|
| SRV-101 | The server MUST speak HTTPS only, on its own machine too. An option by name allows plain HTTP on a loopback address, for a proxy, and each start warns. | `only_https_is_spoken_on_this_machine_too` |
| SRV-102 | It MUST ask for TLS 1.3 with ML-KEM (FIPS 203) unless an option by name allows less. | `tls_needs_ml_kem_unless_an_option_allows_less` |
| SRV-103 | It MUST refuse a request that states a level. | `a_request_that_states_a_level_is_refused` |
| SRV-104 | It MUST set the time of each record itself. Evidence whose reported time is more than 10 seconds away is late, and MUST NOT start a recording. | `late_evidence_starts_no_recording_and_a_late_no_counts` |
| SRV-105 | If its clock is earlier than its last entry, every answer MUST be no. | `with_a_clock_before_the_last_entry_every_answer_is_no` |
| SRV-106 | It MUST NOT make a token that can report what happens in a call and also change contacts or deliver replies. | `no_token_can_report_a_call_and_make_up_a_contact` |
| SRV-107 | It MUST choose the contact for a confirmation itself. The program that asks for it gets the code to speak, and MUST NOT get the contact, the word or the reply. | `whoever_asks_for_a_confirmation_gets_the_code_and_nothing_else` |
| SRV-108 | A code has six random digits and a word has four characters of 32. They are good once, for 10 minutes and five tries, and only for what the message showed. | `a_code_is_good_once_for_10_minutes_and_five_tries` |
| SRV-109 | The reply NO MUST open a dispute. STOP, QUIT, END, REVOKE, OPT OUT, CANCEL and UNSUBSCRIBE mean: not confirmed, no more messages to this contact, and it gives no level. They MUST NOT count as a withdrawal. | `no_opens_a_dispute_and_stop_ends_the_messages_only` |
| SRV-110 | A person MUST NOT get more than 3 messages an hour. | `a_person_gets_3_messages_an_hour` |
| SRV-111 | A participant who agrees MUST get a reference of ten random digits. With it and the date of the call, that conversation MUST be stopped, and deleted on request, and no other. Tries are limited, and those of one visitor MUST NOT use up those of the others. | `a_reference_stops_its_conversation_and_no_other` |
| SRV-172 | If the rules list the texts that are played, a yes MUST be refused for a purpose that its text, by id and version, does not name. A no MUST count, whatever the text was. | `a_yes_counts_only_for_what_its_text_names` |
| SRV-176 | All records of one answer MUST have the same random word, and in one answer a no to a source wins. | `in_one_answer_the_no_to_the_recording_wins` |
| SRV-112 | A stop at level 0 MUST reach only this conversation and the person whom this line was taken for. It MUST NOT reach a member of staff. | `a_stop_reaches_the_line_and_its_person_and_no_staff` |
| SRV-113 | When a person disputes, the calls in which their name was claimed MUST be found. | `a_dispute_finds_the_calls_in_which_the_name_was_claimed` |
| SRV-114 | It MUST have stored a withdrawal or dispute durably before it confirms it. After a crash it is either not confirmed or in force. | `a_withdrawal_survives_a_crash_or_was_not_confirmed` |
| SRV-115 | It MUST be able to list, for each record, every program that got a yes from it. Where the limit is 0, a yes MUST be on disk before it is sent. Renewing a yes makes no new entry. | `who_relied_on_a_record_is_listed_and_a_renewal_adds_nothing` |
| SRV-116 | It MUST check a signed number itself, from the raw header. It MUST fetch the certificate only over https and only from hosts that the operator named. | `a_certificate_comes_from_an_allowed_host_over_https_only` |
| SRV-117 | A token that comes in two calls MUST count in neither, also with another signature of the same text. | `a_token_that_comes_in_two_calls_counts_in_neither` |
| SRV-118 | For a finished call it MUST be able to give the intervals in which the consent that the rule needs was there. | `the_intervals_are_those_in_which_everybody_had_agreed` |
| SRV-119 | Each act that ends a yes MUST also be in a stop log: a refusal, a withdrawal, a dispute, an erasure, a change of a contact, somebody who joins or is named, a stated child. It is on another volume unless an option by name allows the same one, and it MUST be written before the answer "done". If only that copy fails, the stop holds and the answer says so. | `a_stop_is_in_the_stop_log_or_the_answer_says_that_it_is_not` |
| SRV-120 | At each start it MUST compare its database, the stop log, the last checkpoint and the clock. If something is behind or unclear, every answer is no until the missing entries are replayed or a named member of staff releases it. | `a_start_compares_everything_and_stays_closed_if_in_doubt` |
| SRV-121 | A position MUST be an epoch and a number, and each restore begins a new random epoch. | `a_restore_begins_a_new_epoch` |
| SRV-122 | An entry of the journal MUST NOT hold a name, a number, a person id, a Call-ID or the uuid of a vCon, or a plain hash of one. | `the_journal_names_nobody` |
| SRV-170 | A signed record MUST NOT say from which call on it counts, or the exact age of a contact, only "at least 7 days" and "within a year". A record that has more, from an earlier version, MUST count as before. | `a_signed_record_has_no_start_of_a_call_and_no_exact_age` |
| SRV-168 | With `call_days`, Call-IDs and the codes of numbers MUST end so many days after the call. With `record_days`, everything about a call MUST end so many days after its last yes or no has ended. Neither may bring back a yes, also after a restore. | `what_is_too_old_ends_and_no_yes_comes_back` |
| SRV-169 | A deletion MUST remove the data of that conversation, in the stop log too. Of each yes the text, its version, the day and codes with a salt stay, so that whoever brings a reference or the number can be answered. In the stop log the end of a hold, the closing of a dispute and a dispute about all that a person said stay: they have the random name of the call, and the last one the id of the person until an erasure. | `a_deletion_removes_the_call_and_leaves_a_receipt` |
| SRV-174 | A hold MUST go before a deletion, before SRV-168 and before an erasure, and whoever asked MUST get its reason, as a fixed word and never as a text of the staff. An open dispute is a hold. No answer is yes in the meantime. | `a_hold_goes_before_a_deletion_and_says_why` |
| SRV-180 | What a conversation on hold rests on MUST stay with it: answers for all conversations of a person in it, who relied on them, and what ended them, also after a restore. | `a_hold_keeps_the_yes_for_all_calls_that_its_call_rests_on` |
| SRV-181 | With an age for what is stored, the server MUST NOT be ready if the clock is more than 7 days later than the last entry, until a named member of staff confirms it. In the meantime nothing ends, each stop counts, and none of them makes the clock a good one. | `a_clock_that_is_far_too_late_ends_nothing_until_somebody_confirms_it` |
| SRV-182 | A restore MUST NOT allow what was refused before it, or bring back what was deleted, whatever happened between the backup and the restore. | `a_restore_allows_nothing_that_was_refused_and_keeps_nothing_that_was_deleted` |
| SRV-202 | A dispute that came after a deletion MUST NOT keep the data of that call after a restore, also if the call still ran when the copy was made. | `a_dispute_after_a_deletion_keeps_nothing_of_it_in_an_older_copy` |
| SRV-203 | After a restore, a dispute about all that a person said MUST NOT keep a call that was too old already (SRV-168) when it was opened. Without a restore it keeps whatever was there. | `a_dispute_keeps_no_call_in_an_older_copy_that_was_gone_when_it_was_opened` |
| SRV-183 | A database and a stop log of 0.2 MUST mean the same after the update. A no without the word of an answer is one of its own, which a yes of a later answer ends. | `what_0_2_1_wrote_means_the_same_after_the_update` |
| SRV-184 | A no MUST be filed whatever is wrong with a yes in the same answer, also without a line that is surely that person's. For all conversations it MUST reach what a withdrawal on this line reaches. | `a_no_for_all_calls_on_a_line_that_is_surely_theirs_is_not_for_this_call_alone` |
| SRV-185 | A purpose that is not known, and a stated child in a report that is refused for another reason, MUST NOT keep the rest of a stop from being filed. | `a_no_counts_beside_a_yes_that_is_refused` |
| SRV-191 | Whoever joins MUST be a party from then on, also if what else was said of them is refused, or if the call has more parties than there can be. | `whoever_joins_is_there_also_if_the_rest_of_the_report_is_refused` |
| SRV-186 | A stop that says what the last one said already MUST add nothing to what is stored, unless there was a yes since that it can reach, also in another call. (SRV-222) | `a_second_withdrawal_of_the_same_thing_adds_no_entry` |
| SRV-187 | An open dispute MUST reach what is filed for its person or its line after it, also where nothing was on file before. | `a_yes_after_a_dispute_without_records_does_not_count` |
| SRV-188 | One address MUST NOT be able to take all connections over HTTPS. | `one_address_cannot_take_all_places` |
| SRV-189 | A Call-ID that is in more than one open session MUST be listed for none of them, whoever records them. | `a_call_id_in_two_sessions_is_listed_for_neither` |
| SRV-192 | With `parties = "one"` too, an open dispute about a line or its person MUST be a no for the whole call, also if nothing is on file for them, and no time of the call is agreed until it is closed. (LIB-426) | `where_one_is_enough_a_dispute_without_a_record_is_still_a_no` |
| SRV-193 | A dispute about a call MUST reach each line of it that is taken for this person. | `a_dispute_about_a_call_reaches_each_line_of_the_person` |
| SRV-194 | A dispute about a line alone MUST also reach what was filed in this call for the person whom the line is taken for. If it was somebody else, that MUST NOT count again. | `what_was_filed_for_somebody_on_a_disputed_line_counts_again_only_if_it_was_them` |
| SRV-195 | A no MUST be filed whatever is wrong with what only a yes needs: the time, the text, the recipient, the detail and the days. | `a_no_counts_with_a_time_or_a_prompt_that_cannot_be_read` |
| SRV-196 | A no that changes nothing MUST add nothing, and what a caller with a reference can add MUST have a limit. It MUST NOT be reached by refusing a stop: the next one is then a stop of everything. A repeated no adds at most one for each use, for each of the line and the person, after a start and after a yes that SRV-186 or SRV-222 names. | `noes_that_change_nothing_add_no_entry` |
| SRV-197 | A no and a withdrawal MUST count also if a record of another purpose cannot be read. | `a_withdrawal_counts_beside_a_damaged_record_of_another_purpose` |
| SRV-198 | A call to which more came than can be counted MUST stay a no, whatever becomes known of the last one. | `a_call_with_too_many_parties_stays_a_no_when_the_last_one_becomes_known` |
| SRV-199 | The time in which another session had the same Call-ID MUST NOT be one that was agreed to, as long as that session is stored, also after an erasure in it, and also if it began after the end of the first one. A session counts for a day at most. | `a_time_in_which_two_sessions_had_one_call_id_is_not_agreed` |
| SRV-165 | `other_basis` MUST stand only beside `allow: false` for `call-data` and beside `done` in the answer to an objection, and never while the server is `not-ready`. A yes for `call-data` says which fields it covers, and those about a party only for a party that agreed. | `another_basis_stands_beside_a_no_to_call_data_and_nowhere_else` |
| SRV-220 | Each no that reached a line through the name on it MUST stay with that line after an erasure of the person, with its time and its place before each later yes, also with `parties = "one"`. | `where_one_is_enough_an_erasure_and_a_closed_dispute_keep_the_no_of_a_line` |
| SRV-221 | Whoever a line was taken for MUST be known after a restore too: with a name given while joining, and with one that was not on file in the copy. | `a_restore_keeps_who_a_line_was_taken_for` |
| SRV-222 | A stop that is said again MUST be filed if a yes came since that it can reach once it is said who is on a line without a name: this one, or one in another call. | `a_repeated_stop_reaches_a_line_that_is_named_later` |
| SRV-223 | Nothing but the release by a named member of staff MUST open a server that is closed, also after a deletion or an erasure in the meantime. | `a_deletion_while_the_server_is_closed_does_not_open_it` |
| SRV-224 | A NO to a message MUST open a dispute for 24 hours, also if the call was deleted in the meantime. After that nothing shows that this person was asked in a deleted call. | `a_no_to_a_message_opens_a_dispute_after_the_call_was_deleted` |
| SRV-225 | What a closed dispute found not to be of this person MUST NOT count after a restore either, also if the copy has neither the dispute nor its call. | `a_closed_dispute_about_a_line_holds_after_a_restore` |
| SRV-226 | A stop MUST be filed for the line on which it was said, besides the person. If a dispute finds that it was somebody else, that MUST stay with the line, and what the person said in other calls MUST NOT. | `a_closed_dispute_leaves_a_line_what_was_said_on_it_and_nothing_else` |
| SRV-227 | A dispute MUST stay open if staff name a call in which nobody was taken for this person. | `a_dispute_stays_open_if_a_named_call_is_not_one_of_this_person` |
| SRV-228 | An erasure MUST be done also beside a damaged record, which is then a no. | `an_erasure_is_done_beside_a_damaged_record` |
| SRV-229 | Each answer to a stop MUST say whether the stop log has it, also if it was said before. | `a_repeated_no_says_that_its_second_copy_is_missing` |
| SRV-230 | A no MUST be filed whatever else is wrong with the request, and who is on a line MUST be known whatever else is wrong with the report. | `a_no_and_a_name_count_whatever_else_is_wrong` |
| SRV-231 | An objection MUST be filed for the line too, and stay with it when the name goes. Whoever overrules that of the person overrules it too, as long as the line has the name. | `an_objection_stays_with_its_line_when_the_name_goes` |
| SRV-190 | Each answer for `call-data` MUST say how many places the conversation has, and which of them are programs, as long as this is stored. | `the_answers_for_call_data_say_who_is_there` |
| SRV-166 | A basis MUST NOT be offered after the day of its review. | `a_basis_ends_with_its_review` |
| SRV-177 | Each basis MUST be in the journal with a signature, and named at each start. | `the_journal_has_each_basis_with_a_signature` |
| SRV-167 | An objection MUST end every basis of `legitimate_interests` for its call, or for all calls of its person, and no other one. Only staff can overrule it, with a fixed word. A deletion counts as an objection. | `an_objection_ends_a_legitimate_interest_and_nothing_else` |
| SRV-178 | An objection MUST hold after a restore, and for the calls of a person after their erasure. | `an_objection_reaches_all_calls_of_a_person_and_outlives_a_restore_and_them` |
| SRV-179 | An erasure MUST NOT bring back a use whose source the person had stopped. | `an_erasure_brings_no_transcript_of_a_stopped_recording_back` |
| SRV-123 | It MUST sign each record with ML-DSA (FIPS 204), with the names of RFC 9964. If a record in its database does not fit its signature or its conversation, the answer MUST NOT be yes. | `a_changed_database_gives_no_yes_and_verify_names_the_entry` |
| SRV-124 | An erasure MUST remove what links a record to the person. The journal MUST still verify, and an entry that is kept MUST still open. | `an_erased_person_is_gone_and_a_kept_entry_still_opens` |
| SRV-125 | Changed rules MUST have a higher version, and each decision names it. | `changed_rules_need_a_higher_version` |
| SRV-126 | A token MUST be one of the type SHAKEN with ES256, in its full form, and the only one. | `only_shaken_with_es256_is_taken` |
| SRV-127 | It MUST be for the calling and the called number of this call. The number in the Request-URI MUST be reported, and a call that was forwarded has no token. | `a_token_for_another_number_gives_level_0` |
| SRV-128 | Its time MUST be within 60 seconds of the call, and the call MUST be reported within 10 seconds. | `an_expired_token_gives_level_0` |
| SRV-129 | The certificate of the signer MUST lead to an authority on a trust list that the policy administrator signed. | `a_token_of_an_unknown_authority_gives_level_0` |
| SRV-130 | That certificate MUST be one for telephone numbers (RFC 8226) that covers the calling number. | `a_certificate_covers_the_numbers_that_it_names` |
| SRV-131 | No certificate on the way MUST be on the list of those that were taken back. | `a_certificate_that_was_taken_back_gives_level_0` |
| SRV-132 | If a list is missing, changed or too old, no number counts as signed. | `a_changed_or_an_old_list_gives_level_0` |
| SRV-133 | A certificate MUST come from a public address. | `a_host_has_public_addresses_only` |
| SRV-136 | A redirect to another address of a certificate MUST NOT be followed. | `a_redirect_is_not_followed` |
| SRV-134 | The lists of an emulation MUST be loaded only by an option for it, and MUST be refused in the place of real ones. Each start warns. | `lists_of_an_emulation_and_real_ones_never_take_the_place_of_each_other` |
| SRV-135 | Every answer and every record of a server with an emulation MUST be marked `test`. A yes of it MUST NOT count for a server without that option. | `everything_of_an_emulation_is_marked_and_no_yes_of_it_counts_without_it` |
| SRV-137 | After an erasure no act of the stop log MUST name the person, neither in the database nor in the second file. While the server is closed (SRV-223), the second file waits for the release. Its chain MUST still hold, and an act that is blank without an erasure MUST close the server. | `an_erased_person_is_in_no_act_any_more` |
| SRV-141 | An erasure MUST NOT bring back a yes that the person had taken back, also not after a restore. | `an_erasure_brings_no_withdrawn_yes_back` |
| SRV-142 | With `parties = "one"` somebody who joins MUST NOT end an interval or a yes, and a no of theirs MUST. | `where_one_is_enough_the_recording_goes_on_when_somebody_joins` |
| SRV-143 | A certificate with limits on the claims that it may sign MUST be refused as long as they are not checked. | `a_certificate_with_limits_that_nobody_reads_is_refused` |
| SRV-144 | Another signature of a known token MUST be taken for the same token. | `another_signature_of_the_same_token_is_no_other_token` |
| SRV-138 | A request that is refused MUST NOT write to the stop log, but for a stop in it (SRV-184, SRV-185, SRV-191, SRV-195, SRV-230), and MUST NOT close the server. | `a_report_that_is_refused_closes_nothing` |
| SRV-139 | A token that only asks MUST NOT list the calls of others. | `nobody_who_only_asks_can_close_the_server_or_list_the_calls` |
| SRV-146 | With a certificate with ML-DSA (FIPS 204) and a classical one, a client MUST get the first if it can check it, and otherwise the classical one. | `each_client_gets_the_certificate_that_it_can_check` |
| SRV-147 | Two certificates of one kind, a private key without its certificate, or a certificate without its private key that is in the chain of no other, MUST stop the start. | `what_is_not_one_pair_of_each_kind_stops_the_start` |
| SRV-140 | A check of the journal MUST change nothing, and MUST need no secret. | `a_check_of_the_journal_changes_nothing_and_needs_no_private_key` |

## 8. The recorder

| No. | Rule | Test |
|---|---|---|
| REC-101 | It MUST NOT begin a recording before it holds a yes. | `nothing_is_recorded_before_the_yes` |
| REC-102 | It MUST stop by itself when the yes that it holds has ended, without being told. | `a_recording_stops_by_itself_when_the_yes_has_ended` |
| REC-103 | Each stretch MUST be a file of its own. A recording is stopped and started, not paused. | `each_stretch_is_a_file_of_its_own` |
| REC-104 | If the program that asks ends or hangs, a second one MUST stop all open stretches. | `a_gate_that_ends_or_hangs_records_nothing` |
| REC-105 | Only what lies in the intervals of SRV-118 may leave the folder of the recorder. | `only_what_everybody_agreed_to_leaves_the_closed_folder` |
| REC-106 | A key press MUST be reported by the switchboard, not by an AI agent. | `an_agent_can_report_no_key_press` |
| REC-107 | What a recorder left open because all of it was killed at once MUST be stopped by its next start. | `what_a_gate_left_open_is_stopped_by_whoever_comes_next` |
| REC-108 | If the media relay does not answer, a recorder MUST take it for one that records, and MUST tell it to stop until it answers. | `a_start_and_a_stop_without_an_answer_are_not_forgotten` |
| REC-109 | A recorder MUST NOT record a call whose Call-ID is in more than one session, and MUST hand on nothing from the time in which it was. | `a_call_id_in_two_sessions_is_recorded_for_neither` |

# Specification of consent-server, version 1

State: 25 December 2026. **Version 0.4 is built**: each rule names its test, or the version
for which it is planned. The rules for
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
| LIB-106 | A yes to a summary MUST NOT count for the whole. A yes that names an earlier one takes its place, and what it is less for reaches further (LIB-433). | `a_yes_to_a_summary_is_no_yes_to_all_and_takes_its_place` |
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
| LIB-422 | If a party also agreed to the source, the time that was agreed to MUST be that in which both held, and it ends with the source. Nobody has to be asked for the source, and a yes to it that was over before they agreed counts as none, except where LIB-440 needs one. (SRV-162) | `what_is_made_from_a_source_is_agreed_while_both_hold` |
| LIB-423 | With `parties = "one"`, a no of any other to the source MUST still give no. | `where_one_is_enough_a_no_of_another_to_the_source_still_counts` |
| LIB-424 | If more than one line of a conversation is taken for the same person, their yes to this conversation MUST count only for the line on which it was asked, and for a line that is surely theirs, at the level of the rule and at level 1 at least. | `a_yes_of_a_person_counts_for_one_line_only` |
| LIB-427 | A yes that says on which line it was asked MUST count for that line without more evidence. One that does not say it MUST count for no line without it if there is more than one that is taken for this person. | `the_line_on_which_a_person_was_asked_keeps_their_yes` |
| LIB-428 | As a yes, one takes the place of an earlier one only for a line and a conversation for which it counts. What it is less for reaches further (LIB-433). What a yes from before 0.4 had replaced stays replaced (SRV-272). | `a_yes_takes_the_place_of_another_only_where_it_counts` |
| LIB-429 | For what comes from now on, a participant who has left need not have agreed, and their yes is not the one that is enough. For everything else they MUST have. | `somebody_who_has_left_need_not_agree_to_what_comes_after` |
| LIB-430 | The no of somebody who has left MUST count for the others, until a later yes of the same person on another line. Both lines MUST be surely theirs, as in LIB-424. A dispute, a stated child and a no to a source are not ended by it. | `a_no_of_somebody_who_has_left_stops_until_they_agree_on_another_line` |
| LIB-431 | Between a yes and a no with the same number, the no MUST win. | `a_no_with_the_number_of_a_yes_was_said_again_after_it` |
| LIB-432 | A no on a line MUST count also if nobody knows what is on it, or if it is a program, and also when it has left. For the time before somebody of an unknown kind left there MUST be no yes. | `a_no_on_a_line_of_an_unknown_kind_stays_when_it_has_left` |
| LIB-433 | What a yes is less for, in detail or in time, MUST reach as far as a no in its place, whatever its level: its own line, each line with the name of its person, the conversations of its scope, and each recipient if one of the two names none. An earlier yes that it reaches is for no more than that, until one that is surely later. Another line's own yes and an older conversation are not reached. | `a_yes_for_less_reaches_as_far_as_a_no` |
| LIB-434 | An earlier yes that LIB-433 reaches MUST end no later than the one for less. A record can say up to which number it reaches, 0 for none, and without this its own number counts. | `a_yes_for_less_ends_the_other_one_no_later_than_itself` |
| LIB-435 | A yes to a source for less MUST limit what is made from it as far as a no to the source would reach (LIB-433), in detail and in time, whichever of the two came first, also if it is too weak for the rule of the source or no yes to it for another reason. LIB-422 says which are over. | `a_yes_to_the_source_for_less_reaches_as_far_as_a_no` |
| LIB-436 | A yes MUST end an earlier no only for as much as the last yes that reaches it leaves (LIB-433), also with `parties = "one"`. | `a_no_ends_only_as_far_as_the_last_yes_goes` |
| LIB-437 | LIB-436 MUST hold for a no to the source too (LIB-420): for no more than what the last yes to the purpose, and each one to the source for less, leave. | `a_no_to_the_source_ends_only_as_far_as_the_last_yes_goes` |
| LIB-438 | A yes to a source for less MUST be over after a later yes to the source for exactly the recipient that is asked about. Without any such yes it MUST be over after a later one to the same recipient as its own, or to none if it named none. One that is too weak for the rule of the source ends only one that is too weak as well. | `what_is_over_for_a_source` |
| LIB-439 | Each short sequence of answers MUST have the meaning that a few lines for each rule give it. | `each_short_sequence_of_answers_means_what_the_last_one_says` |
| LIB-440 | Where the rule says that a use needs its source, each party whose yes counts MUST have a yes to the source that holds, at the level, the detail and the recipient that the rule of the source asks for, or the question. So does what is made from this use. Which of the two came first makes no difference, but a no to the source still ends only with a yes to the use itself (LIB-420). Who lacks it stops nobody else. The caller says up to which number a yes is older than this rule. | `a_use_can_need_a_yes_to_its_source` |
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
| 11 | `source-missing` | LIB-440: a yes to this, and none to what it is made from |
| 12 | `expired` | The yes has ended |
| 13 | `source-expired` | LIB-422: the yes to what this is made from has ended |
| 14 | `not-yet-valid` | The yes has not begun |
| 15 | `not-covered` | There is a yes, but for less, for another conversation or another recipient |
| 16 | `not-linked` | LIB-405 |
| 17 | `level-too-low` | LIB-408 |
| 18 | `stated-child` | LIB-413 |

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
| CLI-116 | A program that renews a yes for a long act MUST ask again soon if it got no answer, while the yes lasts. | `one_question_without_an_answer_does_not_end_a_command` |
| CLI-117 | Any `held` in an answer but `null` and `false` is a hold. A program that reads one MUST keep what it has of the conversation, and of the whole call if this has more than one, until a later answer is without it. It MUST NOT take it for a yes. | `a_hold_is_passed_on_and_allows_nothing_new` |
| CLI-118 | A `not-ready`, a no because of `test` and an error are no answer about a hold. A program MUST NOT remove anything because of them, and MUST be able to tell the first two from a no. | `a_server_that_is_not_ready_ends_no_hold` |
| CLI-119 | A program that starts a command for an act MUST end it, with all that it started, when the program itself is ended, in whatever way, and when the command ends. | `a_command_ends_with_the_program_that_asks_for_it` |
| CLI-120 | A program MUST pass on what a refusal says of a stop that counts all the same: whom it reached, and whether the stop log has it. | `a_refusal_beside_a_stop_says_whether_the_stop_log_has_it` |

## 7. The server

| No. | Rule | Test |
|---|---|---|
| SRV-101 | The server MUST speak HTTPS only, on its own machine too. An option by name allows plain HTTP on a loopback address, for a proxy, and each start warns. | `only_https_is_spoken_on_this_machine_too` |
| SRV-102 | It MUST ask for TLS 1.3 with ML-KEM (FIPS 203) unless an option by name allows less. | `tls_needs_ml_kem_unless_an_option_allows_less` |
| SRV-103 | It MUST refuse a request that states a level. | `a_request_that_states_a_level_is_refused` |
| SRV-104 | It MUST set the time of each record itself. Evidence whose reported time is more than 10 seconds away is late: a yes in it MUST be refused for each purpose, and a no MUST count. | `late_evidence_starts_no_recording_and_a_late_no_counts` |
| SRV-105 | If its clock is earlier than its last entry, every answer MUST be no. | `with_a_clock_before_the_last_entry_every_answer_is_no` |
| SRV-106 | It MUST NOT make a token that can report what happens in a call and also change contacts or deliver replies. | `no_token_can_report_a_call_and_make_up_a_contact` |
| SRV-107 | It MUST choose the contact for a confirmation itself. The program that asks for it gets the code to speak, and MUST NOT get the contact, the word or the reply. | `whoever_asks_for_a_confirmation_gets_the_code_and_nothing_else` |
| SRV-108 | A code has six random digits and a word has four characters of 32. They are good once, for 10 minutes and five tries, and only for what the message showed. | `a_code_is_good_once_for_10_minutes_and_five_tries` |
| SRV-109 | The reply NO MUST open a dispute, for each question that SRV-262 names. STOP, QUIT, END, REVOKE, OPT OUT, CANCEL and UNSUBSCRIBE mean: not confirmed, no more messages to this number (SRV-293), and it gives no level. They MUST NOT count as a withdrawal. | `no_opens_a_dispute_and_stop_ends_the_messages_only` |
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
| SRV-119 | Each act that ends a yes MUST also be in a stop log: a refusal, a withdrawal, a dispute, a change of a contact, somebody who joins, leaves or is named, a stated child. So MUST an erasure and a hold, which end no yes. It is on another volume unless an option by name allows the same one, and it MUST be written before the answer "done". If only that copy fails, the stop holds and the answer says so. | `a_stop_is_in_the_stop_log_or_the_answer_says_that_it_is_not` |
| SRV-120 | At each start it MUST compare its database, the stop log, the last checkpoint and the clock. If something is behind or unclear, every answer is no until the missing entries are replayed or a named member of staff releases it, and says which database it is if the stop log is not good (SRV-267). | `a_start_compares_everything_and_stays_closed_if_in_doubt` |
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
| SRV-186 | A stop that says what the last one said already MUST add no record, unless there was a yes of this line or person since, also in another call. (SRV-222) | `a_second_withdrawal_of_the_same_thing_adds_no_entry` |
| SRV-187 | An open dispute MUST reach what is filed for its person or its line after it, also where nothing was on file before. | `a_yes_after_a_dispute_without_records_does_not_count` |
| SRV-188 | One address MUST NOT be able to take all connections over HTTPS. | `one_address_cannot_take_all_places` |
| SRV-189 | A Call-ID that is in more than one open session MUST be listed for none of them, whoever records them. | `a_call_id_in_two_sessions_is_listed_for_neither` |
| SRV-192 | With `parties = "one"` too, an open dispute about a line or its person MUST be a no for the whole call, also if nothing is on file for them, and no time of the call is agreed until it is closed. (LIB-426) | `where_one_is_enough_a_dispute_without_a_record_is_still_a_no` |
| SRV-193 | A dispute about a call MUST reach each line of it that is taken for this person. | `a_dispute_about_a_call_reaches_each_line_of_the_person` |
| SRV-194 | A dispute about a line alone MUST also reach what was filed in this call for the person whom the line is taken for. If it was somebody else, that MUST NOT count again. | `what_was_filed_for_somebody_on_a_disputed_line_counts_again_only_if_it_was_them` |
| SRV-195 | A no MUST be filed whatever is wrong with what only a yes needs: the time, the text, the recipient, the detail and the days. | `a_no_counts_with_a_time_or_a_prompt_that_cannot_be_read` |
| SRV-196 | A no that changes nothing MUST add nothing, and what a caller with a reference can add MUST have a limit. It MUST NOT be reached by refusing a stop: the next one is then a stop of everything. | `noes_that_change_nothing_add_no_entry` |
| SRV-197 | A no and a withdrawal MUST count also if a record of another purpose cannot be read. | `a_withdrawal_counts_beside_a_damaged_record_of_another_purpose` |
| SRV-198 | A call to which more came than can be counted MUST stay a no, whatever becomes known of the last one, and also when it is said to have left. | `a_call_with_too_many_parties_stays_a_no_when_the_last_one_becomes_known` |
| SRV-199 | The time in which another session had the same Call-ID MUST NOT be one that was agreed to, as long as that session is stored, also after an erasure in it, and also if it began after the end of the first one. A session counts for a day at most. | `a_time_in_which_two_sessions_had_one_call_id_is_not_agreed` |
| SRV-211 | A yes of a person MUST say on which line it was asked, and its signature MUST cover this. (LIB-424, LIB-427) | `a_yes_of_a_person_counts_for_one_line_only` |
| SRV-212 | When it is told that a line has left, what is recorded from then on MUST NOT need its yes, and every other use still MUST. A yes on it is refused, and a no counts. Whoever comes back is a new line. (LIB-429) | `what_is_recorded_after_somebody_left_needs_no_yes_of_theirs` |
| SRV-213 | A no on a line that has left MUST stop the recording of the call until the same person says yes on another line, and a contact of theirs has confirmed both. (LIB-430) | `a_no_of_somebody_who_left_ends_only_with_their_own_yes_on_another_line` |
| SRV-214 | A restore MUST NOT forget that a line has left. | `a_restore_does_not_forget_who_left` |
| SRV-215 | A dispute about a line MUST NOT reach what a person was asked on another line of the call, also if it was somebody else. | `a_dispute_about_a_line_leaves_what_was_asked_on_another_one` |
| SRV-216 | A database and a stop log of 0.3 MUST mean the same after the update, but for what LIB-432, SRV-258 and SRV-260 take away. | `what_0_3_1_wrote_means_the_same_after_the_update` |
| SRV-217 | An update of the database MUST be done whole or not at all, whenever it is cut off. | `an_update_that_is_cut_off_leaves_the_database_as_it_was` |
| SRV-218 | While a conversation is on hold, or has an open dispute, each yes and each no about it and each answer with intervals MUST have `held: true`, so that a recorder removes nothing of it, also if the same call has another conversation with a no. It MUST NOT say why, who holds it or since when: that is about a person, and stands in the list of SRV-219. | `a_recorder_hears_that_a_call_is_on_hold_and_not_why` |
| SRV-219 | The disputes that are open and the conversations on hold MUST be listed for the staff, the oldest first, with their number and since when each is there, and without any text of the staff. When one ends, the next answer about its call MUST NOT have `held` because of it. | `an_open_dispute_and_a_hold_are_listed_and_keep_the_call_until_they_end_and_no_longer` |
| SRV-165 | `other_basis` MUST stand only beside `allow: false` for `call-data` and beside `done` in the answer to an objection, and never while the server is `not-ready`. A yes for `call-data` says which fields it covers, and those about a party only for a party that agreed. | `another_basis_stands_beside_a_no_to_call_data_and_nowhere_else` |
| SRV-220 | Each no that reached a line through the name on it MUST stay with that line after an erasure of the person, with its time and its place before each later yes, also with `parties = "one"`. | `where_one_is_enough_an_erasure_and_a_closed_dispute_keep_the_no_of_a_line` |
| SRV-221 | Whoever a line was taken for MUST be known after a restore too: with a name given while joining, and with one that was not on file in the copy. | `a_restore_keeps_who_a_line_was_taken_for` |
| SRV-222 | A stop that is said again MUST be later than each yes from before it, whoever gave that: it can still be said who is on a line, here or in another call. | `a_repeated_stop_reaches_a_line_that_is_named_later` |
| SRV-223 | Nothing but the release by a named member of staff MUST open a server that is closed, also after somebody asked for a deletion or an erasure in the meantime. | `a_deletion_while_the_server_is_closed_does_not_open_it` |
| SRV-224 | A NO to a message MUST open a dispute for 24 hours, also if the call was deleted in the meantime. After that nothing shows that this person was asked in a deleted call. | `a_no_to_a_message_opens_a_dispute_after_the_call_was_deleted` |
| SRV-225 | What a closed dispute found not to be of this person MUST NOT count after a restore either, also if the copy has neither the dispute nor its call. | `a_closed_dispute_about_a_line_holds_after_a_restore` |
| SRV-226 | A stop MUST be filed for the line on which it was said, besides the person. If a dispute finds that it was somebody else, that MUST stay with the line, and what the person said in other calls MUST NOT. | `a_closed_dispute_leaves_a_line_what_was_said_on_it_and_nothing_else` |
| SRV-227 | A dispute MUST stay open if staff name a call in which nobody was taken for this person. | `a_dispute_stays_open_if_a_named_call_is_not_one_of_this_person` |
| SRV-228 | An erasure MUST be done also beside a damaged record, which is then a no. | `an_erasure_is_done_beside_a_damaged_record` |
| SRV-229 | Each answer to a stop MUST say whether the stop log has it, also if it was said before. | `a_repeated_no_says_that_its_second_copy_is_missing` |
| SRV-230 | A no MUST be filed whatever else is wrong with the request, and who is on a line MUST be known whatever else is wrong with the report. | `a_no_and_a_name_count_whatever_else_is_wrong` |
| SRV-231 | An objection MUST be filed for the line too, and stay with it when the name goes. Whoever overrules that of the person overrules it too, as long as the line has the name. | `an_objection_stays_with_its_line_when_the_name_goes` |
| SRV-232 | That a stop was said again MUST also be in the stop log, in a file that is written anew when most of it is of no use, and MUST count after a restore and after a wrong name was taken off a line. Each checkpoint says that this file is there, and without it the stop log is damaged (SRV-120). It MUST NOT end a yes that was said after it (SRV-263). | `a_stop_that_is_said_again_counts_when_a_name_was_wrong_and_after_a_restore` |
| SRV-233 | A place in a journal that was lost MUST NOT count in the one that goes on after a restore, however far that one comes. What was said there is later than all that the copy has. | `a_number_of_a_journal_that_was_lost_is_none_of_a_later_one` |
| SRV-234 | Before it says yes, a build for tests MUST read all requests and answers there were, and MUST NOT say it if somebody said no after the yes on which it rests. The server that is released does not have this. | `a_yes_that_goes_out_over_a_later_no_is_found` |
| SRV-235 | After a restore the file of a person can be missing. A name of which any no, objection or dispute is there MUST still reach the line, and the report is refused all the same. | `after_a_restore_a_name_that_only_a_stop_has_still_reaches_the_line` |
| SRV-236 | A no on a line MUST count for each line of that call with the same name, for each purpose in it. For a member of staff without a login it MUST NOT reach another call. | `a_no_to_one_call_reaches_each_line_with_that_name` |
| SRV-237 | A confirmation MUST count only if the line still has the name of the person who was asked. | `a_confirmation_links_only_the_person_who_was_asked` |
| SRV-238 | If a dispute finds that it was somebody else in more than one call, what was said for all calls on one of these lines MUST stay with each of them. What the person said elsewhere MUST NOT. | `a_no_said_in_one_named_call_stays_with_the_lines_of_the_others` |
| SRV-239 | If a call that staff name for this has more than one line with the name, they MUST be asked which one it was. The others keep the name and what was said on them. | `a_closing_asks_which_line_it_was` |
| SRV-240 | A yes and a no for all calls MUST stay when the call in which they were said is deleted. The answer MUST say that such a yes is there, and how it is taken back. | `a_yes_and_a_no_for_all_calls_outlive_the_call_in_which_they_were_said` |
| SRV-241 | A stop with a member that is wrong, not known or there twice MUST count, as far as it can be read and otherwise for everything and for all calls, and is refused all the same. A purpose with a yes and a no in one answer is a no. An objection, a dispute and somebody who joins count in the same way. | `a_withdrawal_and_a_doubled_answer_count_as_a_no` |
| SRV-242 | An act that the stop log has MUST NOT be added to it again, whenever the process ended. | `an_act_that_the_stop_log_has_already_is_not_added_again` |
| SRV-243 | If an older copy was in use, and then a newer one is restored, a no from the time between MUST be later than each yes of the newer one. | `a_newer_copy_after_an_older_one_brings_no_yes_back` |
| SRV-244 | When a name goes, a line MUST get one no for each purpose and recipient, however often it was said. After a restore it can be more (SRV-363). | `repeated_noes_of_a_person_do_not_grow_with_the_yeses_of_others` |
| SRV-245 | While the server is closed, it MUST NOT write to the stop log, and MUST NOT say that a stop is in it. | `a_closed_server_claims_no_second_copy` |
| SRV-246 | An act that the database cannot read MUST be read from the stop log and written back. A deletion and an erasure MUST be done beside it, and MUST NOT take it out. | `an_act_that_the_database_cannot_read_comes_from_the_stop_log` |
| SRV-247 | An erasure MUST find a person of whom only a record, an objection or a dispute is there. | `an_erasure_finds_somebody_who_only_objected` |
| SRV-248 | An erasure that was done in an older copy MUST leave the noes of that person in a newer one too, also for calls that the older one did not have. | `an_erasure_in_an_older_copy_holds_in_a_newer_one` |
| SRV-249 | That a stop was said again MUST NOT be lost through a copy that does not have this stop. | `a_stop_said_again_outlives_a_copy_that_does_not_know_it` |
| SRV-250 | A no that a name left behind MUST NOT keep a call longer than `record_days` after what was said in it. | `a_no_that_a_name_left_behind_keeps_no_call_longer` |
| SRV-251 | In a restored copy a place of its own journal MUST NOT be taken for one of another journal, whichever copy is restored after it. | `a_place_in_the_journal_of_an_older_copy_is_none_in_a_newer_one` |
| SRV-252 | A no that is said again MUST be in the stop log also if all that is there of the first one came from an erasure that was done again after a restore. So it is filed anew, and MUST NOT only be noted as said again: which lines an erasure leaves a no depends on the copy, and another copy can lack that one. | `a_no_said_again_after_a_restored_erasure_is_in_the_stop_log` |
| SRV-253 | Outside of one database a place in the journal MUST have the epoch in which its number was counted. The same number in another epoch MUST NOT be taken for it. | `one_number_is_another_place_in_each_journal` |
| SRV-254 | If neither copy of an act can be read, it MUST stay, and every answer is no until a named member of staff releases the server, names the acts that this gives up, and says which database it is if the stop log is not good. A deletion and an erasure MUST be done for all that can be read, and say how many acts cannot. | `an_act_that_no_copy_can_read_closes_the_server_and_stays` |
| SRV-255 | In a database with a restore that an earlier version did, a place from before that restore MUST be none that another copy has. | `a_place_from_before_a_restore_of_0_3_is_in_no_other_copy` |
| SRV-256 | After a restore it MUST sign a checkpoint at once. The next start and `verify` MUST NOT find the same restore again. | `a_restore_is_found_once` |
| SRV-257 | A refusal beside which a stop was filed MUST say what a good answer says of it: the name of what was filed, and whom it reached. If that is only this call, it MUST say how all calls are reached. | `a_refusal_beside_a_stop_says_what_was_filed_and_whom_it_reached` |
| SRV-258 | A no on the line of a program, or of one of which nobody knows what it is, MUST be filed, and MUST still count when the line has left. (LIB-432) | `a_no_said_on_a_line_that_is_no_person_s_stays_when_it_has_left` |
| SRV-259 | A yes that ends sooner or is for less detail than an earlier one that it reaches (LIB-433) MUST end that one after a restore too: one for all calls in each call from its own on, and one for this call in this call (SRV-336). For a year after a restore this holds also if the one for more is in another copy only. | `a_yes_for_less_ends_the_earlier_one_in_an_older_copy_too` |
| SRV-260 | The time in which a line of an unknown kind was in the call MUST NOT be agreed, also not when it has left: `agreed_since` and the interval begin when it left. | `the_time_with_a_line_of_an_unknown_kind_is_never_agreed` |
| SRV-261 | For a day after a restore, or after a release without a good stop log, a NO from a known contact MUST open a dispute about all that is in this person's name, whether a question is there or not. The answer MUST say so and name it. A YES to such a question confirms nothing. | `a_no_after_a_restore_is_one_to_all_in_this_name` |
| SRV-262 | A NO MUST count for each question of the last day that was asked of somebody with this contact, whichever way it went and whichever way the NO comes, and for each person who has the contact. If the dispute about such a question was closed, a later NO MUST open a new one. | `a_no_counts_for_each_question_of_the_last_day_on_every_way` |
| SRV-263 | A yes ends a no only if it was filed later and said later. In one call the times of the switchboard are compared, and at the same moment the no wins. Against a no from elsewhere the yes MUST be more than 10 seconds later, and more than 20 if that was seen by the switchboard of another call: each clock can differ by ten. A no without a good time has the one at which it was filed, and a code the one at which it was asked for. Both are of another clock than the switchboard's, so they are compared as if they came from elsewhere. A yes that is too early MUST NOT be filed, and the refusal says that the same yes counts if it is said again. | `a_yes_that_was_said_before_a_no_does_not_end_it` |
| SRV-264 | A no that reaches a line only by a name that it got later MUST end each yes that was not said after it. | `a_no_that_reaches_a_line_by_a_later_name_is_no_earlier_than_when_it_was_said` |
| SRV-265 | The same answer again, of the same line in the same call, with the same time and the same in all else that it says, MUST be one answer: it changes nothing, and gets the records that are there. | `the_same_answer_again_is_one_answer` |
| SRV-266 | If the stop log or a file beside it is damaged, a release MUST first do what the good part of it has and the database lacks. | `a_release_after_a_restore_loses_no_stop_that_the_log_still_has` |
| SRV-267 | A release without a good stop log MUST be refused until staff say whether the database is the one that was in use or a backup. Of a backup each yes and each basis to which somebody can object MUST end, a basis of another kind MUST stay, and no contact counts or gets a message until it is put on file again. The answer and the journal MUST say that deletions and erasures since the backup are to be done again. | `without_a_good_stop_log_staff_say_which_database_it_is` |
| SRV-268 | The first start of a version with a new format MUST say that once in the stop log, in a way that the version before refuses. | `a_stop_log_says_its_format_once` |
| SRV-269 | A no for all calls MUST reach a line that gets the name later, also if the call in which it was said was deleted or its dispute was closed before. This holds too if the person says the same on another line that keeps the name, and if the line that lost it was given it again. | `a_no_for_all_calls_counts_when_its_call_was_closed_or_deleted_first` |
| SRV-270 | A refusal MUST NOT say whom a no reached if none was filed. | `a_refusal_claims_no_reach_if_no_no_was_filed` |
| SRV-271 | The answer to a deletion MUST NOT name a yes for all calls that was taken back. | `a_deletion_names_no_yes_that_was_taken_back` |
| SRV-272 | An update by itself MUST NOT allow anything that was a no before it, and begins no new epoch. | `an_update_allows_nothing` |
| SRV-273 | If somebody who joined is reported late with `since`, the time from then on MUST NOT be agreed without them. A time before the call is its begin, one after the report is that of the report, and one that cannot be read is refused while they have joined all the same. | `the_time_before_a_late_report_is_not_agreed` |
| SRV-274 | A second report of somebody who joined MUST be one more party, unless it names the same `leg` and that line has not left. | `whoever_is_reported_twice_is_one_party_only_with_a_name_of_the_line` |
| SRV-275 | A dispute that is open and somebody who has left MUST NOT be filed a second time, and the answer says `already`. A dispute that is closed MUST NOT be closed again. | `what_is_said_twice_stands_already` |
| SRV-276 | A stop for a call without data MUST count for the call, and for the person if the request or the reference proves who it is. The answer MUST say which. | `a_stop_for_a_call_without_data_says_whom_it_reached` |
| SRV-277 | An id that is put on file again after an erasure MUST be a new person. What stayed with the lines MUST NOT come to them. But of somebody whom a release took off file (SRV-290) a code of the id stays, with what they refused and when, and whether they objected, had an open dispute or wanted no more messages, also after an erasure and without an end. All of that comes to whoever is put on file with this id. After a release that said `restored`, each erasure of somebody whose file is unsure leaves such a code with that word alone (SRV-418). | `the_same_id_after_an_erasure_is_somebody_new` |
| SRV-278 | From a deletion on, each answer about the call MUST be no, also while the call goes on. Its data MUST be removed after its end. | `a_deletion_during_a_call_is_done_after_its_end` |
| SRV-279 | `verify` MUST read a database and a stop log of 0.2 and 0.3 before the update, and MUST NOT change them. | `verify_reads_an_older_database_and_stop_log_before_the_update` |
| SRV-280 | A release MUST NOT take the word that a database was in use if the mark or the last checkpoint is of a place that this database does not have, or did not have when it started. Acts that it lacked are no proof: a crash can leave one out. | `a_database_that_the_files_prove_to_be_a_backup_is_not_taken_for_the_current_one` |
| SRV-281 | An older database beside a stop log that has fewer acts than the last checkpoint says MUST stay closed, also over a start, until staff have said which database it is. What the closed server did itself is none of these acts. | `an_older_copy_beside_a_shortened_stop_log_stays_closed` |
| SRV-282 | An erasure MUST keep the refusals of a person that came as an answer to a question, also for a call that only another copy has. | `an_erasure_in_an_older_copy_keeps_a_no_to_a_question` |
| SRV-283 | That a no was said again MUST be kept when its call is removed for its age: another copy can have a later yes. | `a_no_said_again_outlives_its_call_in_an_older_copy` |
| SRV-284 | A release MUST leave a stop log that the next start takes, also if a call was deleted in the good file and in this database. | `a_release_leaves_a_good_stop_log_if_a_call_was_deleted_twice` |
| SRV-285 | A closed server MUST NOT erase a person, change one or their contacts, or remove what is too old. It MUST refuse the first two with 503. | `a_closed_server_erases_and_changes_nobody` |
| SRV-286 | If somebody asks a closed server for the deletion of a call, each answer for it MUST be no from then on, and its data MUST go after the release. | `a_closed_server_deletes_a_call_after_the_release` |
| SRV-287 | A hold that a closed server took MUST stay after the release, also if the stop log has the end of an earlier one, or the copy has that one on. | `a_hold_of_a_closed_server_stays_after_the_release` |
| SRV-288 | Whoever joins a call on a closed server MUST count after the release. If the stop log has somebody on this line too, each answer about the call MUST be no for good. | `whoever_joins_on_a_closed_server_is_there_after_the_release` |
| SRV-289 | A STOP to a closed server MUST hold for a contact with this number that only the stop log has. | `a_stop_to_a_closed_server_holds_for_the_number` |
| SRV-290 | If the closed server or the stop log erased a person, and the other one has any act about them, the release MUST take this person off file. Each no, open dispute, objection and STOP of theirs MUST be filed again when they are put on file, and each call of theirs MUST be no for good. A call of theirs whose data the server still has MUST be put on hold, and nothing of it MUST be removed until staff end that hold. | `whoever_has_two_stories_goes_off_file_and_their_noes_wait` |
| SRV-291 | The answer to such a release MUST name each hold and each open dispute that it does not take over. | `a_release_names_the_hold_that_it_does_not_take_over` |
| SRV-292 | A NO to a closed server MUST open a dispute about all in the name of whoever has this number, also if only the stop log has the question or the contact. | `a_no_to_a_closed_server_holds_for_the_number` |
| SRV-293 | A STOP MUST hold for its number, whoever has it now or later, also after a restore. It MUST end only with START or UNSTOP from this number to a server that is ready, or as SRV-358 says. START is no yes. What waits for somebody after two stories stops their numbers each time that they are put on file, also after a START, and a new START ends it. | `a_stop_holds_for_a_number_until_a_start_comes_from_it` |
| SRV-294 | After a restore a no that was said again MUST have the time at which it was said last (SRV-263), so it is later than a question of a message that was asked before. | `a_no_said_again_has_its_time_after_a_restore` |
| SRV-295 | If the stop log has the erasure of somebody and the same person on file anew after it, what a closed server took in this name MUST count for them after the release, as soon as they are on file again (SRV-290). | `what_a_closed_server_took_counts_for_whoever_is_on_file_anew` |
| SRV-296 | If a closed server and the stop log both have an act about one line, and one of them says who is there, each answer about this call MUST be no for good. The answer to the release MUST name the call. | `a_line_with_two_names_after_a_release_allows_nothing` |
| SRV-297 | What the stop log has about a person from after the last erasure of this person in the database MUST count after a release, as soon as they are on file again (SRV-290). | `what_was_said_after_an_erasure_is_not_left_out` |
| SRV-298 | A no that the server took before staff confirmed the clock MUST end each yes that was said before it. | `a_yes_from_before_a_no_that_did_not_wait_for_the_clock_is_not_filed` |
| SRV-299 | A no that was said again more than once MUST have the last of these times after a restore, also if nothing was filed between them. | `a_no_said_twice_again_has_the_last_time_after_a_restore` |
| SRV-300 | A no that was taken while the clock waited to be confirmed or was earlier than the last entry, or whose time is more than 20 seconds ahead of the clock, MUST count as said at the first moment at which the clock is right and a yes comes or staff confirm the clock. Until then no yes MUST end it. | `a_no_by_a_wrong_clock_counts_from_when_the_clock_is_right` |
| SRV-305 | A closed server MUST NOT store a proof of who is on a line or the kind of an unknown line, and MUST NOT end a hold. | `a_closed_server_takes_nothing_that_helps_a_yes` |
| SRV-306 | A token that was signed before a restore or a release, or that came while the server was closed, MUST NOT show who is on a line. | `a_token_from_before_a_release_shows_nothing` |
| SRV-307 | What the stop log has that the database lacks MUST be known by the name of each act, wherever it stands: a restore after an erasure MUST take nobody off file. | `a_plain_restore_has_no_two_stories` |
| SRV-308 | The hold of a release MUST stand beside another one, and end only if the request names it. The answers stay no. | `the_hold_of_a_release_ends_only_by_its_name` |
| SRV-309 | If somebody whom a release took off file is named, the call MUST be no for good. Until all of them are on file, a STOP or a NO from any number MUST be kept, and done for whoever is put on file with it, also after that. | `nobody_goes_on_without_somebody_who_waits` |
| SRV-310 | After a release each blank act of the stop log MUST be listed by another one, so that the next start does not close the server again. The answer MUST have the numbers of those of which no act said why. | `a_release_leaves_no_blank_act_that_nobody_lists` |
| SRV-311 | An interval of SRV-118 MUST end when the no was said, if that is earlier than when it came, and begin when the yes was filed. A time that is missing, cannot be read or is still to come is that of the request. | `an_interval_ends_when_a_no_was_said_and_not_when_it_came` |
| SRV-312 | If a leaving is reported late with `at`, what it ends MUST end at that time, and what it lets begin MUST begin with the report. | `a_leaving_that_is_told_late_makes_no_interval_longer` |
| SRV-313 | Beside a no about a call that is in doubt, a basis to which somebody can object MUST NOT stand: an objection in it can be lost. | `a_call_in_doubt_has_no_basis_that_somebody_can_object_to` |
| SRV-314 | A name that a closed server hears again and has on this line already MUST NOT be a second story about the line. | `a_name_that_the_call_began_with_is_nothing_new` |
| SRV-315 | While the server is closed, a no, a withdrawal, a dispute and an objection on a line with the name of a member of staff MUST reach that person also without a login. | `a_no_to_a_closed_server_reaches_a_member_of_staff_without_a_login` |
| SRV-316 | If a line loses its name, by an erasure or because it was somebody else, each no that reached it by the name MUST stay on it with its time, so that no interval gets longer. If the act of an erasure does not say when a no was said, as before 0.4, it MUST count from the beginning of the call. | `a_name_that_goes_leaves_each_no_with_its_time` |
| SRV-317 | If staff confirm the clock after a restore, a yes that is said after that MUST count, also if the copy or the stop log has entries of a later time. | `a_restore_after_a_wrong_clock_takes_a_yes_when_staff_confirm_it` |
| SRV-318 | If all that the stop log and a closed server have about a line is the same name, however often, it MUST NOT be two stories. | `the_same_name_twice_to_a_closed_server_is_no_other_story` |
| SRV-319 | With `record_days`, no yes for all calls of a person MUST be removed before each such yes of this person has ended. | `no_answer_for_all_calls_goes_by_age_before_the_others_of_this_person` |
| SRV-320 | When staff confirm the clock, each no whose time is still to come MUST get this time at once, and not at the first question. It MUST have it after a restore of any copy too. | `a_no_by_a_clock_that_was_ahead_has_its_time_when_staff_confirm_the_clock` |
| SRV-321 | A no for all calls MUST NOT end by its age, in the database and in the stop log. It MUST stay on file until their erasure, and with it the other answers of this person for all calls, so that age changes no answer. | `a_no_for_all_calls_does_not_end_by_age` |
| SRV-322 | The stop log MUST keep a hold, an open dispute and each act about such a call until it has their end, whatever the database knows. A dispute about all that somebody said can be about each call. | `a_hold_and_a_dispute_stay_in_the_stop_log_until_it_has_their_end` |
| SRV-323 | From the moment at which `record_days` are over, each question about the call, about now or about the past, MUST get 404, also before its data is removed. A call on hold or in an open dispute MUST keep its answers. | `a_call_is_gone_when_its_time_is_over_and_not_only_after_the_sweep` |
| SRV-324 | A deletion that was done MUST take the data of the call out of an older copy at the release too, whatever dispute the closed server opened since. A hold of the staff MUST keep it. | `a_deletion_stays_done_whatever_a_closed_server_heard_since` |
| SRV-325 | If a dispute about several calls is closed as somebody else, a no from before 0.4 on one of these lines MUST count on each of them, because it does not say whether it was for all calls. | `a_no_that_can_be_for_all_calls_reaches_each_call_of_a_dispute` |
| SRV-326 | If nobody has the number after the release, a STOP or a NO to the closed server MUST be done for whoever is put on file with it next. An open server MUST say `not-on-file` to a STOP from a number that nobody has or had. | `a_stop_to_a_closed_server_waits_for_whoever_has_the_number_next` |
| SRV-327 | A no that is said again MUST keep the first and the last of its times. A yes ends it only if it was said after the last one, and for what was recorded it counts from the first one. A restore and a release MUST come to the same, whatever the order in which they do the acts again. | `the_times_of_a_no_are_the_same_in_every_order_of_the_acts` |
| SRV-328 | At the release, a NO to the closed server MUST NOT open a dispute about somebody who has not had the number for more than a day. Neither a NO nor a STOP may put the name of somebody who was erased on file again. | `a_no_to_a_closed_server_is_not_for_whoever_had_the_number_before` |
| SRV-329 | When a closed server hears again who is on a line, a login that the line has from before MUST stay. | `a_login_stays_when_a_closed_server_hears_the_name_again` |
| SRV-330 | Two yeses of the same line in the same call with the same time, to the same purpose for the same recipient and the same calls, that differ in anything else MUST count only for what both allow: until the earlier end, and for a summary if one of them is for that. The order in which they come, also once more, MUST make no difference. For other calls or recipients SRV-335 holds. | `of_two_answers_with_the_same_time_only_what_both_allow_counts` |
| SRV-331 | When staff confirm the clock, each question to a contact whose time is still to come MUST end, so that its code ends no no that was said after it. | `a_question_by_a_clock_that_was_ahead_ends_when_staff_confirm_the_clock` |
| SRV-332 | When staff confirm the clock, each call that began, or in which somebody joined, left or said yes, at a time that is still to come MUST be in doubt and on hold, with each call that has a Call-ID of it and was not over before. A yes for all calls with such a time MUST end, with each other one of this person for all calls to the same purpose and recipient, and each one that it was for less than and reached (LIB-433). This MUST hold after a restore of any copy too. | `nothing_by_a_clock_that_was_ahead_allows_more_when_staff_confirm_the_clock` |
| SRV-333 | A dispute about all that a person said, with a time that is still to come when staff confirm the clock, MUST keep after a restore what was young enough before it was opened. | `a_dispute_by_a_clock_that_was_ahead_keeps_its_calls_after_a_restore` |
| SRV-334 | In the intervals of SRV-118 a yes for less detail than an earlier one that it reaches (LIB-433) MUST end that one when it was said or when it came, whichever is earlier. What both are for goes on. | `a_yes_for_less_ends_the_one_for_more_in_the_intervals_at_once` |
| SRV-335 | A yes for more ends one for less (LIB-433) only if it came later and was surely said later, with the times of SRV-263. Otherwise the one for less MUST limit it, whichever came first. | `the_last_yes_is_the_one_that_was_said_last` |
| SRV-336 | If a restore or a release brings back a copy without a yes for less that was for one call, this line MUST have no yes in that call and no interval before, until it says one again. The server files a no in its place, which names the server and is in no stop log. Other calls go on. | `a_yes_for_less_that_a_restore_lost_ends_each_one_for_more_that_it_reached` |
| SRV-337 | A yes that staff found to be somebody else's MUST limit nobody in another call. | `a_yes_for_less_of_somebody_else_limits_nobody` |
| SRV-339 | What was asked on that line for less MUST stay with the line in this call, whoever gets its name, and after a restore too. | `a_yes_for_less_stays_with_its_line_when_the_name_was_wrong` |
| SRV-340 | A yes for less that a restore ended is no yes any more, and MUST still limit what it reached. | `a_yes_for_less_that_an_earlier_restore_ended_limits_what_it_reached` |
| SRV-341 | What a member of staff without a login says for all calls MUST limit a yes in its own call only (SRV-112). | `a_yes_for_less_of_staff_without_a_login_stays_in_its_call` |
| SRV-342 | A line without a name that says for how much MUST limit whoever gets its name later, after a restore too. | `a_yes_for_less_that_a_restore_lost_reaches_a_name_that_comes_later` |
| SRV-343 | If a person is erased who said for less than a line had agreed to, the line MUST get a no in the place of that, for this purpose and recipient. | `what_a_person_agreed_to_for_less_stays_with_the_line_when_they_are_erased` |
| SRV-344 | The same MUST hold for what somebody else said on a line in the name of the person. | `what_somebody_else_said_for_less_stays_with_the_line_when_the_person_is_erased` |
| SRV-345 | If it is not sure which of a no to a source and a yes to it for less was said later (SRV-263), the yes is none and MUST still limit what is made from the source. | `a_yes_to_the_source_for_less_that_came_right_after_a_no_still_limits` |
| SRV-350 | The numbers for the operator MUST be served on a loopback address only, MUST be there while the server is not ready, and MUST NOT name a person, a number, a call or a program. | `the_metrics_say_what_waits_and_name_nobody` |
| SRV-351 | A hold and a closed dispute MUST be shown with who did it and why, to the right `audit` alone. If a restore lost that, it MUST be shown as not known, and never as that of an earlier one. | `staff_see_who_set_a_hold_and_who_closed_a_dispute` |
| SRV-352 | An error about a member MUST name it and what is expected, and MUST NOT repeat a value, or a name that does not look like one of the interface. | `an_error_names_the_member_and_never_repeats_what_was_sent` |
| SRV-353 | From 30 days before a certificate or one of its chain ends, the server MUST say so at each start, at each reload and once a day. | `a_certificate_is_named_from_30_days_before_the_first_end_of_its_chain` |
| SRV-364 | Acts that are done again MUST NOT give a line a no twice that it got when a name went (SRV-363). | `a_line_gets_no_no_twice_when_an_erasure_is_done_again` |
| SRV-363 | When a name goes, a line MUST get each no that was filed again after a restore or a release, and the first one after them: another copy can have a yes that is not here (SRV-244). | `a_no_beside_a_yes_that_is_only_in_another_copy_stays_when_the_name_goes` |
| SRV-356 | `/alive`, at the address of the numbers, MUST answer without waiting for the database. | `whether_the_server_is_alive_waits_for_nothing` |
| SRV-355 | While every answer is no, `/ready` MUST have the status 503 with the reason, `/health` MUST have 200, and a stop MUST count. | `a_closed_server_is_healthy_and_not_ready_and_takes_a_stop` |
| SRV-354 | `contract/openapi.json` MUST have each address with its right, each member and each code of the interface, and nothing else. | `every_address_of_the_contract_is_there_and_needs_the_right_that_it_names` |
| SRV-357 | A version MUST NOT go on with a stop log that names a later format. | `no_version_goes_on_with_a_stop_log_of_a_later_one` |
| SRV-358 | A STOP MUST end with the erasure of the last person who had the number, and nothing about the number may stay. | `a_stop_goes_with_the_last_person_who_had_the_number` |
| SRV-359 | While somebody waits after a release (SRV-309), a STOP or a NO from a number that somebody else has MUST be done for the one who waits too. | `what_a_shared_number_said_while_somebody_waits_is_theirs_too` |
| SRV-360 | A release MUST NOT take over a START that only the stop log has. | `a_start_that_only_the_stop_log_has_ends_no_stop` |
| SRV-361 | The update from 0.4 MUST keep each STOP for its number, also if the contact was removed by its age, and each deletion for the recorder. | `what_0_4_1_wrote_gets_its_place_in_the_new_format` |
| SRV-362 | What a recorder says that it did MUST count only for the entry that it saw. | `what_a_recorder_did_counts_for_the_entry_that_it_saw` |
| SRV-365 | A release that gives up acts, or opens the server with a backup, MUST put each call on hold that was deleted after the first lost act and whose recording can still be there, until staff end this hold by its reason. An erasure MUST say each line of the person and who recorded the call, so that a copy without the call can tell its recorder. | `a_copy_without_the_call_hears_of_a_hold_and_an_erasure` |
| SRV-366 | A yes for less detail or fewer days that is refused MUST end each yes for more that it would have limited (LIB-433), and nothing else, until a new yes. It MUST NOT if something was said after it (SRV-263), or for a purpose that its text does not name. | `a_yes_for_less_that_is_refused_ends_the_one_for_more` |
| SRV-367 | Such a yes for all calls MUST reach this call, those that began later and no older one, also after a restore. What was agreed before it stays. | `a_refused_yes_for_less_for_all_calls_reaches_no_older_one` |
| SRV-368 | The same report MUST count once, also with a time that is still to come, and not at all if its yes is on file. | `a_refused_yes_for_less_that_comes_twice_counts_once` |
| SRV-369 | If no yes for more is on file, or a later one is for as little already, a refused one MUST end nothing that is on file. | `a_refused_yes_for_less_leaves_what_is_for_as_little` |
| SRV-370 | On a line without a name it MUST limit whoever gets the name later. | `a_refused_yes_for_less_of_a_line_without_a_name_limits_the_name_of_later` |
| SRV-372 | `transcribe` MUST need a yes to `record` (LIB-440). | `a_transcript_needs_a_yes_to_the_recording_that_holds` |
| SRV-373 | In a call that began before the update to format 5, a yes from before it to `transcribe` MUST need no yes to `record`, and the answer MUST say so. A later yes, and one in a later call, MUST need it. | `a_call_of_before_the_update_keeps_the_rule_of_then` |
| SRV-374 | Each start MUST name a text that asks for `transcribe` and not for `record`. | `a_text_for_a_transcript_alone_is_named_at_each_start` |
| SRV-375 | `verify` of an older database, and the first start with it, MUST say how many people agreed to a transcript of all their calls and not to the recording. | `whoever_agreed_to_a_transcript_alone_is_counted_before_the_update` |
| SRV-376 | A line for which a name was refused because its person waits after a release (SRV-309) MUST get this name when they are on file again, unless it has another one by then, also after a restore. An erasure MUST end that. If the line had another name in between and lost it, the first one comes to it all the same, and only noes come with it. | `a_line_gets_the_name_that_was_refused_when_they_are_on_file_again` |
| SRV-377 | A no that waited for a person after a release (SRV-290) MUST count from the first time at which it was said, also for a line that gets their name later. If a time is not known, it counts from when they are on file again. | `a_no_that_waited_for_somebody_counts_from_when_it_was_said` |
| SRV-378 | The same report of a new call with the same `key` from the same token within 60 seconds MUST get the same session, as long as no request but the reads of a recorder and the question of a gate has named that session. | `the_same_report_with_its_key_is_the_same_call` |
| SRV-379 | In every other case a key that is known MUST get 409, without the name of the session, also if the request that named the session was refused, after a restore, and after an erasure of somebody in it. | `a_key_that_was_used_begins_no_call_and_joins_none` |
| SRV-380 | A key MUST have at least 22 characters and a Call-ID beside it, and MUST NOT be made from that. | `a_key_is_long_and_not_made_from_the_call_id` |
| SRV-381 | Only a code over the token and the key, and one over the report, may be stored, for a day. | `the_codes_of_a_key_go_after_a_day` |
| SRV-382 | The key of one token MUST say nothing to another one. | `a_key_is_that_of_its_token` |
| SRV-383 | An erasure MUST answer with the calls of the person, each with the recorder of its report and everybody who was told yes. | `an_erasure_names_the_calls_of_the_person_and_who_was_told_yes` |
| SRV-384 | The free text of staff about a person and their calls MUST go with the erasure. Who wrote it and what they found stays. | `what_staff_wrote_goes_with_the_person` |
| SRV-385 | Staff MUST be able to delete a call by its session, under the same conditions as with a reference, and that MUST hold after a restore. | `staff_delete_a_call_without_its_reference` |
| SRV-386 | A yes for less of somebody who cannot agree, because nobody has shown that it is a person or this one, MUST end the yes for more too. | `who_cannot_agree_can_want_less` |
| SRV-387 | A refused yes for less MUST end nothing that was said after it, also if something else is wrong with the report. | `a_refused_yes_for_less_ends_nothing_that_was_said_after_it` |
| SRV-388 | A yes for less that was said before a restore and reported after it MUST end the yes for more. | `a_yes_for_less_from_before_a_restore_ends_the_one_for_more` |
| SRV-389 | To a closed server the right code for a summary MUST end the yes for more. A wrong, used or old code MUST end nothing. | `a_closed_server_hears_a_code_for_less` |
| SRV-390 | A yes to a transcript alone from before the update MUST count in its call, also after a restore of a copy of either format, and MUST NOT in a call that began later. | `a_transcript_agreed_to_before_the_update_counts_in_its_call` |
| SRV-391 | Whoever has read the list for a recorder MUST see each later change of its calls, whatever made it: a no, a hold, a dispute, an objection, a deletion, and the end of each. A deletion or an objection that is there already is no change and gives no new entry. | `each_change_after_the_last_look_is_in_the_list` |
| SRV-392 | A deletion MUST stay in the list until its recorder has confirmed it, also when the call is gone and after a restore. Only a token for that recorder, or staff, can confirm it. | `a_deletion_stays_in_the_list_until_its_recorder_has_confirmed_it` |
| SRV-393 | A hold or a dispute MUST go before a deletion and an erasure in the list and in `/agreed`, and a confirmation MUST count only for the last entry of the call. | `a_hold_goes_before_a_deletion_in_the_list` |
| SRV-394 | An erasure MUST have a word of its own, with the lines in `/agreed`, and MUST NOT be confirmed by an entry from before a later change. | `an_erasure_has_its_own_word_and_a_second_one_is_not_covered` |
| SRV-395 | A server without a name MUST NOT give the list, and a token for another recorder or for none MUST NOT get it. | `a_server_without_a_name_has_no_list` |
| SRV-396 | A place from before a restore MUST get the list from its beginning, with the deletion of a call that the copy lacks. | `after_a_restore_the_list_begins_again` |
| SRV-397 | A page of the list MUST be able to end between two calls with one number, and no call may be left out. | `a_page_can_end_between_two_calls_with_one_number` |
| SRV-398 | A confirmed deletion MUST stay for `record_days`, and for 90 days at least. One that nobody has confirmed MUST stay. | `a_confirmed_deletion_goes_by_age_and_no_other_one` |
| SRV-399 | A token for a recorder MUST have the right `record`, and a name of letters, digits, `_`, `.` and `-`. | `a_token_for_a_recorder_has_its_name_and_the_right_to_record` |
| SRV-400 | A client MUST have a file deleted only if the same server says so right before, in the same time between two restores, and without `held`. | `a_file_goes_only_if_the_same_server_says_so_now` |
| SRV-401 | A client MUST be told the name of the server, and do nothing at the word of one with another name. | `a_list_of_another_server_is_not_taken` |
| SRV-402 | After a restore of the server a client MUST do nothing until somebody has looked, and then forget what waited and read the list from its beginning. | `after_a_restore_nothing_is_done_until_somebody_has_looked` |
| SRV-403 | A client MUST give a command only a name that has the form of a session. | `only_a_name_of_a_call_becomes_an_argument` |
| SRV-404 | A client MUST do nothing at the word of a server whose journal is shorter than it was. | `a_list_of_an_older_copy_is_not_taken` |
| SRV-405 | A hold, a dispute or two stories MUST keep the recording also on a server that lacks the call. A dispute about everything that is in somebody's name does not keep one there that its recorder has removed already. One limit: after a restore, a recording that had to go already, by a deletion or an erasure, MAY be without this hold if its call was too old (SRV-168) when the dispute was opened, or since. | `what_keeps_a_file_keeps_it_when_the_copy_lacks_the_call` |
| SRV-406 | A `detail` or `days` that is there twice MUST count as the one for less. | `a_term_that_is_there_twice_is_the_one_for_less` |
| SRV-407 | A dispute of a person whom a release takes off file MUST stay open without the name, and keep the recording until staff close it. | `a_dispute_of_somebody_who_goes_off_file_still_keeps_the_recording` |
| SRV-408 | A yes for all calls whose own call is deleted MUST be no yes any more when staff find somebody else in a dispute about all calls, and MUST go on limiting the other ones (LIB-433). | `a_yes_that_nobody_can_place_is_no_yes_and_still_limits` |
| SRV-409 | A release MUST NOT remove the data of a call whose deletion waits for a hold or a dispute, whatever the closed server heard about it. | `a_release_removes_no_data_that_a_dispute_keeps` |
| SRV-410 | A release MUST keep for the recorder each line that an erasure in the stop log names, also if it takes the person off file and the copy does not know the name on that line. | `the_recorder_hears_of_an_erasure_also_if_somebody_goes_off_file` |
| SRV-411 | A refused yes for less on the line of a program MUST count on that line if somebody in the call agreed to more, and otherwise on each line that has no name and is no program. | `a_refused_yes_for_less_of_a_program_is_one_of_each_line_without_a_name` |
| SRV-412 | If a closed server hears another name than the one that the line has, or two names and the stop log knows the first one, each answer about this call MUST be no for good. In 0.4.3 that holds for each name that it does not know too: SRV-413 is in the place of that. | `another_name_that_a_closed_server_hears_allows_nothing_in_this_call` |
| SRV-413 | A name that a closed server hears for a line without one, of somebody whom it does not know, MUST count after the release if the stop log knows them. | `a_name_that_a_closed_server_hears_counts_after_the_release` |
| SRV-414 | If the stop log does not know them either, nothing MUST have the name, and the line MUST get it when they are on file, unless it has another one by then. | `a_name_of_nobody_waits_until_they_are_on_file` |
| SRV-415 | If a closed server lacks the call, the line or the reference of a no, a dispute, an objection, a hold or a report, it MUST answer 503 `not-ready`, say that nothing was kept, and keep nothing. | `a_closed_server_says_that_it_kept_nothing_about_what_it_lacks` |
| SRV-416 | If a closed server hears two names for one line, and the stop log alone knows both, the line MUST get none of them, and each answer about this call MUST be no for good. | `two_names_that_a_closed_server_does_not_know_allow_nothing_in_this_call` |
| SRV-417 | If staff close the last open dispute about everything that somebody said, no dispute of before MUST open again when they are put on file, also after an erasure and in a restored copy. One that is open MUST stay open, and the close of one without a name ends none that waits for somebody: that one opens once more. | `a_dispute_that_staff_closed_stays_closed_when_somebody_is_on_file_again` |
| SRV-418 | After a release that says `restored`, a new file of somebody whom the backup knew, with or without a file, MUST be as unsure as an old one: no basis to which they can object counts for them (SRV-267). That holds also after an erasure of this person, in a copy from before this person was on file too, but not if the stop log had that erasure before the release. | `a_new_file_of_somebody_whom_a_backup_knew_gets_no_basis_to_which_they_can_object` |
| SRV-419 | If the power goes while a request to put somebody on file is written, the same request again MUST file all that waited for them: the names of lines, each no, and the dispute after a NO. The message to whoever had a contact before can be missing. | `whoever_is_put_on_file_twice_has_said_all_that_waited` |
| SRV-420 | If the power goes while the close of a dispute is written, the same request again MUST leave on the line what was said there for less, in a restored copy too. Who closed it and why can be missing. | `a_closing_that_comes_twice_leaves_on_the_line_what_was_said_for_less` |
| SRV-421 | If the power goes while a refused yes for less is written, the same report again MUST end all that the first one would have ended. | `a_refused_yes_for_less_that_comes_twice_ends_all_of_the_one_for_more` |
| SRV-422 | The deletion of a call MUST also remove its closed disputes from a restored copy that lacks the call. One that is open stays. | `a_deleted_call_leaves_no_closed_dispute_in_a_copy_that_lacks_it` |
| SRV-423 | When a name goes, each no that holds against a later filed yes of the line, because that was not surely said later, MUST stay with the line. If a restore can have lost such a yes, each no before it stays. | `a_no_at_the_time_of_a_yes_stays_when_the_name_goes` |
| SRV-424 | If a yes of the line lies between two noes whose time says nothing, both MUST stay with the line when the name goes, whatever other noes stay. | `a_no_by_a_wrong_clock_stays_when_the_name_goes` |
| SRV-425 | When a name goes from a line, each no that holds longer against a yes of some call than all that were said after it MUST stay on the line. Of more than 50 that were said with no yes between, or all by one clock whose time said nothing, a line MUST get at least the one that counts first and one that holds as long as all of them. Those between SHOULD NOT be filed again. Each line still reads all of them, so with thousands on one line an erasure or a release takes some seconds or longer. | `many_noes_to_a_closed_server_leave_few_on_each_other_line` |
| SRV-426 | The erasure of somebody whose objection can be lost since a release (SRV-267, SRV-418) MUST leave that doubt on each line that had their name: no basis to which somebody can object counts for the call. It MUST NOT reach another call of somebody else who was in it. | `a_call_gets_no_basis_by_the_erasure_of_somebody_who_can_have_objected` |
| SRV-427 | An open dispute about a call that this server lacks, or about all calls of somebody, MUST keep the recording from an erasure too, whichever of both came first. When it is closed, the recorder MUST hear of the erasure. After a restore it has the limit of SRV-405. | `a_dispute_keeps_a_file_from_an_erasure_when_the_copy_lacks_the_call` |
| SRV-428 | A release as in SRV-365 MUST also put each call on hold whose recorder has not yet confirmed an erasure, until staff end this hold by its reason. This hold keeps the recording, and not the data of the call. | `an_erasure_waits_after_a_release_that_can_have_lost_a_hold` |
| SRV-429 | SRV-259 MUST hold for a yes to a source too: in a copy that lacks it, each yes for more to what is made from that source MUST end as the yes for less limited it (LIB-435). | `a_yes_for_less_to_a_source_reaches_what_is_made_from_it_after_a_restore_too` |
| SRV-430 | SRV-366 MUST hold for a yes to a source too: if it is refused, each yes for more to what is made from that source MUST end where it reaches (LIB-435). | `a_refused_yes_for_less_to_a_source_ends_what_is_made_from_it` |
| SRV-431 | When staff confirm the clock (SRV-332), and a yes for all calls with a time still to come was for less than one to another recipient that it reaches, or to what is made from its purpose, that one MUST end too, for all calls and in each copy. | `a_yes_for_less_by_a_clock_that_was_ahead_lets_nothing_go_on` |
| SRV-432 | A no of another call MUST hold on a line as long as before when the name goes from it: against a yes that is not surely said later, also if the same person said no in this call since. | `a_no_of_another_call_holds_on_a_line_as_long_as_before_when_the_name_goes` |
| SRV-433 | An erasure that is done again in a copy from before a line got the name MUST leave on that line what it left in the database of then: no number, no Call-ID, no free text of staff, each objection and each doubt about one. | `an_erasure_in_a_copy_from_before_a_line_got_the_name_leaves_the_same_on_it` |
| SRV-434 | A yes for all calls MUST NOT count for a call that began before its own, also if both began in the same second. | `a_yes_for_all_calls_reaches_none_that_began_earlier_in_the_same_second` |
| SRV-435 | When a person is erased or goes off file, a line that staff took from them by a close with `other-person` MUST keep what it has, and no recorder is asked to erase it, unless the line got their name again. | `a_line_on_which_staff_found_somebody_else_stays_as_it_is_when_the_person_goes` |
| SRV-436 | A yes that is for as little already (SRV-369) MUST stand for a refused one only in the calls that it reaches. | `a_yes_for_as_little_stands_for_a_refused_one_only_where_it_reaches` |
| SRV-437 | A release that makes the files unsure (SRV-418) MUST say so in the stop log for each person on file, as a code over the id, so that a copy from before the file knows it. That is one act for each person at each such release. | `a_release_says_whose_file_was_unsure_also_in_a_copy_without_them` |
| SRV-438 | If one side erased a person and the other one has something else about a line of theirs, this call MUST be in doubt (SRV-296). | `a_line_of_somebody_erased_that_gets_another_name_at_the_closed_server_has_two_stories` |
| SRV-439 | A yes for less for all calls, on file or refused (SRV-366), MUST limit what a line agreed to before it also if the line gets the name of this person later, in an older copy too. | `a_yes_for_less_reaches_a_line_that_gets_the_name_later` |
| SRV-440 | What a release keeps for somebody whom it took off file (SRV-290) MUST be said once: a later yes for less to a closed server and a later release MUST NOT say it again. | `what_waited_for_somebody_is_said_once` |
| SRV-441 | An erasure, by staff or by a release with two stories, MUST say in the stop log what the person said no to, and when. So a call that its database lacked says in another copy until when it was agreed, as before. | `an_erasure_keeps_until_when_it_was_agreed_in_a_call_that_its_copy_lacked` |
| SRV-442 | SRV-441 MUST hold for each yes for less too: in another copy it ends what was agreed for more before it. | `an_erasure_says_what_was_said_for_less` |
| SRV-443 | A START MUST count for its number, as a STOP does, for each contact that has it or had it, also for one that only an older copy still has. | `a_start_counts_for_each_one_with_the_number_in_an_older_copy_too` |
| SRV-444 | With `record_days`, an act MAY leave the stop log only when the journal shows that it was filed longer ago than these days and a year, whatever time it or a later act says. What a restore, a release or an update brought from elsewhere waits for an act that was filed after it and is as old. | `a_deletion_stays_in_the_stop_log_beside_a_no_from_long_ago` |
| SRV-445 | No act MAY add a no or an objection to a call whose data was removed, also if a release brings it from another stop log. | `what_comes_about_a_call_whose_data_is_gone_is_not_filed` |
| SRV-446 | A no that only a restore files, for a yes for less that was refused, MUST NOT keep its call longer than in use, also not through an open dispute. | `a_no_that_only_a_restore_files_keeps_no_call_longer` |
| SRV-447 | A call whose yes for less an older copy lacks MUST end in that copy on the same day as in use if that yes has an act of its own in the stop log, also after a second restore and after a release. An open dispute that keeps it in use MUST keep it there if a no stands in the place of that yes. | `a_call_ends_on_the_same_day_in_a_copy_that_lacks_its_last_yes` |
| SRV-448 | A no that 0.4 filed in the place of a lost yes MUST keep its call after the update as long as before it, and so MUST an open dispute about it. | `a_no_that_0_4_3_filed_in_the_place_of_a_yes_keeps_its_call_as_long` |
| SRV-449 | An open dispute about all that a person said MUST keep the data and the recording of each call in which a line has their name, also if nothing that they said in it is there, until the call is too old (SRV-168). Its end MUST let both go, and the recorder MUST hear of it. | `a_dispute_about_all_keeps_a_call_whose_yes_a_copy_lacks` |
| SRV-450 | After a restore, a release, or a crash after which the start did acts again: while a dispute about one call is open, and that call began before this, no yes from before it that the same person gave, or a line with their name, MAY count in any call, whenever the dispute was opened, and no newer one in a call that such a yes reaches. A newer one counts where none of these reaches the call. It MUST keep no data of another call. | `a_dispute_about_one_call_lets_no_yes_take_the_place_of_a_lost_one` |
| SRV-451 | After a restore, a release, or a crash after which the start did acts again: if a line lost its name, by a close with `other-person` or an erasure, in a call that began before this, no yes from before it MAY count in that call for whoever gets the line then, for all calls or for this one. What the line or that person says later counts. | `a_line_that_had_a_wrong_name_has_no_yes_of_before_a_restore` |
| SRV-452 | What somebody said about another call alone is nothing that was said after a refused yes for less (SRV-366, SRV-387). It MUST NOT keep the yes for more in this call, whether the one for less is refused for its form, as too early (SRV-263), or came by a code. | `a_no_to_another_call_alone_saves_no_yes_from_a_refused_one_for_less` |
| SRV-453 | SRV-309 and SRV-376 MUST hold also if the copy has anything in the name of this person, such as a no from the stop log, while they are not on file. | `a_line_waits_for_somebody_of_whom_the_copy_has_only_noes` |
| SRV-454 | A call in which somebody who waits is named, at its begin, on a line of it or as one more party, MUST be no for good at once (SRV-309), and no basis to which somebody can object MUST stand in it, whatever the copy has or lacks in the name of this person. | `a_call_with_somebody_who_waits_stops_whatever_the_copy_has_of_them` |
| SRV-455 | If a closed server hears once more the name that a line has in its copy, and this person waits, the line MUST have the name when they are on file again, also if the lost part took it off. | `a_name_said_again_to_a_closed_server_is_on_the_line_of_somebody_who_waits` |
| SRV-371 | A closed server MUST take it too, for the time after the release and for each other copy. | `a_closed_server_hears_a_yes_for_less_too` |
| SRV-338 | A call whose data was removed MUST get nobody and no answer by a release. | `nobody_joins_a_call_that_was_removed` |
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
| SRV-137 | After an erasure no act of the stop log MUST name the person, neither in the database nor in the second file. If the erasure closes the server (SRV-254), the second file waits for the release. Its chain MUST still hold, and an act that is blank without an erasure MUST close the server. | `an_erased_person_is_in_no_act_any_more` |
| SRV-141 | An erasure MUST NOT bring back a yes that the person had taken back, also not after a restore. | `an_erasure_brings_no_withdrawn_yes_back` |
| SRV-142 | With `parties = "one"` somebody who joins MUST NOT end an interval or a yes, and a no of theirs MUST. | `where_one_is_enough_the_recording_goes_on_when_somebody_joins` |
| SRV-143 | A certificate with limits on the claims that it may sign MUST be refused as long as they are not checked. | `a_certificate_with_limits_that_nobody_reads_is_refused` |
| SRV-144 | Another signature of a known token MUST be taken for the same token. | `another_signature_of_the_same_token_is_no_other_token` |
| SRV-138 | A request that is refused MUST NOT write to the stop log, but for a stop in it (SRV-184, SRV-185, SRV-191, SRV-195, SRV-230, SRV-241), and MUST NOT close the server. | `a_report_that_is_refused_closes_nothing` |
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
| REC-110 | A recorder MUST hand on nothing of a call on hold and delete nothing of it, until the hold has ended. | `nothing_of_a_call_on_hold_leaves_the_closed_folder_or_is_deleted` |

## 9. What a store reports after a deletion

This is planned, and nothing of it is built. A deletion ends what this server has. The recording, its
text and what was made from them are elsewhere, in one or more stores, and today nobody hears
whether they are gone.

| No. | Rule | Test |
|---|---|---|
| SRV-171 | A person who asked for a deletion MUST be told that all is gone only if each store has said so. | *0.5* |

- **The server calls nobody.** A store fetches the orders that wait for it, with a token that has the
  right `store` and no other. An order has the random name of the session and nothing about a person.
- **A store reports one of four words:** `deleted`; `none`, if it never had anything; `held`, with
  `legal-hold`, `dispute` or `billing`; or `later`, with the day. There is no free text, because the
  person gets to read it.
- **Backups are part of the answer.** `deleted` has `backups_until`, the day on which the last backup
  with the data ends, or says that there is none.
- **The operator lists the stores** in the file of rules. One that is in the list and says nothing is
  `waiting`, and is shown as that. A store that is not in the list is not known here.
- **All is gone** if each store in the list has said `deleted` or `none`, and no day of a backup is still
  to come. Before that the answer says what is missing, and until when.
- **After a restore of its own data** a store fetches all orders again before it opens. So an order stays
  until the last day of a backup has passed, and has the name of the session until then.
- **The limit:** this server shows what a store said. It cannot look whether it is true.

For this a store has to keep the name of the session beside what it stores. vcon-server and sipnab do
not do that yet.

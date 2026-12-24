+++
title = "Before you record, share or keep a conversation: may I?"
template = "index.html"

[extra]
eyebrow = "Open source · Written in Rust · First version"
lead = "consent-server answers one question for the programs that handle your calls. It says yes only if enough of the people in the call have agreed: all of them, or just one where the law asks for no more and you have set it so. It must also have been checked well enough who they are, and nobody may have said no or taken it back. If it does not know, the answer is no."
parties = 'How many have to agree is a setting for each purpose. `parties = "all"` is the default. `parties = "one"` is for places where the consent of one person is enough. You choose: the server does not guess the law.'
state_title = "Released, and new."
state = "Nobody outside the project has reviewed it. [Status](@/docs/status.md) says how to install it, what works and what does not, and the [rules](@/docs/spec.md) name their tests."

# The notice above the headline.
notice_title = "A yes does not make a recording lawful"
notice = "It says that consent of the quality you asked for is on file. Which consent the law asks for, and whether consent is enough, depends on where you and the other people are. You are responsible for that. [What a yes means](@/docs/what-a-yes-means.md) says more. It is not legal advice."

question_intro = "A program asks before it records, and asks again while it records. It asks before it shares, trains on or keeps a conversation. The answer is yes or no, with an age limit, and never “probably”."
yes_if = [
  "The operator has a **rule** for this use.",
  "**Everybody** in the conversation is known to be a person or a program, and **enough** of the people have agreed: all of them, or one if you have set it so.",
  "The yes covers **this** conversation, this much of it and this recipient, and has not ended.",
  "The evidence reaches the **level** that the rule asks for.",
  "Nobody has said **no**, taken a yes back, or said “that was not me”.",
]

# The hard case.
jane_title = "“I am John”, says Jane"
jane_intro = "Jane calls, says that she is John, and agrees to everything. So two things are kept apart: the line, and the person John. Jane can agree that the line she is on is recorded. For anything that is John's, John's own contact has to confirm it."
jane_outro = "The operator sets the level for each use. The defaults are 0 for recording and 2 for sharing, training and keeping. A voice that sounds like John never counts, because voices can be cloned. No level sees a John who is forced. [John and Jane](@/docs/john-and-jane.md) goes through each case."
standards_intro = "Others have written about consent and recorded conversations. These are drafts of the IETF: work in progress, and no standards. An expired one has no standing at all. Listing them is no endorsement, and this project is not affiliated with the IETF or the authors."
family_intro = "Each project works without the others and answers a question of its own. None of the three asks consent-server anything yet."

[[extra.levels]]
name = "0 claimed"
check = "Nothing. She says so."
jane = "**No.** But her yes counts only for this line in this call, never as John's."
state = "Built"

[[extra.levels]]
name = "1 number attested"
check = "The telephone company signed the number (STIR/SHAKEN), and it is John's own number on file."
jane = "**Yes,** unless she uses John's telephone or a careless company signs."
state = "Built, tested with our own authority"

[[extra.levels]]
name = "2 contact confirmed"
check = "John's telephone or app, known before the call, is shown the request. It has to send back a code that was spoken in this very call."
jane = "**Yes,** unless she holds John's unlocked telephone or talks him into it."
state = "Built"

[[extra.levels]]
name = "3 identity checked"
check = "A login or a digital identity document of John."
jane = "**Yes,** unless she can unlock that too."
state = "Later"

[[extra.family]]
name = "[sipnab](https://sipnab.com/)"
question = "What happened on the network?"
together = "Tells what it saw of a call. A no can keep it from storing content."

[[extra.family]]
name = "[vcon-server](https://vcon-server.com/)"
question = "Where is the conversation, and who read it?"
together = "Asks before it gives a conversation to somebody, if its operator wants that."

[[extra.family]]
name = "[scitt-server](https://scitt-server.com/)"
question = "What was recorded in the log, and has it changed?"
together = "Gets a hash from time to time, so that nobody can rewrite the past in secret. Never a name."

[[extra.features]]
title = "The line is not the person"
icon = "people"
body = "A yes of the line covers this conversation alone. It never becomes a yes of the person whose name was given."
link = "@/docs/design.md#2-model"
link_text = "The model"

[[extra.features]]
title = "No, if in doubt"
icon = "no"
body = "No rule, no record, too weak, too old, or no answer at all: no. There is no setting for the opposite."
link = "@/docs/design.md#4-rules-and-decisions"
link_text = "Rules and decisions"

[[extra.features]]
title = "A yes with an end"
icon = "clock"
body = "60 seconds for a recording, then the program asks again. For sharing it asks before each act. So a withdrawal counts soon, even if no message arrives."
link = "@/docs/design.md#how-long-a-yes-may-be-used"
link_text = "How long a yes lives"

[[extra.features]]
title = "Stopping is easy"
icon = "stop"
body = "Whoever says “I am John, stop” stops the use, without a check. Deleting John's data needs one. So Jane can pause his consent, and cannot destroy his data."
link = "@/docs/design.md#withdrawal-and-dispute"
link_text = "Withdrawal and dispute"

[[extra.features]]
title = "Voices count for nothing"
icon = "voice"
body = "No comparison of voices, and no voiceprint is stored. A clone gets exactly as far as somebody who only says the name."
link = "@/docs/design.md#voices"
link_text = "Voices"

[[extra.features]]
title = "Who relied on it"
icon = "list"
body = "When John says “that was not me”, the operator gets the list of all programs that were told yes. Copies that left before have to be chased by hand."
link = "@/docs/design.md#withdrawal-and-dispute"
link_text = "Disputes"
+++

## Signed numbers: what was tested

The check of the signatures of the telephone companies (STIR/SHAKEN) was verified against our own
test authority, and not yet on a carrier's line. Many carriers take the signature out before a call
leaves their network.

## What it will not do

- **Judge the law.** A no means that consent is not on file. It does not mean that the act is
  unlawful.
- **Call back copies.** A stop reaches the programs that ask. What left before has left.
- **Tell if somebody is honest,** or free to choose. It says how a claim was checked.
- **Replace your other duties.** Who has to record by law must not depend on this server.

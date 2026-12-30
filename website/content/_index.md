+++
title = "Before you record, share or keep a conversation: may I?"
template = "index.html"

[extra]
eyebrow = "Open source · Runs on Linux · New"
lead = "consent-server keeps who agreed to what in a telephone call. You connect two programs to it. Your telephone system reports who pressed which key: this part you have to build. Your recorder asks “may I record?” before it begins, and again while it records. The answer is yes only if a yes was reported for everybody who has to agree, and nobody has said no since. If the server does not know, the answer is no."
parties = 'You set in a file how many have to agree. `parties = "all"` is the default: everybody in the call. `parties = "one"` is for places where the consent of one person is enough.'

# The notice above the headline.
notice_title = "A yes does not make a recording lawful"
notice = "It says that a yes was reported for each person who had to agree under the rules that you wrote. Which consent the law wants depends on where you and the other people are. That is your responsibility, and this is not legal advice. [What a yes means](@/docs/what-a-yes-means.md) says more."

drawing_text = "After 60 seconds the yes is over, and the recorder has to ask again. So a no counts within a minute, even if no message arrives. No answer is a no."

example_intro = "Two people are in a call, and both have pressed 1. The recorder asks:"
example_between = "The caller presses 2. The recorder asks again, and has to stop:"
example_outro = "[Get started](@/docs/getting-started.md) plays this call on your own machine. You need no telephone system."

# When somebody needs this.
[[extra.uses]]
title = "You record calls"
body = "The recording begins after the yes, and ends when somebody says no or a new person joins who has not agreed."

[[extra.uses]]
title = "You want to use a recording later"
body = "Sharing it, or training a speech model with it, needs a yes of its own. By default the person confirms that by a message to their own telephone, or in your app."

[[extra.uses]]
title = "Somebody asks about their call"
body = "The server keeps which text was played, what they answered, and which programs were told yes. They can stop the use, and have the data on this server deleted. The recording itself you have to delete."
+++

## What it does not do

- **It does not know the law.** Whether all have to agree or one is enough where you are, you have to find out.
- **It does not play the question, and it does not record.** Your telephone system and your recorder do that. A
  recorder that does not ask is not stopped. [What you have to build](@/docs/about.md#what-you-have-to-build).
- **It does not decide about what was recorded before a no.** The law and your own rules do. It cannot call back
  copies either.
- **It does not know who pressed the key.** For a recording nobody checks that, unless you ask for more.
  Anybody on the line can press 1 for somebody else.

It is new: nobody outside the project has used it, and no independent audit has been made.
[What it does, and what not](@/docs/about.md) says more, and [status](@/docs/status.md) says what is built.

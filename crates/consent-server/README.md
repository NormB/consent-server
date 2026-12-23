# consent-server

Will answer "may I?" before a conversation is recorded, used, shared or kept.

**State: in design.** Version 0.0.1 holds the name and the first code. It is no server
yet: it opens no port, stores nothing and answers no question. The program has one
command, which reads the operator's file of rules, says what each purpose asks for,
and refuses what cannot work.

## The file of rules

With the program built from this repository (`cargo build`) on the `PATH`:

```sh
cat > rules.toml <<'END'
version = 1

[purpose.record]
about = "participant"

[purpose.share]
about = "person"
END
consent-server check-rules rules.toml
```

```text
rules, version 1
record: about the participant, level 0, all parties, ask again within 60 s
share: about the person, level 2, all parties, ask before each act
```

| Name | Values | Default |
|---|---|---|
| `version` | A number that you raise with each change. It is required | |
| `about` | `participant`: whoever is on the line. `person`: somebody you knew before the call. It is required | |
| `level` | 0 or 2: how surely it was them. Level 1 comes with version 0.2 | 0 for a participant, 2 for a person |
| `parties` | `all`, or `one` if one yes is enough. A no of any other still counts | `all` |
| `max_age_s` | For how many seconds a yes may be used, at most 900. 0: ask before each act | 60 for a participant, 0 for a person |
| `refuse_same_number` | `true` refuses a confirmation by the telephone that is calling | `false` |
| `allow_weak` | `true` lets a purpose about a person have level 0 | `false` |

A purpose that is not in the file is never allowed. There is no setting for the
opposite. A name that is not in this table is refused.

A purpose about a person at level 0 lets anybody agree for that person. So it has to
say that this is meant, and is named each time:

```sh
cat > weak.toml <<'END'
version = 2

[purpose.share]
about = "person"
level = 0
allow_weak = true
END
consent-server check-rules weak.toml 2>&1
```

```text
rules, version 2
share: about the person, level 0, all parties, ask before each act
warning: share: whoever says a person's name can agree for them
```

| Exit status | Meaning |
|---|---|
| 0 | The rules can be used |
| 1 | They are refused, and the message says why |
| 2 | The command line is wrong |

## License

MIT or Apache-2.0, at your option.

#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""plant.py TREE: puts all planted faults into a copy of the tree. CONSENT_PLANT chooses one when it runs,
so one build has them all. Without it the server is as it was. `plant.py --names` lists them."""
import pathlib
import sys

S = "crates/consent-server/src/"
ON = 'std::env::var("CONSENT_PLANT").is_ok_and(|one| one == "{}")'

# name, file, what is there (once), what stands there with the plant; @ is the question whether it is on
PLANTS = [
    # Rules 1 and 2: a STOP is one of the number.
    ("stop-of-one", S + "store/merge.rs",
     "    pub(crate) fn is_stopped(&self, search: &str) -> Result<bool, Error> {\n",
     "    pub(crate) fn is_stopped(&self, search: &str) -> Result<bool, Error> {\n        if @ { return Ok(false); }\n"),
    ("stop-of-one", S + "store.rs",
     "                        EXISTS (SELECT 1 FROM contact WHERE search = ?4 AND stopped))\";\n",
     "                        EXISTS (SELECT 1 FROM contact WHERE search = ?4 AND stopped))\";\n                let sql = if @ { sql.replace(\"AND stopped\", \"AND 0\") } else { sql.to_owned() };\n                let sql = sql.as_str();\n"),
    # START.
    ("start-of-all", S + "service/confirm.rs",
     '    let sql = "SELECT id, person FROM contact WHERE search = ?1 AND stopped";\n',
     '    let sql = "SELECT id, person FROM contact WHERE search = ?1 AND stopped";\n    let sql = if @ { sql.replace("search = ?1", "(search = ?1 OR 1)") } else { sql.to_owned() };\n    let sql = sql.as_str();\n'),
    ("start-of-the-other-side", S + "store/merge.rs",
     "Act::ContactStarted { id, .. } if is_here => {",
     "Act::ContactStarted { id, .. } if is_here || @ => {"),
    # Rule 3: a refused yes for less.
    ("less-not-heard", S + "service/refused.rs",
     "        if !is_for_less || self.is_filed(store, detail)? {\n",
     "        if !is_for_less || self.is_filed(store, detail)? || @ {\n"),
    ("less-not-kept", S + "service/refused.rs",
     "        Ok((acts, handles))\n",
     "        if @ { acts.retain(|act| !matches!(act, Act::No { about: About::Person { .. }, .. })); }\n        Ok((acts, handles))\n"),
    ("less-here-alone", S + "service/refused.rs",
     "        if let Some(person) = person.filter(|_| self.all) {\n            calls.extend(",
     "        if let Some(person) = person.filter(|_| self.all && !@) {\n            calls.extend("),
    ("less-code-not-heard", S + "service/confirm.rs",
     "    // As the yes would have been: what was said since the question stands.\n",
     "    if @ { return Ok(()); }\n    // As the yes would have been: what was said since the question stands.\n"),
    # Rule 4: the source of a transcript.
    ("source-not-needed", "crates/consent/src/decide.rs",
     "    let mut is_needed = side.rule.needs_source;\n",
     "    let mut is_needed = side.rule.needs_source && !@;\n"),
    ("old-text-later", S + "store.rs",
     "        FROM session WHERE id = ?1\";\n    let found = db.prepare_cached(sql)?",
     "        FROM session WHERE id = ?1\";\n    let sql = if @ { sql.replace(\"old * (\", \"(\") } else { sql.to_owned() };\n    let found = db.prepare_cached(&sql)?"),
    # A report that comes twice.
    ("twice-late", S + "service/keyed.rs",
     "            WHERE id = ?1 AND key IS NOT NULL AND NOT is_named\";\n",
     "            WHERE id = ?1 AND key IS NOT NULL AND NOT is_named\";\n        let sql = if @ { sql.replace(\"= ?1\", \"= ?1 AND 0\") } else { sql.to_owned() };\n        let sql = sql.as_str();\n"),
    # An erasure.
    ("erasure-says-none", S + "service/people.rs",
     "        let calls = calls_left(&store, id)?;\n",
     "        let mut calls = calls_left(&store, id)?;\n        if @ { calls.pop(); }\n"),
    ("erasure-not-listed", S + "store/keep.rs",
     "        self.recording(id, self.recorder_of(id)?.as_deref().or(recorder))?;\n        let sql = \"UPDATE recording SET erased = 1",
     "        if @ { return self.touch(Some(id), None); }\n        self.recording(id, self.recorder_of(id)?.as_deref().or(recorder))?;\n        let sql = \"UPDATE recording SET erased = 1"),
    # The list for recorders.
    ("deletion-not-listed", S + "store/keep.rs",
     "        self.recording(id, recorder)?;\n        let sql = \"UPDATE recording SET deleted = 1 WHERE session = ?1\";\n",
     "        if @ { return Ok(()); }\n        self.recording(id, recorder)?;\n        let sql = \"UPDATE recording SET deleted = 1 WHERE session = ?1\";\n"),
    ("hold-not-heard", S + "service/changes.rs",
     "        if is_held {\n            Some(\"held\")\n",
     "        if is_held && !@ {\n            Some(\"held\")\n"),
    ("hold-not-new", S + "store/keep.rs",
     "        self.hold_recording(id, HOLD, reason.is_some())?;\n",
     "        self.hold_recording(id, HOLD, reason.is_some())?;\n        if @ { return Ok(()); }\n"),
    ("unconfirmed-lost", S + "store/keep.rs",
     "    format!(\"((deleted AND confirmed IS NULL) OR erased) AND NOT {held}\")\n",
     "    let held = if @ { \"1\".to_owned() } else { held };\n    format!(\"((deleted AND confirmed IS NULL) OR erased) AND NOT {held}\")\n"),
    ("dispute-not-heard", S + "store/keep.rs",
     "fn held(id: &str) -> String {\n    format!(\n",
     "fn held(id: &str) -> String {\n    if @ {\n        return format!(\"EXISTS (SELECT 1 FROM session s WHERE s.id = {id} AND s.hold IS NOT NULL)\");\n    }\n    format!(\n"),
    ("done-for-any", S + "service/changes.rs",
     "        if !is_asked || !is_last || is_held {\n",
     "        if (!is_asked || !is_last || is_held) && !@ {\n"),
    ("dispute-goes-with-person", S + "store/merge.rs",
     "        let acts = here.iter().map(|(_, act)| act).chain(there.iter().map(|one| &one.act));\n        let closed: HashSet<String> = acts\n",
     "        if @ { return HashSet::new(); }\n        let acts = here.iter().map(|(_, act)| act).chain(there.iter().map(|one| &one.act));\n        let closed: HashSet<String> = acts\n"),
    ("limit-goes-with-dispute", S + "store.rs",
     '            let sql = format!("UPDATE record SET ends_for = 0 WHERE seq IN ({LOST_CALL})");\n',
     '            let what = if @ { "void = 1" } else { "ends_for = 0" };\n            let sql = format!("UPDATE record SET {what} WHERE seq IN ({LOST_CALL})");\n'),
    ("waiting-deletion-removes", S + "store/merge.rs",
     "        *gone\n    } else {\n",
     "        *gone || @\n    } else {\n"),
    ("erased-line-goes-off-file", S + "store/merge.rs",
     "        calls.extend(elsewhere);\n",
     "        if !@ { calls.extend(elsewhere); }\n"),
    # What a closed server hears of who is on a line.
    ("other-name-not-heard", S + "service/sessions.rs",
     "        if store.closed.is_some() && new.taken_for.as_ref().is_some_and(is_other) {\n",
     "        if store.closed.is_some() && new.taken_for.as_ref().is_some_and(is_other) && !@ {\n"),
    ("waiting-name-lost", S + "store/merge.rs",
     "            mark: Mark { lines, name_only: true, ..Mark::default() },\n",
     "            mark: Mark { lines: if @ { Default::default() } else { lines }, name_only: true, ..Mark::default() },\n"),
    ("second-name-not-in-doubt", S + "store.rs",
     "                acts.extend(self.lines_with_another(&person, &mark, now)?);\n",
     "                if !@ { acts.extend(self.lines_with_another(&person, &mark, now)?); }\n"),
    ("two-names-go-to-one", S + "store.rs",
     "        self.doubt_lines_of_two(&mut acts, now);\n",
     "        if !@ { self.doubt_lines_of_two(&mut acts, now); }\n"),
    # A yes for less by a clock that was ahead.
    ("less-of-the-clock-lost", S + "store.rs",
     "            self.end_limited(&act, made, acts)?;\n",
     "            if !@ { self.end_limited(&act, made, acts)?; }\n"),
    # A deletion by staff.
    ("staff-deletion-lost", S + "service/keep.rs",
     "        let acts = if kept.is_none() {\n            store.deletions(std::slice::from_ref(&session.id))?\n",
     "        let acts = if @ {\n            Vec::new()\n        } else if kept.is_none() {\n            store.deletions(std::slice::from_ref(&session.id))?\n"),
]

if sys.argv[1] == "--names":
    print(*dict.fromkeys(name for name, *_ in PLANTS))
    sys.exit()
tree, bad = pathlib.Path(sys.argv[1]), 0
for name, path, old, new in PLANTS:
    file = tree / path
    text = file.read_text()
    if text.count(old) != 1:
        print(f"{name}: {path}: {text.count(old)} times")
        bad = 1
        continue
    file.write_text(text.replace(old, new.replace("@", ON.format(name))))
sys.exit(bad)

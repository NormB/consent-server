# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""The standards and drafts that the project uses or watches, from
website/data/standards.toml.

  standards.py check       README.md has the table that the file gives, and the
                           file is complete
  standards.py write       puts that table into README.md
  standards.py remote      asks the datatracker of the IETF and the RFC Editor
                           whether revision, state, title and date are still
                           those of the file

scripts/website.py makes the page "Standards and drafts" with page(). Exits 0, or
1 with one line for each thing that is wrong.
"""

import datetime
import json
import pathlib
import re
import sys
import tomllib
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
DRAFTS = {"Individual draft", "Working group draft", "EXPIRED"}
LABELS = DRAFTS | {"RFC", "Standard", "Guideline", "Community group report"}
BEGIN = "<!-- Made from website/data/standards.toml by scripts/standards.py write. -->"
END = "<!-- End of the table. -->"
MONTHS = "January February March April May June July August September October November December".split()

INTRO = """\
These documents are resources: what this project uses, and what it only reads. You need none of
them to run the server.

- **A draft is work in progress, and no standard.** It can change or disappear at any time.
- **An expired draft has no standing at all.** It is listed because it shows what was tried.
- **Listing a document is no endorsement,** neither of the document by us nor of us by anybody.
- **consent-server is not affiliated** with the IETF, the authors or any body named here.

Drafts about consent to email, to the use of websites or to payments are left out. Each entry was
compared with its source on **{checked}**, unless it says otherwise. Once a week a program compares
the entries of the IETF again and reports each difference. The others are compared by hand.
"""


def read():
    return tomllib.loads((ROOT / "website/data/standards.toml").read_text(encoding="utf-8"))


def link(entry):
    if "url" in entry:
        return entry["url"]
    if entry["label"] == "RFC":
        return f"https://www.rfc-editor.org/rfc/{entry['name'].lower().replace(' ', '')}.html"
    return f"https://datatracker.ietf.org/doc/{entry['name']}/{entry['revision']}/"


def full_name(entry):
    return f"{entry['name']}-{entry['revision']}" if "revision" in entry else entry["name"]


def day(date):
    """`2026-12-01`, `2018-02` or `2023` for a reader."""
    parts = str(date).split("-")
    words = [parts[0]]
    if len(parts) > 1:
        words.insert(0, MONTHS[int(parts[1]) - 1])
    if len(parts) > 2:
        words.insert(0, str(int(parts[2])))
    return " ".join(words)


def grouped(data):
    for group in data["group"]:
        yield group, [entry for entry in data["entry"] if entry["group"] == group["id"]]


def page(data):
    """The text of the page, in Markdown."""
    parts = [INTRO.format(checked=day(data["checked"]))]
    for group, entries in grouped(data):
        parts.append(f"## {group['title']}\n")
        for entry in entries:
            css = re.sub(r"[^a-z]+", "-", entry["label"].lower())
            facts = [entry["standing"]] if "standing" in entry else []
            facts += [day(entry["date"]), ", ".join(entry["authors"])]
            if "updated_by" in entry:
                facts.append("updated by " + ", ".join(entry["updated_by"]))
            text = [
                f"### {entry['title']}\n",
                f'<span class="status status-{css}">{entry["label"]}</span> **[{full_name(entry)}]({link(entry)})**\n',
                " · ".join(facts) + "\n",
                " ".join([entry["note"]] if "note" in entry else []) + (" " if "note" in entry else "") + entry["says"] + "\n",
                f"**Used here for:** {entry['used']}\n",
            ]
            parts.append("\n".join(text))
    return "\n".join(parts)


def table(data):
    """The table of README.md: every draft. The rest is on the page."""
    lines = [BEGIN, "", f"Compared with the sources on {day(data['checked'])}.", "", "| Status | Document | Date |", "|---|---|---|"]
    for entry in data["entry"]:
        if entry["label"] in DRAFTS:
            label = f"**{entry['label']}**" if entry["label"] == "EXPIRED" else entry["label"]
            lines.append(f"| {label} | [{entry['title']}]({link(entry)}), `{full_name(entry)}` | {day(entry['date'])} |")
    return "\n".join([*lines, "", END])


def problems_of_data(data):
    """What is wrong or missing in the file itself."""
    groups = {group["id"] for group in data["group"]}
    seen = set()
    for entry in data["entry"]:
        name = entry["name"]
        if name in seen:
            yield f"{name} is there twice"
        seen.add(name)
        for key in ("title", "authors", "date", "says", "used"):
            if not entry.get(key):
                yield f"{name} has no {key}"
        if entry["group"] not in groups:
            yield f"{name} is in no group"
        if entry["label"] not in LABELS:
            yield f"{name}: there is no label {entry['label']!r}"
        if (entry["label"] in DRAFTS) != ("revision" in entry):
            yield f"{name}: a draft has a revision, and nothing else has one"


def with_table(readme, data):
    """README.md with the table that the file gives."""
    head, begin, rest = readme.partition(BEGIN)
    _, end, tail = rest.partition(END)
    if not begin or not end:
        raise ValueError("README.md has no place for the table of standards")
    return head + table(data) + tail


def label_of(document):
    """The label that a document of the datatracker has now."""
    if document["state"] == "Expired":
        return "EXPIRED"
    if document["state"] != "Active":
        return document["state"]
    return "Individual draft" if document["group"]["acronym"] == "none" else "Working group draft"


def draft_now(entry, document):
    """(what, in the file, at the datatracker) for each thing to compare."""
    published = [one["published"][:10] for one in document["rev_history"] if one["name"] == entry["name"] and one["rev"] == document["rev"]]
    yield "revision", entry["revision"], document["rev"]
    yield "state", entry["label"], label_of(document)
    yield "title", entry["title"], " ".join(document["title"].split())
    yield "date", entry["date"], (published or ["none"])[0]


def rfc_now(entry, document):
    month, year = document["pub_date"].split()
    yield "status", entry["standing"].upper(), document["status"]
    yield "title", entry["title"], " ".join(document["title"].split())
    yield "date", entry["date"], f"{year}-{MONTHS.index(month) + 1:02}"
    yield "obsoleted by", "", ", ".join(document["obsoleted_by"])
    yield "updated by", ", ".join(entry.get("updated_by", [])), ", ".join(re.sub(r"^RFC(\d)", r"RFC \1", one) for one in document["updated_by"])


def differences(data, fetch):
    """A line for each entry of the IETF that is not as the file says. `fetch`
    gives the JSON at an address."""
    for entry in data["entry"]:
        if entry["label"] in DRAFTS:
            now = draft_now(entry, fetch(f"https://datatracker.ietf.org/doc/{entry['name']}/doc.json"))
        elif entry["label"] == "RFC":
            now = rfc_now(entry, fetch(f"https://www.rfc-editor.org/rfc/{entry['name'].lower().replace(' ', '')}.json"))
        else:
            continue
        for what, ours, theirs in now:
            if ours != theirs:
                yield f"{entry['name']}: {what} is {theirs!r}, and the file says {ours!r}"


def fetch_json(url):
    request = urllib.request.Request(url, headers={"User-Agent": "consent-server-standards (+https://github.com/NormB/consent-server)"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return json.load(answer)


def main(argv):
    data, readme = read(), ROOT / "README.md"
    text = readme.read_text(encoding="utf-8")
    match argv:
        case ["check"]:
            problems = list(problems_of_data(data))
            if with_table(text, data) != text:
                problems.append("README.md is not what the file gives: run scripts/standards.py write")
        case ["write"]:
            problems = list(problems_of_data(data))
            readme.write_text(with_table(text, data), encoding="utf-8")
        case ["remote"]:
            problems = list(differences(data, fetch_json))
            if not problems:
                print(f"standards: the entries of the IETF are as their sources say, {datetime.date.today()}")
        case _:
            print("usage: standards.py check | write | remote", file=sys.stderr)
            return 2
    for problem in problems:
        print(f"standards: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

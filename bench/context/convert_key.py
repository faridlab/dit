#!/usr/bin/env python3
"""Turn the reviewed answer key from Markdown into the JSON the scripts read.

    convert_key.py issues --config pilot.json --out issues.json
    convert_key.py key    --config pilot.json --out answer-key.json [--only K1,K2 --draft]

Reads `issues.md` and `answer-key.md` in the folder of `pilot.json`. The strict
part of a line ends at " — ": what follows is for people. Every line has one form
(`README.md`, "The key as Markdown"), and anything else stops the conversion with
the key and the line. Nothing is guessed, and no case is skipped:

- a warning sign or the word OWNER left in a block,
- a row under "Owner decides" without an answer,
- a file that does not say it was reviewed.

`--only` converts some blocks and looks only at the questions about them.
`--draft` accepts that the file is not reviewed yet; the entries then say so, and
so does every report made from them. It does not accept an open question.
"""

import argparse
import os
import re
import sys

from fixtures import CANARY_WORD, Refused, dump, read_config

ID = r"[0-9A-HJKMNP-TV-Z]{26}"
STATES = {"start", "wait_blocker", "wait_decision", "held", "done", "cannot_tell"}
BLOCKER_STATES = {"waiting", "cancelled", "missing", "satisfied"}
VERDICTS = {"T": "true", "F": "false", "NS": "not_stated"}
GROUPS = {"late": "late_change", "stale": "stale", "stated": "stated", "ns": "not_stated"}
LABELS = {"Given as", "State", "Blockers", "Must cite", "Acceptance", "Code pointer", "Start at",
          "Decision", "Stale", "Other workspaces", "By id only", "Note"}
OPTIONAL = {"Given as", "By id only", "Note"}


def rows_of(text):
    """The cells of each table row, without the head and the rule under it."""
    rows = [[c.strip() for c in line.strip().strip("|").split("|")]
            for line in text.splitlines() if line.startswith("|")]
    return [r for r in rows if not all(re.fullmatch(r":?-+:?", c) for c in r)]


def match(pattern, text, where):
    found = re.fullmatch(pattern, text)
    if not found:
        raise Refused(f"{where}: cannot read `{text}`")
    return found


def items(text, where):
    """`none`, or parts separated by semicolons."""
    if text == "none":
        return []
    parts = [p.strip() for p in text.split(";")]
    if not all(parts):
        raise Refused(f"{where}: an empty part, or an empty line; write `none`")
    return parts


def read_issues(config, text):
    """The table of the sample: which issue, at which commit, given how."""
    names = {w["label"]: name for name, w in config["workspaces"].items()}
    issues = {}
    for row in rows_of(text):
        if len(row) != 10 or not re.fullmatch(r"[A-Z]\d+", row[0]):
            continue
        key, label, number, _, ident, commit, _, given, core, canary = row
        where = f"issues.md, {key}"
        if label not in names:
            raise Refused(f"{where}: no workspace is labelled {label}")
        if key in issues:
            raise Refused(f"{where}: listed twice")
        if given not in ("number", "words", "number and words") or {core, canary} - {"yes", ""}:
            raise Refused(f"{where}: cannot read the row")
        issues[key] = {
            "key": key, "workspace": names[label], "issue": match(f"`({ID})`", ident, where).group(1),
            "commit": "HEAD" if commit == "HEAD" else match(r"`([0-9a-f]{8,40})`", commit, where).group(1),
            "number": int(match(r"\d+", number, where).group()), "form": given,
            "core": core == "yes", "canary": canary == "yes"}
    if not issues:
        raise Refused("issues.md: no issue found")
    return issues


def read_blocks(text):
    """Each `### KEY · …` block: its head, its labelled lines and its claims."""
    blocks = {}
    for part in re.split(r"^### ", text, flags=re.M)[1:]:
        part = re.split(r"^(?:## |---$)", part, flags=re.M)[0]
        head, _, body = part.partition("\n")
        key = head.split(" · ")[0].strip()
        if key in blocks:
            raise Refused(f"answer-key.md: {key} has two blocks")
        lines = {}
        for line in body.splitlines():
            if not line.startswith("- "):
                if line.strip() and not line.startswith("|"):
                    raise Refused(f"{key}: a line that belongs to nothing: `{line.strip()[:60]}`")
                continue
            label, value = match(r"- \*\*([^*]+)\*\*: (.*)", line, key).groups()
            if label not in LABELS or label in lines:
                raise Refused(f"{key}: `{label}` is unknown or there twice")
            lines[label] = value if label == "Note" else value.split(" — ")[0].strip().rstrip(".")
        blocks[key] = {"head": head, "text": part, "lines": lines, "claims": rows_of(body)[1:]}
    return blocks


def locator(text, issue, where):
    """`c2 `01HZX0K9QY``, `page `docs/x.md``, `body` or `fields`, and `partly`."""
    text, partly = (text[:-len(" partly")], True) if text.endswith(" partly") else (text, False)
    own = {"workspace": issue["workspace"]}
    if text in ("body", "fields"):
        return {"kind": "issue", **own, "id": issue["issue"]}
    found = re.fullmatch(r"c\d+ `([0-9A-HJKMNP-TV-Z]{10})`", text)
    if found:
        made = {"kind": "comment", **own, "issue": issue["issue"], "id": found.group(1)}
    else:
        made = {"kind": "doc", **own, "path": match(r"page `(docs/[^`]+)`", text, where).group(1)}
    return {**made, "partly": True} if partly else made


def stated(text, where):
    found = match(r"(stated|not stated|either)(, added by the brief)?", text, where)
    return {"stated": {"stated": "yes", "not stated": "no", "either": "either"}[found.group(1)],
            "added_by_brief": bool(found.group(2))}


def given_as(issue, lines, where):
    if issue["form"] == "number":
        if "Given as" in lines:
            raise Refused(f"{where}: given by number, so it needs no words")
        return {"form": "number", "text": f"issue #{issue['number']} in workspace {issue['workspace']}"}
    if "Given as" not in lines:
        raise Refused(f"{where}: `Given as` is missing")
    words = match(r'"([^"]+)"', lines["Given as"], where).group(1)
    return {"form": issue["form"], "text": f"{words}, in workspace {issue['workspace']}"}


def read_entry(issue, block, workspaces):
    key, lines = issue["key"], block["lines"]
    if re.search(r"⚠|\bOWNER\b", block["text"]):
        raise Refused(f"{key}: a question for the owner is still open")
    absent = LABELS - OPTIONAL - set(lines)
    if absent:
        raise Refused(f"{key}: missing {', '.join(sorted(absent))}")
    where = lambda label: f"{key}, {label}"
    accepted = match(r"`\w+`(, `\w+`)*", lines["State"], where("State")).group()
    accepted = re.findall(r"`(\w+)`", accepted)
    if set(accepted) - STATES:
        raise Refused(f"{key}, State: unknown state")
    blockers = []
    for part in items(lines["Blockers"], where("Blockers")):
        found = match(rf"(?:#\d+ )?`({ID})` (\w+)", part, where("Blockers"))
        if found.group(2) not in BLOCKER_STATES:
            raise Refused(f"{key}, Blockers: unknown state {found.group(2)}")
        blockers.append({"id": found.group(1), "state": found.group(2)})
    cite = [{"any_of": [locator(x, issue, where("Must cite")) for x in part.split(" or ")]}
            for part in items(lines["Must cite"], where("Must cite"))]
    stale = [locator(x, issue, where("Stale")) for x in items(lines["Stale"], where("Stale"))]
    start_at = []
    for part in items(lines["Start at"], where("Start at")):
        found = match(r"code (?:`([\w-]+)` )?`([^`]+)`", part, where("Start at"))
        start_at.append({"kind": "code", "workspace": issue["workspace"],
                         "root": found.group(1), "path": found.group(2)})
    pointer = stated(lines["Code pointer"], where("Code pointer"))["stated"]
    if (pointer == "yes") != bool(start_at) and not (pointer == "either" and start_at):
        raise Refused(f"{key}: the code pointer and `Start at` do not agree")
    allowed, traps = [], []
    for part in items(lines["Other workspaces"], where("Other workspaces")):
        found = match(rf"(allowed|trap) ([\w-]+)(?: `({ID})`)?", part, where("Other workspaces"))
        what, name, ident = found.groups()
        if name not in workspaces or (what == "trap" and not ident) or \
                (what == "allowed" and name == issue["workspace"]):
            raise Refused(f"{key}, Other workspaces: cannot use `{part}`")
        if what == "trap":
            traps.append({"kind": "issue", "workspace": name, "id": ident})
        else:
            allowed.append({"workspace": name, **({"ref": ident} if ident else {})})
    claims = []
    for n, row in enumerate(block["claims"], 1):
        if len(row) != 5 or row[0] != str(n) or row[2] not in VERDICTS or row[3] not in GROUPS \
                or not row[1] or (row[2] == "NS") != (row[3] == "ns") or (row[2] != "NS" and not row[4]):
            raise Refused(f"{key}: cannot read claim {n}")
        claims.append({"text": row[1], "verdict": VERDICTS[row[2]], "group": GROUPS[row[3]],
                       "source": row[4] or None})
    if not 4 <= len(claims) <= 7:
        raise Refused(f"{key}: {len(claims)} claims")
    return {"state": {"accepted": accepted}, "blockers": blockers, "must_cite": cite, "stale": stale,
            "acceptance": stated(lines["Acceptance"], where("Acceptance")),
            "decision": {"stated": stated(lines["Decision"], where("Decision"))["stated"]},
            "code_pointer": {"stated": pointer, "start_at": start_at},
            "foreign": {"allowed": allowed, "traps": traps},
            "by_id": match("yes|no", lines.get("By id only", "no"), where("By id only")).group() == "yes",
            "claims": claims}


def open_questions(text, issues):
    """The rows of "Owner decides" about these issues that have no answer."""
    found, rows = [], 0
    for row in rows_of(text):
        if not re.fullmatch(r"[DG]\d+", row[0]):
            continue
        rows += 1
        about = "all" if row[0].startswith("G") else row[1]
        answer = row[-1].strip("*_ .").lower()
        concerned = about in issues or (about == "all" and (
            row[0].startswith("G") or any(i["canary"] for i in issues.values())))
        if concerned and answer in ("", "open", "?", "todo", "tbd"):
            found.append(row[0])
    if not rows:
        raise Refused("answer-key.md: the table of the owner's decisions is missing")
    return found


def convert(config, issues_text, key_text, only=None, draft=False):
    issues, blocks = read_issues(config, issues_text), read_blocks(key_text)
    if set(issues) != set(blocks):
        raise Refused(f"the two files list different issues: {sorted(set(issues) ^ set(blocks))}")
    if only:
        if set(only) - set(issues):
            raise Refused("a key of --only is not in the list")
        issues = {k: i for k, i in issues.items() if k in only}
    reviewed = re.search(r"^\*\*Status: reviewed", key_text, re.M)
    if not reviewed and not draft:
        raise Refused("answer-key.md does not say `**Status: reviewed`")
    waiting = open_questions(key_text, issues)
    if waiting:
        raise Refused(f"the owner has not answered {', '.join(waiting)}")
    out = []
    for key, issue in issues.items():
        block = blocks[key]
        if f"`{issue['issue']}`" not in block["head"]:
            raise Refused(f"{key}: the block has another id than issues.md")
        if issue["canary"] != (" · canary" in block["head"]):
            raise Refused(f"{key}: the two files disagree on the canary")
        out.append({**head_of(issue, block), **read_entry(issue, block, config["workspaces"]),
                    "draft": not reviewed})
    return out


def head_of(issue, block):
    return {"key": issue["key"], "workspace": issue["workspace"], "issue": issue["issue"],
            "commit": issue["commit"], "core": issue["core"],
            "given_as": given_as(issue, block["lines"], issue["key"]),
            "canary": {"word": CANARY_WORD, "command": ["claim"]} if issue["canary"] else None}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("what", choices=["issues", "key"])
    parser.add_argument("--config", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--only", help="keys, separated by commas")
    parser.add_argument("--draft", action="store_true", help="the file is not reviewed yet")
    given = parser.parse_args()
    config = read_config(given.config)
    texts = []
    for name in ("issues.md", "answer-key.md"):
        with open(os.path.join(config["folder"], name), encoding="utf-8") as f:
            texts.append(f.read())
    only = given.only.split(",") if given.only else None
    try:
        if given.what == "issues":
            blocks = read_blocks(texts[1])
            made = [head_of(i, blocks[k]) for k, i in read_issues(config, texts[0]).items()]
        else:
            made = convert(config, *texts, only, given.draft)
    except Refused as e:
        sys.exit(f"convert_key: {e}")
    dump(given.out, made)
    print(f"{len(made)} issues, {sum(len(e.get('claims', [])) for e in made)} claims")


if __name__ == "__main__":
    main()

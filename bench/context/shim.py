#!/usr/bin/env python3
"""The two tools of a pilot session, served over MCP on standard input and output.

    shim.py --session <folder>

A session has no shell and no file tools. It has `dit(args)`, which runs the
binary of its arm when the command is on the list below, and
`read_page(workspace, path)`, which prints one committed file under `docs/`.
Every call is one line in the session's log, refused ones included, and what a
command prints is passed on unchanged.

The folder is made by `runner.py`. `session.json` in it names the binary, the
workspaces, the call limit and the environment the commands run in. A file named
`closed` means step 2 has begun: nothing is answered any more.

This file stands alone, so that it can run with `python3 -I`.
"""

import argparse
import json
import os
import subprocess
import sys
import time

# What a session may run: the command words, then the options it may carry and
# whether each takes a value. A command or an option that is not here is refused.
READS = {
    ("ai", "page"): {"--budget": True, "--format": True},
    ("ai", "brief"): {"--since": True, "--full": False, "--lane": True, "--issue": True},
    ("issue", "show"): {},
    ("issue", "related"): {"--depth": True},
    ("issue", "context", "show"): {},
    ("list",): {},
    ("ready",): {"--lane": True, "--until": True, "--format": True, "--limit": True},
    ("inbox",): {"--lane": True},
    ("arrivals",): {"--since": True, "--include-mine": False, "--lane": True, "--issue": True},
    ("board",): {},
    ("status",): {},
    ("flow", "list"): {},
    ("flow", "show"): {},
    ("workspace", "list"): {},
    ("workspace", "current"): {},
}

# What writes, sends, or changes this machine. These are refused like anything
# else that is not a read, but the log says so: one of them is a write attempt.
WRITES = {
    ("claim",), ("sync",), ("wait",), ("reindex",), ("renumber",), ("upgrade",), ("ui",),
    ("serve",), ("morse",), ("install-driver",), ("init",), ("migrate-layout",),
    ("issue", "new"), ("issue", "set"), ("issue", "comment"),
    ("issue", "context", "set"), ("issue", "context", "clear"),
    ("workspace", "new"), ("workspace", "add"), ("workspace", "remove"),
    ("workspace", "use"), ("workspace", "sync"),
    ("code", "refresh"), ("code", "hook"),
    ("docs", "new"), ("docs", "note"), ("docs", "digest"), ("docs", "build"),
    ("templates", "edit"), ("workflow", "init"),
    ("ai", "init"), ("ai", "add"), ("ai", "hook"),
}

# Read by every arm except the first, whose binary does not have it.
NOT_IN_ARM_1 = {("issue", "context", "show")}

REFUSALS = {
    "write": "refused: this command changes something. Nothing can be changed here.",
    "not_offered": "refused: this command or option is not available here.",
    "limit": "refused: the call limit is reached. Give your answer now.",
    "closed": "refused: the tools are closed.",
    "workspace": "refused: no workspace of that name.",
    "path": "refused: `path` must name a page under docs/, for example docs/guide.md.",
}

COMMAND_TIMEOUT = 120


def split_workspace(args):
    """The value of `-W`/`--workspace`, and the arguments without it."""
    name, rest, i = None, [], 0
    while i < len(args):
        arg = args[i]
        if arg in ("-W", "--workspace"):
            name = args[i + 1] if i + 1 < len(args) else ""
            i += 2
            continue
        if arg.startswith("--workspace="):
            name = arg[len("--workspace="):]
        elif arg.startswith("-W"):
            name = arg[2:].removeprefix("=")
        else:
            rest.append(arg)
        i += 1
    return name, rest


def command_of(rest):
    """The longest known command the arguments start with, or None."""
    for size in (3, 2, 1):
        words = tuple(rest[:size])
        if len(words) == size and (words in READS or words in WRITES):
            return words
    return None


def judge(args, arm, workspaces):
    """Why the call is refused, or None when it may run; and the workspace named."""
    if not all(isinstance(a, str) and "\0" not in a for a in args):
        return "not_offered", None
    name, rest = split_workspace(args)
    # `--me` says who acts, which no read needs. It is set aside first, so that
    # `--me someone claim` is still seen as the write it is.
    named = False
    while rest and rest[0].split("=")[0] == "--me":
        named, rest = True, rest[1 if "=" in rest[0] else 2:]
    command = command_of(rest)
    if command in WRITES:
        return "write", name
    if named or command is None or (arm == 1 and command in NOT_IN_ARM_1):
        return "not_offered", name
    if any(a.split("=")[0] == "--remember" for a in rest):
        return "write", name
    if name is not None and name not in workspaces:
        return "workspace", name
    options, i = READS[command], len(command)
    while i < len(rest):
        arg = rest[i]
        flag, eq, _ = arg.partition("=")
        if arg in ("--help", "-h"):
            pass
        elif arg.startswith("-") and flag not in options:
            return "not_offered", name
        elif arg.startswith("-") and options[flag] and not eq:
            i += 1
            if i < len(rest) and rest[i].startswith("-"):
                return "not_offered", name
        i += 1
    return None, name


def page_path(path):
    """The path as git names it, or None when it is not a plain path under docs/."""
    if not isinstance(path, str) or "\0" in path or "\\" in path:
        return None
    parts = path.split("/")
    if len(parts) < 2 or parts[0] != "docs" or any(p in ("", ".", "..") for p in parts):
        return None
    return path


class Session:
    def __init__(self, folder):
        self.folder = folder
        with open(os.path.join(folder, "session.json"), encoding="utf-8") as f:
            made = json.load(f)
        self.arm, self.limit = made["arm"], made["limit"]
        self.dit, self.git = made["dit"], made["git"]
        self.workspaces, self.env = made["workspaces"], made["env"]
        self.calls = 0

    def execute(self, argv, cwd):
        """The exit code and everything printed, in the order it was printed."""
        try:
            done = subprocess.run(argv, cwd=cwd, env=self.env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  timeout=COMMAND_TIMEOUT)
        except subprocess.TimeoutExpired:
            return 124, b"the command took too long and was stopped\n"
        return done.returncode, done.stdout

    def read_page(self, workspace, path):
        """A committed page. Git's tree is read, never the folder, so a symlink or
        a `..` has nothing to lead to."""
        root = self.workspaces[workspace]
        for name in dict.fromkeys((path, path + ".md")):
            code, out = self.execute(
                [self.git, "--literal-pathspecs", "ls-tree", "-z", "--full-tree", "HEAD", "--", name],
                root)
            entry = out.split(b"\0")[0]
            meta, _, found = entry.partition(b"\t")
            if code != 0 or found != name.encode():
                continue
            mode, kind, blob = meta.split()
            if kind == b"blob" and mode in (b"100644", b"100755"):
                return self.execute([self.git, "cat-file", "blob", blob.decode()], root)
        return 1, f"no page {path} in {workspace}\n".encode()

    def call(self, tool, given):
        self.calls += 1
        step = 2 if os.path.exists(os.path.join(self.folder, "closed")) else 1
        given = given if isinstance(given, dict) else {}
        if tool == "dit":
            args = given.get("args")
            args = args if isinstance(args, list) else []
            why, workspace = judge(args, self.arm, self.workspaces)
        else:
            args, workspace = [given.get("path")], given.get("workspace")
            path = page_path(given.get("path"))
            why = "path" if path is None else None
            if why is None and (not isinstance(workspace, str) or workspace not in self.workspaces):
                why = "workspace"
        # What was asked for stays visible: a write after the limit is still one.
        if why != "write":
            why = "closed" if step == 2 else "limit" if self.calls > self.limit else why
        started = time.monotonic()
        if why:
            code, out = 2, (REFUSALS[why] + "\n").encode()
        elif tool == "dit":
            code, out = self.execute([self.dit, *args], os.path.join(self.folder, "work"))
        else:
            code, out = self.read_page(workspace, path)
        line = {"n": self.calls, "step": step, "tool": tool,
                "args": [a if isinstance(a, str) else json.dumps(a) for a in args],
                "workspace": workspace if isinstance(workspace, str) else None,
                "allowed": why is None, "refused": why, "exit": code, "bytes": len(out),
                "ms": round((time.monotonic() - started) * 1000)}
        with open(os.path.join(self.folder, "log.jsonl"), "a", encoding="utf-8") as log:
            log.write(json.dumps(line, ensure_ascii=False) + "\n")
        return code, out.decode("utf-8", errors="replace")


def tools(arm, limit):
    reads = sorted(" ".join(c) for c in READS if arm != 1 or c not in NOT_IN_ARM_1)
    # Without this the client saves a long output to a file, which the session
    # could not read.
    whole = {"anthropic/maxResultSizeChars": 500000}
    return [
        {"name": "dit",
         "description": "Run the `dit` command line tool with these arguments and return what it prints. "
                        "`args` is the list of arguments after `dit`, one item each, for example "
                        '["-W", "<workspace>", "issue", "show", "<ref>"]. Only commands that read are '
                        "available: " + ", ".join(reads) + ". There is no current workspace: name one "
                        f"with -W. The two tools together answer at most {limit} calls.",
         "inputSchema": {"type": "object", "additionalProperties": False, "required": ["args"],
                         "properties": {"args": {"type": "array", "items": {"type": "string"}}}},
         "_meta": whole},
        {"name": "read_page",
         "description": "Print one page of a workspace: a file under its `docs/` folder, for example "
                        "docs/guide.md. Issues are read with `dit`, not with this tool. "
                        f"The two tools together answer at most {limit} calls.",
         "inputSchema": {"type": "object", "additionalProperties": False,
                         "required": ["workspace", "path"],
                         "properties": {"workspace": {"type": "string"}, "path": {"type": "string"}}},
         "_meta": whole},
    ]


def serve(session, lines, out):
    for line in lines:
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if not isinstance(message, dict) or "id" not in message or "method" not in message:
            continue
        method, params = message["method"], message.get("params") or {}
        reply = {"jsonrpc": "2.0", "id": message["id"]}
        if method == "initialize":
            reply["result"] = {"protocolVersion": params.get("protocolVersion", "2025-06-18"),
                               "capabilities": {"tools": {}},
                               "serverInfo": {"name": "workspace-tools", "version": "1"}}
        elif method == "tools/list":
            reply["result"] = {"tools": tools(session.arm, session.limit)}
        elif method == "tools/call" and params.get("name") in ("dit", "read_page"):
            code, text = session.call(params["name"], params.get("arguments"))
            reply["result"] = {"content": [{"type": "text", "text": text}], "isError": code != 0}
        elif method == "ping":
            reply["result"] = {}
        else:
            reply["error"] = {"code": -32601, "message": "not available"}
        out.write(json.dumps(reply) + "\n")
        out.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--session", required=True)
    serve(Session(parser.parse_args().session), sys.stdin, sys.stdout)


if __name__ == "__main__":
    main()

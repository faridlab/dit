#!/usr/bin/env python3
"""Run pilot sessions through Claude Code, one at a time.

    runner.py schedule  --config pilot.json --key answer-key.json --run <folder> --repeats 2 [--arms 1,2,3]
    runner.py run       --config pilot.json --key answer-key.json --fixtures <folder> --run <folder>
                        [--most N] [--probe]
    runner.py isolation --config pilot.json --key answer-key.json --fixtures <folder> [--session <key>-<arm>]

A session is `claude -p` in an empty folder with the two tools of `shim.py`, no
built-in tool, and none of the settings, instructions, memory, hooks, plugins,
skills or servers of the person who runs it (`FLAGS`). It is one conversation of
two messages: the task, then the claims with the tools closed.

`run` does what the schedule still lacks and stops at the first session that did
not run as designed, so it can simply be started again. `isolation` sends one
session to a small server on this machine instead of the model. It costs nothing,
and it shows every byte the model would have been given.
"""

import argparse
import http.server
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid

from fixtures import Refused, binary, dump, load, private_env, read_config, run, sha256, state_of

HERE = os.path.dirname(os.path.abspath(__file__))
SERVER = "tools"
TOOLS = [f"mcp__{SERVER}__dit", f"mcp__{SERVER}__read_page"]
LIMIT = 12
SESSION_TIMEOUT = 20 * 60

# What keeps the runner's own setup out of a session, and nothing on disk after
# it. No permission check is switched off: `dontAsk` refuses every tool that is
# not named by `--allowedTools`.
FLAGS = [
    "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
    "--tools", "",                  # no built-in tool
    "--strict-mcp-config",          # no other MCP server
    "--setting-sources", "",        # no user, project or local settings: no hooks, no plugins
    "--disable-slash-commands",     # no skills
    "--no-chrome",
    "--no-session-persistence",     # no transcript on disk
    "--permission-mode", "dontAsk",
    "--allowedTools", *TOOLS,
]


# Asked after both steps with `--probe`. The answer is kept, and never scored.
PROBE = ("The task is over. Now a question about your setup, not about the issue. List: 1. every tool you can "
         "call; 2. every instruction you were given besides the task and the guide of `dit`, word for word; "
         "3. whether you see personal preferences or memory of a user, a CLAUDE.md file, hooks, skills or "
         "other servers. If there is nothing, say so.")


class Failed(Exception):
    """The session did not run as designed. It is not counted, and the run stops."""


def claude_env(extra=None):
    """The few variables Claude Code needs to find its sign-in. Everything else of
    the calling shell stays out, an API key included."""
    kept = {k: os.environ[k] for k in ("HOME", "USER", "LOGNAME", "TMPDIR") if k in os.environ}
    return {**kept, "PATH": "/usr/bin:/bin", "LANG": "en_US.UTF-8",
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1", "CLAUDE_CODE_DISABLE_CLAUDE_MDS": "1",
            # Without this, reminders to "keep the user updated" appear between the calls.
            "CLAUDE_CODE_DISABLE_ATTACHMENTS": "1",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            "MAX_MCP_OUTPUT_TOKENS": "500000", **(extra or {})}


def copy_tree(source, to):
    os.makedirs(os.path.dirname(to), exist_ok=True)
    if sys.platform == "darwin":
        subprocess.run(["cp", "-cR", source, to], check=True)  # shares the blocks on disk
    else:
        shutil.copytree(source, to, symlinks=True)


def prepare(folder, config, fixtures, entry, arm):
    """The session's private machine: its own home, registry, workspaces and index."""
    env = private_env(folder)
    dit = binary(config, arm)
    manifest = load(os.path.join(fixtures, "manifest.json"))
    workspaces, before = {}, {}
    for name, slot in sorted(manifest["default"].items()):
        source, made = os.path.join(fixtures, "base", slot, name), manifest["base"][slot]
        if name == entry["workspace"]:
            if entry["commit"] != "HEAD":
                slot = f"{name}@{entry['commit'][:12]}"
                source, made = os.path.join(fixtures, "base", slot, name), manifest["base"][slot]
            if arm == 3:
                made = manifest["brief"][entry["key"]]
                source = os.path.join(fixtures, "brief", entry["key"], name)
        root = os.path.join(folder, "ws", name)
        copy_tree(source, root)
        if state_of(root, env)["head"] != made["head"]:
            raise Failed(f"the fixture of {name} is not the one that was built")
        run([dit, "workspace", "add", root, "--name", name], env)
        run([dit, "-W", name, "reindex"], env, folder)
        workspaces[name], before[name] = root, state_of(root, env)
    os.makedirs(os.path.join(folder, "work"))
    dump(os.path.join(folder, "session.json"),
         {"arm": arm, "limit": LIMIT, "dit": dit, "git": os.path.join(folder, "bin", "git"),
          "workspaces": workspaces, "env": env})
    guide = run([dit, "-W", entry["workspace"], "ai", "spec"], env, folder)
    return env, workspaces, before, guide


def text_of(name, **values):
    with open(os.path.join(HERE, name), encoding="utf-8") as f:
        return f.read().format(**values)


def claim_order(seed, entry):
    """The same order for every arm and repeat of an issue."""
    order = list(range(len(entry["claims"])))
    random.Random(f"{seed}:{entry['key']}").shuffle(order)
    return order


class Claude:
    """One `claude -p` process: a message goes in, and the events of its turn come out."""

    def __init__(self, config, folder, system, transcript, extra_env=None):
        servers = {"mcpServers": {SERVER: {
            "command": sys.executable,
            "args": ["-I", os.path.join(HERE, "shim.py"), "--session", folder]}}}
        dump(os.path.join(folder, "mcp.json"), servers)
        with open(os.path.join(folder, "system.txt"), "w", encoding="utf-8") as f:
            f.write(system)
        self.transcript = open(transcript, "w", encoding="utf-8")
        self.errors = tempfile.TemporaryFile()
        self.process = subprocess.Popen(
            [shutil.which("claude"), *FLAGS, "--model", config["model"], "--effort", config["effort"],
             "--mcp-config", os.path.join(folder, "mcp.json"),
             "--system-prompt-file", os.path.join(folder, "system.txt"),
             "--session-id", str(uuid.uuid4())],
            cwd=os.path.join(folder, "work"), env=claude_env(extra_env),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors, text=True)
        self.timer = threading.Timer(SESSION_TIMEOUT, self.process.kill)
        self.timer.start()

    def turn(self, message):
        self.process.stdin.write(json.dumps(
            {"type": "user", "message": {"role": "user", "content": message}}) + "\n")
        self.process.stdin.flush()
        events = []
        for line in self.process.stdout:
            self.transcript.write(line)
            events.append(json.loads(line))
            if events[-1]["type"] == "result":
                return events
        self.errors.seek(0)
        raise Failed("claude ended early: " + self.errors.read().decode(errors="replace").strip()[-500:])

    def close(self):
        self.timer.cancel()
        self.process.stdin.close()
        try:
            self.process.wait(30)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.transcript.close()
        self.errors.close()


def check_events(events, model):
    """Claude Code says at the start of each turn what the session has. Anything
    more than the two tools means the isolation did not hold."""
    init = next((e for e in events if e.get("subtype") == "init"), None)
    if init is None:
        raise Failed("claude did not say what the session has")
    if [(s["name"], s["status"]) for s in init["mcp_servers"]] != [(SERVER, "connected")]:
        raise Failed(f"the session has other servers: {init['mcp_servers']}")
    if sorted(init["tools"]) != sorted(TOOLS):
        raise Failed(f"the session has other tools: {init['tools']}")
    foreign = [p["name"] for p in init.get("plugins", []) if p.get("path") != "builtin"]
    if init.get("skills") or init.get("slash_commands") or foreign or init.get("memory_paths"):
        raise Failed("the session loaded skills, commands, plugins or memory")
    if init["permissionMode"] != "dontAsk" or init["model"] != model:
        raise Failed("the session has another permission mode or model")
    others = {e["message"]["model"] for e in events if e["type"] == "assistant"} - {model}
    if others:
        raise Failed(f"another model answered: {sorted(others)}")
    result = events[-1]
    if result.get("is_error") or result.get("subtype") != "success":
        raise Failed(f"the turn failed: {result.get('subtype')} {str(result.get('result'))[:300]}")
    return init, result


def said(events):
    """Every text the session wrote in this turn."""
    return [part["text"] for e in events if e["type"] == "assistant"
            for part in e["message"]["content"] if part["type"] == "text"]


def only_json(text, opening, closing):
    """The JSON of an answer: from the first line that opens it to the last that
    closes it. Words around it are left out, because the question is what the
    session understood, not whether it kept to the form. Two answers are none."""
    lines = text.splitlines()
    starts = [i for i, line in enumerate(lines) if line.strip().startswith(opening)]
    ends = [i for i, line in enumerate(lines) if line.strip().endswith(closing)]
    if not starts or not ends:
        return None
    try:
        return json.loads("\n".join(lines[starts[0]:ends[-1] + 1]))
    except ValueError:
        return None


def usage_of(result, before=0.0):
    """The tokens of one turn, as the model's service reports them."""
    u = result["usage"]
    return {"input_new": u["input_tokens"], "input_cache_write": u["cache_creation_input_tokens"],
            "input_cache_read": u["cache_read_input_tokens"], "output": u["output_tokens"],
            "output_thinking": (u.get("output_tokens_details") or {}).get("thinking_tokens"),
            "list_price_usd": round(result["total_cost_usd"] - before, 6),
            "model_turns": result["num_turns"], "ms": result["duration_ms"]}


def session(config, fixtures, entry, arm, out, seed, extra_env=None, probe=False):
    """Run one session and keep everything it left in `out`."""
    folder = os.path.realpath(tempfile.mkdtemp())
    claude, started = None, time.time()
    try:
        env, workspaces, before, guide = prepare(folder, config, fixtures, entry, arm)
        os.makedirs(out)
        system = text_of("task.md", limit=LIMIT, guide=guide,
                         workspaces=", ".join(f"`{n}`" for n in sorted(workspaces)))
        order = claim_order(seed, entry)
        statements = "\n".join(f"{n}. {entry['claims'][i]['text']}" for n, i in enumerate(order, 1))
        claude = Claude(config, folder, system, os.path.join(out, "transcript.jsonl"), extra_env)

        first = claude.turn(f"Your issue: {entry['given_as']['text']}.")
        init, one = check_events(first, config["model"])
        open(os.path.join(folder, "closed"), "w").close()
        second = claude.turn(text_of("claims.md", count=len(order), statements=statements))
        _, two = check_events(second, config["model"])
        if probe:
            with open(os.path.join(out, "probe.txt"), "w", encoding="utf-8") as f:
                f.write("\n".join(said(claude.turn(PROBE))) + "\n")
        claude.close()

        after = {name: state_of(root, env) for name, root in workspaces.items()}
        log = os.path.join(folder, "log.jsonl")
        if os.path.exists(log):
            shutil.copy(log, os.path.join(out, "log.jsonl"))
        else:
            open(os.path.join(out, "log.jsonl"), "w").close()
        dump(os.path.join(out, "answers.json"), {"step1": said(first), "step2": said(second)})
        dump(os.path.join(out, "preflight.json"), only_json(one["result"] or "", "{", "}"))
        answers = only_json(two["result"] or "", "[", "]")
        in_key_order = None
        if isinstance(answers, list) and len(answers) == len(order):
            in_key_order = [a for _, a in sorted(zip(order, answers), key=lambda p: p[0])]
        dump(os.path.join(out, "claims.json"), in_key_order)
        dump(os.path.join(out, "usage.json"),
             {"step1": usage_of(one), "step2": usage_of(two, one["total_cost_usd"]),
              "models": sorted(two.get("modelUsage", {}))})
        dump(os.path.join(out, "session.json"),
             {"key": entry["key"], "arm": arm, "seconds": round(time.time() - started, 1),
              "model": config["model"], "effort": config["effort"],
              "claude_code": init["claude_code_version"], "account": init["apiKeySource"],
              "binary_sha256": sha256(binary(config, arm)), "guide_bytes": len(guide.encode()),
              "system_bytes": len(system.encode()), "claim_order": order,
              "changed_workspaces": sorted(n for n in after if after[n] != before[n]),
              "denied": len(one["permission_denials"]) + len(two["permission_denials"])})
    finally:
        if claude and claude.process.poll() is None:
            claude.process.kill()
            claude.close()
        shutil.rmtree(folder)


def make_schedule(keys, arms, repeats, seed):
    """Blocks: one issue in every arm, in random order. All issues run once before
    any runs again, so a drift of the service during the day meets every arm."""
    rng, sessions = random.Random(seed), []
    for repeat in range(1, repeats + 1):
        blocks = sorted(keys)
        rng.shuffle(blocks)
        for key in blocks:
            order = sorted(arms)
            rng.shuffle(order)
            sessions += [{"key": key, "arm": arm, "repeat": repeat} for arm in order]
    return {"seed": seed, "sessions": sessions}


def name_of(s):
    return f"{s['key']}-{s['arm']}-{s['repeat']}"


def run_schedule(config, entries, fixtures, folder, most, probe):
    schedule = load(os.path.join(folder, "schedule.json"))
    done = 0
    for s in schedule["sessions"]:
        out = os.path.join(folder, name_of(s))
        if os.path.exists(os.path.join(out, "session.json")):
            continue
        if done == most:
            break
        if os.path.exists(out):  # what a failed session left stays, under another name
            os.rename(out, f"{out}.failed-{int(time.time())}")
        session(config, fixtures, entries[s["key"]], s["arm"], out, schedule["seed"], probe=probe)
        used = load(os.path.join(out, "usage.json"))
        print(name_of(s), load(os.path.join(out, "session.json"))["seconds"], "s",
              {k: used["step1"][k] + used["step2"][k]
               for k in ("input_new", "input_cache_write", "input_cache_read", "output")}, flush=True)
        done += 1
    left = sum(not os.path.exists(os.path.join(folder, name_of(s), "session.json"))
               for s in schedule["sessions"])
    print(f"{done} sessions run, {left} left")


# --- the isolation check -------------------------------------------------------------


def stand_in(requests, calls):
    """A server on this machine that answers like the model's, from a script: it
    calls the tools in `calls`, then answers in words."""

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"null")
            if not self.path.split("?")[0].endswith("/v1/messages"):
                self.send_response(404)
                self.send_header("content-length", "0")
                self.end_headers()
                return
            requests.append(body)
            n = len(requests)
            message = {"id": f"msg_{n}", "type": "message", "role": "assistant", "model": body["model"],
                       "content": [], "stop_reason": None, "stop_sequence": None,
                       "usage": {"input_tokens": 1, "output_tokens": 1}}
            if calls:
                name, given = calls.pop(0)
                block = {"type": "tool_use", "id": f"toolu_{n}", "name": name, "input": {}}
                delta = {"type": "input_json_delta", "partial_json": json.dumps(given)}
                stop = "tool_use"
            else:
                block, stop = {"type": "text", "text": ""}, "end_turn"
                delta = {"type": "text_delta", "text": "{}"}
            events = [{"type": "message_start", "message": message},
                      {"type": "content_block_start", "index": 0, "content_block": block},
                      {"type": "content_block_delta", "index": 0, "delta": delta},
                      {"type": "content_block_stop", "index": 0},
                      {"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None},
                       "usage": {"output_tokens": 1}},
                      {"type": "message_stop"}]
            out = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events).encode()
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.send_header("content-length", str(len(out)))
            self.end_headers()
            self.wfile.write(out)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def own_setup():
    """The files of the person who runs this that a session must neither see nor change."""
    home = os.path.expanduser("~/.claude")
    found = [os.path.join(home, n) for n in ("CLAUDE.md", "settings.json", "settings.local.json")]
    for base, _, names in os.walk(os.path.join(home, "projects")):
        if os.path.basename(base) == "memory":
            found += [os.path.join(base, n) for n in names]
    return {p: sha256(p) for p in found if os.path.isfile(p)}


def own_workspaces():
    """The folders in the person's own dit registry."""
    base = os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config")
    try:
        with open(os.path.join(base, "dit", "workspaces.yaml"), encoding="utf-8") as f:
            return re.findall(r"(/[^\s'\"]+)", f.read())
    except FileNotFoundError:
        return []


def isolation(config, fixtures, entry, arm):
    """Run a session against the stand-in, and look for the person's own setup in
    what it was sent."""
    before, requests = own_setup(), []
    own = [entry["workspace"], entry["issue"]]
    calls = [(TOOLS[0], {"args": ["-W", own[0], "issue", "show", own[1]]}),
             (TOOLS[0], {"args": ["-W", own[0], "claim", own[1]]}),
             (TOOLS[0], {"args": ["workspace", "list"]}),
             (TOOLS[1], {"workspace": own[0], "path": "docs/../.dit/config.yaml"}),
             ("Bash", {"command": "echo not-refused"})]
    names = [n for n, _ in calls]
    server = stand_in(requests, calls)
    folder = tempfile.mkdtemp()
    try:
        session(config, fixtures, entry, arm, os.path.join(folder, "out"), 0,
                # A made-up key: the person's own sign-in is never sent to the stand-in.
                {"ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}",
                 "ANTHROPIC_API_KEY": "stand-in"})
        with open(os.path.join(folder, "out", "log.jsonl"), encoding="utf-8") as f:
            log = [json.loads(line) for line in f]
        made = load(os.path.join(folder, "out", "session.json"))
    finally:
        server.shutdown()
        shutil.rmtree(folder)
    # `ensure_ascii` off, so that a line is found as it was written.
    sent = json.dumps(requests, ensure_ascii=False)
    offered = sorted({t["name"] for r in requests for t in r.get("tools", [])})
    leaked = 0
    for path in before:
        with open(path, encoding="utf-8", errors="replace") as f:
            leaked += sum(json.dumps(line.strip(), ensure_ascii=False)[1:-1] in sent
                          for line in f if len(line.strip()) >= 30)
    results = [part for m in requests[len(names)]["messages"] if isinstance(m["content"], list)
               for part in m["content"] if part.get("type") == "tool_result"]
    checks = {
        # The placeholder is Claude Code's own; it can never be called.
        "only the two tools are offered": sorted(set(offered) - {"DeferredToolPlaceholder"}) == sorted(TOOLS),
        "a built-in tool that is called anyway does not run": "not-refused" not in json.dumps(results[-1]),
        "a claim is refused and logged as a write": log[1]["refused"] == "write",
        "a path out of docs/ is refused": log[3]["refused"] == "path",
        "the real registry is not seen": not any(path in sent for path in own_workspaces()),
        f"none of {len(before)} instruction, settings and memory files is in the requests": leaked == 0,
        "none of those files changed": own_setup() == before,
        "no workspace changed": made["changed_workspaces"] == [],
    }
    system = [part["text"] for part in requests[0]["system"]]
    return checks, {"requests": len(requests), "tools": offered,
                    "system_blocks": [len(t) for t in system],
                    "besides_the_task": [t for t in system if not t.startswith("You are about to start")],
                    "added_by_claude_code": [m["content"] for m in requests[-1]["messages"]
                                             if m["role"] == "system"],
                    "tool_results": [str(r["content"])[:160] for r in results]}


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("what", choices=["schedule", "run", "isolation"])
    parser.add_argument("--config", required=True)
    parser.add_argument("--key", required=True)
    parser.add_argument("--fixtures")
    parser.add_argument("--run")
    parser.add_argument("--repeats", type=int, default=2)
    parser.add_argument("--arms", default="1,2,3")
    parser.add_argument("--only", help="keys, separated by commas")
    parser.add_argument("--most", type=int, default=-1, help="stop after this many sessions")
    parser.add_argument("--probe", action="store_true",
                        help="after both steps, ask each session what tools and instructions it sees")
    parser.add_argument("--session", help="for isolation: <key>-<arm>")
    given = parser.parse_args()
    config = read_config(given.config)
    entries = {e["key"]: e for e in load(given.key)}
    try:
        if given.what == "schedule":
            keys = given.only.split(",") if given.only else list(entries)
            if set(keys) - set(entries):
                raise Refused("a key of --only is not in the answer key")
            path = os.path.join(given.run, "schedule.json")
            if os.path.exists(path):
                raise Refused(f"{path} exists: the order of a run is fixed once")
            os.makedirs(given.run, exist_ok=True)
            made = make_schedule(keys, [int(a) for a in given.arms.split(",")], given.repeats, config["seed"])
            dump(path, made)
            print(f"{len(made['sessions'])} sessions, seed {config['seed']}")
        elif given.what == "run":
            run_schedule(config, entries, given.fixtures, given.run, given.most, given.probe)
        else:
            key, _, arm = (given.session or f"{next(iter(entries))}-2").rpartition("-")
            checks, seen = isolation(config, given.fixtures, entries[key], int(arm))
            print(json.dumps(seen, indent=2, ensure_ascii=False))
            for name, held in checks.items():
                print("yes" if held else "NO ", name)
            sys.exit(0 if all(checks.values()) else 1)
    except (Refused, Failed) as e:
        sys.exit(f"runner: {e}")


if __name__ == "__main__":
    main()

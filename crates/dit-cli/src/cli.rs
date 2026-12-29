//! The command line as clap reads it: every command, its arguments and
//! their help text. Nothing here runs anything; `commands/` does.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use dit_core::{DataLayout, IssueKind, Priority};

#[derive(Parser)]
#[command(
    name = "dit",
    version,
    about = "Project management where Markdown files in git are the source of truth"
)]
pub(crate) struct Cli {
    /// The alias your commits are attributed to (default: $DIT_ME, then the
    /// alias saved in this clone by `dit ui`'s settings panel, then $USER).
    #[arg(long, global = true)]
    pub(crate) me: Option<String>,

    /// The workspace to act on, by its name in `dit workspace list`
    /// (default: $DIT_WORKSPACE, then the repository the current directory
    /// is in). An agent working in a code repository names its workspace
    /// here instead of changing directory (ADR 0028).
    #[arg(long, short = 'W', global = true)]
    pub(crate) workspace: Option<String>,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// The workspaces on this machine (ADR 0028): list them, see which one a
    /// command acts on, make or add one, pick the default.
    Workspace {
        #[command(subcommand)]
        cmd: WorkspaceCmd,
    },
    /// Make the current directory a workspace: git init, merge driver, README.
    Init {
        /// Where issue content lives (ADR 0005): `root` keeps `issues/`
        /// visible at the tree root, `dotdir` tucks everything under `.dit/`.
        #[arg(long, default_value = "root")]
        layout: LayoutArg,
        /// Also install the agent guide (`dit ai init`) once the workspace
        /// exists, so agents are told how it works from the first commit.
        #[arg(long)]
        ai: bool,
    },
    /// Create, read and edit issues.
    Issue {
        #[command(subcommand)]
        cmd: Issue,
    },
    /// List issues matching a DQL query (no query = all issues).
    List { query: Vec<String> },
    /// The board: one column per workflow status.
    Board,
    /// Branch, head and working-tree state.
    Status,
    /// Fetch, rebase onto the remote, push. Exits 1 when files need a human.
    /// With `--watch`, keep doing it (ADR 0036): every `--every` seconds and
    /// ~2 s after a local commit, until stopped — for a machine without
    /// `dit ui` running.
    Sync {
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long, default_value = "main")]
        branch: String,
        #[arg(long)]
        watch: bool,
        /// With `--watch`: seconds between syncs.
        #[arg(long, default_value_t = 15)]
        every: u64,
    },
    /// Rebuild the local index from git.
    Reindex {
        #[arg(long, default_value = "all")]
        mode: Mode,
    },
    /// Check everything that silently breaks a workspace when wrong.
    Doctor,
    /// Serve this workspace to the browser and open it: one binary, no
    /// separate installation.
    Ui {
        /// Interface to bind. 127.0.0.1 keeps it on this machine; anything
        /// else opens it to the network the interface sits on.
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Serve every workspace on this machine and open the default,
        /// whatever directory this runs in — how the menu bar app starts
        /// DIT. Without it, a repository that is not a workspace opens as
        /// its code map.
        #[arg(long)]
        all: bool,
        /// Stop when the process that started this one exits — the menu
        /// bar app passes it, so a server never outlives the app, orphaned
        /// and holding the port.
        #[arg(long, hide = true)]
        stop_with_parent: bool,
    },
    /// Run a team server (ADR 0037): one team's DIT at a public URL, behind a
    /// reverse proxy that terminates TLS. People sign in with an alias and a
    /// password; every change is a commit in their name. `--init` prints a
    /// one-time link for making the first admin.
    Serve {
        /// Where people open DIT, e.g. https://dit.example.com — https, or
        /// http://localhost while trying it out.
        #[arg(long)]
        public_url: String,
        /// The folder the server keeps its workspaces in.
        #[arg(long, default_value = "/var/lib/dit")]
        root: std::path::PathBuf,
        /// The local port the reverse proxy forwards to (bound on 127.0.0.1).
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Print a link, valid for an hour, that makes the first admin. Only
        /// on a server with nobody on it yet.
        #[arg(long)]
        init: bool,
        /// Print a link, valid for a day, that lets this person set a new
        /// password, and exit. For the last admin, whom nobody on the server
        /// can help; run it as the server's user, while the server runs.
        #[arg(long, value_name = "ALIAS", conflicts_with = "init")]
        reset_password: Option<String>,
    },
    /// Register this binary as the repository's merge driver.
    InstallDriver,
    /// Upgrade this binary to the latest release, or an exact one
    /// (`dit upgrade 0.1.9`). Downloads are checksum-verified.
    #[command(alias = "update")]
    Upgrade {
        /// An exact version, e.g. 0.1.9 or v0.1.9. Default: the latest release.
        version: Option<String>,
        /// Only say whether a newer release exists — `update <version>` or
        /// `current <version>` — and install nothing. The menu bar app asks
        /// this way.
        #[arg(long, conflicts_with = "version")]
        check: bool,
    },
    /// List and edit the issue templates `.dit/templates/` holds.
    Templates {
        #[command(subcommand)]
        cmd: Templates,
    },
    /// Project documents: make a page from a template (ADR 0031), or build
    /// the generated issue index (ADR 0008).
    Docs {
        #[command(subcommand)]
        cmd: Docs,
    },
    /// Move the workspace's content between layouts (ADR 0005):
    /// `git mv` + reindex, history intact.
    MigrateLayout { to: LayoutArg },
    /// Backfill `#numbers` onto issues created before numbering (ADR 0009):
    /// append-only, one commit, existing numbers never move.
    Renumber {
        /// Instead repair numbers held by several issues (ADR 0038): the
        /// oldest holder keeps it, the others get new ones. `#N` written in
        /// text is listed for you to check, never rewritten.
        #[arg(long)]
        duplicates: bool,
        /// With `--duplicates`: show what would change, and write nothing.
        #[arg(long, requires = "duplicates")]
        dry_run: bool,
    },
    /// Teach AI sessions how this workspace works (ADR 0019, 0020, 0021):
    /// install the agent guide, or print the current specification.
    Ai {
        #[command(subcommand)]
        cmd: AiCmd,
    },
    /// The coordination plane (ADR 0015): scaffold lanes, list them.
    Workflow {
        #[command(subcommand)]
        cmd: WorkflowCmd,
    },
    /// Claim an issue as your exclusive intent, renew, take over or release
    /// (ADR 0015). Refuses protocol violations, naming the way out.
    Claim {
        reference: String,
        /// Refresh your own claim's timestamp (no commit when still live).
        #[arg(long)]
        renew: bool,
        /// Take the issue over from another actor's live claim.
        #[arg(long)]
        takeover: bool,
        /// Clear the claim pair.
        #[arg(long)]
        release: bool,
        /// Write the claim regardless of any guard.
        #[arg(long)]
        force: bool,
    },
    /// List issues pickable right now (ADR 0015): `pick_from` status, every
    /// blocker through the gate. Empty output means wait.
    Ready {
        /// Only issues of this lane.
        #[arg(long)]
        lane: Option<String>,
        /// Override the gate for this call: this status "or later".
        #[arg(long)]
        until: Option<String>,
        /// `text` for people; `json` is one line in a versioned shape
        /// (`dit.ready`) for programs, with whether you can claim each one.
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// With `--format json`: the most issues in each list, 1 to 500
        /// [default: 50]. Whatever is left out is counted, with the command
        /// that reads it. Text is never cut.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=500))]
        limit: Option<u32>,
    },
    /// The lane's inbox (ADR 0015): threads on its issues whose latest
    /// comment is not from the lane's own voice — the questions still
    /// waiting for an answer. Empty output means nobody is waiting on you.
    Inbox {
        /// Only issues of this lane.
        #[arg(long)]
        lane: Option<String>,
    },
    /// Wait until something holds, syncing on the way (ADR 0036): `ready`
    /// (something is pickable), `inbox` (a thread waits on the lane), or an
    /// issue reaching a status — the terminal one unless `--status`. Returns
    /// at once when it already holds, then prints what other actors changed
    /// while it waited. Exit 0 met, 1 a sync needs a human, 2 refused,
    /// 3 busy, 4 timed out. Run it in the background instead of polling.
    Wait {
        /// `ready`, `inbox`, or an issue (`#N`, a short ref, an id).
        target: String,
        /// For `ready` and `inbox`: only this lane.
        #[arg(long)]
        lane: Option<String>,
        /// For an issue: this status or later, instead of the terminal one.
        #[arg(long)]
        status: Option<String>,
        /// Give up after this many seconds.
        #[arg(long)]
        timeout: Option<u64>,
        /// Seconds between syncs.
        #[arg(long, default_value_t = 15)]
        every: u64,
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long, default_value = "main")]
        branch: String,
    },
    /// What other actors changed since a commit (ADR 0036): decisions and
    /// pages added, issues moved, claims, comments, digests gone stale, and
    /// what became ready. Stateless: the last line names the commit it read
    /// up to — pass it back as `--since` next time. A fresh session starts
    /// here.
    Arrivals {
        /// The commit a last read ended at; every arrivals output names
        /// its own end commit as its last line.
        #[arg(long)]
        since: String,
        /// Include your own writes; by default only other actors' are news.
        #[arg(long)]
        include_mine: bool,
        /// Only this lane's issues — pages and digests belong to no lane
        /// and drop out.
        #[arg(long)]
        lane: Option<String>,
        /// Only this issue.
        #[arg(long)]
        issue: Option<String>,
    },
    /// The orchestration flows (ADR 0019): list them, or show one as a
    /// stage-by-stage text tree. Membership is `dit issue set flows=...`.
    Flow {
        #[command(subcommand)]
        cmd: FlowCmd,
    },
    /// Morse (§20): the API scenarios this repository states, and whether
    /// they still match the specs they were written against. Reads only —
    /// nothing here sends a request.
    Morse {
        #[command(subcommand)]
        cmd: MorseCmd,
    },
    /// The code map (ADR 0025): how the registered code roots connect — what
    /// a file imports and calls, who uses a file or symbol, the chain between
    /// two, the most depended-on files. Derived from source at HEAD into the
    /// index; each command brings it up to date first.
    Code {
        #[command(subcommand)]
        cmd: CodeCmd,
    },
    /// Called by git during merges; humans never type this.
    #[command(hide = true)]
    MergeDriver {
        /// %O — the common ancestor version.
        base: PathBuf,
        /// %A — the current version; the result is written here.
        ours: PathBuf,
        /// %B — the incoming version.
        theirs: PathBuf,
        /// %L — conflict marker size.
        marker_size: String,
        /// %P — the path being merged (may be empty).
        #[arg(allow_hyphen_values = true)]
        label: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum WorkflowCmd {
    /// Scaffold the coordination plane: lane registry + coordination block
    /// in workflow.yaml, and the evidence-report template. Idempotent.
    /// Agent-facing rules live in `dit ai` (ADR 0021).
    Init {
        /// Lane ids to register, comma-separated — purely an ordering
        /// hint; lanes are free-form (ADR 0019) and none is registered by
        /// default.
        #[arg(long, value_delimiter = ',')]
        lanes: Vec<String>,
    },
    /// List the registered lanes and the coordination knobs.
    Lanes,
}

#[derive(Subcommand)]
pub(crate) enum AiCmd {
    /// Write `docs/dit-for-agents.md` and point every agent file this repo
    /// uses at it. Idempotent — running it again is how you update it.
    Init {
        /// Also create agent files for tools this repo does not use yet.
        #[arg(long)]
        all: bool,
        /// Restrict to these tools: agents, claude, cursor, copilot.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
    },
    /// Point one named tool's file at the guide, creating that file if the
    /// repo does not have it yet — naming a tool is the whole request.
    Add {
        /// Tools to point: agents, claude, cursor, copilot.
        #[arg(required = true, value_delimiter = ',')]
        tools: Vec<String>,
    },
    /// Print the specification to stdout, generated by this binary so it
    /// always matches this binary. Name a topic to go deeper on one subject:
    /// `issues`, `flow`, `morse`, `code`, `docs`.
    Spec {
        /// A topic: issues, flow, morse, code, docs.
        topic: Option<String>,
    },
    /// The one budgeted read a task starts with: the issue, what it waits
    /// on, the decisions around it, open questions, comments, the code to
    /// read — within a budget, with everything left out counted beside the
    /// command that reads it. Exits 3 when the workspace keeps changing
    /// underneath, or a rebase is stopped halfway.
    Page {
        /// The issue: `#N`, a short ref, or an id.
        reference: String,
        /// The budget in tokens (bytes / 4), 0 to 20000. Whatever does not
        /// fit is counted, never hidden, with the command that fits it.
        #[arg(long, default_value_t = 3000, value_parser = clap::value_parser!(u32).range(0..=20000))]
        budget: u32,
        /// `text` for people; `json` is one line in a versioned shape
        /// (`dit.issue-context`) for programs.
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
    /// The agent lines: what an agent can now do, newer than a version —
    /// or, without `--since`, newer than this workspace's guide, the
    /// session's last-seen DIT.
    News {
        /// A DIT version, e.g. `0.20.2`.
        #[arg(long)]
        since: Option<String>,
    },
    /// One short read at session start (proposal Part 2, N4.9): what other
    /// actors did since a commit, and whether this binary moved past the
    /// guide the session learned from. One line per stream; `--full` for the
    /// detail. Whatever enters the context at turn 1 is re-read every turn,
    /// so the lines stay short.
    Brief {
        /// The commit a last brief ended at; the brief names its own end
        /// commit as its last line.
        #[arg(long)]
        since: Option<String>,
        /// Print the arrivals in full instead of one line.
        #[arg(long)]
        full: bool,
        /// Only this lane's issues.
        #[arg(long)]
        lane: Option<String>,
        /// Only this issue.
        #[arg(long)]
        issue: Option<String>,
        /// Read the `--since` this machine last ended at and remember this
        /// one's end — what the SessionStart hook runs.
        #[arg(long)]
        remember: bool,
    },
    /// The one agent hook DIT ships (proposal Part 2, N4.9): a Claude Code
    /// `SessionStart` hook that runs the brief, so every session opens
    /// current. Writes the personal settings file; refuses a committed one.
    Hook {
        #[command(subcommand)]
        cmd: AiHookCmd,
    },
}

#[derive(Subcommand)]
pub(crate) enum AiHookCmd {
    /// Add the SessionStart hook to `.claude/settings.local.json`, if it is
    /// not there already.
    Install,
}

#[derive(Subcommand)]
pub(crate) enum CodeCmd {
    /// What a file — or the file defining a symbol — imports, by the file
    /// each import reaches.
    Uses {
        name: String,
        /// Also list the calls it makes beyond what its imports name.
        #[arg(long)]
        calls: bool,
    },
    /// Who imports a file, or uses a symbol (followed through barrels).
    Users { name: String },
    /// The shortest import chain from one node to another.
    Path { from: String, to: String },
    /// A node, what it defines, whether it is generated, and who uses it.
    Explain { name: String },
    /// The most depended-on files.
    Hubs {
        /// Only this code root.
        #[arg(long)]
        root: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Include generated files (left out by default).
        #[arg(long)]
        generated: bool,
    },
    /// The files to read for a question: `dit code where token refresh`.
    /// Ranked by how many words a file answers in its path or the names it
    /// defines, then by how much of the code imports it.
    Where {
        #[arg(required = true, num_args = 1..)]
        words: Vec<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Every `dit-map` entry with its verdict: holds, unconfirmed, stale,
    /// broken. Exits non-zero when an entry is broken or a map cannot be
    /// read — stale is a prompt to re-read, not a failure.
    Check,
    /// Path literals in the code matched against the registered specs:
    /// orphan calls no spec describes, and operations called but proven
    /// nowhere. A heuristic over literals — a path built at runtime from
    /// variables is not seen.
    Api {
        /// Every call, including those proven somewhere.
        #[arg(long)]
        all: bool,
    },
    /// Maps of intent (`dit-map` fences).
    Map {
        #[command(subcommand)]
        cmd: MapCmd,
    },
    /// Opt in to refreshing the map in the background after every commit,
    /// merge, checkout and rebase — so the first question after a pull does
    /// not wait for the parse.
    Hook {
        #[command(subcommand)]
        cmd: HookCmd,
    },
    /// Bring the map up to HEAD and say what changed.
    Refresh {
        /// Read every file again, not only those that changed.
        #[arg(long)]
        full: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum HookCmd {
    /// Add the background refresh to this repository's git hooks.
    Install,
    /// Take it back out.
    Uninstall,
}

#[derive(Subcommand)]
pub(crate) enum MapCmd {
    /// You read the map against the code and it still holds: pin every root
    /// it names to HEAD, in one commit.
    Confirm { map: String },
}

#[derive(Subcommand)]
pub(crate) enum FlowCmd {
    /// Every flow with its member count.
    List,
    /// One flow, stage by stage: the text form of the diagram. `all`
    /// renders the union of every flow.
    Show { name: String },
}

#[derive(Subcommand)]
pub(crate) enum MorseCmd {
    /// The registered specs and what each one describes.
    Specs,
    /// One spec's operations — the catalogue a scenario draws from.
    Operations {
        /// The spec id, as `specs:` in .dit/config.yaml registers it.
        spec: String,
    },
    /// Every scenario with its verdict: fresh, stale, broken, unreadable.
    /// Exits non-zero when anything is broken or unreadable — stale is a
    /// fact about the world, not a failure, so it does not fail the check.
    Check,
    /// Fire one scenario against a live environment. This is one of the two
    /// things in DIT that sends a request, and it only ever sends to a host
    /// this machine allows (§20.5).
    Run {
        scenario: String,
        /// The environment to use, overriding the fence's own `env:`.
        #[arg(long)]
        env: Option<String>,
    },
    /// Run a scenario and, only if every step passes, move its `commit:` pin
    /// to where the spec stands now and record `proven.<env>` in the fence —
    /// "proven to work at this commit, on this environment" (ADR 0024). Needs
    /// a live environment, so it cannot run in CI; CI runs `check`, which
    /// only reads.
    Sync {
        scenario: String,
        #[arg(long)]
        env: Option<String>,
    },
    /// Fire one operation from a spec, without a scenario — the terminal twin
    /// of the Send control (ADR 0023). The method and path come from the
    /// spec, the server from the spec or the environment, and the host must
    /// be allowed on this machine. Prints the response here; nothing is
    /// written.
    Send {
        /// `<spec>/<operationId>`, e.g. `party/getParty`.
        operation: String,
        #[arg(long)]
        env: Option<String>,
        /// A path parameter, `name=value` — fills `{name}` in the spec's path.
        #[arg(long = "param", value_name = "NAME=VALUE")]
        params: Vec<String>,
        #[arg(long = "query", value_name = "NAME=VALUE")]
        query: Vec<String>,
        /// `Name: value`. Use `{{name}}` for anything secret.
        #[arg(long = "header", value_name = "NAME: VALUE")]
        headers: Vec<String>,
        /// A JSON request body.
        #[arg(long)]
        body: Option<String>,
        /// The status to expect. Without one, any response counts as sent.
        #[arg(long)]
        status: Option<u16>,
    },
    /// Trust a host on this machine. Written to `.dit/morse.local.yaml`,
    /// which is gitignored: a scenario arriving in a pull request cannot
    /// bring its own permission with it. With no host, lists what is
    /// allowed.
    Allow { host: Option<String> },
    /// Convert a curl command, a Postman collection or a Postman environment
    /// (ADR 0027). Addresses become a spec's server, credentials become
    /// `{{variables}}`, and scripts are dropped — each listed as it goes.
    Import {
        #[command(subcommand)]
        what: MorseImport,
    },
    /// Change this machine's environments in `.dit/morse.local.yaml`. The
    /// allowlist is not one of them — that is `dit morse allow`.
    Env {
        #[command(subcommand)]
        what: MorseEnv,
    },
}

#[derive(Subcommand)]
pub(crate) enum WorkspaceCmd {
    /// Every registered workspace; `*` marks the default.
    List,
    /// The workspace a command here would act on — what an agent checks
    /// before it writes.
    Current,
    /// Make a new workspace by name, under ~/Documents/DIT unless `--at`.
    New {
        name: String,
        #[arg(long)]
        at: Option<std::path::PathBuf>,
    },
    /// Register a folder already on this machine.
    Add {
        path: std::path::PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Take a workspace off the list. Its files are not touched.
    Remove { name: String },
    /// Make a workspace the default — what `dit ui` opens first.
    Use { name: String },
    /// Sync a workspace in the background while `dit ui`, `dit serve` or the
    /// menu bar app runs on this machine, or stop (ADR 0036). A setting of this
    /// machine, never of the repository.
    Sync {
        name: String,
        #[arg(value_enum)]
        state: OnOff,
        /// Seconds between syncs; a local commit goes out ~2 s after it lands.
        #[arg(long, default_value_t = 15)]
        every: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum OnOff {
    On,
    Off,
}

#[derive(Subcommand)]
pub(crate) enum MorseImport {
    /// One curl command, as a scenario of one step.
    Curl {
        /// The command, from `curl` on — quote it, or pass it after `--`.
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
        /// The document the scenario goes in.
        #[arg(long)]
        doc: String,
        /// What the scenario is called.
        #[arg(long, default_value = "imported")]
        scenario: String,
        /// The spec a host nothing names goes to.
        #[arg(long)]
        spec: Option<String>,
        /// Show what would be written, and write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// A Postman collection (v2.1): one scenario per folder.
    Postman {
        file: std::path::PathBuf,
        #[arg(long)]
        doc: String,
        /// The spec `{{baseUrl}}` stands for.
        #[arg(long)]
        spec: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// A Postman environment, into this machine's local file only.
    PostmanEnv { file: std::path::PathBuf },
}

#[derive(Subcommand)]
pub(crate) enum MorseEnv {
    /// Create or change an environment. A value given here lands in your
    /// shell history — for secrets, prefer `dit ui` or editing the file.
    Set {
        name: String,
        /// The server this environment sends to; `--server ''` clears it.
        #[arg(long)]
        server: Option<String>,
        #[arg(long = "var", value_name = "NAME=VALUE")]
        vars: Vec<String>,
        #[arg(long = "unset", value_name = "NAME")]
        unset: Vec<String>,
    },
    /// Remove an environment and its values.
    Rm { name: String },
}

#[derive(Subcommand)]
pub(crate) enum Issue {
    /// Create an issue.
    New {
        /// The title; multiple words are joined into one line.
        title: Vec<String>,
        #[arg(short, long, default_value = "task")]
        kind: Kind,
        #[arg(short, long)]
        status: Option<String>,
        #[arg(short = 'P', long)]
        priority: Option<Pri>,
        #[arg(short = 'a', long)]
        assignee: Vec<String>,
        #[arg(short, long)]
        label: Vec<String>,
        #[arg(long)]
        estimate: Option<u32>,
        #[arg(long)]
        body: Option<String>,
        /// Read the body from a file, or from stdin when `-` — how an agent
        /// writes a multi-paragraph body without shell quoting.
        #[arg(long = "body-file", value_name = "PATH|-")]
        body_file: Option<String>,
        /// Seed the body from `.dit/templates/<name>.md` instead of `--body`.
        #[arg(long)]
        template: Option<String>,
        /// The lane this issue is born into (ADR 0015).
        #[arg(long)]
        lane: Option<String>,
        /// The flow(s) this issue joins at birth (ADR 0019).
        #[arg(long = "flow")]
        flows: Vec<String>,
    },
    /// Show one issue: fields, relations both ways, AI context, body,
    /// comments, field history.
    Show { reference: String },
    /// An issue's AI context: a short text for AI sessions of what done
    /// means, what is out of scope and what to read first (ADR 0041).
    Context {
        #[command(subcommand)]
        command: IssueContextCmd,
    },
    /// The issues around one issue (ADR 0033): epic and children, what it
    /// waits on and what waits on it, what it feeds, and wiki links both
    /// ways — one hop out, or more with `--depth`.
    Related {
        reference: String,
        /// How many hops out to follow, 1 to 3.
        #[arg(long, default_value_t = 1)]
        depth: usize,
    },
    /// The dependency chain between two issues, whichever way it runs,
    /// through `blocked_by` and `fed_by` — why one waits on the other.
    Path { from: String, to: String },
    /// The open issues the most open work waits on through `blocked_by`,
    /// most first — where unblocking pays off.
    Hubs {
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Change fields, e.g. `dit issue set 01K3MA1 status=done labels=a,b`.
    Set {
        reference: String,
        /// field=value pairs; list fields take comma-separated values.
        fields: Vec<String>,
        /// Write a status the workflow does not declare (ADR 0015's escape).
        #[arg(long)]
        force: bool,
    },
    /// Add a comment, a reply with `--reply <comment ref>`, or an evidence
    /// report drafted from a template with `--template <name>`.
    Comment {
        reference: String,
        /// The comment text; multiple words are joined into one paragraph.
        text: Vec<String>,
        /// The parent comment this replies to: its id or 7-char short form.
        #[arg(long)]
        reply: Option<String>,
        /// Seed the comment from `.dit/templates/<name>.md`, edit it in
        /// $EDITOR, and post the result (refused if left untouched).
        #[arg(long)]
        template: Option<String>,
        /// Read the comment from a file, or from stdin when `-` — how an
        /// agent fills a template non-interactively, no editor involved:
        /// `--template report --body-file -`.
        #[arg(long = "body-file", value_name = "PATH|-")]
        body_file: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum IssueContextCmd {
    /// Print it, in the form `set --file` reads.
    Show { reference: String },
    /// Write all of it from a file, or from stdin when `-`: `summary:`, and
    /// the lists `acceptance:`, `out_of_scope:`, `docs:` and `code:`.
    /// A key left out is removed.
    Set {
        reference: String,
        #[arg(long = "file", value_name = "PATH|-")]
        file: String,
    },
    /// Remove it.
    Clear { reference: String },
    /// List a lane's open issues and what their AI context holds. A report:
    /// it changes nothing, and readiness does not depend on it.
    Check {
        #[arg(long)]
        lane: String,
    },
}

/// How a read prints its answer.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum OutputFormat {
    Text,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Kind {
    Task,
    Bug,
    Story,
    Spike,
    Chore,
}

impl From<Kind> for IssueKind {
    fn from(k: Kind) -> IssueKind {
        match k {
            Kind::Task => IssueKind::Task,
            Kind::Bug => IssueKind::Bug,
            Kind::Story => IssueKind::Story,
            Kind::Spike => IssueKind::Spike,
            Kind::Chore => IssueKind::Chore,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Pri {
    P0,
    P1,
    P2,
    P3,
    P4,
}

impl From<Pri> for Priority {
    fn from(p: Pri) -> Priority {
        match p {
            Pri::P0 => Priority::P0,
            Pri::P1 => Priority::P1,
            Pri::P2 => Priority::P2,
            Pri::P3 => Priority::P3,
            Pri::P4 => Priority::P4,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum Mode {
    All,
    State,
    Events,
}

#[derive(Subcommand)]
pub(crate) enum Templates {
    /// Print the template names `issue new --template` accepts.
    List,
    /// Print one template's skeleton — the read side of `edit`, for an
    /// agent filling it through `--body-file`.
    Show { name: String },
    /// Open a template in $EDITOR.
    Edit { name: String },
}

#[derive(Subcommand)]
pub(crate) enum Docs {
    /// The kinds of document a page can be made from: PRD, FSD, business
    /// flow and the rest (ADR 0031), plus the workspace's own.
    Templates,
    /// Make a page from a document template, placed by its stage:
    /// `dit docs new prd "Checkout v2"` writes docs/business/checkout-v2.md.
    New {
        /// The template id, as `dit docs templates` lists it.
        kind: String,
        /// The page's title; its file name is made from it.
        #[arg(required = true, trailing_var_arg = true)]
        title: Vec<String>,
    },
    /// Write a note pinned to what it describes (proposal Part 2): a fact
    /// with its why, pinned to a code symbol, a range of lines, or a branch
    /// — never a whole file, which would flag stale on every unrelated
    /// edit. `dit doctor` says when the pin moved. The pin is written as
    /// `symbol <root>:<path> <name>`, `lines <path> <a>-<b>` or
    /// `branch <name>`.
    Note {
        /// The note's title, quoted; the page lands at
        /// `docs/notes/<name>.md`.
        title: String,
        /// What the note is pinned to, in the fence's own form.
        #[arg(long)]
        pin: String,
        /// The note's fact and why from a file, or stdin when `-`; without
        /// it the page is seeded with `## Fact` and `## Why`.
        #[arg(long = "body-file", value_name = "PATH|-")]
        body_file: Option<String>,
    },
    /// Digest a big source into a page: `dit docs digest design.html --as
    /// checkout` writes `docs/digests/checkout.md` recording the source's
    /// content hash in a `dit-digest` fence, so `dit doctor` says when the
    /// source moved. A URL is recorded and never fetched.
    Digest {
        /// The source digested: a file, or a URL (recorded, never fetched).
        source: String,
        /// The digest's name; the page lands at `docs/digests/<name>.md`.
        #[arg(long = "as")]
        name: String,
        /// The digest text from a file, or stdin when `-`; without it the
        /// page is seeded with the sections a digest wants.
        #[arg(long = "body-file", value_name = "PATH|-")]
        body_file: Option<String>,
    },
    /// Regenerate `issues/README.md`, the human-browsable issue index.
    Build {
        /// Build the issue index README (the one target, named for the ones
        /// that follow).
        #[arg(long)]
        index: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum LayoutArg {
    Root,
    Dotdir,
}

impl From<LayoutArg> for DataLayout {
    fn from(l: LayoutArg) -> DataLayout {
        match l {
            LayoutArg::Root => DataLayout::Root,
            LayoutArg::Dotdir => DataLayout::DotDir,
        }
    }
}

//! The agent guide (ADR 0021): one canonical document and the pointers to it.

use dit_core::{Dit, DitError};
use dit_vcs::Repo;

use crate::{ai_workspace, workspace};

#[test]
fn agent_docs_write_one_document_and_point_every_agent_file_at_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = ai_workspace(tmp.path());

    // A tool file the team already uses, with a hand-written rule in it, and
    // one they do not use at all.
    std::fs::write(
        tmp.path().join("CLAUDE.md"),
        "# House rules\n\nAlways run the linter.\n",
    )
    .unwrap();

    let report = dit
        .write_agent_docs(&dit_core::AgentDocOptions::default())
        .unwrap();

    // The canonical document is written where people can review it.
    let doc = std::fs::read_to_string(tmp.path().join("docs/dit-for-agents.md")).unwrap();
    assert!(doc.contains("<!-- dit:agent-spec -->"), "{doc}");
    assert!(doc.contains(env!("CARGO_PKG_VERSION")), "stamped: {doc}");
    assert!(
        doc.contains("edit an issue file directly"),
        "the rule that matters most is stated: {doc}"
    );

    // AGENTS.md always gets a pointer; it is the cross-tool convention.
    let agents = std::fs::read_to_string(tmp.path().join("AGENTS.md")).unwrap();
    assert!(agents.contains("docs/dit-for-agents.md"), "{agents}");
    assert!(agents.contains("<!-- dit:agent-pointer -->"), "{agents}");

    // A tool file that already exists gets a pointer, and its hand-written
    // rules survive byte-for-byte.
    let claude = std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap();
    assert!(claude.contains("Always run the linter."), "{claude}");
    assert!(claude.contains("docs/dit-for-agents.md"), "{claude}");

    // A tool file that does not exist is never created.
    assert!(
        !tmp.path().join(".cursor/rules").exists(),
        "no file for a tool this team does not use"
    );
    assert!(report.pointers.iter().any(|p| p == "AGENTS.md"));
    assert!(report.pointers.iter().any(|p| p == "CLAUDE.md"));

    // Idempotent: a second run changes nothing at all.
    let before = std::fs::read_to_string(tmp.path().join("docs/dit-for-agents.md")).unwrap();
    let again = dit
        .write_agent_docs(&dit_core::AgentDocOptions::default())
        .unwrap();
    assert!(!again.changed, "a second run is a no-op: {again:?}");
    assert_eq!(
        before,
        std::fs::read_to_string(tmp.path().join("docs/dit-for-agents.md")).unwrap()
    );
}

#[test]
fn agent_docs_absorb_the_legacy_protocol_block() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = ai_workspace(tmp.path());

    // A workspace scaffolded before ADR 0021: the protocol lives inline.
    std::fs::write(
        tmp.path().join("CLAUDE.md"),
        "# Rules\n\n<!-- dit:workflow-protocol -->\n\n## DIT peer protocol\n\nold text\n\n<!-- /dit:workflow-protocol -->\n\nKeep this line.\n",
    )
    .unwrap();

    dit.write_agent_docs(&dit_core::AgentDocOptions::default())
        .unwrap();

    let claude = std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap();
    assert!(
        !claude.contains("dit:workflow-protocol"),
        "the legacy block is replaced, not left to rot: {claude}"
    );
    assert!(!claude.contains("old text"), "{claude}");
    assert!(claude.contains("docs/dit-for-agents.md"), "{claude}");
    assert!(claude.contains("Keep this line."), "{claude}");
    assert!(claude.contains("# Rules"), "{claude}");
}

#[test]
fn workflow_init_no_longer_writes_claude_md() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    dit.init_workflow(&[]).unwrap();
    assert!(
        !tmp.path().join("CLAUDE.md").exists(),
        "agent rules moved to `dit ai` (ADR 0021)"
    );
}

#[test]
fn the_agent_spec_states_the_flow_fence_grammar_and_names_no_executable() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let spec = dit.agent_spec();

    // What an agent cannot guess: the data model and the fence grammar.
    assert!(spec.contains("```dit-flow"), "{spec}");
    assert!(spec.contains("phase/"), "{spec}");
    assert!(spec.contains("fed_by"), "{spec}");
    assert!(spec.contains("blocked_by"), "{spec}");

    // I7: the spec tells a reader what to run; it never becomes a field that
    // DIT itself would run or fetch.
    for banned in ["run:", "command:", "exec:", "hook:", "url:"] {
        assert!(
            !spec.contains(banned),
            "the spec must not teach a field DIT would execute: {banned}"
        );
    }
}

#[test]
fn naming_a_tool_creates_its_file_because_naming_it_is_the_intent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = ai_workspace(tmp.path());

    let report = dit
        .write_agent_docs(&dit_core::AgentDocOptions {
            all: false,
            only: vec!["claude".into()],
        })
        .unwrap();

    // The guard against littering a repo with files for tools nobody uses
    // must not fire on a tool the caller asked for by name.
    let claude = std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap();
    assert!(claude.contains("docs/dit-for-agents.md"), "{claude}");
    assert_eq!(report.pointers, vec!["CLAUDE.md"], "{report:?}");
    // And only that one: naming claude is not naming everything.
    assert!(!tmp.path().join("AGENTS.md").exists());
    assert!(!tmp.path().join(".cursor/rules").exists());
}

#[test]
fn an_unknown_tool_is_named_rather_than_silently_doing_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = ai_workspace(tmp.path());

    let err = dit
        .write_agent_docs(&dit_core::AgentDocOptions {
            all: false,
            only: vec!["claude".into(), "emacs".into()],
        })
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("emacs"), "{message}");
    // The way out is named, not left to be guessed.
    assert!(message.contains("claude"), "{message}");
    // Nothing was written: a refused call does half of nothing.
    assert!(!tmp.path().join("CLAUDE.md").exists());
}

#[test]
fn the_agent_spec_teaches_the_flow_as_the_place_sessions_read_each_other() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let spec = dit.agent_spec();

    // The mechanism was always complete — `dit flow show` prints who holds
    // what — but the guide never said so, which left every session
    // coordinating one issue at a time with no view of the whole.
    assert!(spec.contains("dit flow show"), "{spec}");
    assert!(
        spec.contains("[alias]") && spec.contains("stale"),
        "it must say the claim holder is visible there: {spec}"
    );
    // Work outside the flow is invisible to everyone reading the flow.
    assert!(spec.contains("flows="), "{spec}");
    // The handoff is `fed_by`, precisely because it cannot block anyone.
    assert!(spec.contains("fed_by="), "{spec}");
    assert!(spec.contains("dit claim"), "{spec}");
    assert!(spec.contains("dit ready"), "{spec}");
    assert!(spec.contains("dit inbox"), "{spec}");

    // Still nothing a checkout would execute (I7).
    for banned in ["run:", "command:", "exec:", "hook:", "url:"] {
        assert!(!spec.contains(banned), "{banned} appears in the spec");
    }
}

/// `dit ai spec` names every rules file an agent must read: this workspace's
/// own, nested ones, and those of each linked code repository (read from its
/// HEAD, never checked out). A committed file is what counts — an untracked
/// draft in the working tree is nobody's rule yet.
#[test]
fn the_agent_spec_names_the_rules_files_here_and_in_linked_repos() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = tmp.path().join("backend");
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&backend).unwrap();
    std::fs::create_dir_all(&ws).unwrap();

    let code = Repo::init(&backend).unwrap();
    code.set_identity("DIT Test", "dit@test.local").unwrap();
    std::fs::create_dir_all(backend.join("services/auth")).unwrap();
    std::fs::write(backend.join("services/auth/AGENTS.md"), "# rules\n").unwrap();
    std::fs::write(backend.join("README.md"), "# backend\n").unwrap();
    code.add(".").unwrap();
    code.commit("rules").unwrap();

    let _ = workspace(&ws);
    std::fs::write(ws.join("CLAUDE.md"), "# workspace rules\n").unwrap();
    std::fs::create_dir_all(ws.join("apps/web")).unwrap();
    std::fs::write(ws.join("apps/web/CLAUDE.md"), "# web rules\n").unwrap();
    std::fs::create_dir_all(ws.join(".dit")).unwrap();
    std::fs::write(
        ws.join(".dit/config.yaml"),
        format!(
            "schema_version: 1\nlayout: root\nnumbering: local\nrepos:\n  - {{ name: backend, remote: \"{}\" }}\n",
            backend.display()
        ),
    )
    .unwrap();
    let repo = Repo::open(&ws).unwrap();
    repo.add(".").unwrap();
    repo.commit("rules and a linked repo").unwrap();
    // Untracked: in the working tree only, not yet anybody's rule.
    std::fs::write(ws.join("AGENTS.md"), "draft").unwrap();

    let dit = Dit::open(&ws).unwrap();
    let spec = dit.agent_spec();
    assert!(spec.contains("- `CLAUDE.md`\n"), "{spec}");
    assert!(spec.contains("- `apps/web/CLAUDE.md`\n"), "{spec}");
    assert!(
        spec.contains("- backend: `services/auth/AGENTS.md`\n"),
        "{spec}"
    );
    assert!(!spec.contains("README"), "only rules files are listed");
    assert!(
        !spec.contains("- `AGENTS.md`"),
        "an untracked draft is not listed"
    );
}

/// `dit ai init` in a repository that is not a DIT workspace is refused with
/// the command that makes it one. Writing a guide to a workspace that does
/// not exist left agents following rules for issues no command could create,
/// and an untracked `.dit-cache/` behind.
#[test]
fn agent_docs_refuse_a_repository_that_is_not_a_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    std::fs::write(tmp.path().join("CLAUDE.md"), "# rules\n").unwrap();
    assert!(!Dit::is_workspace(tmp.path()).unwrap());

    let err = dit
        .write_agent_docs(&dit_core::AgentDocOptions::default())
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("dit init"), "{msg}");
    assert!(msg.contains("--ai"), "{msg}");
    assert!(!tmp.path().join("docs/dit-for-agents.md").exists());
    let claude = std::fs::read_to_string(tmp.path().join("CLAUDE.md")).unwrap();
    assert_eq!(claude, "# rules\n", "nothing written before the refusal");
}

#[test]
fn the_agent_spec_teaches_finding_issues_and_walking_their_relations() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let spec = dit.agent_spec();
    for command in [
        "dit list",
        "dit issue related",
        "dit issue path",
        "dit issue hubs",
    ] {
        assert!(spec.contains(command), "the spec names `{command}`");
    }
    assert!(
        spec.contains("[[<short-ref>]]"),
        "the spec says how to link an issue"
    );

    let topic = dit.agent_topic("issues").unwrap();
    assert!(
        topic.contains("~ \""),
        "the issues topic teaches word search"
    );
    assert!(
        topic.contains("ORDER BY updated DESC LIMIT"),
        "the topic orders and limits a listing"
    );
    assert!(
        topic.contains("of <total>"),
        "the topic says a listing stops at a page"
    );
    for question in ["linked from", "waits on", "most open work"] {
        assert!(
            topic.contains(question),
            "the issues topic answers `{question}`"
        );
    }
}

/// A code repository that is not a workspace gets a pointer to the
/// workspace that tracks it (ADR 0034): in the personal CLAUDE.local.md,
/// beside whatever the person wrote, never committed.
#[test]
fn a_code_repository_is_pointed_at_its_workspace_without_a_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let dit = workspace(&ws);
    let code = tmp.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    let repo = dit_vcs::Repo::init(&code).unwrap();
    repo.set_identity("Dev", "dev@example.com").unwrap();
    std::fs::write(code.join("README.md"), "# code\n").unwrap();
    repo.add("README.md").unwrap();
    repo.commit("start").unwrap();
    std::fs::write(code.join("CLAUDE.local.md"), "# Mine\n\nKeep this.\n").unwrap();
    let head = repo.head().unwrap();

    let report = dit.point_code_repo(&code, "acme").unwrap();
    assert!(report.changed);
    assert!(
        !report.ignored,
        "nothing ignores it yet, and the report says so"
    );
    // Compared resolved: git spells a Windows root `C:/…`, canonicalize `\\?\C:\…`.
    assert_eq!(
        std::fs::canonicalize(&report.file).unwrap(),
        std::fs::canonicalize(code.join("CLAUDE.local.md")).unwrap()
    );
    let text = std::fs::read_to_string(&report.file).unwrap();
    assert!(
        text.starts_with("# Mine\n\nKeep this.\n"),
        "the person's text stays first: {text}"
    );
    for needle in [
        "`acme`",
        "dit -W acme ai spec",
        "DIT_WORKSPACE=acme",
        "dit -W acme list",
    ] {
        assert!(
            text.contains(needle),
            "the pointer names `{needle}`: {text}"
        );
    }

    let again = dit.point_code_repo(&code, "acme").unwrap();
    assert!(!again.changed, "a second run is a no-op");
    assert_eq!(std::fs::read_to_string(&again.file).unwrap(), text);

    std::fs::write(code.join(".gitignore"), "CLAUDE.local.md\n").unwrap();
    assert!(dit.point_code_repo(&code, "acme").unwrap().ignored);
    assert_eq!(
        repo.head().unwrap(),
        head,
        "nothing is committed in someone's code repo"
    );

    let refused = dit.point_code_repo(&ws, "acme");
    assert!(matches!(refused, Err(DitError::Refuse(_))), "{refused:?}");
}

/// The context page (proposal Part 2, N4.6): one budgeted read per task —
/// the issue, what it waits on, the decisions that apply, the code to read —
/// and a budget that never cuts silently: whatever it drops is named in the
/// closing line.
#[test]
fn the_context_page_reads_within_a_budget_and_names_its_cuts() {
    use crate::write_doc;
    use dit_vcs::Repo;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = crate::workspace(path);
    std::fs::create_dir_all(path.join("service")).unwrap();
    std::fs::write(
        path.join("service/export_gate.py"),
        "def run_gate():\n    return 1\n",
    )
    .unwrap();
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"service/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("the service").unwrap();
    let mut dit = dit_core::Dit::open(path).unwrap();
    dit.refresh_code().unwrap();

    // The task, waiting on an open question, naming a digest in its body.
    let question = {
        let mut tx = dit.transaction("farid").unwrap();
        let q = tx
            .create_issue(crate::draft_with("Tidy the units first?", "The answer."))
            .unwrap();
        tx.commit("create").unwrap().unwrap();
        q
    };
    let task = {
        let mut tx = dit.transaction("farid").unwrap();
        let t = tx
            .create_issue(crate::draft_with(
                "Ship the export gate",
                "Read [[docs/digests/design.md]] before touching the gate.",
            ))
            .unwrap();
        tx.set_fields(
            &t,
            dit_model::FieldPatch {
                blocked_by: Some(vec![question]),
                ..Default::default()
            },
        )
        .unwrap();
        tx.commit("create").unwrap().unwrap();
        t
    };
    let task_ref = task.short_ref().as_str().to_owned();

    // A decision that applies, linked from its own page.
    write_doc(
        &mut dit,
        "docs/decisions/gate.md",
        &format!("---\nkind: adr\ntitle: One gate per site\n---\n\nApplies to [[{task_ref}]].\n"),
    );
    write_doc(
        &mut dit,
        "docs/digests/design.md",
        "---\nkind: digest\ntitle: The gate design\n---\n\n## What it says\n",
    );

    let full = dit.ai_page("#2", 3000).unwrap();
    for expected in [
        "Ship the export gate",
        "waits on",
        "Tidy the units first?",
        "decisions that apply",
        "gate.md — One gate per site",
        "digests",
        "design.md — The gate design",
        "export_gate.py",
        "run_gate",
    ] {
        assert!(full.contains(expected), "missing `{expected}`:\n{full}");
    }
    assert!(!full.contains("cut:"), "nothing dropped at 3000:\n{full}");

    // A small budget keeps the header, cuts whole sections, and says so —
    // with the command that fits them.
    let tight = dit.ai_page("#2", 40).unwrap();
    assert!(tight.contains("Ship the export gate"), "{tight}");
    assert!(
        tight.contains("cut: run `dit ai page #2 --budget 80`"),
        "{tight}"
    );
    assert!(!tight.contains("export_gate.py"), "{tight}");
}

/// The agent lines (N4.9): each is marked `unreleased` or with the version
/// that shipped it, and only lines newer than the version asked about show.
/// A version bump renames the marks, so nothing here may depend on them.
#[test]
fn agent_lines_come_newer_than_a_version() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = crate::workspace(tmp.path());
    let lines = dit.ai_news(None).unwrap();
    assert!(!lines.is_empty(), "no guide means everything is new");
    assert!(lines.iter().any(|l| l.contains("Python")), "{lines:?}");
    assert_eq!(dit.ai_news(Some("0.0.0")).unwrap(), lines);

    let unreleased: Vec<String> = lines
        .iter()
        .filter(|l| l.starts_with("unreleased "))
        .cloned()
        .collect();
    // Nothing is marked newer than the binary that carries it, so beside
    // this version — or a future one — only unreleased lines are left.
    for since in [env!("CARGO_PKG_VERSION"), "99.0.0"] {
        assert_eq!(dit.ai_news(Some(since)).unwrap(), unreleased, "{since}");
    }
    assert!(dit.ai_news(Some("unreleased")).unwrap().is_empty());
}

/// The one agent hook DIT ships (N4.9): installs once into the personal
/// Claude settings, is idempotent, and refuses once the file is committed —
/// the team's settings are the team's.
#[test]
fn the_session_hook_installs_once_and_refuses_the_teams_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = crate::workspace(tmp.path());
    let file = tmp.path().join(".claude/settings.local.json");

    assert!(
        dit.install_agent_hook().unwrap(),
        "the first install writes"
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("dit ai brief --remember"), "{text}");
    assert!(text.contains("SessionStart"), "{text}");
    assert!(
        !dit.install_agent_hook().unwrap(),
        "the second install changes nothing"
    );

    let repo = dit_vcs::Repo::open(tmp.path()).unwrap();
    // DIT's own .gitignore keeps the personal file personal; a team that
    // commits it anyway has chosen to, and the refusal is for them.
    repo.git(&["add", "-f", ".claude/settings.local.json"])
        .unwrap();
    repo.commit("the team's settings").unwrap();
    let refused = dit.install_agent_hook().unwrap_err();
    assert!(refused.to_string().contains("committed"), "{refused}");
}

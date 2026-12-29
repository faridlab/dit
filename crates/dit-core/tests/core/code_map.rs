//! The code map (ADR 0025): who uses what, judged against the code.

use std::path::Path;

use dit_core::{Dit, ReindexMode};
use dit_vcs::Repo;

use crate::{workspace, write_doc};

/// A small TypeScript root in the workspace itself: a page importing a hook
/// through a path alias and a view through a relative path, and a barrel.
fn code_workspace(path: &Path) -> Dit {
    let _ = workspace(path);
    let files: &[(&str, &str)] = &[
        (
            "tsconfig.json",
            "{\n  // comments are allowed in tsconfig\n  \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"] } }\n}\n",
        ),
        (
            "src/crud/hooks.ts",
            "export function useThing() { return 1; }\nexport const LIMIT = 3;\n",
        ),
        (
            "src/crud/index.ts",
            "export { useThing } from \"./hooks\";\n",
        ),
        (
            "src/pages/Page.tsx",
            "import { useThing } from \"@/crud/hooks\";\nimport { View } from \"./View\";\nexport function Page() { useThing(); return <View />; }\n",
        ),
        (
            "src/pages/View.tsx",
            "export function View() { return null; }\n",
        ),
        (
            "src/pages/Other.tsx",
            "import { useThing } from \"@/crud\";\nexport function Other() { return useThing(); }\n",
        ),
        ("src/generated/Model.ts", "export type Model = { id: string };\n"),
    ];
    for (rel, text) in files {
        let p = path.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"src/**\"], generated: [\"src/generated/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a small web app").unwrap();
    Dit::open(path).unwrap()
}

/// A Vite-shaped web app: the root `tsconfig.json` holds only `references`,
/// and the `@/*` alias lives in `tsconfig.app.json` behind a block comment —
/// the layout Vite scaffolds by default. `with_aliases` drops the `paths`
/// from the app config, the shape of a map that read no alias at all.
fn vite_workspace(path: &Path, with_aliases: bool) -> Dit {
    let _ = workspace(path);
    let app = if with_aliases {
        "{\n  /* Bundler mode */\n  \"compilerOptions\": {\n    \"baseUrl\": \".\",\n    \"paths\": { \"@/*\": [\"./src/*\"] }\n  }\n}\n"
    } else {
        "{\n  /* Bundler mode */\n  \"compilerOptions\": { \"baseUrl\": \".\" }\n}\n"
    };
    let files: &[(&str, &str)] = &[
        (
            "tsconfig.json",
            "{\n  \"files\": [],\n  \"references\": [\n    { \"path\": \"./tsconfig.app.json\" },\n    { \"path\": \"./tsconfig.node.json\" }\n  ]\n}\n",
        ),
        ("tsconfig.app.json", app),
        (
            "tsconfig.node.json",
            "{\n  \"compilerOptions\": { \"baseUrl\": \".\" } }\n",
        ),
        (
            "src/hooks.ts",
            "export function useThing() { return 1; }\n",
        ),
        (
            "src/pages/Page.tsx",
            "import { useThing } from \"@/hooks\";\nexport function Page() { return useThing(); }\n",
        ),
    ];
    for (rel, text) in files {
        let p = path.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"src/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a vite web app").unwrap();
    Dit::open(path).unwrap()
}

/// An alias-shaped import that resolves as an external package is the sign
/// of an alias the map did not read: the refresh says so instead of looking
/// complete while `users` comes back empty.
#[test]
fn a_missed_alias_warns_on_the_refresh_report() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = vite_workspace(tmp.path(), false);
    let report = dit.refresh_code().unwrap();
    assert_eq!(report.unresolved, 0, "external, not unresolved: {report:?}");
    assert_eq!(report.warnings.len(), 1, "{report:?}");
    assert!(report.warnings[0].contains("@/hooks"), "{report:?}");
    assert!(
        dit.code_users("useThing").unwrap().is_empty(),
        "the import really was missed"
    );
}

/// Vite's default layout splits the tsconfig: the root file holds only
/// `references`, and the alias lives in `tsconfig.app.json` behind a block
/// comment. The map follows the references, keeps `"@/*"` intact — its `/*`
/// sits inside a string, not a comment — and so answers through `@/`.
#[test]
fn vite_solution_style_tsconfigs_still_map_their_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = vite_workspace(tmp.path(), true);
    dit.refresh_code().unwrap();

    let users = dit.code_users("useThing").unwrap();
    assert_eq!(users.len(), 1, "{users:?}");
    assert_eq!(users[0].path, "src/pages/Page.tsx");
}

/// A Python repository shaped like the ones the proposal measured: namespace
/// packages (no `__init__.py`), a `testing/` root, relative imports,
/// function-local and `TYPE_CHECKING` imports, an `__init__.py` re-export,
/// `__all__`, a star import, a stale import, and a local folder shadowed by
/// a dependency.
fn python_workspace(path: &Path) -> Dit {
    let _ = workspace(path);
    let files: &[(&str, &str)] = &[
        // The dependency that shadows the local folder lives at a depth.
        ("airbyte/requirements.txt", "airbyte==0.45.0\nhttpx==0.27\n"),
        ("airbyte/pipelines/main.py", "import pipelines.config\n"),
        // Namespace packages: acme/ holds code, no __init__ anywhere.
        (
            "acme/domain/model.py",
            "class OrderService:\n    pass\n",
        ),
        (
            "acme/domain/logic.py",
            "from acme.domain.model import OrderService\n",
        ),
        (
            "acme/application/service/gate.py",
            "__all__ = [\"run_gate\"]\ndef run_gate():\n    from acme.domain import model\n    return model\n",
        ),
        (
            "acme/application/api/router.py",
            "from acme.domain.model import OrderService\nfrom acme.domain.model.typo import Gone\nfrom acme.domain import *\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from acme.domain.logic import apply\n",
        ),
        // A regular package whose __init__ re-exports, and a relative
        // import two levels up.
        (
            "api/company/__init__.py",
            "from acme.domain.model import OrderService as OrderService\n",
        ),
        (
            "api/company/views.py",
            "from acme.domain.model import OrderService\nfrom .helpers import format_one\n",
        ),
        (
            "api/company/client.py",
            "from api.company import OrderService\n",
        ),
        ("api/company/helpers.py", "def format_one(x):\n    return x\n"),
        (
            "api/company/deep/leaf.py",
            "from ..helpers import format_one\n",
        ),
        // The second source root: a `tests/__init__.py` marks it, and tests
        // import under `tests.`.
        ("testing/tests/__init__.py", ""),
        (
            "testing/tests/common_utils_test.py",
            "def util():\n    return 1\n",
        ),
        (
            "testing/tests/other_test.py",
            "import tests.common_utils_test\nfrom tests.common_utils_test import util\n",
        ),
        // A local folder named like the installed package it shadows.
        (
            "api/shadow.py",
            "import airbyte as ab\n",
        ),
    ];
    for (rel, text) in files {
        let p = path.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: backend, include: [\"**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a python backend").unwrap();
    Dit::open(path).unwrap()
}

/// ADR 0025 milestone: Python resolves strictly — the forms are kept apart,
/// namespace packages are packages, a dependency read at any depth wins over
/// a local folder, and the refresh says which roots it used.
#[test]
fn python_imports_resolve_strictly_and_barrels_are_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = python_workspace(tmp.path());
    let report = dit.refresh_code().unwrap();
    assert_eq!(report.unresolved, 1, "the stale import: {report:?}");
    assert!(
        report.notes.iter().any(|n| n.contains("backend")
            && n.contains("\"\" (the repository)")
            && n.contains("`testing`")),
        "the roots it used are printed: {:?}",
        report.notes
    );

    // Blast radius: a direct importer, a TYPE_CHECKING one, and one through
    // the package's barrel.
    let users = dit.code_users("OrderService").unwrap();
    let paths: Vec<&str> = users.iter().map(|u| u.path.as_str()).collect();
    for expected in [
        "acme/domain/logic.py",
        "acme/application/api/router.py",
        "api/company/views.py",
        "api/company/client.py",
    ] {
        assert!(paths.contains(&expected), "{expected} missing: {users:?}");
    }
    let client = users
        .iter()
        .find(|u| u.path == "api/company/client.py")
        .expect("through the barrel");
    assert_eq!(
        client.via.as_deref(),
        Some("api/company/__init__.py"),
        "the __init__ re-export is a hop, not a user: {users:?}"
    );

    // What a file imports, resolved to files — and the second source root.
    let uses = dit.code_uses("api/company/views.py").unwrap();
    let targets: Vec<Option<&str>> = uses.imports.iter().map(|i| i.target.as_deref()).collect();
    assert!(targets.contains(&Some("acme/domain/model.py")), "{uses:?}");
    assert!(
        targets.contains(&Some("api/company/helpers.py")),
        "{uses:?}"
    );
    let tests = dit.code_uses("testing/tests/other_test.py").unwrap();
    assert!(
        tests
            .imports
            .iter()
            .any(|i| i.target.as_deref() == Some("testing/tests/common_utils_test.py")),
        "the testing root resolves `tests.` imports: {tests:?}"
    );

    // The stale import stays unresolved instead of guessing, and a star from
    // a namespace package is a package, not a file.
    let router = dit.code_uses("acme/application/api/router.py").unwrap();
    assert!(
        router
            .imports
            .iter()
            .any(|i| i.specifier == "acme.domain.model.typo:Gone" && i.target.is_none()),
        "{router:?}"
    );
    assert!(
        router
            .imports
            .iter()
            .any(|i| i.specifier == "acme.domain:*" && i.target.is_none()),
        "{router:?}"
    );
    assert!(report.packages >= 1, "{report:?}");

    // A dependency read at depth shadows the local folder.
    let shadow = dit.code_uses("api/shadow.py").unwrap();
    assert!(
        shadow
            .imports
            .iter()
            .any(|i| i.specifier == "airbyte" && i.external),
        "the installed package, not the local folder: {shadow:?}"
    );

    // The chain from a view to the model.
    let path = dit
        .code_path("api/company/views.py", "acme/domain/model.py")
        .unwrap();
    assert_eq!(
        path,
        vec!["api/company/views.py", "acme/domain/model.py"],
        "a direct import is one hop: {path:?}"
    );
}

#[test]
fn the_code_map_answers_who_uses_what_through_aliases_and_barrels() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = code_workspace(tmp.path());
    let report = dit.refresh_code().unwrap();
    assert_eq!(report.parsed, 6, "{report:?}");

    // Who uses the hook: Page imports it by alias, Other through the barrel.
    let users = dit.code_users("useThing").unwrap();
    let paths: Vec<&str> = users.iter().map(|u| u.path.as_str()).collect();
    assert!(paths.contains(&"src/pages/Page.tsx"), "{users:?}");
    assert!(
        paths.contains(&"src/pages/Other.tsx"),
        "through the barrel: {users:?}"
    );

    // Who uses the hook's file: the same two, the barrel one named with it.
    let file_users = dit.code_users("src/crud/hooks.ts").unwrap();
    let other = file_users
        .iter()
        .find(|u| u.path == "src/pages/Other.tsx")
        .expect("through the barrel");
    assert_eq!(
        other.via.as_deref(),
        Some("src/crud/index.ts"),
        "{file_users:?}"
    );
    assert!(
        file_users.iter().all(|u| u.path != "src/crud/index.ts"),
        "the barrel is a hop, not a user"
    );

    // What the page depends on, resolved to files.
    let uses = dit.code_uses("src/pages/Page.tsx").unwrap();
    let targets: Vec<Option<&str>> = uses.imports.iter().map(|i| i.target.as_deref()).collect();
    assert!(targets.contains(&Some("src/crud/hooks.ts")), "{uses:?}");
    assert!(targets.contains(&Some("src/pages/View.tsx")), "{uses:?}");
    assert!(uses.calls.iter().any(|c| c == "useThing"), "{uses:?}");

    // The chain from the page to the hook.
    let path = dit
        .code_path("src/pages/Other.tsx", "src/crud/hooks.ts")
        .unwrap();
    assert_eq!(
        path,
        vec![
            "src/pages/Other.tsx",
            "src/crud/index.ts",
            "src/crud/hooks.ts"
        ]
    );

    // Hubs: the hook file is the most depended-on.
    let hubs = dit.code_hubs(None, 3, false).unwrap();
    assert_eq!(hubs[0].path, "src/crud/hooks.ts", "{hubs:?}");

    // Generated code is marked as such.
    let model = dit.code_explain("src/generated/Model.ts").unwrap();
    assert!(model.generated, "{model:?}");

    // Unchanged files are not parsed again.
    assert_eq!(dit.refresh_code().unwrap().parsed, 0);
}

/// The cache is keyed by blob, so a fixed extractor would never reach files
/// that did not change. A different extractor version re-reads everything.
#[test]
fn a_new_extractor_version_re_reads_every_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = code_workspace(tmp.path());
    assert_eq!(dit.refresh_code().unwrap().parsed, 6);
    dit.invalidate_code_map().unwrap();
    assert_eq!(
        dit.refresh_code().unwrap().parsed,
        6,
        "an index written by another extractor is read again"
    );
    assert_eq!(dit.refresh_code().unwrap().parsed, 0);
}

/// ADR 0025 milestone 2: a map entry is judged against the code on every
/// refresh. Unconfirmed until someone confirms it; broken the moment a path
/// it names matches nothing; stale once a file it points at changes after
/// the pin — and only a person moves the pin.
#[test]
fn map_entries_are_judged_against_the_code_and_confirmed_by_a_person() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = code_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/code/map.md",
        "# Where things live\n\n```dit-map\nmap: web\nentries:\n  - task: Use the shared hook\n    example: \"web:src/crud/hooks.ts\"\n    change: [ \"web:src/pages/\" ]\n    never: [ \"web:src/generated/**\" ]\n  - task: A retired pattern\n    example: \"web:src/legacy/Old.tsx\"\n```\n",
    );
    dit.reindex(ReindexMode::State).unwrap();
    dit.refresh_code().unwrap();

    let entries = dit.code_map_report().unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[0].health, dit_core::MapHealth::Unconfirmed);
    assert!(
        matches!(&entries[1].health, dit_core::MapHealth::Broken { reasons } if reasons[0].contains("src/legacy/Old.tsx")),
        "{entries:?}"
    );

    // A map with a broken entry cannot be confirmed: the pin would claim it holds.
    let refused = dit.code_map_confirm("web", "farid").unwrap_err();
    assert!(
        refused.to_string().contains("A retired pattern"),
        "{refused}"
    );
    write_doc(
        &mut dit,
        "docs/code/map.md",
        "# Where things live\n\n```dit-map\nmap: web\nentries:\n  - task: Use the shared hook\n    example: \"web:src/crud/hooks.ts\"\n    change: [ \"web:src/pages/\" ]\n    never: [ \"web:src/generated/**\" ]\n```\n",
    );
    dit.reindex(ReindexMode::State).unwrap();
    dit.refresh_code().unwrap();

    let pinned = dit.code_map_confirm("web", "farid").unwrap();
    assert_eq!(pinned.len(), 1, "one root pinned: {pinned:?}");
    dit.reindex(ReindexMode::State).unwrap();
    dit.refresh_code().unwrap();
    assert_eq!(
        dit.code_map_report().unwrap()[0].health,
        dit_core::MapHealth::Holds
    );

    // The example is rewritten after the pin: the entry is stale.
    std::fs::write(
        tmp.path().join("src/crud/hooks.ts"),
        "export function useThing() { return 2; }\n",
    )
    .unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(".").unwrap();
    repo.commit("rework the hook").unwrap();
    dit.reindex(ReindexMode::State).unwrap();
    dit.refresh_code().unwrap();
    assert_eq!(
        dit.code_map_report().unwrap()[0].health,
        dit_core::MapHealth::Stale { commits: 1 }
    );
}

/// ADR 0025 milestone 3: Kotlin resolves by declaration, a same-package use
/// is an edge although nothing imports it, and path literals are read
/// against the registered specs — a call, an orphan, or too generic to name.
#[test]
fn kotlin_resolves_by_declaration_and_literals_meet_the_spec() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = workspace(path);
    let files: &[(&str, &str)] = &[
        (
            "app/data/Repo.kt",
            "package com.acme.data\n\nclass Repo\n\nobject Routes {\n    const val BASE = \"api/v1/users\"\n}\n",
        ),
        (
            "app/data/Helper.kt",
            "package com.acme.data\n\nfun helper(r: Repo) = r\n",
        ),
        (
            "app/ui/Screen.kt",
            "package com.acme.ui\n\nimport com.acme.data.Repo\nimport kotlinx.coroutines.launch\n\nclass Screen(val repo: Repo) {\n    fun open(id: String) = get(\"${Routes.BASE}/$id\")\n}\n",
        ),
        (
            "web/api.ts",
            "const P = \"api/v1/users\";\nexport const U = {\n  one: (id: string) => `${P}/${id}`,\n  gone: \"api/v1/teams/x/y\",\n  any: (a: string, b: string) => `api/${a}/${b}`,\n};\n",
        ),
        (
            "api/openapi.yaml",
            "openapi: 3.0.3\npaths:\n  /api/v1/users:\n    get:\n      operationId: listUsers\n  /api/v1/users/{id}:\n    get:\n      operationId: getUser\n  /api/v1/users/bulk:\n    post:\n      operationId: bulkUsers\n",
        ),
    ];
    for (rel, text) in files {
        let p = path.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\nspecs:\n  - { id: users, path: api/openapi.yaml }\ncode:\n  - { id: app, include: [\"app/**\"] }\n  - { id: web, include: [\"web/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a kotlin client and a web client").unwrap();
    let mut dit = Dit::open(path).unwrap();
    dit.reindex(ReindexMode::State).unwrap();
    let report = dit.refresh_code().unwrap();
    assert_eq!(
        report.unresolved, 0,
        "a library import is external: {report:?}"
    );

    // The explicit import, and the same-package type use nobody imported.
    let users: Vec<String> = dit
        .code_users("Repo")
        .unwrap()
        .into_iter()
        .map(|u| u.path)
        .collect();
    assert!(users.contains(&"app/ui/Screen.kt".to_owned()), "{users:?}");
    assert!(
        users.contains(&"app/data/Helper.kt".to_owned()),
        "{users:?}"
    );

    let api = dit.code_api().unwrap();
    let call = |resolved: &str| api.calls.iter().find(|c| c.resolved == resolved);
    // A constant from the file, and one from an object in another file.
    let web = call("api/v1/users/${id}").expect("the web literal, constant put back");
    let ops: Vec<&str> = web
        .operations
        .iter()
        .map(|o| o.operation_id.as_str())
        .collect();
    assert_eq!(ops, ["getUser"], "the closest fit only, not /bulk");
    assert!(
        api.calls
            .iter()
            .any(|c| c.root == "app" && c.resolved == "api/v1/users/${id}"),
        "the Kotlin literal through Routes.BASE: {api:?}"
    );
    let orphans: Vec<&str> = api.orphans().map(|c| c.resolved.as_str()).collect();
    assert_eq!(orphans, ["api/v1/teams/x/y"]);
    assert_eq!(api.generic, 1, "api/${{a}}/${{b}} names no one path");
    assert!(api.unproven().iter().any(|o| o.operation_id == "getUser"));

    // The focus view carries the same calls, for the one file in focus.
    let focus = dit.code_neighbourhood("web/api.ts").unwrap();
    let calls: Vec<(&str, usize)> = focus
        .api_calls
        .iter()
        .map(|c| (c.resolved.as_str(), c.operations.len()))
        .collect();
    assert!(calls.contains(&("api/v1/users/${id}", 1)), "{calls:?}");
    assert!(
        calls.contains(&("api/v1/teams/x/y", 0)),
        "the orphan too: {calls:?}"
    );
}

/// A repository that is not a DIT workspace maps itself: no config, the index
/// under `.dit/code/` where a person can find it, and nothing in it ever
/// reaches a commit — the directory ignores itself.
#[test]
fn any_repository_maps_itself_under_dit_code_without_committing_it() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let repo = Repo::init(path).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    let files: &[(&str, &str)] = &[
        (
            "src/hooks.ts",
            "export function useThing() { return 1; }\n",
        ),
        (
            "src/Page.tsx",
            "import { useThing } from \"./hooks\";\nexport function Page() { return useThing(); }\n",
        ),
        (
            "src/client.ts",
            "// Code generated by a tool. DO NOT EDIT.\nexport const base = 1;\n",
        ),
    ];
    for (rel, text) in files {
        let p = path.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    repo.add(".").unwrap();
    repo.commit("a repository with no DIT in it").unwrap();

    let mut dit = Dit::open_code(path).unwrap();
    let report = dit.refresh_code().unwrap();
    assert_eq!(report.parsed, 3, "{report:?}");
    assert!(path.join(".dit/code/index.sqlite").exists());
    assert!(path.join(".dit/code/.gitignore").exists());
    assert!(
        !Dit::is_workspace(path).unwrap(),
        "mapping a repository does not make it a workspace"
    );

    let users = dit.code_users("useThing").unwrap();
    assert_eq!(users.len(), 1, "{users:?}");
    assert_eq!(users[0].path, "src/Page.tsx");
    assert!(
        dit.code_explain("src/client.ts").unwrap().generated,
        "by its header"
    );

    // Nothing to commit: the map ignores itself.
    assert!(
        repo.is_clean().unwrap(),
        "the map must never show as a change"
    );
}

/// A blob read once is never parsed again, whatever path or branch brings it
/// back: switching away and back costs a cache read, not a parse.
#[test]
fn a_blob_seen_before_comes_from_the_cache_not_the_parser() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = code_workspace(tmp.path());
    assert_eq!(dit.refresh_code().unwrap().parsed, 6);
    let repo = Repo::open(tmp.path()).unwrap();
    let hooks = tmp.path().join("src/crud/hooks.ts");
    let before = std::fs::read_to_string(&hooks).unwrap();

    // Away: a new blob is parsed.
    std::fs::write(&hooks, "export function useThing() { return 2; }\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("change the hook").unwrap();
    let away = dit.refresh_code().unwrap();
    assert_eq!((away.parsed, away.reused), (1, 0), "{away:?}");

    // Back: the old blob returns, and nothing is parsed.
    std::fs::write(&hooks, &before).unwrap();
    repo.add(".").unwrap();
    repo.commit("back to the first hook").unwrap();
    let back = dit.refresh_code().unwrap();
    assert_eq!((back.parsed, back.reused), (0, 1), "{back:?}");
    let users = dit.code_users("useThing").unwrap();
    assert!(
        users.iter().any(|u| u.path == "src/pages/Page.tsx"),
        "{users:?}"
    );
}

/// A root pinned to a ref maps that ref, whatever the checkout has on HEAD —
/// a linked repository someone switched to a feature branch does not move
/// the map.
#[test]
fn a_root_pinned_to_a_ref_maps_that_ref_not_the_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = code_workspace(tmp.path());
    let repo = Repo::open(tmp.path()).unwrap();
    repo.git(&["branch", "stable"]).unwrap();
    // HEAD moves on: a new page importing the hook.
    std::fs::write(
        tmp.path().join("src/pages/New.tsx"),
        "import { useThing } from \"@/crud/hooks\";\nexport const New = () => useThing();\n",
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("a new page on HEAD").unwrap();
    std::fs::write(
        tmp.path().join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"src/**\"], ref: stable }\n",
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("pin the map to stable").unwrap();
    let mut dit = {
        drop(dit);
        Dit::open(tmp.path()).unwrap()
    };
    dit.refresh_code().unwrap();
    let users: Vec<String> = dit
        .code_users("useThing")
        .unwrap()
        .into_iter()
        .map(|u| u.path)
        .collect();
    assert!(
        users.contains(&"src/pages/Page.tsx".to_owned()),
        "{users:?}"
    );
    assert!(
        !users.contains(&"src/pages/New.tsx".to_owned()),
        "HEAD's new page is not on stable: {users:?}"
    );
}

/// The background refresh is opt-in and polite: it goes in as one marked
/// block after an existing hook's shebang, comes back out leaving the hook as
/// it was, and refuses when the hooks are committed files.
#[test]
fn code_hooks_install_beside_existing_ones_and_refuse_committed_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let repo = Repo::init(path).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    let mine = "#!/bin/sh\necho mine\nexit 0\n";
    let hook = path.join(".git/hooks/post-merge");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, mine).unwrap();

    let installed = dit_core::code::install_code_hooks(path).unwrap();
    assert_eq!(installed.len(), 4, "{installed:?}");
    let with = std::fs::read_to_string(&hook).unwrap();
    assert!(with.starts_with("#!/bin/sh\n# >>> dit code map"), "{with}");
    assert!(
        with.ends_with("echo mine\nexit 0\n"),
        "the hook keeps what it had"
    );
    assert!(
        dit_core::code::install_code_hooks(path).unwrap().is_empty(),
        "installing twice changes nothing"
    );

    dit_core::code::uninstall_code_hooks(path).unwrap();
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), mine);
    assert!(
        !path.join(".git/hooks/post-commit").exists(),
        "a hook that held only the block is gone"
    );

    // A hook manager's committed hooks directory is the team's, not ours.
    std::fs::create_dir_all(path.join(".husky")).unwrap();
    std::fs::write(path.join(".husky/post-merge"), mine).unwrap();
    repo.add(".").unwrap();
    repo.commit("a hook manager").unwrap();
    repo.git(&["config", "core.hooksPath", ".husky"]).unwrap();
    let refused = dit_core::code::install_code_hooks(path).unwrap_err();
    assert!(refused.to_string().contains("committed"), "{refused}");
}

/// The map's picture is drawn one folder at a time: subfolders and files as
/// units, imports between them counted, imports across the edge kept as
/// inbound and outbound — and a file in focus with both of its sides.
#[test]
fn the_code_map_is_drawn_one_folder_at_a_time_and_one_file_in_focus() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = code_workspace(tmp.path());
    dit.refresh_code().unwrap();

    let top = dit.code_overview("web", "src").unwrap();
    let units: Vec<(&str, bool, usize)> = top
        .units
        .iter()
        .map(|u| (u.path.as_str(), u.folder, u.files))
        .collect();
    assert_eq!(
        units,
        [
            ("src/crud", true, 2),
            ("src/generated", true, 1),
            ("src/pages", true, 3)
        ]
    );
    let edge = top
        .edges
        .iter()
        .find(|e| e.from == "src/pages" && e.to == "src/crud")
        .expect("pages import crud");
    assert_eq!(edge.imports, 2, "Page → hooks and Other → the barrel");
    assert_eq!(top.units[1].generated, 1);

    let pages = dit.code_overview("web", "src/pages").unwrap();
    let page = pages
        .units
        .iter()
        .find(|u| u.path == "src/pages/Page.tsx")
        .unwrap();
    assert!(!page.folder);
    assert_eq!(page.outbound, 1, "its import of the hook leaves the folder");
    assert!(pages
        .edges
        .iter()
        .any(|e| e.from == "src/pages/Page.tsx" && e.to == "src/pages/View.tsx"));

    // The whole root at once, edges by index.
    let all = dit.code_graph("web").unwrap();
    assert_eq!(all.files.len(), 6);
    let idx = |p: &str| all.files.iter().position(|f| f.0 == p).unwrap() as u32;
    assert!(all
        .edges
        .contains(&(idx("src/pages/Page.tsx"), idx("src/crud/hooks.ts"))));
    let hooks = &all.files[idx("src/crud/hooks.ts") as usize];
    assert_eq!(hooks.3, 2, "Page and the barrel import it: {hooks:?}");
    assert!(all.files[idx("src/generated/Model.ts") as usize].1);

    let focus = dit.code_neighbourhood("src/crud/hooks.ts").unwrap();
    let users: Vec<(&str, Option<&str>)> = focus
        .users
        .iter()
        .map(|u| (u.path.as_str(), u.via.as_deref()))
        .collect();
    assert!(users.contains(&("src/pages/Page.tsx", None)), "{users:?}");
    assert!(
        users.contains(&("src/pages/Other.tsx", Some("src/crud/index.ts"))),
        "{users:?}"
    );
    assert!(focus.defines.contains(&"useThing".to_owned()));
    let page = dit.code_neighbourhood("src/pages/Page.tsx").unwrap();
    let uses: Vec<&str> = page.uses.iter().map(|u| u.path.as_str()).collect();
    assert_eq!(uses, ["src/crud/hooks.ts", "src/pages/View.tsx"]);
}

/// On a team server (ADR 0037) the repository's own config cannot point the
/// server at another checkout on its disk: `repos:` is content anyone with
/// push access writes, and a linked path would let the code map read
/// whatever git repository the server happens to hold.
#[test]
fn a_confined_workspace_reads_no_linked_checkout_from_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let other = tmp.path().join("server-secret");
    std::fs::create_dir_all(other.join("src")).unwrap();
    std::fs::write(
        other.join("src/secret.ts"),
        "export const KEY = \"hunter2\";\n",
    )
    .unwrap();
    let other_repo = Repo::init(&other).unwrap();
    other_repo.set_identity("Ops", "ops@test.local").unwrap();
    other_repo.add(".").unwrap();
    other_repo.commit("not the team's").unwrap();

    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    drop(workspace(&ws));
    std::fs::create_dir_all(ws.join(".dit")).unwrap();
    std::fs::write(
        ws.join(".dit/config.yaml"),
        format!(
            "schema_version: 1\nlayout: root\nnumbering: local\nrepos:\n  - {{ name: other, remote: \"{}\" }}\ncode:\n  - {{ id: other, repo: other }}\n",
            other.display()
        ),
    )
    .unwrap();
    let repo = Repo::open(&ws).unwrap();
    repo.add(".").unwrap();
    repo.commit("point at another checkout").unwrap();

    // On a person's own machine, a linked checkout is the point.
    let mut open = Dit::open(&ws).unwrap();
    let report = open.refresh_code().unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert!(open
        .code_overview("other", "")
        .unwrap()
        .units
        .iter()
        .any(|u| u.files > 0));

    let mut confined = Dit::open(&ws).unwrap();
    confined.confine().unwrap();
    let report = confined.refresh_code().unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("team server")),
        "{:?}",
        report.problems
    );
    let read = confined.code_overview("other", "");
    assert!(
        read.map(|o| o.units.iter().all(|u| u.files == 0))
            .unwrap_or(true),
        "the confined workspace read the other checkout"
    );
}

/// The same for a Morse spec: a confined workspace neither reads a linked
/// checkout's document nor keeps what an unconfined reindex stored from it.
#[test]
fn a_confined_workspace_reads_no_spec_from_a_linked_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let other = tmp.path().join("service");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(
        other.join("openapi.yaml"),
        "openapi: 3.0.0\ninfo: { title: Internal, version: \"1\" }\npaths:\n  /secrets:\n    get: { operationId: listSecrets }\n",
    )
    .unwrap();
    let other_repo = Repo::init(&other).unwrap();
    other_repo.set_identity("Ops", "ops@test.local").unwrap();
    other_repo.add(".").unwrap();
    other_repo.commit("a service's document").unwrap();

    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    drop(workspace(&ws));
    std::fs::create_dir_all(ws.join(".dit")).unwrap();
    std::fs::write(
        ws.join(".dit/config.yaml"),
        format!(
            "schema_version: 1\nlayout: root\nnumbering: local\nrepos:\n  - {{ name: service, remote: \"{}\" }}\nspecs:\n  - {{ id: svc, repo: service, path: openapi.yaml }}\n",
            other.display()
        ),
    )
    .unwrap();
    let repo = Repo::open(&ws).unwrap();
    repo.add(".").unwrap();
    repo.commit("link a spec").unwrap();

    let mut open = Dit::open(&ws).unwrap();
    open.reindex(dit_core::ReindexMode::All).unwrap();
    let spec = open.morse_report().unwrap().specs.remove(0);
    assert_eq!(
        spec.operations.len(),
        1,
        "unconfined, the linked spec is read"
    );

    let mut confined = Dit::open(&ws).unwrap();
    confined.confine().unwrap();
    let spec = confined.morse_report().unwrap().specs.remove(0);
    assert!(spec.operations.is_empty(), "{spec:?}");
    assert!(
        spec.problem
            .as_deref()
            .is_some_and(|p| p.contains("team server")),
        "{spec:?}"
    );

    // A full reindex — what a team server's sync loop runs after a pull —
    // stays confined.
    confined.reindex(dit_core::ReindexMode::All).unwrap();
    let spec = confined.morse_report().unwrap().specs.remove(0);
    assert!(spec.operations.is_empty(), "{spec:?}");
}

/// Proposal M4: a FastAPI route is a declared operation — the decorator's
/// path with the router's own prefix in front — read against the registered
/// specs. A route no spec describes is an orphan; an operation no route or
/// literal serves is handlerless.
#[test]
fn fastapi_routes_meet_the_spec() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = workspace(path);
    std::fs::create_dir_all(path.join("api/jobs")).unwrap();
    let files: &[(&str, &str)] = &[
        (
            "api/jobs/router.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/api/v1/jobs\")\n\n@router.get(\"/{job_id}/assets\")\ndef list_assets(job_id: str):\n    pass\n\n@router.post(\"/internal/secret\")\ndef secret():\n    pass\n",
        ),
        (
            "api/openapi.yaml",
            "openapi: 3.0.3\npaths:\n  /api/v1/jobs/{job_id}/assets:\n    get:\n      operationId: listJobAssets\n  /api/v1/jobs/export:\n    post:\n      operationId: exportJobs\n",
        ),
    ];
    for (rel, text) in files {
        std::fs::write(path.join(rel), text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\nspecs:\n  - { id: jobs, path: api/openapi.yaml }\ncode:\n  - { id: backend, include: [\"api/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a fastapi service").unwrap();
    let mut dit = Dit::open(path).unwrap();
    dit.reindex(ReindexMode::All).unwrap();
    dit.refresh_code().unwrap();

    let api = dit.code_api().unwrap();
    let served = api
        .calls
        .iter()
        .find(|c| c.resolved == "/api/v1/jobs/{job_id}/assets")
        .expect("the declared route is a call");
    assert!(
        served
            .operations
            .iter()
            .any(|o| o.operation_id == "listJobAssets"),
        "{served:?}"
    );
    let orphans: Vec<&str> = api.orphans().map(|c| c.resolved.as_str()).collect();
    assert!(
        orphans.contains(&"/api/v1/jobs/internal/secret"),
        "a route no spec describes: {orphans:?}"
    );
    assert!(
        api.handlerless
            .iter()
            .any(|o| o.operation_id == "exportJobs"),
        "the spec promises, nothing serves: {:?}",
        api.handlerless
    );
}

/// Proposal M5: a Flutter package maps — `package:<pubspec name>/…` resolves
/// into `lib/…`, other packages and `dart:` are external, a part and its
/// owner are one library linked both ways, and the codegen suffixes mark
/// their files generated.
#[test]
fn a_flutter_package_maps_with_parts_and_generated_files() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = workspace(path);
    std::fs::create_dir_all(path.join("lib/core")).unwrap();
    let files: &[(&str, &str)] = &[
        ("pubspec.yaml", "name: acme\n"),
        (
            "lib/main.dart",
            "import 'package:acme/core/x.dart';\nimport 'package:flutter/material.dart';\nimport 'dart:async';\npart 'main.g.dart';\n\nclass App {\n  final User u = User();\n}\n",
        ),
        ("lib/core/x.dart", "class User {}\n"),
        (
            "lib/main.g.dart",
            "part of 'main.dart';\n\nclass _Generated {}\n",
        ),
    ];
    for (rel, text) in files {
        std::fs::write(path.join(rel), text).unwrap();
    }
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: app, include: [\"lib/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a flutter package").unwrap();
    let mut dit = Dit::open(path).unwrap();
    let report = dit.refresh_code().unwrap();
    assert_eq!(report.unresolved, 0, "{report:?}");

    // Who uses User: main.dart, through the package: import.
    let users = dit.code_users("User").unwrap();
    assert_eq!(users.len(), 1, "{users:?}");
    assert_eq!(users[0].path, "lib/main.dart");

    // The part is the same library: both directions are edges.
    let uses = dit.code_uses("lib/main.dart").unwrap();
    let targets: Vec<&str> = uses
        .imports
        .iter()
        .filter_map(|i| i.target.as_deref())
        .collect();
    assert!(targets.contains(&"lib/main.g.dart"), "{uses:?}");
    let part = dit.code_uses("lib/main.g.dart").unwrap();
    assert!(
        part.imports
            .iter()
            .any(|i| i.target.as_deref() == Some("lib/main.dart")),
        "part of links back: {part:?}"
    );

    // Codegen suffixes are generated, beside any header or config glob.
    assert!(dit.code_explain("lib/main.g.dart").unwrap().generated);
}

/// Two roots can hold the same path with the same name in it. Their order
/// came out of a hash map, so an answer could change between two runs.
#[test]
fn equal_matches_in_two_roots_keep_one_order() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    std::fs::write(tmp.path().join("gate.ts"), "export function runGate() {}\n").unwrap();
    std::fs::create_dir_all(tmp.path().join(".dit")).unwrap();
    std::fs::write(
        tmp.path().join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: b, include: [\"gate.ts\"] }\n  - { id: a, include: [\"gate.ts\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(".").unwrap();
    repo.commit("two roots, one file").unwrap();
    let mut dit = Dit::open(tmp.path()).unwrap();
    dit.refresh_code().unwrap();

    for _ in 0..20 {
        let roots: Vec<String> = dit
            .code_where("gate", 5)
            .unwrap()
            .into_iter()
            .map(|m| m.root)
            .collect();
        assert_eq!(roots, ["a", "b"]);
    }
}

# Architecture decision records

Each record states one decision, the options weighed against it, and why it won. A record is never
edited to change its decision; a new record supersedes it. Start a new one from
[`0000-template.md`](0000-template.md) — `ARCHITECTURE.md` §7 says when one is required.

## Storage and the file format

| ADR | Decision |
| --- | --- |
| [0001](0001-crockford-base32-in-dit-model.md) | Crockford base32 is implemented in `dit-model` instead of depending on `ulid` |
| [0005](0005-hybrid-data-root.md) | Content at the tree root, machinery in `.dit/` |
| [0006](0006-readme-body-filename.md) | `README.md` is the body file of an issue or a doc page |
| [0007](0007-issue-number-frontmatter.md) | Human-friendly issue numbers live in frontmatter, never in folder names |
| [0009](0009-number-backfill.md) | `dit renumber` backfills numbers append-only |
| [0018](0018-reference-resolution-ambiguity.md) | A reference matching several issues is refused, never silently resolved |
| [0026](0026-image-attachments-in-plain-git.md) | Images are attachments in plain git beside their page |

## Indexing, history and generated output

| ADR | Decision |
| --- | --- |
| [0008](0008-generated-index-readme.md) | CI-generated index READMEs — the one place Principle 3 yields |
| [0010](0010-doc-editor-api.md) | The doc editor reads pages from the file tree; issue reads stay index-only |
| [0014](0014-release-read-model.md) | The release read model ships ahead of the verification engine |
| [0017](0017-external-write-visibility-watcher.md) | A file watcher in `dit-core` makes writes by other processes visible |

## The editor and documents

| ADR | Decision |
| --- | --- |
| [0011](0011-editor-wasm-bridge.md) | The rich editor serializes through Rust compiled to WASM |
| [0012](0012-diagram-blocks-store-svg-text.md) | Diagrams are SVG source in a `dit-diagram` fence, rendered sanitized |
| [0013](0013-mermaid-fences-render-lazily.md) | `mermaid` fences render through a lazily loaded renderer |
| [0031](0031-document-templates-for-the-delivery-lifecycle.md) | Eleven document templates, overridable per workspace, placed by stage |

## Coordination and flows

| ADR | Decision |
| --- | --- |
| [0015](0015-lanes-claims-derived-readiness.md) | Lanes, claims and derived readiness for parallel actors |
| [0016](0016-merge-policy-for-coordination-fields.md) | Divergent claims conflict; dependencies merge as a union |
| [0019](0019-flows-many-to-many-orchestration.md) | Flows: many-to-many membership, `blocked_by` as the diagram's edges |
| [0020](0020-authored-flow-shape-phases-groups-non-gating-edges.md) | The authored flow shape lives in a document fence |
| [0024](0024-proven-seams-gate-readiness.md) | A seam's proof is per environment, and readiness reads it |
| [0036](0036-many-machines-sync-loop-arrivals-and-dit-wait.md) | Many machines: a background sync loop carries the commits; `dit wait` and browser notifications wake whoever waits |

## Morse — API scenarios

| ADR | Decision |
| --- | --- |
| [0022](0022-morse-api-scenarios-declarative-never-auto-fired.md) | Scenarios live in the repository, stay declarative, and are never fired automatically |
| [0023](0023-morse-workbench-send-one-operation-edit-the-fence.md) | The workbench may send one operation and edits the fence |
| [0027](0027-morse-authoring-envs-new-requests-imports-bodies.md) | Environments, new requests, imports and request bodies |

## The code map, issue relations and AI agents

| ADR | Decision |
| --- | --- |
| [0021](0021-dit-ai-one-canonical-agent-document.md) | One canonical agent document, thin pointers, the spec printed by the binary |
| [0025](0025-code-map-derived-graph-and-pinned-intent.md) | The import graph is derived into the index; the intent behind it is authored |
| [0033](0033-issue-relations-backlinks-and-the-dependency-graph.md) | Issue relations: indexed backlinks, a neighbourhood, and a dependency graph agents can walk |
| [0034](0034-pointing-a-code-repository-at-its-workspace.md) | `dit -W <name> ai init` in a code repository points its agents at the workspace, in the personal `CLAUDE.local.md` |
| [0035](0035-releases-from-a-public-repository-source-private.md) | Release binaries come from the public repository `faridlab/dit`; the source repository is private. *Superseded by 0044* |
| [0044](0044-the-source-is-public-in-the-release-repository.md) | The source is public in `faridlab/dit`, beside the releases, and developed there |
| [0045](0045-the-public-history-is-complete.md) | `faridlab/dit` carries the full development history |

## Delivery, installing and the UI

| ADR | Decision |
| --- | --- |
| [0002](0002-monorepo-until-schema-freeze.md) | One repository until the schema freeze |
| [0003](0003-react-ui-stack.md) | Radix primitives + Tailwind, not a component library |
| [0004](0004-staged-open-sourcing.md) | Publish the design first, open the source at v0.2 |
| [0028](0028-many-workspaces-one-server.md) | One server serves every workspace at `/w/<name>/` |
| [0029](0029-menu-bar-app-and-homebrew-tap.md) | A macOS menu bar app, shipped from our own Homebrew tap |
| [0037](0037-team-server-on-a-vps.md) | A team server on a VPS: invite links and passwords, every write attributed to its person, git synced to the forge |
| [0040](0040-a-team-server-holds-colliding-changes-on-a-branch.md) | A team server never stays stopped in a rebase: it holds colliding changes on a `dit-held/…` branch for a developer to merge |
| [0042](0042-read-keys-for-ai-clients.md) | *Proposed, not built:* read-only keys for AI clients that cannot keep a clone |
| [0030](0030-choosing-a-folder-with-the-systems-own-dialog.md) | The browser chooses a folder through the system's own dialog |
| [0032](0032-the-menu-bar-app-shows-its-version-and-updates-itself.md) | The menu bar app shows its version and updates through Homebrew |
| [0038](0038-repairing-duplicated-numbers.md) | Duplicated numbers are repaired by `dit renumber --duplicates`; the oldest holder keeps each |
| [0039](0039-structured-issue-context.md) | The context page (`dit ai page`) is one projection with a versioned JSON form, typed locators and a stated revision |
| [0043](0043-the-context-page-shows-whole-comments.md) | The context page shows whole comments when the budget has room |
| [0041](0041-an-issue-may-carry-an-authored-ai-context.md) | An issue may carry an authored AI context: one optional `ai_context` block in its frontmatter, five fields, whole-block conflicts |

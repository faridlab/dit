// The only module allowed to call fetch. Every endpoint of the server lives
// here as a typed function, so components never touch URLs or headers and a
// wire-format change is a one-file change.

import { getToken } from "./auth";
import { workspaceBase } from "./workspace";
import { targetQuery, type AttachTarget } from "./attachments";
import type {
  AttachedDto,
  BoardDto,
  CodeGraphDto,
  CodeNeighbourhoodDto,
  CodeOverviewDto,
  CodeRootsDto,
  CommentDto,
  DocBodyDto,
  DocTemplateDto,
  DocEntryDto,
  ActivityPageDto,
  ArrivalsDto,
  ActivitySummaryDto,
  FieldEventDto,
  FieldPatch,
  IssueDto,
  IssueListDto,
  IssueRelatedDto,
  MorseCreateDto,
  MorseEnvsDto,
  MorseReportDto,
  MorseRunDto,
  MorseScenarioDetailDto,
  MorseScenarioEditDto,
  MorseRegisterSpecDto,
  MorseImportDto,
  MorseImportPreviewDto,
  MorseImportedDto,
  MorseEnvImportedDto,
  MorseInlineRequestDto,
  MorseEnvSetDto,
  MorseSendDto,
  MorseStepDto,
  NewIssueInput,
  SchemaDto,
  SetSettingsInput,
  SettingsDto,
  StatusInfo,
  ReleaseDto,
  ReleasePatchInput,
  FlowBoardDto,
  FlowSummaryDto,
  FolderChosenDto,
  FolderPurpose,
  WorkspaceAddedDto,
  WorkspaceCommentDto,
  WorkspacesDto,
} from "./types";

export class ApiError extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

/** A request to this page's workspace: `/w/<name>/api/…` on a server that
 *  serves several (ADR 0028), `/api/…` on one that serves a single one. */
function request<T>(path: string, init?: RequestInit): Promise<T> {
  return send<T>(workspaceBase() + path, init);
}

async function send<T>(path: string, init?: RequestInit): Promise<T> {
  const token = getToken();
  const headers: Record<string, string> = {};
  if (token) headers.Authorization = `Bearer ${token}`;
  const hasBody = init?.body !== undefined && init.body !== null;
  // Every body here is JSON text except an attachment upload's bytes.
  if (hasBody) headers["Content-Type"] = typeof init?.body === "string" ? "application/json" : "application/octet-stream";

  let res: Response;
  try {
    res = await fetch(path, { ...init, headers });
  } catch (cause) {
    // Network refusal: server not running, or the tab lost the connection.
    // Throwing a plain message keeps every error path a string for the UI.
    throw new ApiError(
      cause instanceof Error ? `Network error: ${cause.message}` : "Network error",
      0,
    );
  }

  if (!res.ok) {
    // The server's error contract is a JSON body { error: "human-readable" }.
    let message = `Request failed (${res.status})`;
    try {
      const body = (await res.json()) as { error?: unknown };
      if (typeof body.error === "string" && body.error.length > 0) message = body.error;
    } catch {
      // Non-JSON error body — keep the generic message.
    }
    throw new ApiError(message, res.status);
  }

  // A 204 says "done, nothing to say" — DELETE is the only caller today.
  if (res.status === 204) return undefined as T;

  return (await res.json()) as T;
}

// ---------------------------------------------------------------- endpoints

export function getStatus(): Promise<StatusInfo> {
  return request<StatusInfo>("/api/status");
}

export function getSchema(): Promise<SchemaDto> {
  return request<SchemaDto>("/api/schema");
}

export interface IssueListParams {
  q?: string;
  limit?: number;
  offset?: number;
}

export function listIssues(params: IssueListParams = {}): Promise<IssueListDto> {
  const search = new URLSearchParams();
  if (params.q) search.set("q", params.q);
  if (params.limit !== undefined) search.set("limit", String(params.limit));
  if (params.offset !== undefined) search.set("offset", String(params.offset));
  const qs = search.toString();
  return request<IssueListDto>(`/api/issues${qs ? `?${qs}` : ""}`);
}

export function getIssue(id: string): Promise<IssueDto> {
  return request<IssueDto>(`/api/issues/${encodeURIComponent(id)}`);
}

export function patchIssue(id: string, set: FieldPatch): Promise<IssueDto> {
  return request<IssueDto>(`/api/issues/${encodeURIComponent(id)}`, {
    method: "PATCH",
    body: JSON.stringify({ set }),
  });
}

export function putIssueBody(id: string, body: string): Promise<IssueDto> {
  return request<IssueDto>(`/api/issues/${encodeURIComponent(id)}/body`, {
    method: "PUT",
    body: JSON.stringify({ body }),
  });
}

export function getComments(id: string): Promise<CommentDto[]> {
  return request<CommentDto[]>(`/api/issues/${encodeURIComponent(id)}/comments`);
}

export function addComment(
  id: string,
  body: string,
  replyTo?: string | null,
): Promise<CommentDto> {
  return request<CommentDto>(`/api/issues/${encodeURIComponent(id)}/comments`, {
    method: "POST",
    body: JSON.stringify({ body, ...(replyTo ? { reply_to: replyTo } : {}) }),
  });
}

export function createIssue(input: NewIssueInput): Promise<IssueDto> {
  return request<IssueDto>("/api/issues", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

/** One issue's relations both ways and the graph around it, `depth` hops
 *  out (ADR 0033). */
export function getRelated(id: string, depth: number): Promise<IssueRelatedDto> {
  return request<IssueRelatedDto>(`/api/issues/${encodeURIComponent(id)}/related?depth=${depth}`);
}

/** Removes the issue's files in one commit; its history stays in git. */
export function deleteIssue(id: string): Promise<void> {
  return request<void>(`/api/issues/${encodeURIComponent(id)}`, { method: "DELETE" });
}

export function getBoard(): Promise<BoardDto> {
  return request<BoardDto>("/api/board");
}

/** Morse's read model (§20): the derived catalogue and each scenario's
 *  verdict. A read — the server answers from the index and sends nothing. */
export function getMorse(): Promise<MorseReportDto> {
  return request<MorseReportDto>("/api/morse");
}

/** Fire one scenario. The one call in the UI that reaches the network, and
 *  it only ever reaches a host this machine already allows — the allowlist
 *  is not editable from the browser (§20.5). */
export function runMorse(scenario: string, env: string | null): Promise<MorseRunDto> {
  const query = env ? `?env=${encodeURIComponent(env)}` : "";
  return request<MorseRunDto>(`/api/morse/run/${encodeURIComponent(scenario)}${query}`, {
    method: "POST",
  });
}

/** Fire one operation as a tab drafted it (ADR 0023). The draft has no field
 *  that could name a host — the server takes method and path from the spec
 *  and the base URL from the spec or this machine. */
export function sendMorse(input: MorseSendDto): Promise<MorseRunDto> {
  return request<MorseRunDto>("/api/morse/send", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

/** This machine's environments by name and the hosts it allows. Variable
 *  values never reach the page. */
export function getMorseEnvs(): Promise<MorseEnvsDto> {
  return request<MorseEnvsDto>("/api/morse/envs");
}

/** Set an environment's server and values (ADR 0027). Values go one way:
 *  the answer lists names, never a value. */
export function setMorseEnv(name: string, input: MorseEnvSetDto): Promise<MorseEnvsDto> {
  return request<MorseEnvsDto>(`/api/morse/envs/${encodeURIComponent(name)}`, {
    method: "PUT",
    body: JSON.stringify(input),
  });
}

export function renameMorseEnv(name: string, to: string): Promise<MorseEnvsDto> {
  return request<MorseEnvsDto>(`/api/morse/envs/${encodeURIComponent(name)}`, {
    method: "PATCH",
    body: JSON.stringify({ op: "rename", to }),
  });
}

export function deleteMorseEnv(name: string): Promise<MorseEnvsDto> {
  return request<MorseEnvsDto>(`/api/morse/envs/${encodeURIComponent(name)}`, { method: "DELETE" });
}

/** Committed files that read as OpenAPI and are not registered yet. */
export function getSpecCandidates(): Promise<string[]> {
  return request<string[]>("/api/morse/specs/candidates");
}

/** Register a spec — one config commit (ADR 0027). */
export function registerMorseSpec(input: MorseRegisterSpecDto): Promise<MorseReportDto> {
  return request<MorseReportDto>("/api/morse/specs", { method: "POST", body: JSON.stringify(input) });
}

export function unregisterMorseSpec(id: string): Promise<MorseReportDto> {
  return request<MorseReportDto>(`/api/morse/specs/${encodeURIComponent(id)}`, { method: "DELETE" });
}

/** What an import would write (ADR 0027) — nothing is written. */
export function previewMorseImport(input: MorseImportDto): Promise<MorseImportPreviewDto> {
  return request<MorseImportPreviewDto>("/api/morse/import/preview", { method: "POST", body: JSON.stringify(input) });
}

/** Import into a document, one commit. */
export function morseImport(input: MorseImportDto): Promise<MorseImportedDto> {
  return request<MorseImportedDto>("/api/morse/import", { method: "POST", body: JSON.stringify(input) });
}

/** A Postman environment into this machine's local file. */
export function morseImportEnv(text: string): Promise<MorseEnvImportedDto> {
  return request<MorseEnvImportedDto>("/api/morse/import/env", { method: "POST", body: JSON.stringify({ text }) });
}

/** Runs and sends kept in the index since its last rebuild, newest first. */
export function getMorseRuns(): Promise<MorseRunDto[]> {
  return request<MorseRunDto[]>("/api/morse/runs");
}

export function getMorseScenario(name: string): Promise<MorseScenarioDetailDto> {
  return request<MorseScenarioDetailDto>(`/api/morse/scenarios/${encodeURIComponent(name)}`);
}

/** Save one step into its fence — replaced by id, or appended. One commit. */
/** Save one step; a request it calls that the page typed travels with it,
 *  so both land in one commit (ADR 0027). */
export function saveMorseStep(
  scenario: string,
  step: MorseStepDto,
  defineRequest?: MorseInlineRequestDto,
): Promise<MorseScenarioDetailDto> {
  return request<MorseScenarioDetailDto>(
    `/api/morse/scenarios/${encodeURIComponent(scenario)}/steps`,
    { method: "PUT", body: JSON.stringify(defineRequest ? { ...step, define_request: defineRequest } : step) },
  );
}

/** Start a scenario with one step, as a new fence at the end of a document. */
/** One change to a scenario (ADR 0027): one commit, the fence rewritten. */
export function editMorseScenario(name: string, edit: MorseScenarioEditDto): Promise<MorseScenarioDetailDto> {
  return request<MorseScenarioDetailDto>(`/api/morse/scenarios/${encodeURIComponent(name)}`, {
    method: "PATCH",
    body: JSON.stringify(edit),
  });
}

export function deleteMorseScenario(name: string): Promise<void> {
  return request<void>(`/api/morse/scenarios/${encodeURIComponent(name)}`, { method: "DELETE" });
}

export function createMorseScenario(input: MorseCreateDto): Promise<MorseScenarioDetailDto> {
  return request<MorseScenarioDetailDto>("/api/morse/scenarios", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

/** Every flow with its member count (ADR 0019). */
export function getFlows(): Promise<FlowSummaryDto[]> {
  return request<FlowSummaryDto[]>("/api/flow");
}

/** One flow as a diagram; `__all__` is the union of every flow. */
export function getFlowBoard(name: string): Promise<FlowBoardDto> {
  return request<FlowBoardDto>(`/api/flow/${encodeURIComponent(name)}`);
}

// -- the code map ---------------------------------------------------------------

/** Every code root, after the server brings the map up to HEAD — so the
 *  first call can take a few seconds while it parses. */
export function getCodeRoots(): Promise<CodeRootsDto> {
  return request<CodeRootsDto>("/api/code");
}

/** One folder of a root as units (its subfolders and files) and the imports
 *  between them; `""` is the top of the tree. */
export function getCodeOverview(root: string, folder: string): Promise<CodeOverviewDto> {
  const search = new URLSearchParams({ root, folder });
  return request<CodeOverviewDto>(`/api/code/overview?${search.toString()}`);
}

/** Every file of a root and every import between them — the whole network,
 *  about half a megabyte on a big repository, so asked for only when the
 *  All view opens. */
export function getCodeGraph(root: string): Promise<CodeGraphDto> {
  return request<CodeGraphDto>(`/api/code/graph?${new URLSearchParams({ root }).toString()}`);
}

/** One file (named by path or by a symbol it defines) with who uses it and
 *  what it uses. A 404 means nothing indexed goes by that name. */
export function getCodeNode(name: string): Promise<CodeNeighbourhoodDto> {
  return request<CodeNeighbourhoodDto>(`/api/code/node?${new URLSearchParams({ name }).toString()}`);
}

// -- docs (ADR 0010) ----------------------------------------------------------

/** The path is `docs/…`-shaped with slug-safe segments, so encoding each
 *  segment separately keeps the slashes the wildcard route needs. */
function docUrl(path: string): string {
  return `/api/docs/${path.split("/").map(encodeURIComponent).join("/")}`;
}

/** Commit a picture beside its page or issue (ADR 0026); the answer holds
 *  the relative link to write into the markdown. */
export function uploadAttachment(target: AttachTarget, file: Blob, name: string): Promise<AttachedDto> {
  return request<AttachedDto>(`/api/attachments?${targetQuery(target)}&name=${encodeURIComponent(name)}`, {
    method: "POST",
    body: file,
  });
}

export function listDocs(): Promise<DocEntryDto[]> {
  return request<DocEntryDto[]>("/api/docs");
}

export function getDoc(path: string): Promise<DocBodyDto> {
  return request<DocBodyDto>(docUrl(path));
}

/** The kinds of document a page can be made from (ADR 0031). */
export function getDocTemplates(): Promise<DocTemplateDto[]> {
  return request<DocTemplateDto[]>("/api/docs/templates");
}

/** Make a page of `kind` titled `title`, placed by its stage; one commit. */
export function docFromTemplate(kind: string, title: string): Promise<DocBodyDto> {
  return request<DocBodyDto>("/api/docs/from-template", {
    method: "POST",
    body: JSON.stringify({ kind, title }),
  });
}

/** One save is one commit; the response carries the formatted body that
 *  actually landed, so the editor can show the canonical form. */
export function putDoc(path: string, body: string): Promise<DocBodyDto> {
  return request<DocBodyDto>(docUrl(path), {
    method: "PUT",
    body: JSON.stringify({ body }),
  });
}

export function deleteDoc(path: string): Promise<void> {
  return request<void>(docUrl(path), { method: "DELETE" });
}

/** Move or rename a page. One commit, recorded by git as a rename so the
 *  history follows; a 409 means the target already exists and nothing
 *  moved. */
export function moveDoc(from: string, to: string): Promise<void> {
  return request<void>("/api/docs/move", {
    method: "POST",
    body: JSON.stringify({ from, to }),
  });
}

export function getSettings(): Promise<SettingsDto> {
  return request<SettingsDto>("/api/settings");
}

/** One field at a time in practice: a layout change is the guided migration
 * (git mv + reindex, one commit), a numbering change is a config flip. */
export function putSettings(input: SetSettingsInput): Promise<SettingsDto> {
  return request<SettingsDto>("/api/settings", {
    method: "PUT",
    body: JSON.stringify(input),
  });
}

/** Field history in `seq` order. `field` omitted = every field, which powers
 *  the detail history timeline and the Home activity feed in one request. */
/** One page of the workspace's field history, newest first. `beforeSeq` is
 *  the cursor from the previous page. */
export function getActivity(params: { beforeSeq?: number | null; limit?: number } = {}): Promise<ActivityPageDto> {
  const qs = new URLSearchParams();
  if (params.beforeSeq !== undefined && params.beforeSeq !== null) {
    qs.set("before_seq", String(params.beforeSeq));
  }
  if (params.limit !== undefined) qs.set("limit", String(params.limit));
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  return request<ActivityPageDto>(`/api/activity${suffix}`);
}

/** What other sessions changed since `since`, the HEAD the page last
 *  rendered (ADR 0036). `reset` means start again from the returned head. */
export function getArrivals(since: string): Promise<ArrivalsDto> {
  return request<ArrivalsDto>(`/api/arrivals?since=${encodeURIComponent(since)}`);
}

/** The board then, the board now, and the difference. `seq` is a position in
 *  the commit graph; absent means now. */
export function getActivitySummary(
  params: { seq?: number | null; since_day?: string | null; days?: number } = {},
): Promise<ActivitySummaryDto> {
  const qs = new URLSearchParams();
  if (params.seq !== undefined && params.seq !== null) qs.set("seq", String(params.seq));
  if (params.since_day) qs.set("since_day", params.since_day);
  if (params.days !== undefined) qs.set("days", String(params.days));
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  return request<ActivitySummaryDto>(`/api/activity/summary${suffix}`);
}

/** The most recent comments across the workspace, newest first. */
export function listWorkspaceComments(limit = 200): Promise<WorkspaceCommentDto[]> {
  return request<WorkspaceCommentDto[]>(`/api/comments?limit=${limit}`);
}

export function listReleases(): Promise<ReleaseDto[]> {
  return request<ReleaseDto[]>("/api/releases");
}

/** Move a release's target date or status — one commit to its release.md. */
export function patchRelease(version: string, patch: ReleasePatchInput): Promise<ReleaseDto> {
  return request<ReleaseDto>(`/api/releases/${encodeURIComponent(version)}`, {
    method: "PATCH",
    body: JSON.stringify(patch),
  });
}

export function getFieldEvents(id: string, field?: string): Promise<FieldEventDto[]> {
  const qs = new URLSearchParams();
  if (field) qs.set("field", field);
  const suffix = qs.size > 0 ? `?${qs.toString()}` : "";
  return request<FieldEventDto[]>(`/api/issues/${encodeURIComponent(id)}/history${suffix}`);
}

export function renderMarkdown(text: string): Promise<{ html: string }> {
  return request<{ html: string }>("/api/markdown/render", {
    method: "POST",
    body: JSON.stringify({ text }),
  });
}

// Build the WebSocket URL for live updates. Browsers cannot set headers on a
// WebSocket handshake, so the token rides in the query string for this one
// endpoint only. Same-origin in production; Vite proxies in development.
export function eventsUrl(): string | null {
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  const base = `${proto}//${window.location.host}${workspaceBase()}/api/events`;
  // A team server's socket rides the session cookie, like every request.
  if (teamServer) return base;
  const token = getToken();
  if (!token) return null;
  return `${base}?token=${encodeURIComponent(token)}`;
}

// ---------------------------------------------------------------- team server
// A team server (ADR 0037) signs people in with a session cookie instead of
// the local token. These live at the server's root, like the workspace list.

/** Set once at start-up: this page is served by a team server, so requests
 *  ride the session cookie and the live socket needs no token. */
let teamServer = false;

export function setTeamServer(on: boolean): void {
  teamServer = on;
}

export function isTeamServer(): boolean {
  return teamServer;
}

export type TeamRole = "viewer" | "member" | "admin";

export interface Me {
  alias: string;
  name: string;
  role: TeamRole;
}

export interface Person extends Me {
  email: string;
  created: string;
}

export interface OpenInvite {
  id: string;
  role: TeamRole;
  by: string;
  /** Seconds since the epoch. */
  expires: number;
}

export interface MadeInvite extends Omit<OpenInvite, "by"> {
  /** The link to send, shown this once. */
  url: string;
}

export interface MadeReset {
  /** The link to send, shown this once. */
  url: string;
  alias: string;
  /** Seconds since the epoch. */
  expires: number;
}

/** What the server says about who this page is, before anything else loads:
 *  signed in on a team server, a team server wanting a sign-in, or a server
 *  on this machine wanting its token. */
export type SessionProbe = { kind: "signed-in"; me: Me } | { kind: "sign-in" } | { kind: "local" };

export async function probeSession(): Promise<SessionProbe> {
  let res: Response;
  try {
    res = await fetch("/api/auth/me");
  } catch {
    return { kind: "local" };
  }
  if (res.ok) return { kind: "signed-in", me: (await res.json()) as Me };
  if (res.status === 401) {
    try {
      const body = (await res.json()) as { sign_in?: unknown };
      if (body.sign_in === true) return { kind: "sign-in" };
    } catch {
      // A local server's 401 carries no sign_in flag.
    }
  }
  return { kind: "local" };
}

/** Who is signed in on this team server. */
export function getMe(): Promise<Me> {
  return send<Me>("/api/auth/me");
}

export function signIn(alias: string, password: string): Promise<Me> {
  return send<Me>("/api/auth/login", { method: "POST", body: JSON.stringify({ alias, password }) });
}

export function signOut(): Promise<void> {
  return send<void>("/api/auth/logout", { method: "POST", body: JSON.stringify({}) });
}

export interface NewPersonInput {
  alias: string;
  name: string;
  email: string;
  password: string;
}

/** The first admin, from the link `dit serve --init` printed. */
export function setUp(token: string, input: NewPersonInput): Promise<Me> {
  return send<Me>("/api/auth/setup", { method: "POST", body: JSON.stringify({ token, ...input }) });
}

/** A person arriving by an invite link. */
export function joinTeam(token: string, input: NewPersonInput): Promise<Me> {
  return send<Me>("/api/auth/join", { method: "POST", body: JSON.stringify({ token, ...input }) });
}

/** A person who forgot their password, by an admin's reset link. */
export function resetPassword(token: string, password: string): Promise<Me> {
  return send<Me>("/api/auth/reset", { method: "POST", body: JSON.stringify({ token, password }) });
}

/** A link that lets `alias` set a new password (admin). */
export function createReset(alias: string): Promise<MadeReset> {
  return send<MadeReset>(`/api/people/${encodeURIComponent(alias)}/reset`, { method: "POST", body: JSON.stringify({}) });
}

export function listPeople(): Promise<Person[]> {
  return send<Person[]>("/api/people");
}

export function setPersonRole(alias: string, role: TeamRole): Promise<{ alias: string; role: TeamRole }> {
  return send(`/api/people/${encodeURIComponent(alias)}`, { method: "PATCH", body: JSON.stringify({ role }) });
}

export function removePerson(alias: string): Promise<void> {
  return send<void>(`/api/people/${encodeURIComponent(alias)}`, { method: "DELETE" });
}

export function listInvites(): Promise<OpenInvite[]> {
  return send<OpenInvite[]>("/api/invites");
}

export function createInvite(role: TeamRole): Promise<MadeInvite> {
  return send<MadeInvite>("/api/invites", { method: "POST", body: JSON.stringify({ role }) });
}

export function revokeInvite(id: string): Promise<void> {
  return send<void>(`/api/invites/${encodeURIComponent(id)}`, { method: "DELETE" });
}

/** A workspace from the team's forge, cloned and synced by the server. */
export function cloneWorkspace(name: string, url: string): Promise<WorkspacesDto> {
  return send<WorkspacesDto>("/api/workspaces/clone", { method: "POST", body: JSON.stringify({ name, url }) });
}

/** The server's SSH public key — what an admin adds to the forge. */
export function getServerKey(): Promise<{ public_key: string }> {
  return send<{ public_key: string }>("/api/server/key");
}

// ---------------------------------------------------------------- workspaces
// The machine's list (ADR 0028). These live at the server's root, not under
// `/w/<name>`: they are about every workspace, not this one. A server started
// for a single workspace has no list and answers 404.

export function listWorkspaces(): Promise<WorkspacesDto> {
  return send<WorkspacesDto>("/api/workspaces");
}

/** A new workspace is a name; it is made under the default folder, or
 *  under `at` when a folder was chosen. */
export function createWorkspace(name: string, at?: string): Promise<WorkspacesDto> {
  return send<WorkspacesDto>("/api/workspaces", { method: "POST", body: JSON.stringify(at ? { name, at } : { name }) });
}

/** Open the system's folder dialog on this machine (ADR 0030): the folder a
 *  person picked, or null when they cancelled. */
export function chooseFolder(purpose: FolderPurpose): Promise<FolderChosenDto> {
  return send<FolderChosenDto>("/api/workspaces/choose-folder", {
    method: "POST",
    body: JSON.stringify({ purpose }),
  });
}

/** Add a folder that already is a DIT workspace. */
export function addWorkspace(path: string): Promise<WorkspaceAddedDto> {
  return send<WorkspaceAddedDto>("/api/workspaces/add", { method: "POST", body: JSON.stringify({ path }) });
}

/** Take a workspace off the list. Its files stay where they are. */
export function removeWorkspace(name: string): Promise<WorkspacesDto> {
  return send<WorkspacesDto>(`/api/workspaces/${encodeURIComponent(name)}`, { method: "DELETE" });
}

export function setDefaultWorkspace(name: string): Promise<WorkspacesDto> {
  return send<WorkspacesDto>(`/api/workspaces/${encodeURIComponent(name)}/default`, { method: "POST" });
}

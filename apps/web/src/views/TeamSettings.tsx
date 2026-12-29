// Settings on a team server (ADR 0037): who you are signed in as, and — for
// an admin — the people on the server and the invite links that let more in.
// An invite's link is shown once, when it is made; afterwards the list says
// only that it exists, for whom, and until when. A password reset link is
// shown once in the same way.

import { useState } from "react";
import { AlertTriangle, Copy, GitBranch, KeyRound, Link2, LogOut, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Btn, SectionHeading } from "../components/chrome";
import { SelectField } from "../components/SelectField";
import { ErrorBox, Loading } from "../components/states";
import type { WorkspaceSyncDto } from "../lib/schema/WorkspaceSyncDto";
import { signOut, type MadeInvite, type MadeReset, type Me, type TeamRole } from "../lib/api";
import {
  useCloneWorkspace,
  useCreateInvite,
  useCreateReset,
  useInvites,
  useServerKey,
  useWorkspaces,
  usePeople,
  useRemovePerson,
  useRevokeInvite,
  useSetPersonRole,
} from "../lib/queries";

const ROLES: { value: TeamRole; label: string }[] = [
  { value: "viewer", label: "Viewer — reads everything" },
  { value: "member", label: "Member — works on issues and docs" },
  { value: "admin", label: "Admin — also manages people" },
];

const ROLE_WORD: Record<TeamRole, string> = { viewer: "Viewer", member: "Member", admin: "Admin" };

function until(seconds: number): string {
  return new Date(seconds * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

async function copyLink(url: string, what: string) {
  try {
    await navigator.clipboard.writeText(url);
    toast.success(`${what} copied`);
  } catch {
    toast.error("Could not copy — select the link and copy it by hand");
  }
}

/** A link shown only now, to copy and send. */
function LinkToSend({ id, label, url, what }: { id: string; label: string; url: string; what: string }) {
  return (
    <div className="field" data-link={id}>
      <label htmlFor={id}>{label}</label>
      <div style={{ display: "flex", gap: 8 }}>
        <input id={id} readOnly value={url} onFocus={(event) => event.target.select()} className="min-w-0 flex-1" />
        <Btn onClick={() => void copyLink(url, what)}>
          <Copy className="i" aria-hidden />
          Copy
        </Btn>
      </div>
    </div>
  );
}

/** You, and the way out. Replaces the alias field: on a team server the
 *  alias is your account, not a setting. */
export function AccountSection({ me }: { me: Me }) {
  const [leaving, setLeaving] = useState(false);
  const leave = async () => {
    setLeaving(true);
    try {
      await signOut();
    } finally {
      // Back to the sign-in page whatever the server said: the cookie is
      // cleared on success, and a failed request leaves nothing to keep.
      window.location.reload();
    }
  };
  return (
    <section className="sset" id="s-account">
      <SectionHeading>Your account</SectionHeading>
      <p>
        Signed in as <strong>{me.name || me.alias}</strong> ({me.alias}), {ROLE_WORD[me.role].toLowerCase()}. Your
        changes are saved under this name.
      </p>
      <Btn onClick={() => void leave()} disabled={leaving}>
        <LogOut className="i" aria-hidden />
        Sign out
      </Btn>
    </section>
  );
}

/** An admin's view of the server's people and invites. */
export function PeopleSection({ me }: { me: Me }) {
  const people = usePeople(true);
  const invites = useInvites(true);
  const setRole = useSetPersonRole();
  const remove = useRemovePerson();
  const create = useCreateInvite();
  const revoke = useRevokeInvite();
  const [inviteRole, setInviteRole] = useState<TeamRole>("member");
  const [made, setMade] = useState<MadeInvite | null>(null);
  const reset = useCreateReset();
  const [madeReset, setMadeReset] = useState<MadeReset | null>(null);

  return (
    <section className="sset" id="s-team">
      <SectionHeading>People</SectionHeading>
      <p>Everyone who can sign in to this server, and what they may do.</p>
      {people.isLoading ? <Loading /> : null}
      {people.error ? <ErrorBox error={people.error} /> : null}
      <ul className="flex flex-col gap-2">
        {(people.data ?? []).map((person) => (
          <li key={person.alias} className="flex flex-wrap items-center gap-2" data-person={person.alias}>
            <span className="min-w-48 flex-1 truncate">
              <strong>{person.name || person.alias}</strong> <span className="text-faint">{person.alias} · {person.email}</span>
            </span>
            <div className="w-24 shrink-0">
              <SelectField
                value={person.role}
                options={ROLES.map((r) => ({ value: r.value, label: ROLE_WORD[r.value] }))}
                onChange={(role) => setRole.mutate({ alias: person.alias, role: role as TeamRole })}
                ariaLabel={`Role of ${person.alias}`}
                disabled={setRole.isPending}
              />
            </div>
            <Btn
              aria-label={`Make a password reset link for ${person.alias}`}
              title="Forgot their password? Make a link to send them"
              disabled={reset.isPending}
              onClick={() => reset.mutate(person.alias, { onSuccess: setMadeReset })}
            >
              <KeyRound className="i" aria-hidden />
            </Btn>
            {person.alias === me.alias ? (
              <span className="text-[11px] text-faint">you</span>
            ) : (
              <Btn
                aria-label={`Remove ${person.alias}`}
                title="Remove from this server — their past changes keep their name"
                disabled={remove.isPending}
                onClick={() => {
                  if (window.confirm(`Remove ${person.name || person.alias}? They are signed out at once.`)) {
                    remove.mutate(person.alias);
                  }
                }}
              >
                <Trash2 className="i" aria-hidden />
              </Btn>
            )}
          </li>
        ))}
      </ul>
      {madeReset ? (
        <>
          <LinkToSend
            id="resetLink"
            label={`Password reset for ${madeReset.alias} — shown only now`}
            url={madeReset.url}
            what="Reset link"
          />
          <p>
            Send it to them yourself. It works once, for 24 hours, and signs them out everywhere else. Until they use it,
            their old password still works.
          </p>
        </>
      ) : null}

      <SectionHeading className="mt-4">Invite someone</SectionHeading>
      <p>Make a link, send it however you like. It works once, for 7 days.</p>
      <div style={{ display: "flex", gap: 8 }}>
        <SelectField
          value={inviteRole}
          options={ROLES}
          onChange={(role) => setInviteRole(role as TeamRole)}
          ariaLabel="Role for the invite"
        />
        <Btn
          primary
          disabled={create.isPending}
          onClick={() => create.mutate(inviteRole, { onSuccess: (invite) => setMade(invite) })}
        >
          <Link2 className="i" aria-hidden />
          Make invite link
        </Btn>
      </div>
      {made ? (
        <LinkToSend
          id="inviteLink"
          label={`New invite (${ROLE_WORD[made.role].toLowerCase()}) — shown only now`}
          url={made.url}
          what="Invite link"
        />
      ) : null}
      {(invites.data ?? []).length > 0 ? (
        <ul className="mt-2 flex flex-col gap-1">
          {(invites.data ?? []).map((invite) => (
            <li key={invite.id} className="flex items-center gap-2 text-sm" data-open-invite={invite.id}>
              <span className="flex-1">
                {ROLE_WORD[invite.role]} invite by {invite.by}, open until {until(invite.expires)}
              </span>
              <Btn disabled={revoke.isPending} onClick={() => revoke.mutate(invite.id)}>
                Take back
              </Btn>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}

const ATTENTION_WORDS: Record<string, string> = {
  "dirty tree": "a file on the server is not saved in git",
  "needs a human": "a change here and one on the forge collide",
  held: "changes made here wait for a developer to combine them with the forge",
  "set aside": "some changes made here are not in the workspace",
  failed: "syncing stopped",
};

/** States whose own sentence an admin needs in full, under the row. */
const SAYS_MORE = ["held", "set aside"];

/** The sentence for a person; git's own words are on the lines after it. */
const firstLine = (detail: string) => detail.split("\n", 1)[0] ?? "";

/** A workspace's last sync in words an admin can act on. When the forge
 *  refuses the server, the first line of the detail is that sentence. */
export function syncWords(sync: WorkspaceSyncDto): string {
  if (sync.state === "cannot sync") return firstLine(sync.detail) || "the forge refuses the server";
  if (sync.needs_attention) return ATTENTION_WORDS[sync.state] ?? sync.state;
  if (sync.state === "synced") return "In sync";
  if (sync.state === "offline") return "The forge cannot be reached right now — trying again by itself";
  return sync.state;
}

/** An admin's view of the server's workspaces (ADR 0037): how each one's
 *  sync with the forge is going, adding one from the forge, and the deploy
 *  key the forge must trust for that. */
export function ServerWorkspacesSection() {
  const workspaces = useWorkspaces();
  const clone = useCloneWorkspace();
  const [showKey, setShowKey] = useState(false);
  const key = useServerKey(showKey);
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  const add = () => {
    setProblem(null);
    clone.mutate(
      { name: name.trim(), url: url.trim() },
      {
        onSuccess: () => {
          toast.success(`${name.trim()} is on the server and syncing`);
          setName("");
          setUrl("");
        },
        onError: (error) => setProblem(error instanceof Error ? error.message : String(error)),
      },
    );
  };
  const copyKey = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast.success("Deploy key copied");
    } catch {
      toast.error("Could not copy — select the key and copy it by hand");
    }
  };

  return (
    <section className="sset" id="s-workspaces">
      <SectionHeading>Workspaces</SectionHeading>
      <p>Each one is a clone of a repository on your forge, kept in sync by the server.</p>
      <ul className="flex flex-col gap-2">
        {(workspaces.data?.workspaces ?? []).map((w) => (
          <li key={w.name} className="flex flex-wrap items-center gap-2" data-workspace={w.name}>
            <strong className="flex-1">{w.name}</strong>
            {w.sync?.needs_attention ? (
              <span className="flex items-start gap-1 text-crit-text" title={SAYS_MORE.includes(w.sync.state) ? undefined : w.sync.detail}>
                <AlertTriangle className="i shrink-0" aria-hidden />
                <span>Needs attention: {syncWords(w.sync)}</span>
              </span>
            ) : w.sync ? (
              <span className="text-faint">{syncWords(w.sync)}</span>
            ) : (
              <span className="text-faint">not synced yet</span>
            )}
            {w.sync && SAYS_MORE.includes(w.sync.state) ? <p className="w-full break-words">{firstLine(w.sync.detail)}</p> : null}
          </li>
        ))}
      </ul>

      <SectionHeading className="mt-4">Add from your forge</SectionHeading>
      <p>
        The repository must already be a DIT workspace. Give the server its deploy key first, with write access, so it can
        save changes back.
      </p>
      <div className="field">
        <label htmlFor="cloneName">Name</label>
        <input id="cloneName" value={name} onChange={(event) => setName(event.target.value)} placeholder="plan" />
      </div>
      <div className="field">
        <label htmlFor="cloneUrl">Repository</label>
        <input
          id="cloneUrl"
          value={url}
          onChange={(event) => setUrl(event.target.value)}
          placeholder="git@github.com:acme/plan.git"
          spellCheck={false}
        />
      </div>
      {problem ? <p className="text-crit-text">{problem}</p> : null}
      <div style={{ display: "flex", gap: 8 }}>
        <Btn primary disabled={clone.isPending || !name.trim() || !url.trim()} onClick={add}>
          <GitBranch className="i" aria-hidden />
          {clone.isPending ? "Cloning…" : "Add workspace"}
        </Btn>
        <Btn onClick={() => setShowKey(true)} disabled={showKey}>
          <KeyRound className="i" aria-hidden />
          Show the deploy key
        </Btn>
      </div>
      {showKey ? (
        key.data ? (
          <div className="field" data-deploy-key>
            <label htmlFor="deployKey">Deploy key — add it to the repository, with write access</label>
            <div style={{ display: "flex", gap: 8 }}>
              <input id="deployKey" readOnly value={key.data.public_key} onFocus={(event) => event.target.select()} className="min-w-0 flex-1" />
              <Btn onClick={() => void copyKey(key.data.public_key)}>
                <Copy className="i" aria-hidden />
                Copy
              </Btn>
            </div>
          </div>
        ) : key.error ? (
          <ErrorBox error={key.error} />
        ) : (
          <Loading />
        )
      ) : null}
    </section>
  );
}

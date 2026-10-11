// Settings on a team server (ADR 0037): who you are signed in as, and — for
// an admin — the people on the server and the invite links that let more in.
// An invite's link is shown once, when it is made; afterwards the list says
// only that it exists, for whom, and until when.

import { useState } from "react";
import { Copy, Link2, LogOut, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Btn, SectionHeading } from "../components/chrome";
import { SelectField } from "../components/SelectField";
import { ErrorBox, Loading } from "../components/states";
import { signOut, type MadeInvite, type Me, type TeamRole } from "../lib/api";
import {
  useCreateInvite,
  useInvites,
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

  const copy = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      toast.success("Invite link copied");
    } catch {
      toast.error("Could not copy — select the link and copy it by hand");
    }
  };

  return (
    <section className="sset" id="s-team">
      <SectionHeading>People</SectionHeading>
      <p>Everyone who can sign in to this server, and what they may do.</p>
      {people.isLoading ? <Loading /> : null}
      {people.error ? <ErrorBox error={people.error} /> : null}
      <ul className="flex flex-col gap-2">
        {(people.data ?? []).map((person) => (
          <li key={person.alias} className="flex items-center gap-2" data-person={person.alias}>
            <span className="min-w-0 flex-1 truncate">
              <strong>{person.name || person.alias}</strong> <span className="text-faint">{person.alias} · {person.email}</span>
            </span>
            <SelectField
              value={person.role}
              options={ROLES.map((r) => ({ value: r.value, label: ROLE_WORD[r.value] }))}
              onChange={(role) => setRole.mutate({ alias: person.alias, role: role as TeamRole })}
              ariaLabel={`Role of ${person.alias}`}
              disabled={setRole.isPending}
            />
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
        <div className="field" data-invite-link>
          <label htmlFor="inviteLink">New invite ({ROLE_WORD[made.role].toLowerCase()}) — shown only now</label>
          <div style={{ display: "flex", gap: 8 }}>
            <input id="inviteLink" readOnly value={made.url} onFocus={(event) => event.target.select()} className="min-w-0 flex-1" />
            <Btn onClick={() => void copy(made.url)}>
              <Copy className="i" aria-hidden />
              Copy
            </Btn>
          </div>
        </div>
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

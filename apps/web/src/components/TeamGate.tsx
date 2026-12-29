// The way into a team server (ADR 0037): sign in, make the first admin from
// the link `dit serve --init` printed, join from an admin's invite link, or
// set a new password from an admin's reset link. The tokens arrive in the URL fragment — never sent to the
// server in a request line, so never in its logs — and are scrubbed from the
// address bar as soon as they are read.

import { type FormEvent, type ReactNode, useState } from "react";
import { ApiError, joinTeam, type Me, resetPassword, setUp, signIn } from "../lib/api";

export type Arrival = { kind: "setup" | "join" | "reset"; token: string } | { kind: "sign-in" };

const LINK = /^#\/(setup|join|reset)\/([0-9a-f]{64})\/?$/;

/** What the URL asks for: a setup, join or reset link, or a sign-in.
 *  Reading it scrubs the token from the address bar and history. */
export function readArrival(location: Pick<Location, "hash" | "pathname" | "search"> = window.location): Arrival {
  const match = LINK.exec(location.hash);
  if (!match) return { kind: "sign-in" };
  try {
    window.history.replaceState(null, "", location.pathname + location.search);
  } catch {
    // A page that cannot rewrite its history still works; the link was single-use.
  }
  return { kind: match[1] as "setup" | "join" | "reset", token: match[2] ?? "" };
}

/** An alias from a name: `Dina Putri` → `dina-putri`. The person can edit it. */
export function aliasFrom(name: string): string {
  return name
    .normalize("NFKD")
    // Accents split off by NFKD are marks, not separators: Ö → O, not O-.
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
}

function message(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.status === 429) return "Too many attempts. Wait a few minutes and try again.";
    return error.message;
  }
  return "Something went wrong. Try again.";
}

function Card({ title, lead, children }: { title: string; lead: ReactNode; children: ReactNode }) {
  return (
    <main className="flex min-h-dvh items-center justify-center bg-app p-6">
      <div className="w-full max-w-sm rounded-lg border border-edge bg-card p-6">
        <h1 className="text-lg font-semibold text-ink">{title}</h1>
        <p className="mt-2 text-sm text-ink-2">{lead}</p>
        {children}
      </div>
    </main>
  );
}

function Field({
  label,
  value,
  onChange,
  type = "text",
  autoComplete,
  autoFocus,
  hint,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  type?: string;
  autoComplete: string;
  autoFocus?: boolean;
  hint?: string;
}) {
  return (
    <label className="flex flex-col gap-1 text-xs text-ink-2">
      {label}
      <input
        type={type}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        autoComplete={autoComplete}
        autoFocus={autoFocus}
        className="h-8 rounded border border-ctl bg-app px-2 text-sm text-ink placeholder:text-faint focus:border-accent focus:outline-none"
      />
      {hint ? <span className="text-[11px] text-faint">{hint}</span> : null}
    </label>
  );
}

function Submit({ busy, children }: { busy: boolean; children: ReactNode }) {
  return (
    <button
      type="submit"
      disabled={busy}
      className="mt-1 h-8 rounded bg-accent text-xs font-medium text-on-accent hover:bg-accent-hi disabled:opacity-60"
    >
      {busy ? "One moment…" : children}
    </button>
  );
}

/** The way out for somebody who is signed in and opened a link by mistake. */
function Back({ onBack }: { onBack: () => void }) {
  return (
    <p className="mt-3 text-[11px] text-faint">
      You are already signed in.{" "}
      <button type="button" onClick={onBack} className="text-accent underline">
        Back to DIT
      </button>
    </p>
  );
}

function SignIn({ onSignedIn }: { onSignedIn: (me: Me) => void }) {
  const [alias, setAlias] = useState("");
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      onSignedIn(await signIn(alias.trim(), password));
    } catch (cause) {
      setError(message(cause));
      setBusy(false);
    }
  };

  return (
    <Card title="Sign in to DIT" lead="Use the alias and password you chose when you joined.">
      <form onSubmit={(event) => void submit(event)} className="mt-4 flex flex-col gap-3">
        <Field label="Alias" value={alias} onChange={setAlias} autoComplete="username" autoFocus />
        <Field label="Password" value={password} onChange={setPassword} type="password" autoComplete="current-password" />
        {error ? <p className="text-xs text-crit-text">{error}</p> : null}
        <Submit busy={busy}>Sign in</Submit>
      </form>
      <p className="mt-3 text-[11px] text-faint">
        New here? Ask an admin for an invite link. Forgot your password? An admin can send you a reset link.
      </p>
    </Card>
  );
}

/** A new password, from an admin's reset link. */
function NewPassword({
  token,
  onDone,
  onBack,
}: {
  token: string;
  onDone: (me: Me) => void;
  onBack?: () => void;
}) {
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (password !== again) {
      setError("The two passwords are not the same.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      onDone(await resetPassword(token, password));
    } catch (cause) {
      setError(message(cause));
      setBusy(false);
    }
  };

  return (
    <Card
      title="Choose a new password"
      lead="It replaces your old one. You are signed in here afterwards, and signed out everywhere else."
    >
      <form onSubmit={(event) => void submit(event)} className="mt-4 flex flex-col gap-3">
        <Field
          label="New password"
          value={password}
          onChange={setPassword}
          type="password"
          autoComplete="new-password"
          autoFocus
          hint="At least 10 characters."
        />
        <Field label="New password, again" value={again} onChange={setAgain} type="password" autoComplete="new-password" />
        {error ? <p className="text-xs text-crit-text">{error}</p> : null}
        <Submit busy={busy}>Set password</Submit>
      </form>
      {onBack ? <Back onBack={onBack} /> : null}
    </Card>
  );
}

/** Making an account: the first admin's, or one from an invite. */
function NewPerson({
  title,
  lead,
  action,
  onDone,
  onBack,
}: {
  title: string;
  lead: string;
  action: (input: { alias: string; name: string; email: string; password: string }) => Promise<Me>;
  onDone: (me: Me) => void;
  onBack?: () => void;
}) {
  const [name, setName] = useState("");
  const [alias, setAlias] = useState("");
  const [aliasTouched, setAliasTouched] = useState(false);
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const shownAlias = aliasTouched ? alias : aliasFrom(name);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (password !== again) {
      setError("The two passwords are not the same.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      onDone(await action({ alias: shownAlias, name: name.trim(), email: email.trim(), password }));
    } catch (cause) {
      setError(message(cause));
      setBusy(false);
    }
  };

  return (
    <Card title={title} lead={lead}>
      <form onSubmit={(event) => void submit(event)} className="mt-4 flex flex-col gap-3">
        <Field label="Your name" value={name} onChange={setName} autoComplete="name" autoFocus />
        <Field
          label="Alias"
          value={shownAlias}
          onChange={(value) => {
            setAliasTouched(true);
            setAlias(value);
          }}
          autoComplete="username"
          hint="How your changes are signed: lowercase letters, digits and dashes."
        />
        <Field label="Email" value={email} onChange={setEmail} type="email" autoComplete="email" />
        <Field
          label="Password"
          value={password}
          onChange={setPassword}
          type="password"
          autoComplete="new-password"
          hint="At least 10 characters."
        />
        <Field label="Password, again" value={again} onChange={setAgain} type="password" autoComplete="new-password" />
        {error ? <p className="text-xs text-crit-text">{error}</p> : null}
        <Submit busy={busy}>Continue</Submit>
      </form>
      {onBack ? <Back onBack={onBack} /> : null}
    </Card>
  );
}

/** The form `arrival` asks for. `onBack` is there when somebody is already
 *  signed in and can leave the link unused. */
export function TeamGate({
  arrival,
  onSignedIn,
  onBack,
}: {
  arrival: Arrival;
  onSignedIn: (me: Me) => void;
  onBack?: () => void;
}) {
  if (arrival.kind === "setup") {
    return (
      <NewPerson
        title="Set up DIT"
        lead="You are the first person here, so you will be its admin. Afterwards you can invite the rest of the team."
        action={(input) => setUp(arrival.token, input)}
        onDone={onSignedIn}
      />
    );
  }
  if (arrival.kind === "join") {
    return (
      <NewPerson
        title="Join DIT"
        lead="You were invited. Choose how your name appears and a password, and you are in."
        action={(input) => joinTeam(arrival.token, input)}
        onDone={onSignedIn}
        onBack={onBack}
      />
    );
  }
  if (arrival.kind === "reset") return <NewPassword token={arrival.token} onDone={onSignedIn} onBack={onBack} />;
  return <SignIn onSignedIn={onSignedIn} />;
}

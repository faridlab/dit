# Run a team server

How to install, run, back up and repair `dit serve` on one Linux server. The reasons behind this design are in
[ADR 0037](adr/0037-team-server-on-a-vps.md); what was really run to check this page is in
[team-server-verification.md](team-server-verification.md).

A team server is one more clone of your workspaces. People sign in through a browser; developers and AI sessions keep
working in their own clones; the forge (GitHub, GitLab, …) stays in the middle.

The [public README](https://github.com/faridlab/dit#run-a-team-server) has a shorter guide with a simpler layout:
everything under one home folder, the binary included. Both work. Use one or the other: the paths differ.

- [Before you start](#before-you-start)
- [1. Install a pinned version](#1-install-a-pinned-version)
- [2. HTTPS](#2-https)
- [3. The first admin](#3-the-first-admin)
- [4. The service](#4-the-service)
- [5. Workspaces from the forge](#5-workspaces-from-the-forge)
- [6. Invite people](#6-invite-people)
- [7. AI sessions and developers](#7-ai-sessions-and-developers)
- [Back up and restore](#back-up-and-restore)
- [Upgrade and roll back](#upgrade-and-roll-back)
- [When something is wrong](#when-something-is-wrong)

## Before you start

You need:

- A Linux server with systemd, on x86_64 or arm64. The commands below are for Debian and Ubuntu.
- A DNS name pointing at it, here `dit.example.com`. DIT must be at the root of its host, not under a path.
- Ports 80 and 443 open to people (80 is for the certificate and the redirect), and SSH open to you. Port 7700 stays
  closed: DIT listens on `127.0.0.1` only.
- A repository on your forge that is already a DIT workspace (`dit init`, then push), on the branch `main`: background
  sync uses `origin` and `main`.

**Everyone who signs in can read every workspace on the server**, viewers included. Someone who may see only some of the
work needs a separate team server, with its own user, folders, port and name.

### What goes where

| Path | What it is |
| --- | --- |
| `/usr/local/bin/dit` | The binary the service runs, owned by root. Each clone's merge driver names this path, so keep it fixed. |
| `/usr/local/lib/dit/dit-<version>` | A copy of each version you installed, for rolling back |
| `/var/lib/dit/workspaces` | `--root`: the clones |
| `/var/lib/dit/config` | `XDG_CONFIG_HOME`. DIT keeps `dit/workspaces.yaml` and `dit/team/` (accounts, sessions, invite and password reset links) in it. |
| `/var/lib/dit/home` | The `dit` user's home: its SSH key, `known_hosts` and SSH settings |

`HOME` must be the home folder the user has in `/etc/passwd`. DIT makes the deploy key under `HOME`, but `ssh` looks for
it under the passwd entry; when the two differ, every clone and sync ends in "Permission denied".

## 1. Install a pinned version

As root:

```bash
apt-get install -y git openssh-client curl sudo
useradd --system --home-dir /var/lib/dit/home --shell /usr/sbin/nologin dit
install -d -o dit -g dit -m 700 /var/lib/dit /var/lib/dit/{home,home/.ssh,config,workspaces}

version=0.20.2
target="$(uname -m)-unknown-linux-musl"
base="https://github.com/faridlab/dit/releases/download/v$version"
cd "$(mktemp -d)"
curl -fsSLO "$base/dit-$target.tar.gz"
curl -fsSLO "$base/dit-$target.tar.gz.sha256"
sha256sum -c "dit-$target.tar.gz.sha256" &&
  tar -xzf "dit-$target.tar.gz" &&
  install -D -m 755 dit "/usr/local/lib/dit/dit-$version" &&
  install -m 755 dit /usr/local/bin/dit
dit --version
```

The checksum comes from the same release page as the archive. It catches a damaged download, not a replaced release;
write the digest in your own records if you install the same version on several servers.

The `musl` build is static and runs on any distribution. The `gnu` build needs glibc 2.39 or newer (Ubuntu 24.04,
Debian 13). Both contain the web pages, so there is nothing else to install.

Every command that touches the server's files must run as the `dit` user, with the same two folders the service uses.
Define this once per terminal; the rest of this page uses it:

```bash
as_dit() { sudo -u dit env HOME=/var/lib/dit/home XDG_CONFIG_HOME=/var/lib/dit/config "$@"; }
cd /
```

## 2. HTTPS

DIT does not terminate TLS. [Caddy](https://caddyserver.com/docs/install) does, and gets the certificate itself. Add the
block from [`packaging/caddy/Caddyfile`](../packaging/caddy/Caddyfile) to `/etc/caddy/Caddyfile`, change the name, then:

```bash
caddy validate --config /etc/caddy/Caddyfile
systemctl reload-or-restart caddy
```

Another proxy works too if it keeps the `Host` header, passes WebSockets through, and sets `X-Forwarded-For` to the
client's address (failed sign-ins are counted by it).

If you use a firewall, for example `ufw`: `ufw allow OpenSSH`, `ufw allow 80,443/tcp`, `ufw enable`.

## 3. The first admin

Do this once, by hand, **before** the service runs: both need port 7700.

```bash
as_dit /usr/local/bin/dit serve --public-url https://dit.example.com \
  --root /var/lib/dit/workspaces --port 7700 --init
```

It prints a link that makes the first admin. The link works once, for one hour, and only while this command runs. Anyone
who has it can become the admin, so do not paste it into a chat or a ticket. Open it, fill in the page, then press
Ctrl-C.

If the link expired, run the command again. Once anyone has an account, `--init` refuses to run.

## 4. The service

Install [`packaging/systemd/dit.service`](../packaging/systemd/dit.service) as `/etc/systemd/system/dit.service` and
change the public URL in it. Do not add `--init`: the link would be written to the journal. Then:

```bash
systemd-analyze verify /etc/systemd/system/dit.service
systemctl daemon-reload
systemctl enable --now dit
```

Check it:

```bash
systemctl is-active dit
ss -ltn | grep 7700                                                  # 127.0.0.1:7700, nothing else
curl -s -o /dev/null -w '%{http_code}\n' https://dit.example.com/    # 200
```

And from another machine, `curl http://dit.example.com:7700/` must fail to connect.

## 5. Workspaces from the forge

**Check the forge's host key first.** DIT trusts a host it has never seen, because there is nobody at a terminal to ask.
Put the key in place yourself, and that never happens:

```bash
ssh-keyscan -t ed25519 github.com > /tmp/forge.keys
ssh-keygen -lf /tmp/forge.keys      # compare with the fingerprint your forge publishes
as_dit tee -a /var/lib/dit/home/.ssh/known_hosts < /tmp/forge.keys
```

GitHub publishes its fingerprints
[here](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints).

**Then, in the browser, as an admin:**

1. **Settings → Workspaces → Show the deploy key.** The server makes its key the first time and never replaces it.
2. Add it to the repository as a deploy key **with write access**. Read access is not enough: what people change in the
   browser is pushed.
3. **Add workspace**, with a name and `git@github.com:acme/plan.git`.

DIT clones it, sets up the merge driver and syncs it every 15 seconds. The list shows **In sync** when it works.
An `https://` address works for public repositories only, and a token inside the address is refused.

### More than one private repository on GitHub

GitHub accepts a deploy key on
[one repository only](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys).
Either add the server's key to a machine user that can write to all of them, or give each further repository its own key
and an SSH alias:

```bash
as_dit ssh-keygen -t ed25519 -N "" -C dit-server-second -f /var/lib/dit/home/.ssh/second
as_dit tee -a /var/lib/dit/home/.ssh/config <<'EOF'
Host github-second
	HostName github.com
	HostKeyAlias github.com
	IdentityFile ~/.ssh/second
	IdentitiesOnly yes
EOF
cat /var/lib/dit/home/.ssh/second.pub      # the deploy key for that repository
```

Then add the workspace as `git@github-second:acme/second.git`.

### Change the server's key

Make the new key beside the old one, and remove the old one from the forge last:

```bash
S=/var/lib/dit/home/.ssh
as_dit ssh-keygen -t ed25519 -N "" -C "dit-server-$(date +%F)" -f $S/id_ed25519.new
cat $S/id_ed25519.new.pub                  # add it to the forge, with write access
as_dit env GIT_SSH_COMMAND="ssh -i $S/id_ed25519.new -o IdentitiesOnly=yes" \
  git -C /var/lib/dit/workspaces/plan push --dry-run origin main
as_dit mv $S/id_ed25519.new $S/id_ed25519
as_dit mv $S/id_ed25519.new.pub $S/id_ed25519.pub
```

When the list still says **In sync** a minute later, remove the old key from the forge. No restart is needed.

## 6. Invite people

**Settings → People → Make invite link**, choose a role, and send the link yourself. It works once, for 7 days.

| Role | Can |
| --- | --- |
| `viewer` | Read every workspace. The right start for a stakeholder. |
| `member` | Also write: issues, docs, comments, claims, the board. The page offers this role first, so change it for a viewer. |
| `admin` | Also manage people, invites, workspaces and settings, and see the deploy key |

- **Who made a change.** DIT shows the person by alias. From 0.21.0, git's author is the person, with the name and
  email of their account, and the committer is the server (`dit <dit@dit.local>`); before, the server was both. The message ends with
  `Dit-Author: <alias>`. An account without an email is recorded as `<alias>@dit.local`. To show another server name on
  the forge, set `user.name` and `user.email` with `git config` in that clone.
- **People type their own name and email**, and DIT does not check that the address is theirs. A forge shows a commit
  under whichever of its accounts has that email, so look at the addresses in **Settings → People** after someone joins.
- **Sessions** end when a person signs out, when an admin removes them, or after 30 days unused. A restart keeps them. A
  changed role applies at once.
- **A forgotten password** (from 0.21.0). In **Settings → People**, press the key button beside the person and send them
  the link yourself. They choose the new password; you never see it. The link works once, for 24 hours, and a new link
  ends the one before. Using it signs them out everywhere else. Until then the old password still works, so if someone
  else may know it, remove the person instead and invite them again: with the same alias their work stays theirs.
- **Links end with the admin who made them** (from 0.21.0). Removing an admin, taking the role away, or resetting an
  admin's password ends the invites and reset links they made that nobody has used yet. Make new ones for the people
  still waiting. Look at **Settings → People** afterwards for accounts you do not know.
- **A link opened where DIT is already open** shows its form there, and leaves the address bar at once. Joining or setting
  a password signs that browser in as the person the link was for; **Back to DIT** leaves the link unused.
- **The last admin forgot theirs.** Nobody on the page can help, so make the link on the server, while DIT runs:

  ```bash
  as_dit /usr/local/bin/dit serve --public-url https://dit.example.com --reset-password farid
  ```

  It prints the link and exits. Run it as the `dit` user: as root it looks for the accounts in another folder.
  Whoever can run commands as that user can do this for anyone, so keep that access small. Two admins avoid the need.
  If the link is refused, an admin made or used another one in the same instant: run the command again.
- **After repeated failed sign-ins** (5 for one alias, 50 from one address) sign-in waits up to 15 minutes.

## 7. AI sessions and developers

They do not sign in to the server. They work in their own clone, and the forge carries the changes both ways. Give an AI
workstation **its own** forge identity — a machine user or its own deploy key — never the server's key or a person's.
Then you can stop one without the others.

```bash
git clone git@github.com:acme/plan.git && cd plan
dit install-driver                          # do this before the first sync
dit workspace add . --name plan
export DIT_ME=agent-1                       # the alias its changes carry; one per machine or agent
dit -W plan ai spec                         # the guide an agent reads first
dit -W plan ready                           # what can be started
dit -W plan issue comment '#12' "Done"      # quote '#12': a bare # starts a comment in the shell
dit -W plan sync                            # fetch, rebase, push
```

`dit sync --watch` keeps syncing, and `dit wait` waits for work to arrive.

## Back up and restore

The forge has everything that synced. Only the server has: accounts, the workspace list, its SSH keys, and changes not
pushed yet. The backup holds password hashes and private keys: encrypt it and keep it private.

```bash
umask 077
systemctl stop dit
tar -C / -czf "/root/dit-$(date +%F).tar.gz" \
  --exclude=.dit-cache \
  --exclude=var/lib/dit/config/dit/team/sessions.json \
  --exclude=var/lib/dit/config/dit/team/invites.json \
  --exclude=var/lib/dit/config/dit/team/resets.json \
  var/lib/dit usr/local/lib/dit etc/systemd/system/dit.service etc/caddy/Caddyfile
systemctl start dit
```

What is left out, and why:

- `.dit-cache` is the index. DIT builds it again from git.
- `sessions.json`, `invites.json` and `resets.json`: an old copy would bring back sessions that were ended and links
  that were used. Without them, everyone signs in again and you make new links.

**Restore on a clean server.** Stop the old one first, or remove its key from the forge: two servers must not run from
one backup. Then, as root:

```bash
apt-get install -y git openssh-client curl sudo      # and Caddy, as in step 2
useradd --system --home-dir /var/lib/dit/home --shell /usr/sbin/nologin dit
tar -C / -xpzf dit-2027-01-31.tar.gz                 # replaces /etc/caddy/Caddyfile
install -m 755 /usr/local/lib/dit/dit-0.20.2 /usr/local/bin/dit
systemctl daemon-reload
systemctl reload-or-restart caddy
systemctl enable --now dit
```

Point the DNS name at the new server. People sign in with the passwords they had, and changes the old server had not
pushed go out at the first sync. Then:

- Look at **Settings → People**: someone removed after the backup is back, and must be removed again.
- If the old server was lost or broken into, change every key in `/var/lib/dit/home/.ssh`.

Try a restore before you need one.

## Upgrade and roll back

Read the release notes, take a backup, then download and check the new version as in step 1, up to the copy in
`/usr/local/lib/dit`. Then:

```bash
systemctl stop dit
install -m 755 "/usr/local/lib/dit/dit-$version" /usr/local/bin/dit
systemctl start dit
dit --version && systemctl is-active dit
```

To roll back, run the same three lines with the older `version`. If the newer version changed files in a workspace,
restore the backup as well.

A workspace that says `needs a human` before the upgrade frees itself at the first sync after it, and shows `held`
instead. Edits somebody had half finished by hand in the stopped files on the server are discarded, so finish or copy
them first. Saved changes stay. If changes were saved on top of the unfinished merge, the journal names a
`refs/dit/undone/…` that keeps them, and the workspace says `Needs attention` until you
[have looked at them](#look-at-changes-that-were-set-aside).

`sudo dit upgrade 0.20.2` also works: it checks the download and keeps the `musl` or `gnu` build you have. Without a
version it takes the latest release, and it keeps no old copy. The `dit` user cannot run it, because the binary is
root's.

## When something is wrong

Start here:

```bash
systemctl status dit
journalctl -u dit -n 50
as_dit dit -W plan doctor
```

The journal has sync problems, failed sign-ins with the address they came from, and password resets. A failed sign-in
names the person only when that alias exists, because people sometimes type a password there.

**Settings → Workspaces** shows each workspace's sync state and what to do about it. Hold the pointer over **Needs
attention** for the file or git's own words; `dit doctor` prints them too. Before 0.21.0 every forge problem showed as
`offline`.

| You see | It means | Do |
| --- | --- | --- |
| "Permission denied (publickey)" while adding a workspace | The forge does not have the key, or `HOME` is not the `dit` user's home | Add the deploy key. Compare `HOME` in the unit with `getent passwd dit`. |
| "that repository is not a DIT workspace" | It has no `.dit/config.yaml` | Run `dit init` in it, push, add it again |
| "The forge cannot be reached right now" | The network or the forge is down for the moment | Nothing: DIT tries again. If it stays for hours, check the server's network and the forge's name. |
| Needs attention, "refused this machine's key" | The key was removed from the repository, or replaced | Add the deploy key again, with write access |
| Needs attention, "does not find the repository" | It was moved or deleted; a forge also says this when the key may not see it | Check the key first, then the address: `as_dit git -C /var/lib/dit/workspaces/plan remote -v` |
| Needs attention, "does not accept changes" | The key can only read, or the branch is protected | Give the key write access, or let it push to the branch |
| Needs attention, "a reason DIT does not recognise" | git failed with words DIT has no rule for. It asks for a person rather than stay quiet; the next sync that works clears it. | `dit doctor` prints git's own message |
| Needs attention, "the forge's host key changed" | The forge has another host key, or someone is in between | Find the new fingerprint on the forge's site. Only if it matches: `as_dit ssh-keygen -R <host>`, then add the key as in step 5. |
| Needs attention, `dirty tree` | A file in the server's clone was changed by hand, or the server was killed in the middle of a [save](#a-save-that-was-killed) | `as_dit git -C /var/lib/dit/workspaces/plan status`, then commit the file (`commit -m`, because nothing can be saved while an editor is open) or put it back |
| Needs attention, "changes made here wait for a developer" (`held` in `dit doctor`) | People here and on the forge changed the same lines. Saving still works; nothing arrives from the forge until this is merged | A developer [merges the held branch](#merge-what-the-server-held) |
| Needs attention, "Branch dit-held/… stays on the forge" | The branch has changes that DIT does not find in `main` | A developer merges it as below, or deletes it on the forge when everything on it is in `main` or nobody needs it |
| Needs attention, "They are kept on the server as refs/dit/undone/…" | Changes were saved on top of an unfinished merge, or stood alone when it was undone | [Look at them, bring them back or remove them](#look-at-changes-that-were-set-aside) |
| Needs attention, "has kept this workspace locked for more than five minutes" | A DIT program hangs, or DIT 0.21.0 or older was killed while it wrote | `systemctl restart dit`. If it says so again and `ps -u dit -o pid,etime,args` lists nothing but `dit serve`, stop the service, remove the file it names, and start it |
| Needs attention, "git is at work in this workspace, or was stopped in the middle" | Somebody runs git in the server's clone, for example a `git commit` with the editor open, or a git was killed | Finish that git. If there is none, [clear its lock](#clear-the-lock-of-a-git-that-was-killed) |
| Needs attention, "has DIT's own folder `.dit-cache` committed" | Somebody committed the folder DIT keeps its index in. The server takes nothing from the forge until it is gone; reading and saving still work | In a clone: `git pull`, `git rm -rf .dit-cache`, commit, push. The server then catches up by itself |
| Needs attention, "git tracks `.dit-cache` in this repository", and the workspace does not open | The same folder is already in the server's clone, from a `git pull` by hand or from before this version | [Remove it from the server's clone](#remove-a-cache-folder-that-came-from-git) |
| "nothing was saved: this workspace stopped halfway through a sync" | The server was stopped in the middle of a sync | Wait two minutes: it clears by itself. If it stays, or the list says "syncing stopped", [undo it by hand](#undo-an-unfinished-sync-by-hand) |
| 502 in the browser | Caddy runs, DIT does not | `journalctl -u dit` |
| "Address in use" | `--init` and the service at the same time, or another program | Stop one of them |
| "this server only answers at its public address" | The name in the browser is not the one in `--public-url`, or the proxy changes `Host` | Make them the same |
| "this request did not come from DIT's own page" | `--public-url` has another scheme, name or port than the browser | Make them the same |
| Nobody can sign in; `dit doctor` or the journal says `accounts.json can be read by other users`, or that it cannot be read | Its permissions or its owner were changed | `chown dit:dit` and `chmod 600` on the file it names, then `systemctl restart dit` |
| No certificate | DNS does not point here, or port 80 or 443 is closed | `journalctl -u caddy` |
| Two issues have the same `#number` | Two clones made an issue at the same time | Use the `ref`, which never changes. From 0.21.0, `dit renumber --duplicates` in one clone repairs the numbers. |

### Merge what the server held

When people here and on the forge change the same lines, the server keeps its own version, and saving goes on. It puts
its waiting changes on a branch of the forge, `dit-held/…`, and takes in nothing new from the forge until a developer
has merged that branch into `main`. Admins see this in **Settings → Workspaces**; members and viewers are not told, so
do it soon.

In your own clone, not on the server:

```bash
dit install-driver && dit doctor            # the merge needs DIT's merge driver
git fetch origin
git switch main && git pull --no-rebase origin main
git merge origin/dit-held/abf65a564742      # the name is in Settings → Workspaces
# in each file git names: keep what is right, delete the <<<<<<< ||||||| ======= >>>>>>> lines
git add docs/plan.md && git commit
git push origin main                        # refused? git pull --no-rebase origin main, push again
```

The list says **In sync** again within a minute, and the server removes the branch.

- **Merge it.** Do not rebase, squash or cherry-pick it, and do not push the merge with `dit sync`: those make new
  commits. The server tries again when `main` moves, but if you edited the text it collides again, or it cannot tell
  that the branch is finished and leaves it. If that happened, merge the branch once more, keep `main`'s text
  (`git checkout --ours docs/plan.md`), commit and push.
- **Nothing on that branch gets lost.** The server never overwrites it, and deletes it only when every change on it is in
  `main`. Otherwise the branch stays, and the list says so until you merge it or delete it.
- **Do not `git reset` the clone on the server while it is held.** The branch on the forge still has the changes, but
  they leave the server's pages until the branch is merged.
- **"could not be sent there"** in the list: look for a branch rule that blocks `dit-held/*`, or a deploy key that can
  only read. The changes are safe on the server, and it tries again at every sync.
- CI that runs on every pushed branch runs on `dit-held/*` too.

### Look at changes that were set aside

Only for whoever runs the server. The list names a `refs/dit/undone/…`; put its last part in `id`:

```bash
id=0f3c5a7b9d1e
plan() { as_dit git -C /var/lib/dit/workspaces/plan "$@"; }
plan log --patch origin/main..refs/dit/undone/$id                      # what it has that main does not
plan push origin refs/dit/undone/$id:refs/heads/look-at-$id            # needed: a developer merges this branch
plan update-ref -d refs/dit/undone/$id                                 # not needed, or pushed: clear the notice
```

It also clears by itself once the changes are in `main`.

### Clear the lock of a git that was killed

While git changes a clone it keeps the file `.git/index.lock`. DIT removes one only when it can prove that its own git
was killed. While it is there, nothing is saved. Never remove it while a git runs: that git's commit could then not be
finished properly.

```bash
ps -e -o user,pid,etime,args | grep '[g]it '              # any git in this clone, by anybody? let it finish, stop here
systemctl stop dit
rm /var/lib/dit/workspaces/plan/.git/index.lock
as_dit git -C /var/lib/dit/workspaces/plan reset -q       # needed: the old index may not fit the last commit, and sync stops then
as_dit git -C /var/lib/dit/workspaces/plan status         # only changes you know? commit them or put them back
systemctl start dit
```

If `status` says a rebase is in progress, use the next section instead of `reset`.

### A save that was killed

When the server is killed in the middle of a save, the files it had written stay in the clone, uncommitted. DIT does not
commit them by itself, and later saves of other files leave them out. If something new arrives from the forge, the
workspace needs attention with `dirty tree`, and the message names the files.

```bash
cd /var/lib/dit/workspaces/plan
as_dit git status                                        # which files wait
as_dit git diff HEAD                                     # what changed in them
as_dit git commit -a -m "finish a save that was stopped" # keep the changes; `git add` a new file first
as_dit git restore --staged --worktree -- <file>         # or put a file back
```

### A file that is too old to save

If a save is refused because a file "is older here than in the last commit", git moved the branch without the folder.
`dit doctor` lists the files. Look at `git diff HEAD -- <file>` first: commit the file if the text in the folder is the
one to keep, otherwise use the `git restore` command from the message.

### Remove a cache folder that came from git

DIT does not open a `.dit-cache` that git tracks: whoever committed it could have put anything in it. The other
workspaces are not affected, and the server does not need a restart.

```bash
cd /var/lib/dit/workspaces/plan
as_dit git rm -rf .dit-cache                             # the name as DIT's message spells it
as_dit git commit -m "remove DIT's cache folder from git"
```

DIT makes a fresh index, and the next sync pushes the commit. If somebody already removed the folder on the forge,
`as_dit git pull --rebase` is enough. Do not use `git rm --cached`: it leaves the files on the disk, and DIT would then
take them for its own. Look at who committed the folder; it does not happen by accident while `.gitignore` lists it.

### Undo an unfinished sync by hand

DIT does this itself. It cannot when git's notes about the unfinished merge are damaged, for example after a full disk or
a power cut; `git rebase --abort` fails then as well. Saved changes are on the `main` branch and are not touched; edits
made by hand in the files of the unfinished merge are lost.

```bash
systemctl stop dit
ps -e -o user,pid,etime,args | grep '[g]it '             # nothing may be listed for this clone
cd /var/lib/dit/workspaces/plan
as_dit git update-ref refs/dit/undone/by-hand HEAD       # keep what the merge had so far
as_dit rm -rf .git/rebase-merge .git/rebase-apply .git/index.lock
as_dit git checkout -f main
systemctl start dit
```

Then [look at `by-hand`](#look-at-changes-that-were-set-aside) and remove it. If a workspace still says "syncing
stopped", `dit doctor` prints git's message.

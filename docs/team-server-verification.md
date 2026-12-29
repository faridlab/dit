# Team server: what was run to check the runbook

**Local container verification, 2026-12-29. Not staging and not production.** Everything ran in throwaway containers on
one arm64 Mac. A run on a real server, with a real name and a real forge, is still to be done; record it here under its
own date when it is.

| | |
| --- | --- |
| DIT | 0.20.2, the published `aarch64-unknown-linux-musl` release, SHA-256 `b7cf5f297703b05257fed6f4d7e4177412472fd8d177d5e4024d1ec3dd6de6dc`. The source tree was at 0.21.0, unreleased and not run. |
| Main run | Debian 12, glibc 2.36, systemd 252 as PID 1, Caddy 2.6.2 and git 2.39.5 from the distribution |
| Second run | Ubuntu 24.04.5, glibc 2.39, systemd 255, Caddy 2.6.2: the runbook's own command blocks, taken from the page |
| Forge | A container with `sshd` and two bare repositories, called `forge.example.com` |
| Workstation | A container with a developer, a separate `agent` user with its own key, and Chromium |
| TLS | The packaged Caddyfile plus one line, `tls internal`: Caddy's own certificate authority, trusted by the workstation |

"API" below means `curl` through Caddy with the person's session cookie.

## Results

| Check | How | Result |
| --- | --- | --- |
| Pinned install | Version URL, `sha256sum -c` | `OK`; an archive with extra bytes was refused; no web build step, and the pages were served |
| Pinned `install.sh` | `DIT_RELEASE_BASE=…/download/v0.20.2` | Checked and installed 0.20.2 |
| x86_64 | Both archives, in an emulated Debian 12 | Both checksums `OK`; the musl build ran and served a page (200); the gnu build refused to start (`GLIBC_2.39 not found`), as documented |
| Unit file | `systemd-analyze verify` on both distributions | No output, exit 0 |
| First admin | `--init` in the foreground as `dit`, then the link's token by API | Admin made; the same link again 403; `--init` again refused, exit 1 |
| Service | `systemctl enable --now dit`, runs as `dit` | Active; sessions survived a restart, `SIGKILL` (restarted by systemd) and a container restart |
| Port 7700 | `ss -ltn`; `curl` from another container | Bound to `127.0.0.1` only; connection refused from outside |
| HTTPS | `curl` and Chromium through Caddy | HTTP/2 200; `http://` redirected (308); cookie `__Host-`, `HttpOnly`, `Secure`, `SameSite=Strict`, invisible to scripts |
| Wrong host or origin | Request around the proxy; `Origin: https://evil.example` | 403 and 403 |
| Live updates | Chromium on the issue list while the AI clone pushed an issue | WebSocket 101; the issue appeared without a reload in 2.6 s |
| Forge host key | `ssh-keyscan`, fingerprint compared, then the clone | Same fingerprint. After the forge's key was swapped, sync stopped with git's warning |
| Workspace from the forge | API, before and after the deploy key was added | 400 naming the deploy key, then 201; `synced` |
| Second key by SSH alias | `git@forge-second:second.git` | 201, `synced` |
| Key rotation | The runbook's commands, then the old key removed from the forge | An issue made afterwards reached the forge |
| Invites | One viewer, one member, by API | Joined with the right role; each link refused the second time |
| Viewer | API and Chromium | Read 200, write 403, people and key 403; no "New issue" button |
| Member | API, and typed into the page in Chromium | Issue made; invites, settings and new workspaces 403 |
| Who made it | `git log` on the forge | `Dit-Author: member-one`; the git author is `dit <dit@dit.local>` |
| AI clone | Own user, key and `DIT_ME`; `ai spec`, `ready`, `issue set`, `comment`, `sync` | Saw the member's issue; its status change, comment and new issue were on the server within 20 s |
| Conflict | The same line of a page changed on both sides | `needs a human`; reading worked, saving in that workspace failed (500), the other workspace was fine; `synced` after the runbook's steps |
| Uncommitted file | A file changed by hand in the clone | `dirty tree`; `synced` once it was put back |
| Accounts file at mode 644 | `chmod 644`, sign-in, restart | Nobody could sign in and the service would not start; the journal named the fix |
| Removed person | Removed, then invited with the same alias | Old session 401 at once; new sign-in worked; the last admin could not be removed (409) |
| Roll back, upgrade | 0.20.2 → 0.20.1 → 0.20.2 by copying the kept binary | Same issues and sessions each time |
| `dit upgrade 0.20.1` | As `dit`, then as root on a copy | Permission denied, then replaced; the result started on glibc 2.36 |
| Backup and restore | Forge stopped, issue made, backup, clean Debian container, forge started | No `.dit-cache` in the backup; the same passwords worked, the old session did not; all issues were there, and the unpushed one reached the forge |

## Not checked

- What a server does with colliding changes since [ADR 0040](adr/0040-a-team-server-holds-colliding-changes-on-a-branch.md).
  The "Conflict" row above is the old behaviour. To be run in the same containers once it is released: change the same
  line of a page on both sides; save an issue in the browser (201); the forge has `dit-held/…`; merge it from the
  workstation; the server says `synced` and the branch is gone.
- A real server, DNS name, firewall, or certificate from a public authority.
- GitHub, GitLab or any other hosted forge. The one-repository rule for deploy keys is from GitHub's documentation.
- systemd on x86_64, and x86_64 on real hardware.
- `ufw`, and any proxy other than Caddy.
- 0.21.0 as a server. Between v0.20.2 and this commit, `dit serve`, the accounts, the registry and the server's guard
  did not change; the git and index code did.
- Setup, join, invites and adding a workspace as pages. They were done through the API those pages call.
- The 30-day session, 7-day invite and one-hour setup limits, and the sign-in wait. They were read in the source.
- Many people at once, large workspaces, and a server that runs for days.

# Reset a forgotten password on a team server

- An admin makes a reset link for a person in **Settings → People** and sends it to them. The
  person opens it and chooses a new password; the admin never sees it. The link works once, for
  24 hours. Using it signs the person out everywhere else.
- When the last admin is locked out, `dit serve --public-url <url> --reset-password <alias>`,
  run as the server's user, prints such a link and exits. The server can keep running.
- Removing a person ends their open link. An admin who is removed, loses the role or gets a new
  password leaves no working link behind: the invites and reset links they made end too.
- A reset or invite link opened in a tab where DIT is already open now shows its form, and its
  token leaves the address bar at once. Before, nothing happened and the token stayed there.
- Leave `team/resets.json` out of backups, as you do `sessions.json` and `invites.json`.
- The people list shows each person's name, alias and email again: the role field took the whole
  row and left no room for them.

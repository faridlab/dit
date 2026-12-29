# A sync that cannot work says so

- When the forge refuses the server for good — its host key changed, the key was removed or can
  only read, the repository or branch is gone, the certificate is not trusted — **Settings →
  Workspaces** shows "Needs attention" with a sentence that says what to do. Before, all of
  these showed `offline`, like a network that is down for a minute.
- A failure DIT does not recognise also asks for attention. The next sync that works clears it.
- `dit sync --watch`, `dit wait` and `dit doctor` name the new state, `cannot sync`, and show
  git's own message after the plain sentence.
- git is asked for English messages while fetching and pushing, so this works in every language.
- On a team server only an admin gets git's own message: it can name the forge, the repository and
  files on the server.

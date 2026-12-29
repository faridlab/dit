# Git names the person who made a change on a team server

- A change made in the browser of a team server is committed with the signed-in person's name
  and account email as git's author. The committer is still the server, and the `Dit-Author`
  line stays. Before, git and the forge showed `dit` for everyone.
- A settings change on a team server names the admin who made it.
- A page you added on a team server no longer arrives as news to you, and arrives to others
  under your alias.
- Nothing changes for `dit ui` or the CLI, and commits already made keep their author.

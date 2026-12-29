# Reporting a security problem

Please do not open a public issue for a security problem. Report it privately on GitHub: open the
repository's **Security** tab and choose **Report a vulnerability**.

Say which version you use (`dit --version`), what somebody could do with the problem, and the
smallest steps that show it.

## What counts

DIT reads repositories other people can write to, and a team server is on the internet. These are
problems we want to hear about:

- a file in a repository that makes DIT run a program, send a request, or read or write outside
  the workspace;
- content that runs a script in the browser UI;
- a way around sign-in, a role, or the session token of the local server;
- a merge or a sync that loses committed work without saying so.

`DESIGN.md` §17 describes what DIT treats as hostile input and how it is held back.

## Supported versions

Only the newest release gets fixes. `dit upgrade` installs it.

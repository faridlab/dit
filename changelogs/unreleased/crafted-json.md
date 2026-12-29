# A crafted JSON file can no longer crash DIT

A `tsconfig.json` written for the purpose could end the whole program when DIT read it for the code
map, and a `.dit-cache/sync.json` committed to a repository could do the same to `dit doctor` and
to the list of workspaces. Someone who could push to a repository could stop a team server this way.
DIT now reads such a file, or passes over it, and carries on.

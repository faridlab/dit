# Notes that know when they are stale

- `dit docs note "<title>" --pin <pin>` writes a page under `docs/notes/` carrying a
  `dit-note` fence: a fact with its why, pinned to what it describes — a code symbol
  (`symbol <root>:<path> <name>`, fresh while the file still defines it, wherever it
  moved inside the file), a range of lines (`lines <path> <a>-<b>`, hashed at HEAD, fresh
  while exactly those lines hold), or a branch (`branch <name>`, stale once merged or
  deleted). Pinning to a whole file is deliberately not offered: it would flag stale on
  every unrelated edit, and stale warnings nobody believes are worse than none.
- `dit doctor` recomputes every pin and names the notes whose pin moved — and stays quiet
  while they hold. A note pinned to something that does not exist is refused at birth.

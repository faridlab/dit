# Files with non-ASCII names are read

git writes a path with characters outside ASCII in quotes unless asked for
NUL-separated output, and the quoted form names no file. An issue or page with
such a name was left out of the index and its history. Every path listing now
asks for NUL separators. Run `dit reindex` once to pick up what was missed.

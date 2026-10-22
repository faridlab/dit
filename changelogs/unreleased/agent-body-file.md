# Bodies from files and stdin, and templates an agent can fill

- `dit issue comment` and `dit issue new` take `--body-file <path|->`: the body is read
  from a file, or from stdin when the path is `-`. An agent can write a multi-paragraph
  report without shell quoting, and post it with one summary line in the conversation and
  the full text on the issue.
- `dit templates show <name>` prints a template's skeleton — the read side of
  `dit templates edit`. Together with `--body-file`, a templated comment can be filled
  non-interactively: read the skeleton, fill it, post
  `dit issue comment '#<n>' --template <name> --body-file -`. Posting the skeleton
  untouched is refused, the file form like the editor form. The agent guide teaches the
  pattern.

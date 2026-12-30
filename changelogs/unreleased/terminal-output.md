# Clean output in the terminal

- `dit list | head`, and any other command whose reader stops early, ends quietly. Before, it
  printed a crash message. Its exit code is then 141, as for other programs in a pipe.
- `dit inbox`, `dit wait`, `dit arrivals`, `dit list`, `dit board` and the fields
  and history in `dit issue show` no longer pass control characters on from a title, a lane or a comment. Such a title could clear
  the screen or pretend to be another line.

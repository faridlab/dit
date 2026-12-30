# Clean output in the terminal

- `dit list | head`, and any other command whose reader stops early, ends quietly. Before, it
  printed a crash message. Its exit code is then 141, as for other programs in a pipe.

# A newer SQLite under the index

DIT's index now runs on SQLite 3.54.1. The version before it could return leftover memory of the
program when it opened a database file, and the `-wal` file beside it, that somebody had crafted.
An index you already have goes on working: there is nothing to rebuild.

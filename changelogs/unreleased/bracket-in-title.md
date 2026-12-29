# A bracket in a title no longer hides an issue

An issue titled `Restore [draft`, with a bracket that never closes, was written
in a form DIT itself could not read back, so no command could find it. Such a
value is now written in quotes. Files that already hold one need the quotes
added by hand: `dit reindex` names them.

# Issues in a clone with Windows line endings can be changed

Git for Windows writes other line endings on checkout. DIT showed the issues of such a clone, but
refused every change: "frontmatter must open with a `---` line". Now it reads these files, and
saves them with its own line endings, so a commit holds only what changed.

A digest made on Windows from a file in the workspace now names that file by its place in the
workspace, so DIT can say when it changed. Before, it held the full path on that machine.

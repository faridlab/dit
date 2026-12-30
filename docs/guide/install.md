# Install DIT

The short way, for Homebrew or one command, is in the [README](../../README.md#install).

The installer downloads the release binary for your platform and installs it
only if it matches the SHA-256 published beside it. On Linux it picks the
glibc build where glibc is 2.39 or newer, and the static build everywhere
else.

## By hand

Download the archive for your platform from the
[latest release](https://github.com/faridlab/dit/releases/latest), check it
against its `.sha256` file, and put `dit` on your `PATH`.

| Platform | Archive |
|---|---|
| macOS, Apple silicon | `dit-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `dit-x86_64-apple-darwin.tar.gz` |
| Linux, x86_64, glibc 2.39+ | `dit-x86_64-unknown-linux-gnu.tar.gz` |
| Linux, arm64, glibc 2.39+ | `dit-aarch64-unknown-linux-gnu.tar.gz` |
| Linux, x86_64, any (static) | `dit-x86_64-unknown-linux-musl.tar.gz` |
| Linux, arm64, any (static) | `dit-aarch64-unknown-linux-musl.tar.gz` |
| macOS app | `DIT-macos.zip` |

## From source

You need Rust 1.89 or newer with the `wasm32-unknown-unknown` target, Node.js 22,
[`just`](https://github.com/casey/just) and
[`wasm-pack`](https://rustwasm.github.io/wasm-pack/).

```bash
git clone https://github.com/faridlab/dit && cd dit
just wasm-build                  # the editor's Markdown bridge
npm ci --prefix apps/web && npm run build --prefix apps/web
cargo install --path crates/dit-cli --features embed-ui --locked
```

For the command line alone, `cargo install --path crates/dit-cli --locked` is
enough: everything works except the browser UI.

## On Linux

**Requirements**

- Any distribution. The glibc builds need glibc 2.39 (Ubuntu 24.04,
  Debian 13, Fedora 40, or later); everywhere else — Ubuntu 22.04, Debian 12,
  Alpine — the installer picks the static build, which has no such need.
- git 2.28 or newer, and `bash` and `curl` for the installer.

**Where it goes.** The installer puts `dit` in `~/.cargo/bin` if that folder
exists, otherwise in `~/.local/bin`, and tells you when that folder is not on
your `PATH`.

**Running the browser UI.** There is no menu bar app on Linux. Run the server
from a terminal and leave it open:

```bash
dit ui --all        # every workspace on this machine, at http://127.0.0.1:7700
```

It opens your browser with `xdg-open`. Stop it with Ctrl-C. To keep a workspace
synced without the UI, run `dit sync --watch` instead ([more](machines.md)).

**Notifications.** In the browser, open **Settings → Notifications → Notify
me**. While the DIT tab is in the background, you are told when another
session or machine finishes an issue, makes one ready to pick, or comments.

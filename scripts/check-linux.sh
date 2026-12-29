#!/usr/bin/env bash
# Run the Rust lint and tests on Linux, in a container, from any machine with Docker. The image
# carries the newest stable Rust, as CI does, so its lint can be stricter than the local one.
#
#   just check-linux                                  this machine's own architecture
#   DIT_LINUX_PLATFORM=linux/amd64 just check-linux   another one, emulated and slow
#
# The container gets a copy of the working tree (tracked and new files, not ignored ones), so
# nothing in the checkout changes. Builds and downloaded crates are kept in two volumes per
# architecture; `docker volume ls -q -f name=dit-check-linux` lists them for removal.
set -euo pipefail
cd "$(dirname "$0")/.."

platform="${DIT_LINUX_PLATFORM:-linux/$(docker version --format '{{.Server.Arch}}')}"
volume="dit-check-linux-${platform##*/}"

# Compiling and testing as root would hide permission bugs, so only the setup runs as root.
# shellcheck disable=SC2016  # expanded in the container
in_container='
set -euo pipefail
id dit >/dev/null 2>&1 || useradd --create-home dit
rustup component add clippy >/dev/null 2>&1
# Cargo rebuilds a file only when it is newer than the last build, and that build may come from
# another branch whose files were newer, so every file counts as changed now.
mkdir /src && tar -x --touch -C /src -f -
chown -R dit /src /target /usr/local/cargo/registry
cd /src
exec setpriv --reuid=dit --regid=dit --init-groups env HOME=/home/dit bash -euc "
  uname -srm; rustc -V; git --version
  failed=0
  cargo clippy --workspace --all-targets --locked --keep-going -- -D warnings || failed=1
  cargo test --workspace --no-fail-fast --locked || failed=1
  exit \$failed"
'

git ls-files -z --cached --others --exclude-standard |
  COPYFILE_DISABLE=1 tar --null -T - -cf - |
  docker run --rm -i --init --platform "$platform" \
    --memory "${DIT_LINUX_MEMORY:-12g}" --env CARGO_BUILD_JOBS="${DIT_LINUX_JOBS:-4}" \
    --env CARGO_TERM_COLOR=always --env RUSTFLAGS="-D warnings" --env CARGO_TARGET_DIR=/target \
    --volume "$volume-target:/target" --volume "$volume-registry:/usr/local/cargo/registry" \
    rust:1-trixie bash -c "$in_container"

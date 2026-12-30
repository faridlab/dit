#!/usr/bin/env bash
# Check that a folder holds every file of a release, each with the digest its
# `.sha256` names, and nothing else. Prints nothing when all is well.
#
#   scripts/check-release-files.sh <folder>
#
# CI runs it before a release becomes public: `brew`, `dit upgrade` and the
# one-line install all fail for people when a file is missing.
set -euo pipefail

cd "${1:?usage: check-release-files.sh <folder>}"

archives="
dit-x86_64-unknown-linux-gnu.tar.gz
dit-aarch64-unknown-linux-gnu.tar.gz
dit-x86_64-unknown-linux-musl.tar.gz
dit-aarch64-unknown-linux-musl.tar.gz
dit-aarch64-apple-darwin.tar.gz
dit-x86_64-apple-darwin.tar.gz
DIT-macos.zip
"
expected="dit.rb install.sh"
for name in $archives; do expected="$expected $name $name.sha256"; done

digest() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

bad=0
complain() { echo "release: $1" >&2; bad=1; }

for name in $expected; do
  [ -f "$name" ] || complain "$name is missing"
done
for name in *; do
  case " $expected " in
    *" $name "*) ;;
    *) complain "$name is not a file of a release" ;;
  esac
done
for name in $archives; do
  if [ -f "$name" ] && [ -f "$name.sha256" ]; then
    [ "$(digest "$name")" = "$(cut -d' ' -f1 "$name.sha256")" ] ||
      complain "$name does not have the digest in $name.sha256"
  fi
done
exit "$bad"

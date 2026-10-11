#!/usr/bin/env bash
# Install the `dit` CLI: download a release binary when one exists for this
# platform, otherwise build from source. Safe to re-run.

set -euo pipefail

repo="faridlab/dit"
repo_url="https://github.com/${repo}"

say() { printf 'dit: %s\n' "$*"; }
die() { printf 'dit: error: %s\n' "$*" >&2; exit 1; }

# --- where the binary goes ----------------------------------------------------
# Cargo's bin dir when it exists (the usual case on a Rust machine), otherwise
# ~/.local/bin, the XDG conventional spot.

install_to() {
  local src="$1" dest
  if [ -n "${CARGO_HOME:-}" ] && [ -d "${CARGO_HOME}/bin" ]; then
    dest="${CARGO_HOME}/bin"
  elif [ -d "${HOME}/.cargo/bin" ]; then
    dest="${HOME}/.cargo/bin"
  else
    dest="${HOME}/.local/bin"
    mkdir -p "$dest"
  fi
  install -m 755 "$src" "${dest}/dit"
  say "installed ${dest}/dit"
  case ":${PATH}:" in
    *":${dest}:"*) ;;
    *) say "note: ${dest} is not on your PATH — add it to use 'dit'" ;;
  esac
}

# --- build from source ---------------------------------------------------------
# The fallback when no release matches. With npm available the web UI is built
# and embedded, giving a binary that serves the browser UI; without npm the
# binary is CLI-only until rebuilt with --features embed-ui.

build_from_source() {
  command -v git >/dev/null 2>&1 || die "git is required to build from source"
  command -v cargo >/dev/null 2>&1 || die "cargo is required to build from source (https://rustup.rs)"

  # The source repository is private (ADR 0035); ${repo} carries only releases.
  # Someone with access to the source points DIT_SOURCE_URL at a clone URL.
  local source_url="${DIT_SOURCE_URL:-}"
  [ -n "$source_url" ] || die "no prebuilt release for this platform, and DIT's source is not public: set DIT_SOURCE_URL to a git URL of the source you can access"
  local src="$tmpdir/dit-src"
  git clone --depth 1 --quiet "$source_url" "$src"

  local features=""
  if command -v npm >/dev/null 2>&1; then
    say "building the web UI (npm found)"
    (cd "$src" && npm ci --prefix apps/web && npm run build --prefix apps/web)
    features="--features embed-ui"
  else
    say "npm not found — building without the embedded UI ('dit ui' will not serve pages)"
  fi

  # shellcheck disable=SC2086
  (cd "$src" && cargo build --release --locked $features -p dit-cli)
  install_to "$src/target/release/dit"
}

# --- download a release --------------------------------------------------------

# The glibc builds need glibc 2.39 (Ubuntu 24.04, Debian 13, Fedora 40); an
# older Linux — many servers — or one without glibc (Alpine) gets the static
# musl build, which runs anywhere.
linux_libc() {
  local version
  version="$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')"
  [ -n "$version" ] || { echo musl; return; }
  local major="${version%%.*}" minor="${version#*.}"
  minor="${minor%%.*}"
  if [ "$major" -gt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -ge 39 ]; }; then
    echo gnu
  else
    echo musl
  fi
}

target=""
case "$(uname -s):$(uname -m)" in
  Darwin:arm64)  target="aarch64-apple-darwin" ;;
  Darwin:x86_64) target="x86_64-apple-darwin" ;;
  Linux:aarch64) target="aarch64-unknown-linux-$(linux_libc)" ;;
  Linux:x86_64)  target="x86_64-unknown-linux-$(linux_libc)" ;;
  *) say "no prebuilt release for $(uname -s) $(uname -m)" ;;
esac

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

# The SHA-256 of a file, by whichever tool this system has.
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    return 1
  fi
}

if [ -n "$target" ]; then
  # DIT_RELEASE_BASE points at a mirror or a fixed release; by default the
  # latest release of ${repo}.
  base="${DIT_RELEASE_BASE:-${repo_url}/releases/latest/download}"
  archive="dit-${target}.tar.gz"
  url="${base}/${archive}"
  if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL "$1" -o "$2"; }
  elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q "$1" -O "$2"; }
  else
    say "neither curl nor wget found — building from source"
    fetch() { return 1; }
  fi

  if fetch "$url" "$tmpdir/$archive"; then
    # Every archive is published with its digest beside it; a binary whose
    # digest is missing or different is never installed.
    fetch "${url}.sha256" "$tmpdir/${archive}.sha256" ||
      die "the release has no ${archive}.sha256 to check the download against"
    expected="$(awk '{print $1}' "$tmpdir/${archive}.sha256")"
    actual="$(sha256_of "$tmpdir/$archive")" ||
      die "neither sha256sum nor shasum is installed, so the download cannot be checked"
    [ -n "$expected" ] && [ "$expected" = "$actual" ] ||
      die "${archive} does not match its published SHA-256 — not installing it"
    say "checked ${archive} against its SHA-256"
    tar -xzf "$tmpdir/$archive" -C "$tmpdir"
    [ -f "$tmpdir/dit" ] || die "the downloaded archive has no 'dit' binary"
    install_to "$tmpdir/dit"
    exit 0
  fi
  say "no release binary at ${url} — building from source"
fi

build_from_source

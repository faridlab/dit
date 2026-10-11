//! Remotes a team server clones a workspace from (ADR 0037).
//!
//! An admin types a URL into a page; git would happily take far more than a
//! forge address from it. `ext::` and the other remote helpers run programs,
//! `file://` and plain paths read the server's own disk, and a value starting
//! with `-` is an option. So a URL becomes a [`CheckedRemote`] only through
//! [`CheckedRemote::parse`], which accepts exactly the shapes a forge serves —
//! `git@host:path`, `ssh://…`, `https://…` without credentials — and
//! [`clone_remote`] takes nothing else. The clone itself also tells git to
//! allow only those transports, and puts `--` before the URL.

use std::path::Path;
use std::process::Command;

use crate::git::{Repo, VcsError};

/// A URL a team server may clone from. Made only by [`CheckedRemote::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedRemote {
    url: String,
    transport: Transport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Ssh,
    Https,
}

impl CheckedRemote {
    /// Accept a forge address, or say why it is not one.
    pub fn parse(url: &str) -> Result<CheckedRemote, String> {
        let url = url.trim();
        let refuse = |why: &str| {
            Err(format!(
                "`{url}` {why} — use git@host:org/repo.git (with the server's deploy key) \
                 or https://host/org/repo.git"
            ))
        };
        if url.is_empty() {
            return refuse("is empty");
        }
        if url.starts_with('-') || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return refuse("is not a remote address");
        }
        if let Some(rest) = url.strip_prefix("https://") {
            let Some((authority, path)) = rest.split_once('/') else {
                return refuse("names no repository");
            };
            if authority.contains('@') {
                return refuse(
                    "carries credentials, which would be kept in plain text on the server",
                );
            }
            if !valid_host_port(authority) || !valid_path(path) {
                return refuse("is not a forge address");
            }
            return Ok(CheckedRemote {
                url: url.to_owned(),
                transport: Transport::Https,
            });
        }
        if let Some(rest) = url.strip_prefix("ssh://") {
            let Some((authority, path)) = rest.split_once('/') else {
                return refuse("names no repository");
            };
            let host_port = match authority.split_once('@') {
                Some((user, host)) if valid_user(user) => host,
                Some(_) => return refuse("is not a forge address"),
                None => authority,
            };
            if !valid_host_port(host_port) || !valid_path(path) {
                return refuse("is not a forge address");
            }
            return Ok(CheckedRemote {
                url: url.to_owned(),
                transport: Transport::Ssh,
            });
        }
        // The scp-like form: user@host:path. The user is required, which
        // keeps it apart from `ext::…`, `C:\…` and every other `x:y`.
        if let Some((user_host, path)) = url.split_once(':') {
            if let Some((user, host)) = user_host.split_once('@') {
                if valid_user(user) && valid_host(host) && valid_path(path) && !path.contains("::")
                {
                    return Ok(CheckedRemote {
                        url: url.to_owned(),
                        transport: Transport::Ssh,
                    });
                }
            }
        }
        refuse("is not a remote DIT clones from")
    }

    /// The URL, as accepted.
    pub fn as_str(&self) -> &str {
        &self.url
    }
}

fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && !host.starts_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn valid_host_port(authority: &str) -> bool {
    match authority.split_once(':') {
        Some((host, port)) => valid_host(host) && port.parse::<u16>().is_ok_and(|p| p > 0),
        None => valid_host(authority),
    }
}

/// A repository path on the forge: something to name, nothing that climbs
/// out of it or reads as an option.
fn valid_path(path: &str) -> bool {
    let path = path.trim_start_matches('/');
    !path.is_empty()
        && !path.starts_with('-')
        && !path.split('/').any(|part| part == "..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~'))
}

/// Clone `remote` into `to` — over SSH or HTTPS only, never prompting, and
/// trusting an SSH host the first time it is seen (the server has no person
/// at a terminal to answer). Returns the new repository.
pub fn clone_remote(remote: &CheckedRemote, to: &Path) -> Result<Repo, VcsError> {
    let allow = match remote.transport {
        Transport::Ssh => "ssh",
        Transport::Https => "https",
    };
    clone_allowing(remote.as_str(), to, &[allow])
}

fn clone_allowing(url: &str, to: &Path, allowed: &[&str]) -> Result<Repo, VcsError> {
    let parent = to.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| VcsError::Git {
        args: "clone".to_owned(),
        stderr: format!("cannot create {}: {e}", parent.display()),
    })?;
    let mut args: Vec<String> = vec!["-c".into(), "protocol.allow=never".into()];
    for protocol in allowed {
        args.push("-c".into());
        args.push(format!("protocol.{protocol}.allow=always"));
    }
    args.extend(["clone", "--quiet", "--"].map(String::from));
    args.push(url.to_owned());
    args.push(to.display().to_string());
    let out = Command::new("git")
        .args(&args)
        .current_dir(parent)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new",
        )
        .output()
        .map_err(|_| VcsError::GitMissing)?;
    if !out.status.success() {
        return Err(VcsError::Git {
            args: format!("clone {url}"),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    Repo::open(to)
}

/// The server's SSH public key — `~/.ssh/id_ed25519.pub` under `home` — made
/// with `ssh-keygen` the first time and never replaced: it is what the forge
/// was told to trust. This is the key an admin adds as a deploy key.
pub fn ensure_ssh_key(home: &Path) -> Result<String, VcsError> {
    let dir = home.join(".ssh");
    let key = dir.join("id_ed25519");
    let public = dir.join("id_ed25519.pub");
    let read = || {
        std::fs::read_to_string(&public)
            .map(|text| text.trim().to_owned())
            .map_err(|e| VcsError::Git {
                args: "ssh-keygen".to_owned(),
                stderr: format!("cannot read {}: {e}", public.display()),
            })
    };
    if public.exists() {
        return read();
    }
    if key.exists() {
        return Err(VcsError::Git {
            args: "ssh-keygen".to_owned(),
            stderr: format!(
                "{} exists without its .pub — restore it, or move it away to make a new one",
                key.display()
            ),
        });
    }
    std::fs::create_dir_all(&dir).map_err(|e| VcsError::Git {
        args: "ssh-keygen".to_owned(),
        stderr: format!("cannot create {}: {e}", dir.display()),
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let key_path = key.display().to_string();
    let out = Command::new("ssh-keygen")
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "dit-server",
            "-f",
            &key_path,
        ])
        .output()
        .map_err(|_| VcsError::Git {
            args: "ssh-keygen".to_owned(),
            stderr: "ssh-keygen is not installed — install the OpenSSH client".to_owned(),
        })?;
    if !out.status.success() {
        return Err(VcsError::Git {
            args: "ssh-keygen".to_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    read()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// The clone path itself, against a local bare repository — which only a
    /// test may name, by allowing `file` explicitly.
    #[test]
    fn a_clone_lands_as_a_repository_and_other_transports_stay_shut() {
        let tmp = tempfile::tempdir().unwrap();
        let work = Repo::init(&tmp.path().join("work")).unwrap();
        work.set_identity("T", "t@test.local").unwrap();
        std::fs::write(tmp.path().join("work/README.md"), "x\n").unwrap();
        work.add(".").unwrap();
        work.commit("first").unwrap();
        let bare = tmp.path().join("remote.git");
        Repo::clone_to_bare(&tmp.path().join("work"), &bare).unwrap();
        // A file URL in the form git takes on every platform:
        // file:///tmp/x, and file:///C:/Users/x on Windows.
        let path = bare.display().to_string().replace('\\', "/");
        let url = if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };

        let cloned = clone_allowing(&url, &tmp.path().join("srv/plan"), &["file"]).unwrap();
        assert!(cloned.root().join("README.md").exists());

        // The production policy refuses it: only ssh or https are allowed.
        let refused = clone_allowing(&url, &tmp.path().join("srv/other"), &["https"]);
        assert!(
            refused.is_err(),
            "file:// cloned under the https-only policy"
        );
    }
}

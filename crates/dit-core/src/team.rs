//! The people of a team server (ADR 0037): one account per person, with a
//! role and an Argon2id password hash, in a private file in the server's
//! config directory. Never in a repository — a repository is shared with
//! everyone who clones it, and this file is the most sensitive thing DIT
//! keeps.
//!
//! The alias is the person's commit author and comment-file name, so it
//! follows the same rule as every other alias ([`crate::check_alias`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use dit_store::atomic;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::{check_alias, Diagnostic, DitError};

/// Where the open sessions live, inside the config directory.
pub const SESSIONS_FILE: &str = "team/sessions.json";

/// A session unused this long ends.
pub const SESSION_IDLE_DAYS: i64 = 30;

/// A session's last use is written back at most this often, so a busy
/// browser does not rewrite the file on every request.
const TOUCH_EVERY_SECS: i64 = 3600;

/// A point in time, as the session and invite checks take it.
pub type Now = OffsetDateTime;

/// The current time, for callers that do not otherwise depend on `time`.
pub fn now() -> Now {
    OffsetDateTime::now_utc()
}

/// Where open invites live, inside the config directory.
pub const INVITES_FILE: &str = "team/invites.json";

/// How long an invite link works.
pub const INVITE_VALID_DAYS: i64 = 7;

/// Where open password reset links live, inside the config directory.
pub const RESETS_FILE: &str = "team/resets.json";

/// How long a password reset link works. Shorter than an invite: it opens an
/// account that already exists, to someone who is waiting for it.
pub const RESET_VALID_HOURS: i64 = 24;

/// Where the accounts live, inside the config directory.
pub const ACCOUNTS_FILE: &str = "team/accounts.json";

/// Shorter passwords are refused. Long enough to rule out the guessable,
/// short enough for a person who has never used a password manager.
pub const MIN_PASSWORD_CHARS: usize = 10;

/// Longer passwords are refused: hashing cost grows with length, and nobody
/// types a kilobyte.
const MAX_PASSWORD_BYTES: usize = 1024;

/// What a person may do on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Reads everything, writes nothing.
    Viewer,
    /// Writes issues, docs and comments; claims and moves cards.
    Member,
    /// Also manages people, invites, workspaces and settings.
    Admin,
}

impl Role {
    /// The role as it is written in the accounts file and on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Member => "member",
            Role::Admin => "admin",
        }
    }

    /// The role written `text`, or `None` for anything else.
    pub fn parse(text: &str) -> Option<Role> {
        match text {
            "viewer" => Some(Role::Viewer),
            "member" => Some(Role::Member),
            "admin" => Some(Role::Admin),
            _ => None,
        }
    }

    /// May change the workspace.
    pub fn can_write(self) -> bool {
        matches!(self, Role::Member | Role::Admin)
    }

    /// May manage people, invites and workspaces.
    pub fn can_admin(self) -> bool {
        self == Role::Admin
    }
}

/// One person, as everything outside this module sees them — no hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub alias: String,
    pub name: String,
    /// The commit author's email.
    pub email: String,
    pub role: Role,
    /// RFC3339, when the account was made.
    pub created: String,
}

/// What it takes to make an account; the password is passed beside it.
#[derive(Debug, Clone)]
pub struct NewAccount {
    pub alias: String,
    pub name: String,
    pub email: String,
    pub role: Role,
}

struct Stored {
    account: Account,
    hash: String,
}

/// The accounts of one server.
pub struct Team {
    file: PathBuf,
    stored: Vec<Stored>,
}

// The hashes stay out of debug output, whoever prints a `Team`.
impl std::fmt::Debug for Team {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Team")
            .field("file", &self.file)
            .field("accounts", &self.accounts())
            .finish()
    }
}

impl Team {
    /// Read the accounts under `config_dir`; a missing file is a server
    /// with nobody on it yet. A file other users can read is refused: the
    /// hashes in it are worth stealing.
    pub fn load(config_dir: &Path) -> Result<Team, DitError> {
        let file = config_dir.join(ACCOUNTS_FILE);
        let mut team = Team {
            file: file.clone(),
            stored: Vec::new(),
        };
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(team),
            Err(e) => return Err(e.into()),
        };
        refuse_if_readable_by_others(&file)?;
        let bad = |why: &str| DitError::Refuse(format!("{}: {why}", file.display()));
        let root: Value = serde_json::from_str(&text).map_err(|e| bad(&e.to_string()))?;
        let items = root["accounts"]
            .as_array()
            .ok_or_else(|| bad("expected an `accounts` list"))?;
        for item in items {
            let field = |key: &str| {
                item[key]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| bad(&format!("an account without `{key}`")))
            };
            let role = field("role")?;
            team.stored.push(Stored {
                account: Account {
                    alias: field("alias")?,
                    name: field("name")?,
                    email: field("email")?,
                    role: Role::parse(&role)
                        .ok_or_else(|| bad(&format!("unknown role `{role}`")))?,
                    created: field("created")?,
                },
                hash: field("hash")?,
            });
        }
        Ok(team)
    }

    /// Every account, in the order they were made.
    pub fn accounts(&self) -> Vec<&Account> {
        self.stored.iter().map(|s| &s.account).collect()
    }

    /// The account of `alias`, if there is one.
    pub fn get(&self, alias: &str) -> Option<&Account> {
        self.find(alias).map(|s| &s.account)
    }

    /// The account `alias` when `password` is its password. An unknown alias
    /// costs the same hashing work as a known one, so timing does not say
    /// which aliases exist.
    pub fn verify(&self, alias: &str, password: &str) -> Option<&Account> {
        let Some(stored) = self.find(alias) else {
            let _ = verify_hash(dummy_hash(), password);
            return None;
        };
        verify_hash(&stored.hash, password).then_some(&stored.account)
    }

    /// Make an account and save the file.
    pub fn add(&mut self, new: NewAccount, password: &str) -> Result<&Account, DitError> {
        check_alias(&new.alias)?;
        if self.find(&new.alias).is_some() {
            return Err(DitError::Refuse(format!(
                "`{}` is taken — pick another alias",
                new.alias
            )));
        }
        let hash = hash_password(password)?;
        let created = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|e| DitError::Refuse(e.to_string()))?;
        self.stored.push(Stored {
            account: Account {
                alias: new.alias,
                name: new.name,
                email: new.email,
                role: new.role,
                created,
            },
            hash,
        });
        if let Err(e) = self.save() {
            self.stored.pop();
            return Err(e);
        }
        Ok(&self.stored[self.stored.len() - 1].account)
    }

    /// Change a person's role. The last admin cannot be demoted.
    pub fn set_role(&mut self, alias: &str, role: Role) -> Result<(), DitError> {
        let current = self.require(alias)?.account.role;
        if current == Role::Admin && role != Role::Admin {
            self.refuse_if_last_admin()?;
        }
        if let Some(stored) = self.find_mut(alias) {
            stored.account.role = role;
        }
        self.save()
    }

    /// Replace a person's password.
    pub fn set_password(&mut self, alias: &str, password: &str) -> Result<(), DitError> {
        self.require(alias)?;
        let hash = hash_password(password)?;
        if let Some(stored) = self.find_mut(alias) {
            stored.hash = hash;
        }
        self.save()
    }

    /// Whether `alias` still has the password it has here in `now`, a later
    /// reading of the accounts. False when either has no such person.
    pub fn same_password(&self, now: &Team, alias: &str) -> bool {
        match (self.find(alias), now.find(alias)) {
            (Some(before), Some(after)) => before.hash == after.hash,
            _ => false,
        }
    }

    /// Take a person off the server. Their commits keep their name; the last
    /// admin cannot be removed.
    pub fn remove(&mut self, alias: &str) -> Result<(), DitError> {
        if self.require(alias)?.account.role == Role::Admin {
            self.refuse_if_last_admin()?;
        }
        self.stored.retain(|s| s.account.alias != alias);
        self.save()
    }

    fn find(&self, alias: &str) -> Option<&Stored> {
        self.stored.iter().find(|s| s.account.alias == alias)
    }

    fn find_mut(&mut self, alias: &str) -> Option<&mut Stored> {
        self.stored.iter_mut().find(|s| s.account.alias == alias)
    }

    fn require(&self, alias: &str) -> Result<&Stored, DitError> {
        self.find(alias)
            .ok_or_else(|| DitError::Missing(format!("person `{alias}`")))
    }

    fn refuse_if_last_admin(&self) -> Result<(), DitError> {
        let admins = self
            .stored
            .iter()
            .filter(|s| s.account.role == Role::Admin)
            .count();
        if admins <= 1 {
            return Err(DitError::Refuse(
                "this is the last admin — make someone else an admin first".to_owned(),
            ));
        }
        Ok(())
    }

    fn save(&self) -> Result<(), DitError> {
        let accounts: Vec<Value> = self
            .stored
            .iter()
            .map(|s| {
                json!({
                    "alias": s.account.alias,
                    "name": s.account.name,
                    "email": s.account.email,
                    "role": s.account.role.as_str(),
                    "created": s.account.created,
                    "hash": s.hash,
                })
            })
            .collect();
        let doc = json!({
            "_": "DIT team server accounts (ADR 0037). Never commit this file; keep it private (chmod 600).",
            "accounts": accounts,
        });
        let text =
            serde_json::to_string_pretty(&doc).map_err(|e| DitError::Refuse(e.to_string()))?;
        atomic::write_private(&self.file, &(text + "\n"))?;
        Ok(())
    }
}

/// The open sessions of one server. The browser holds a random id; this
/// file holds only its SHA-256, so reading the file signs nobody in. A
/// session is good while its person still has an account and has used it
/// within [`SESSION_IDLE_DAYS`]; their role is read from the accounts on
/// every check, so a change applies at once.
pub struct Sessions {
    file: PathBuf,
    /// SHA-256 of the id (hex) → (alias, last use in seconds since the epoch).
    open: HashMap<String, (String, i64)>,
}

// Session digests stay out of debug output.
impl std::fmt::Debug for Sessions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sessions")
            .field("file", &self.file)
            .field("open", &self.open.len())
            .finish()
    }
}

impl Sessions {
    /// Read the open sessions under `config_dir`; a missing or unreadable
    /// file is no open sessions — everyone signs in again, nothing worse.
    pub fn load(config_dir: &Path) -> Result<Sessions, DitError> {
        let file = config_dir.join(SESSIONS_FILE);
        let mut sessions = Sessions {
            file: file.clone(),
            open: HashMap::new(),
        };
        let Ok(text) = std::fs::read_to_string(&file) else {
            return Ok(sessions);
        };
        refuse_if_readable_by_others(&file)?;
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            for item in root["sessions"].as_array().into_iter().flatten() {
                if let (Some(digest), Some(alias), Some(used)) = (
                    item["digest"].as_str(),
                    item["alias"].as_str(),
                    item["used"].as_i64(),
                ) {
                    sessions
                        .open
                        .insert(digest.to_owned(), (alias.to_owned(), used));
                }
            }
        }
        Ok(sessions)
    }

    /// Open a session for `alias` and return its id — 256 random bits as
    /// hex, for the browser's cookie and nowhere else.
    pub fn start(&mut self, alias: &str, now: OffsetDateTime) -> Result<String, DitError> {
        let id = crate::generate_token()?;
        self.open
            .insert(digest(&id), (alias.to_owned(), now.unix_timestamp()));
        self.save()?;
        Ok(id)
    }

    /// The person behind `id`, with their current role — or `None` when the
    /// id is unknown, unused too long, or its person has been removed.
    pub fn check(&mut self, id: &str, team: &Team, now: OffsetDateTime) -> Option<Account> {
        let key = digest(id);
        let (alias, used) = self.open.get(&key)?.clone();
        let now = now.unix_timestamp();
        let expired = now.saturating_sub(used) > SESSION_IDLE_DAYS * 86_400;
        let account = team.get(&alias).cloned();
        if expired || account.is_none() {
            self.open.remove(&key);
            let _ = self.save();
            return None;
        }
        if now.saturating_sub(used) > TOUCH_EVERY_SECS {
            self.open.insert(key, (alias, now));
            let _ = self.save();
        }
        account
    }

    /// [`Sessions::start`] at the current time.
    pub fn start_now(&mut self, alias: &str) -> Result<String, DitError> {
        self.start(alias, OffsetDateTime::now_utc())
    }

    /// [`Sessions::check`] at the current time.
    pub fn check_now(&mut self, id: &str, team: &Team) -> Option<Account> {
        self.check(id, team, OffsetDateTime::now_utc())
    }

    /// Sign out: the id stops working.
    pub fn end(&mut self, id: &str) -> Result<(), DitError> {
        if self.open.remove(&digest(id)).is_some() {
            self.save()?;
        }
        Ok(())
    }

    /// End every session of `alias` — after a password change, or when they
    /// leave.
    pub fn end_all_for(&mut self, alias: &str) -> Result<(), DitError> {
        let before = self.open.len();
        self.open.retain(|_, (who, _)| who != alias);
        if self.open.len() != before {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> Result<(), DitError> {
        let sessions: Vec<Value> = self
            .open
            .iter()
            .map(
                |(digest, (alias, used))| json!({ "digest": digest, "alias": alias, "used": used }),
            )
            .collect();
        let doc = json!({
            "_": "DIT team server sessions (ADR 0037): SHA-256 of each id, never the id. Keep private.",
            "sessions": sessions,
        });
        let text =
            serde_json::to_string_pretty(&doc).map_err(|e| DitError::Refuse(e.to_string()))?;
        atomic::write_private(&self.file, &(text + "\n"))?;
        Ok(())
    }
}

/// One open invite, as an admin sees it — never its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    /// A short handle for listing and taking it back.
    pub id: String,
    pub role: Role,
    /// The admin who made it.
    pub by: String,
    /// Seconds since the epoch when it stops working.
    pub expires: i64,
}

/// Invite links an admin has handed out (ADR 0037). Like sessions, the file
/// holds each token's SHA-256 only; a link works once, for
/// [`INVITE_VALID_DAYS`], and gives the role it was made with.
pub struct Invites {
    file: PathBuf,
    /// SHA-256 of the token (hex) → the invite.
    open: HashMap<String, Invite>,
}

impl std::fmt::Debug for Invites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invites")
            .field("file", &self.file)
            .field("open", &self.open.len())
            .finish()
    }
}

impl Invites {
    /// Read the open invites under `config_dir`; a missing file is none.
    pub fn load(config_dir: &Path) -> Result<Invites, DitError> {
        let file = config_dir.join(INVITES_FILE);
        let mut invites = Invites {
            file: file.clone(),
            open: HashMap::new(),
        };
        let Ok(text) = std::fs::read_to_string(&file) else {
            return Ok(invites);
        };
        refuse_if_readable_by_others(&file)?;
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            for item in root["invites"].as_array().into_iter().flatten() {
                if let (Some(digest), Some(role), Some(by), Some(expires)) = (
                    item["digest"].as_str(),
                    item["role"].as_str().and_then(Role::parse),
                    item["by"].as_str(),
                    item["expires"].as_i64(),
                ) {
                    invites.open.insert(
                        digest.to_owned(),
                        Invite {
                            id: digest.chars().take(12).collect(),
                            role,
                            by: by.to_owned(),
                            expires,
                        },
                    );
                }
            }
        }
        Ok(invites)
    }

    /// Make an invite for `role`, by admin `by`. Returns its token — for the
    /// link, shown once — and the invite.
    pub fn create(
        &mut self,
        role: Role,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(String, Invite), DitError> {
        let token = crate::generate_token()?;
        let key = digest(&token);
        let invite = Invite {
            id: key.chars().take(12).collect(),
            role,
            by: by.to_owned(),
            expires: now.unix_timestamp() + INVITE_VALID_DAYS * 86_400,
        };
        self.open.insert(key, invite.clone());
        self.save()?;
        Ok((token, invite))
    }

    /// The open invites, soonest to expire first.
    pub fn list(&self, now: OffsetDateTime) -> Vec<Invite> {
        let now = now.unix_timestamp();
        let mut open: Vec<Invite> = self
            .open
            .values()
            .filter(|i| i.expires > now)
            .cloned()
            .collect();
        open.sort_by_key(|i| i.expires);
        open
    }

    /// The role the invite behind `token` would give, without using it up —
    /// so a request that fails for another reason does not burn the link.
    pub fn peek(&self, token: &str, now: OffsetDateTime) -> Option<Role> {
        self.open
            .get(&digest(token))
            .filter(|i| i.expires > now.unix_timestamp())
            .map(|i| i.role)
    }

    /// Use up the invite behind `token`: its role, or `None` when the token
    /// is unknown, used or expired.
    pub fn take(&mut self, token: &str, now: OffsetDateTime) -> Result<Option<Role>, DitError> {
        let now = now.unix_timestamp();
        let before = self.open.len();
        self.open.retain(|_, i| i.expires > now);
        let taken = self.open.remove(&digest(token)).map(|i| i.role);
        if taken.is_some() || self.open.len() != before {
            self.save()?;
        }
        Ok(taken)
    }

    /// Take back the invite with handle `id`.
    pub fn revoke(&mut self, id: &str) -> Result<(), DitError> {
        let before = self.open.len();
        self.open.retain(|_, i| i.id != id);
        if self.open.len() == before {
            return Err(DitError::Missing(format!("invite `{id}`")));
        }
        self.save()
    }

    /// End the invites `gone` picks — made by an admin who no longer is one,
    /// or from a session that may not have been theirs.
    pub fn end_where(&mut self, gone: impl Fn(&Invite) -> bool) -> Result<(), DitError> {
        let before = self.open.len();
        self.open.retain(|_, i| !gone(i));
        if self.open.len() != before {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> Result<(), DitError> {
        let invites: Vec<Value> = self
            .open
            .iter()
            .map(|(digest, i)| {
                json!({ "digest": digest, "role": i.role.as_str(), "by": i.by, "expires": i.expires })
            })
            .collect();
        let doc = json!({
            "_": "DIT team server invites (ADR 0037): SHA-256 of each token, never the token. Keep private.",
            "invites": invites,
        });
        let text =
            serde_json::to_string_pretty(&doc).map_err(|e| DitError::Refuse(e.to_string()))?;
        atomic::write_private(&self.file, &(text + "\n"))?;
        Ok(())
    }
}

/// The right to change the team files under a configuration folder, against
/// every other process on this machine. Ends when dropped, or with the
/// process.
#[derive(Debug)]
pub struct EditLock {
    _os: atomic::OsLock,
}

impl EditLock {
    /// Wait for the lock. `None` where the file system has none, or when
    /// another process keeps it for seconds, which none does on purpose:
    /// nobody could sign in while that lasts, and what is left without the
    /// lock is a race of milliseconds.
    pub fn take(config_dir: &Path) -> Option<EditLock> {
        let path = config_dir.join("team/edit.lock");
        let patience = std::time::Duration::from_secs(5);
        match atomic::os_lock(&path, patience) {
            Ok(os) => Some(EditLock { _os: os }),
            Err(e) => {
                tracing::warn!("changing the team files without a lock: {e}");
                None
            }
        }
    }
}

/// One open password reset link — never its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reset {
    /// Whose password it sets.
    pub alias: String,
    /// The admin who made it.
    pub by: String,
    /// Seconds since the epoch when it stops working.
    pub expires: i64,
}

/// Password reset links an admin has handed out (ADR 0037). As with invites,
/// the file holds each token's SHA-256 only, and a link works once, for
/// [`RESET_VALID_HOURS`]. A person has at most one: making another ends it.
pub struct Resets {
    file: PathBuf,
    /// SHA-256 of the token (hex) → the link.
    open: HashMap<String, Reset>,
}

impl std::fmt::Debug for Resets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resets")
            .field("file", &self.file)
            .field("open", &self.open.len())
            .finish()
    }
}

impl Resets {
    /// Read the open links under `config_dir`; a missing file is none.
    pub fn load(config_dir: &Path) -> Result<Resets, DitError> {
        let file = config_dir.join(RESETS_FILE);
        let mut resets = Resets {
            file: file.clone(),
            open: HashMap::new(),
        };
        let Ok(text) = std::fs::read_to_string(&file) else {
            return Ok(resets);
        };
        refuse_if_readable_by_others(&file)?;
        if let Ok(root) = serde_json::from_str::<Value>(&text) {
            for item in root["resets"].as_array().into_iter().flatten() {
                if let (Some(digest), Some(alias), Some(by), Some(expires)) = (
                    item["digest"].as_str(),
                    item["alias"].as_str(),
                    item["by"].as_str(),
                    item["expires"].as_i64(),
                ) {
                    resets.open.insert(
                        digest.to_owned(),
                        Reset {
                            alias: alias.to_owned(),
                            by: by.to_owned(),
                            expires,
                        },
                    );
                }
            }
        }
        Ok(resets)
    }

    /// Make a link for `alias`, by admin `by`, ending any earlier one for
    /// them. Returns its token — for the link, shown once — and when it
    /// stops working, in seconds since the epoch.
    pub fn create(
        &mut self,
        alias: &str,
        by: &str,
        now: OffsetDateTime,
    ) -> Result<(String, i64), DitError> {
        let token = crate::generate_token()?;
        let now = now.unix_timestamp();
        let expires = now + RESET_VALID_HOURS * 3600;
        self.open.retain(|_, r| r.alias != alias && r.expires > now);
        self.open.insert(
            digest(&token),
            Reset {
                alias: alias.to_owned(),
                by: by.to_owned(),
                expires,
            },
        );
        self.save()?;
        Ok((token, expires))
    }

    /// Whose password the link behind `token` sets, without using it up — so
    /// a password that is refused does not burn the link.
    pub fn peek(&self, token: &str, now: OffsetDateTime) -> Option<&str> {
        self.open
            .get(&digest(token))
            .filter(|r| r.expires > now.unix_timestamp())
            .map(|r| r.alias.as_str())
    }

    /// Use up the link behind `token`: whose password it sets, or `None` when
    /// the token is unknown, used or expired.
    pub fn take(&mut self, token: &str, now: OffsetDateTime) -> Result<Option<String>, DitError> {
        let now = now.unix_timestamp();
        let before = self.open.len();
        self.open.retain(|_, r| r.expires > now);
        let taken = self.open.remove(&digest(token)).map(|r| r.alias);
        if self.open.len() != before {
            self.save()?;
        }
        Ok(taken)
    }

    /// End the links `gone` picks — for a person who left, or made by an
    /// admin who no longer is one.
    pub fn end_where(&mut self, gone: impl Fn(&Reset) -> bool) -> Result<(), DitError> {
        let before = self.open.len();
        self.open.retain(|_, r| !gone(r));
        if self.open.len() != before {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> Result<(), DitError> {
        let resets: Vec<Value> = self
            .open
            .iter()
            .map(|(digest, r)| {
                json!({ "digest": digest, "alias": r.alias, "by": r.by, "expires": r.expires })
            })
            .collect();
        let doc = json!({
            "_": "DIT team server password reset links (ADR 0037): SHA-256 of each token, never the token. Keep private.",
            "resets": resets,
        });
        let text =
            serde_json::to_string_pretty(&doc).map_err(|e| DitError::Refuse(e.to_string()))?;
        atomic::write_private(&self.file, &(text + "\n"))?;
        Ok(())
    }
}

fn digest(id: &str) -> String {
    Sha256::digest(id.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `password` may be one: long enough, and not absurdly long.
pub fn check_password(password: &str) -> Result<(), DitError> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(DitError::Refuse(format!(
            "a password needs at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(DitError::Refuse("that password is too long".to_owned()));
    }
    Ok(())
}

/// Argon2id with the crate's default parameters and a fresh 16-byte salt
/// from the OS, as a PHC string (`$argon2id$v=19$…`).
fn hash_password(password: &str) -> Result<String, DitError> {
    check_password(password)?;
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| DitError::Io(std::io::Error::other(e.to_string())))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| DitError::Refuse(e.to_string()))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| DitError::Refuse(e.to_string()))
}

fn verify_hash(hash: &str, password: &str) -> bool {
    if password.len() > MAX_PASSWORD_BYTES {
        return false;
    }
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// A hash no password matches, verified against for unknown aliases.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| hash_password("no account has this password").unwrap_or_default())
}

/// What `dit doctor` says about a team server's private files (ADR 0037):
/// one line per file that is open to other users or closed to this one, or
/// one that they are in order. Empty on a machine with no team accounts.
pub fn doctor(config_dir: &Path) -> Vec<Diagnostic> {
    const CODE: &str = "team-accounts";
    if !config_dir.join(ACCOUNTS_FILE).exists() {
        return Vec::new();
    }
    let wrong: Vec<Diagnostic> = [ACCOUNTS_FILE, SESSIONS_FILE, INVITES_FILE, RESETS_FILE]
        .iter()
        .map(|name| config_dir.join(name))
        .filter(|file| file.exists())
        .filter_map(|file| {
            if let Err(e) = refuse_if_readable_by_others(&file) {
                return Some(Diagnostic::error(
                    CODE,
                    format!("{e}; until then the server refuses to use it"),
                ));
            }
            let e = std::fs::File::open(&file).err()?;
            Some(Diagnostic::error(
                CODE,
                format!(
                    "{} cannot be read ({e}) — it must belong to the user the server runs as, \
                     with `chmod 600`",
                    file.display()
                ),
            ))
        })
        .collect();
    if wrong.is_empty() {
        return vec![Diagnostic::ok(
            CODE,
            "only this user can read the team's accounts",
        )];
    }
    wrong
}

#[cfg(unix)]
fn refuse_if_readable_by_others(file: &Path) -> Result<(), DitError> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(file)?.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(DitError::Refuse(format!(
            "{} can be read by other users of this machine — run `chmod 600 {}`",
            file.display(),
            file.display()
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_if_readable_by_others(_file: &Path) -> Result<(), DitError> {
    Ok(())
}

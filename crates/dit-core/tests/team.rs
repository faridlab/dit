//! The people of a team server (ADR 0037): accounts, passwords and roles, in
//! a private file in the server's config directory — never in a repository.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use dit_core::team::{NewAccount, Role, Team};
use dit_core::DitError;

fn farid() -> NewAccount {
    NewAccount {
        alias: "farid".into(),
        name: "Farid \"FH\" Hidayat: admin".into(),
        email: "farid@example.com".into(),
        role: Role::Admin,
    }
}

#[test]
fn an_account_survives_the_file_and_only_its_password_opens_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut team = Team::load(tmp.path()).unwrap();
    assert!(team.accounts().is_empty());
    team.add(farid(), "correct horse battery").unwrap();

    let team = Team::load(tmp.path()).unwrap();
    let account = team.get("farid").unwrap();
    assert_eq!(
        account.name, "Farid \"FH\" Hidayat: admin",
        "quotes and colons survive"
    );
    assert_eq!(account.role, Role::Admin);

    assert_eq!(
        team.verify("farid", "correct horse battery")
            .map(|a| a.alias.as_str()),
        Some("farid")
    );
    assert!(team.verify("farid", "correct horse batterY").is_none());
    assert!(team.verify("nobody", "correct horse battery").is_none());

    // The file holds a hash, never the password.
    let text = std::fs::read_to_string(tmp.path().join("team/accounts.json")).unwrap();
    assert!(!text.contains("correct horse battery"), "{text}");
    assert!(text.contains("$argon2id$"), "{text}");
}

#[test]
fn aliases_are_commit_authors_and_passwords_have_a_floor() {
    let tmp = tempfile::tempdir().unwrap();
    let mut team = Team::load(tmp.path()).unwrap();
    let with_alias = |alias: &str| NewAccount {
        alias: alias.into(),
        ..farid()
    };

    // The alias becomes the commit author and comment file names: the same
    // charset those already allow.
    for bad in ["Farid", "farid hidayat", "", "../x", "farid@pc"] {
        let err = team
            .add(with_alias(bad), "long enough password")
            .unwrap_err();
        assert!(matches!(err, DitError::Refuse(_)), "{bad:?}: {err:?}");
    }
    let err = team.add(farid(), "short").unwrap_err();
    assert!(matches!(err, DitError::Refuse(_)), "{err:?}");

    team.add(farid(), "long enough password").unwrap();
    let err = team.add(farid(), "another long password").unwrap_err();
    assert!(
        matches!(err, DitError::Refuse(_)),
        "a second farid: {err:?}"
    );
}

#[test]
fn roles_change_and_people_leave_but_the_last_admin_stays() {
    let tmp = tempfile::tempdir().unwrap();
    let mut team = Team::load(tmp.path()).unwrap();
    team.add(farid(), "correct horse battery").unwrap();
    team.add(
        NewAccount {
            alias: "dina".into(),
            name: "Dina".into(),
            email: "dina@example.com".into(),
            role: Role::Member,
        },
        "dina's own password",
    )
    .unwrap();

    // Nobody can lock the team out of its own server.
    assert!(matches!(
        team.set_role("farid", Role::Member),
        Err(DitError::Refuse(_))
    ));
    assert!(matches!(team.remove("farid"), Err(DitError::Refuse(_))));

    team.set_role("dina", Role::Viewer).unwrap();
    team.set_password("dina", "a brand new password").unwrap();
    let reloaded = Team::load(tmp.path()).unwrap();
    assert_eq!(reloaded.get("dina").unwrap().role, Role::Viewer);
    assert!(reloaded.verify("dina", "dina's own password").is_none());
    assert!(reloaded.verify("dina", "a brand new password").is_some());

    team.remove("dina").unwrap();
    assert!(Team::load(tmp.path()).unwrap().get("dina").is_none());
    assert!(matches!(team.remove("dina"), Err(DitError::Missing(_))));
}

/// The accounts file is the most sensitive thing DIT keeps: written private,
/// and refused when someone has made it readable to others.
#[cfg(unix)]
#[test]
fn the_accounts_file_is_private_and_a_readable_one_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let mut team = Team::load(tmp.path()).unwrap();
    team.add(farid(), "correct horse battery").unwrap();
    let file = tmp.path().join("team/accounts.json");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let err = Team::load(tmp.path()).unwrap_err();
    assert!(
        matches!(&err, DitError::Refuse(why) if why.contains("chmod 600")),
        "{err:?}"
    );
}

// -- sessions -------------------------------------------------------------------

use dit_core::team::{Sessions, SESSION_IDLE_DAYS};
use time::{Duration, OffsetDateTime};

fn team_with_dina(dir: &std::path::Path) -> Team {
    let mut team = Team::load(dir).unwrap();
    team.add(farid(), "correct horse battery").unwrap();
    team.add(
        NewAccount {
            alias: "dina".into(),
            name: "Dina".into(),
            email: "dina@example.com".into(),
            role: Role::Member,
        },
        "dina's own password",
    )
    .unwrap();
    team
}

#[test]
fn a_session_opens_for_its_person_and_ends_on_sign_out() {
    let tmp = tempfile::tempdir().unwrap();
    let team = team_with_dina(tmp.path());
    let now = OffsetDateTime::now_utc();
    let mut sessions = Sessions::load(tmp.path()).unwrap();

    let id = sessions.start("dina", now).unwrap();
    assert_eq!(id.len(), 64, "256 random bits, hex");
    let who = sessions.check(&id, &team, now).unwrap();
    assert_eq!((who.alias.as_str(), who.role), ("dina", Role::Member));
    assert!(sessions.check("not-a-session", &team, now).is_none());
    assert!(sessions.check("", &team, now).is_none());

    sessions.end(&id).unwrap();
    assert!(sessions.check(&id, &team, now).is_none());
}

#[test]
fn sessions_survive_a_restart_and_the_file_never_holds_the_id() {
    let tmp = tempfile::tempdir().unwrap();
    let team = team_with_dina(tmp.path());
    let now = OffsetDateTime::now_utc();
    let id = Sessions::load(tmp.path())
        .unwrap()
        .start("dina", now)
        .unwrap();

    let mut restarted = Sessions::load(tmp.path()).unwrap();
    assert!(restarted.check(&id, &team, now).is_some());
    let text = std::fs::read_to_string(tmp.path().join("team/sessions.json")).unwrap();
    assert!(!text.contains(&id), "a stolen file must not sign anyone in");
}

#[test]
fn a_session_ends_when_unused_too_long_or_when_its_person_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut team = team_with_dina(tmp.path());
    let now = OffsetDateTime::now_utc();
    let mut sessions = Sessions::load(tmp.path()).unwrap();

    let idle = sessions.start("farid", now).unwrap();
    let in_use = sessions.start("farid", now).unwrap();
    // Each use pushes the expiry out; only the unused one runs out.
    let halfway = now + Duration::days(SESSION_IDLE_DAYS / 2 + 1);
    assert!(sessions.check(&in_use, &team, halfway).is_some());
    let later = now + Duration::days(SESSION_IDLE_DAYS + 1);
    assert!(sessions.check(&idle, &team, later).is_none());
    assert!(sessions.check(&in_use, &team, later).is_some());

    // Removed means out, on the very next request.
    let dina = sessions.start("dina", now).unwrap();
    team.remove("dina").unwrap();
    assert!(sessions.check(&dina, &team, now).is_none());
}

#[test]
fn a_role_change_applies_to_open_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut team = team_with_dina(tmp.path());
    let now = OffsetDateTime::now_utc();
    let mut sessions = Sessions::load(tmp.path()).unwrap();
    let id = sessions.start("dina", now).unwrap();
    team.set_role("dina", Role::Viewer).unwrap();
    assert_eq!(sessions.check(&id, &team, now).unwrap().role, Role::Viewer);
}

// -- invites --------------------------------------------------------------------

use dit_core::team::{Invites, INVITE_VALID_DAYS};

#[test]
fn an_invite_is_used_once_carries_its_role_and_runs_out() {
    let tmp = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut invites = Invites::load(tmp.path()).unwrap();

    let (token, invite) = invites.create(Role::Member, "farid", now).unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(invite.role, Role::Member);
    assert_eq!(invite.by, "farid");
    assert_eq!(invites.list(now).len(), 1);

    // Survives a restart, and the file never holds the token.
    let mut invites = Invites::load(tmp.path()).unwrap();
    let text = std::fs::read_to_string(tmp.path().join("team/invites.json")).unwrap();
    assert!(!text.contains(&token));

    assert!(invites.take("not-the-token", now).unwrap().is_none());
    assert_eq!(invites.take(&token, now).unwrap(), Some(Role::Member));
    assert_eq!(invites.take(&token, now).unwrap(), None, "single use");
    assert!(invites.list(now).is_empty());

    let (late, _) = invites.create(Role::Viewer, "farid", now).unwrap();
    let after = now + Duration::days(INVITE_VALID_DAYS + 1);
    assert_eq!(invites.take(&late, after).unwrap(), None, "expired");
    assert!(
        invites.list(after).is_empty(),
        "an expired invite is not listed"
    );
}

#[test]
fn an_admin_can_take_an_invite_back() {
    let tmp = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut invites = Invites::load(tmp.path()).unwrap();
    let (token, invite) = invites.create(Role::Admin, "farid", now).unwrap();
    invites.revoke(&invite.id).unwrap();
    assert_eq!(invites.take(&token, now).unwrap(), None);
    assert!(matches!(
        invites.revoke(&invite.id),
        Err(DitError::Missing(_))
    ));
}

#[test]
fn the_invites_one_admin_made_end_together_and_stay_ended() {
    let tmp = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut invites = Invites::load(tmp.path()).unwrap();
    let (gone, _) = invites.create(Role::Admin, "gone", now).unwrap();
    let (kept, _) = invites.create(Role::Member, "farid", now).unwrap();
    invites.end_where(|i| i.by == "gone").unwrap();
    let invites = Invites::load(tmp.path()).unwrap();
    assert_eq!(invites.peek(&gone, now), None);
    assert_eq!(invites.peek(&kept, now), Some(Role::Member));
}

#[test]
fn peeking_at_an_invite_does_not_use_it() {
    let tmp = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut invites = Invites::load(tmp.path()).unwrap();
    let (token, _) = invites.create(Role::Member, "farid", now).unwrap();
    assert_eq!(invites.peek(&token, now), Some(Role::Member));
    assert_eq!(invites.peek(&token, now), Some(Role::Member));
    assert_eq!(invites.peek("nope", now), None);
    assert_eq!(
        invites.peek(&token, now + Duration::days(INVITE_VALID_DAYS + 1)),
        None
    );
    assert_eq!(invites.take(&token, now).unwrap(), Some(Role::Member));
}

/// `dit doctor` says when a private file of the team server is open to other
/// users or closed to this one — either way nobody can sign in — and says
/// nothing on a machine that is no team server.
#[cfg(unix)]
#[test]
fn doctor_reports_team_files_with_the_wrong_permissions() {
    use dit_core::DiagnosticLevel;
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let check = || dit_core::team::doctor(tmp.path());
    assert!(check().is_empty(), "no accounts, nothing to say");

    let team = team_with_dina(tmp.path());
    Sessions::load(tmp.path())
        .unwrap()
        .start("dina", OffsetDateTime::now_utc())
        .unwrap();
    drop(team);
    let fine = check();
    assert_eq!(fine.len(), 1, "{fine:?}");
    assert_eq!(fine[0].level, DiagnosticLevel::Ok);
    assert_eq!(fine[0].code, "team-accounts");

    let mode = |name: &str, mode: u32| {
        let file = tmp.path().join("team").join(name);
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    for bad in [0o644, 0o640, 0o602, 0o200] {
        mode("accounts.json", bad);
        if bad == 0o200 && std::fs::read(tmp.path().join("team/accounts.json")).is_ok() {
            continue; // root reads a file whatever its mode
        }
        let found = check();
        assert_eq!(found.len(), 1, "{bad:o}: {found:?}");
        assert_eq!(found[0].level, DiagnosticLevel::Error, "{bad:o}");
        assert!(found[0].message.contains("chmod 600"), "{found:?}");
        assert!(found[0].message.contains("accounts.json"), "{found:?}");
    }
    mode("accounts.json", 0o600);
    mode("sessions.json", 0o644);
    let found = check();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].level, DiagnosticLevel::Error);
    assert!(found[0].message.contains("sessions.json"), "{found:?}");
}

// -- password reset links ----------------------------------------------------------

use dit_core::team::{Resets, RESET_VALID_HOURS};

#[test]
fn a_reset_link_is_for_one_person_once_and_runs_out() {
    let tmp = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut resets = Resets::load(tmp.path()).unwrap();
    let (first, _) = resets.create("dina", "farid", now).unwrap();
    let (token, expires) = resets.create("dina", "farid", now).unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(
        expires,
        now.unix_timestamp() + RESET_VALID_HOURS * 3600,
        "the page says until when"
    );

    // Survives a restart, in a private file that never holds the token.
    let file = tmp.path().join("team/resets.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains(&token) && !text.contains(&first), "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let mut resets = Resets::load(tmp.path()).unwrap();
    assert_eq!(
        resets.peek(&first, now),
        None,
        "a new link ends the old one"
    );
    assert_eq!(resets.peek("nope", now), None);
    assert_eq!(resets.peek(&token, now), Some("dina"));
    assert_eq!(resets.peek(&token, now), Some("dina"), "peeking keeps it");

    let late = now + Duration::hours(RESET_VALID_HOURS) + Duration::seconds(1);
    assert_eq!(resets.peek(&token, late), None, "expired");
    assert_eq!(resets.take(&token, now).unwrap().as_deref(), Some("dina"));
    assert_eq!(resets.take(&token, now).unwrap(), None, "single use");
    let (token, _) = resets.create("dina", "farid", now).unwrap();
    assert_eq!(resets.take(&token, late).unwrap(), None, "expired");
}

/// Checking a password takes a moment on purpose. One that was right when
/// the check began is not when it has been replaced meanwhile.
#[test]
fn a_replaced_password_is_noticed_by_whoever_checked_the_old_one() {
    let tmp = tempfile::tempdir().unwrap();
    let before = team_with_dina(tmp.path());
    let mut team = Team::load(tmp.path()).unwrap();
    assert!(before.same_password(&team, "dina"));
    team.set_password("dina", "a brand new password").unwrap();
    let after = Team::load(tmp.path()).unwrap();
    assert!(!before.same_password(&after, "dina"));
    assert!(before.same_password(&after, "farid"));
    team.remove("dina").unwrap();
    assert!(!before.same_password(&team, "dina"));
    assert!(!before.same_password(&team, "nobody"));
}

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

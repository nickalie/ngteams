//! What the Manage users and Manage apps pages tell the user (`teams_app::admin`): each problem has words and a kind,
//! and each refusal of the server becomes the problem the page says.

use std::collections::BTreeSet;
use std::time::Duration;

use teams_app::admin::{AdminProblem, AppProblem, SHORT_PASSWORD};
use teams_auth::admin::{AdminError, Refusal};

fn refused(refusal: Refusal, message: &str) -> AdminError {
    AdminError::Refused {
        refusal,
        status: 400,
        message: message.to_owned(),
    }
}

#[test]
fn every_account_problem_has_words_and_a_kind() {
    let problems = [
        AdminProblem::LastAdmin,
        AdminProblem::UpnTaken,
        AdminProblem::InvalidUpn,
        AdminProblem::InvalidName,
        AdminProblem::WeakPassword,
        AdminProblem::NotFound,
        AdminProblem::NotAdmin,
        AdminProblem::SignedOut,
        AdminProblem::Wait,
        AdminProblem::Unreachable,
        AdminProblem::Other(String::new()),
        AdminProblem::Other("The server said so.".to_owned()),
    ];
    let mut kinds = BTreeSet::new();
    for problem in &problems {
        assert!(!problem.words().is_empty(), "{problem:?}");
        assert_eq!(problem.to_string(), problem.words());
        kinds.insert(problem.kind());
    }
    assert_eq!(kinds.len(), problems.len() - 1);
    assert_eq!(problems[11].words(), "The server said so.");
    assert_eq!(AdminProblem::WeakPassword.words(), SHORT_PASSWORD);
}

#[test]
fn the_servers_refusals_become_the_account_problems() {
    let cases = [
        (refused(Refusal::LastAdmin, ""), AdminProblem::LastAdmin),
        (refused(Refusal::UpnTaken, ""), AdminProblem::UpnTaken),
        (refused(Refusal::InvalidUpn, ""), AdminProblem::InvalidUpn),
        (refused(Refusal::InvalidName, ""), AdminProblem::InvalidName),
        (refused(Refusal::WeakPassword, ""), AdminProblem::WeakPassword),
        (refused(Refusal::NotFound, ""), AdminProblem::NotFound),
        (refused(Refusal::NotAdmin, ""), AdminProblem::NotAdmin),
        (refused(Refusal::AccountDisabled, ""), AdminProblem::SignedOut),
        (
            refused(Refusal::SetupCode, "said"),
            AdminProblem::Other("said".to_owned()),
        ),
        (AdminError::Unauthorized, AdminProblem::SignedOut),
        (
            AdminError::Throttled {
                retry_after: Some(Duration::from_secs(1)),
            },
            AdminProblem::Wait,
        ),
    ];
    for (error, expected) in cases {
        assert_eq!(AdminProblem::from(error), expected);
    }
    let AdminProblem::Other(said) = AdminProblem::from(AdminError::UnexpectedResponse { status: 500 }) else {
        panic!("not named");
    };
    assert!(!said.is_empty());
}

#[test]
fn every_app_problem_has_words_and_a_kind() {
    let problems = [
        AppProblem::InvalidName,
        AppProblem::InvalidEndpoint,
        AppProblem::UnsignedNotAllowed,
        AppProblem::InvalidPackage(String::new()),
        AppProblem::InvalidPackage("no manifest.json".to_owned()),
        AppProblem::PackageTooLarge,
        AppProblem::AppExists,
        AppProblem::BotExists,
        AppProblem::UnknownUser,
        AppProblem::NotFound,
        AppProblem::File("gone".to_owned()),
        AppProblem::Account(AdminProblem::SignedOut),
        AppProblem::Account(AdminProblem::NotAdmin),
        AppProblem::EndpointNotAllowed,
        AppProblem::NoEndpoint,
        AppProblem::AppDisabled,
        AppProblem::EndpointMetadata,
    ];
    for problem in &problems {
        assert!(!problem.words().is_empty() && !problem.kind().is_empty(), "{problem:?}");
        assert_eq!(problem.to_string(), problem.words());
    }
    assert!(problems[12].not_admin() && !problems[11].not_admin());
    assert!(problems[4].words().contains("no manifest.json"));
    assert!(problems[10].words().ends_with("gone"));
    assert_eq!(problems[12].words(), AdminProblem::NotAdmin.words());
    assert_ne!(problems[11].words(), AdminProblem::SignedOut.words());
}

#[test]
fn the_servers_refusals_become_the_app_problems() {
    let cases = [
        (refused(Refusal::InvalidEndpoint, ""), AppProblem::InvalidEndpoint),
        (refused(Refusal::EndpointNotAllowed, ""), AppProblem::EndpointNotAllowed),
        (refused(Refusal::EndpointMetadata, ""), AppProblem::EndpointMetadata),
        (refused(Refusal::NoEndpoint, ""), AppProblem::NoEndpoint),
        (refused(Refusal::AppDisabled, ""), AppProblem::AppDisabled),
        (refused(Refusal::UnsignedNotAllowed, ""), AppProblem::UnsignedNotAllowed),
        (
            refused(Refusal::InvalidPackage, "bad"),
            AppProblem::InvalidPackage("bad".to_owned()),
        ),
        (
            refused(Refusal::BotChanged, "bot"),
            AppProblem::InvalidPackage("bot".to_owned()),
        ),
        (refused(Refusal::PackageTooLarge, ""), AppProblem::PackageTooLarge),
        (refused(Refusal::AppExists, ""), AppProblem::AppExists),
        (refused(Refusal::BotExists, ""), AppProblem::BotExists),
        (refused(Refusal::UnknownUser, ""), AppProblem::UnknownUser),
        (refused(Refusal::InvalidName, ""), AppProblem::InvalidName),
        (refused(Refusal::NotFound, ""), AppProblem::NotFound),
        (
            refused(Refusal::NotAdmin, ""),
            AppProblem::Account(AdminProblem::NotAdmin),
        ),
        (AdminError::Unauthorized, AppProblem::Account(AdminProblem::SignedOut)),
    ];
    for (error, expected) in cases {
        assert_eq!(AppProblem::from(error), expected);
    }
    let not_served = AppProblem::from(AdminError::UnexpectedResponse { status: 404 });
    assert!(not_served.words().contains("doesn't serve apps"));
}

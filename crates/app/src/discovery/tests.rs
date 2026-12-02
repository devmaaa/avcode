use avcode_events::{Installation, LoginState, ProbeFailure, VersionState};

use super::*;

fn report(status: Readiness, version: VersionState, login: LoginState) -> HarnessDiscovery {
    HarnessDiscovery {
        harness: Harness::Codex,
        installations: vec![Installation {
            executable: "/Tools/O'Neil Tools/codex".into(),
            real_path: "/Tools/stand-in".into(),
            version,
            login,
            readiness: status,
        }],
        selected: Some(0),
        minimum_release: Some("0.171.0".into()),
        ..HarnessDiscovery::default()
    }
}

#[test]
fn the_app_displays_the_admission_result_even_when_probe_details_could_be_misread() {
    let unknown = report(
        Readiness::Ready,
        VersionState::Unknown,
        LoginState::SignedIn {
            kind: LoginKind::Unspecified,
        },
    );
    let choice = HarnessChoice::new(&unknown).unwrap();
    assert!(choice.status.ready());
    assert_eq!(choice.version().as_deref(), Some("Version unknown"));
    assert!(choice.detail().contains("unspecified"));

    let conflicting = report(
        Readiness::CouldNotCheck {
            reason: "The file changed.".into(),
        },
        VersionState::Known {
            version: "0.172.0".into(),
        },
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin,
        },
    );
    let choice = HarnessChoice::new(&conflicting).unwrap();
    assert!(!choice.status.ready());
    assert_eq!(choice.detail(), "The file changed.");
}

#[test]
fn an_update_shows_both_releases_and_a_login_command_quotes_the_selected_path() {
    let old = report(
        Readiness::UpdateNeeded {
            reason: "Update needed".into(),
        },
        VersionState::UpdateNeeded {
            version: "0.170.0".into(),
            minimum: "0.171.0".into(),
        },
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnexpectedExit { code: Some(2) },
        },
    );
    let detail = HarnessChoice::new(&old).unwrap().detail();
    assert!(detail.contains("v0.170.0") && detail.contains("v0.171.0"));

    let signed_out = report(
        Readiness::SignedOut,
        VersionState::Unknown,
        LoginState::NotSignedIn,
    );
    let choice = HarnessChoice::new(&signed_out).unwrap();
    assert_eq!(
        choice.sign_in_command().as_deref(),
        Some(r"'/Tools/O'\''Neil Tools/codex' login")
    );
}

#[test]
fn a_failed_run_keeps_refresh_available() {
    let mut discovery = Discovery::Checking;
    discovery.apply(DiscoveryResult::Failed {
        reason: avcode_events::DiscoveryFailure::MissingHome,
        harnesses: vec![],
    });
    assert!(discovery.message().unwrap().contains("HOME"));
    assert!(discovery.can_refresh());
    assert!(discovery.refresh());
    assert!(!discovery.can_refresh());
}

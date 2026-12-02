use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use avcode_discovery::Environment;
use avcode_events::LoginKind;

use super::*;

#[tokio::test]
async fn every_probe_combination_publishes_the_actual_admission() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let executable = home.join("codex");
    fs::write(&executable, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let mut good = Environment::macos(home.clone(), Vec::new(), home);
    good.system_bins.clear();
    let [_, codex, _] = Search::new(&good)
        .unwrap()
        .checking(HarnessSet::CODEX_ONLY)
        .with_executable(Harness::Codex, &executable)
        .inspect()
        .await;
    let identity = &codex.evidence[0].identity;
    let mut bad = good.clone();
    bad.path.push("/invalid:path".into());

    let versions = [
        VersionState::Known {
            version: "0.171.0".into(),
        },
        VersionState::UpdateNeeded {
            version: "0.170.0".into(),
            minimum: "0.171.0".into(),
        },
        VersionState::CouldNotTell {
            reason: ProbeFailure::UnrecognizedOutput,
        },
        VersionState::Unknown,
    ];
    let logins = [
        LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin,
        },
        LoginState::SignedIn {
            kind: LoginKind::ApiKey,
        },
        LoginState::SignedIn {
            kind: LoginKind::Unspecified,
        },
        LoginState::NotSignedIn,
        LoginState::CouldNotTell {
            reason: ProbeFailure::TimedOut,
        },
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnsupportedProtocolVersion { version: 2 },
        },
        LoginState::Unknown,
    ];
    let launch_failures = [
        None,
        Some(LaunchFailure::ExecutableChanged),
        Some(LaunchFailure::SelectionChanged),
        Some(LaunchFailure::DiscoveryRequired),
        Some(LaunchFailure::UpdateNeeded),
        Some(LaunchFailure::MissingNativePackage),
        Some(LaunchFailure::MissingInterpreter),
        Some(LaunchFailure::UnsupportedCommand),
        Some(LaunchFailure::InvalidConfiguration),
    ];
    for harness in Harness::KNOWN {
        for version in &versions {
            for login in logins {
                for launch_failure in launch_failures {
                    for environment in [&good, &bad] {
                        let mut entry = InspectedHarness {
                            report: HarnessDiscovery {
                                harness,
                                installations: vec![Installation {
                                    executable: executable.clone(),
                                    real_path: executable.clone(),
                                    version: version.clone(),
                                    login,
                                    readiness: Readiness::Unknown,
                                }],
                                ..HarnessDiscovery::default()
                            },
                            evidence: vec![InstallationEvidence {
                                identity: identity.clone(),
                                launch_failure,
                            }],
                        };
                        let outcome = select(&Search::new(environment).unwrap(), &mut entry, None);
                        let reported = entry.report.readiness();
                        assert_eq!(reported.ready(), outcome.is_ok());
                        if let Err(reason) = outcome {
                            assert_eq!(
                                matches!(reported, Readiness::UpdateNeeded { .. }),
                                reason.update_needed()
                            );
                        }
                        assert_eq!(entry.report.preferred().unwrap().login, login);
                        assert_eq!(&entry.report.preferred().unwrap().version, version);
                    }
                }
            }
        }
    }
}

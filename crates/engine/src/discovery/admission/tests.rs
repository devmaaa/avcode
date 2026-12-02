use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use avcode_discovery::Environment;
use avcode_events::LoginKind;

use crate::harness_version::CODEX_VERSIONS;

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

    let versions = version_cases();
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
        for (version, codex_supported) in &versions {
            for login in logins {
                let login = probe_login(harness, version, login, *codex_supported);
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
                        assert_admission(&mut entry, environment, *codex_supported);
                        assert_probe_facts(entry.report.preferred().unwrap(), login, version);
                    }
                }
            }
        }
    }
}

fn version_cases() -> Vec<(VersionState, Option<bool>)> {
    [
        (
            VersionState::UpdateNeeded {
                version: "0.170.0".into(),
                minimum: "0.171.0".into(),
            },
            None,
        ),
        (
            VersionState::CouldNotTell {
                reason: ProbeFailure::UnrecognizedOutput,
            },
            None,
        ),
        (VersionState::Unknown, None),
    ]
    .into_iter()
    .chain(CODEX_VERSIONS.map(|(version, supported)| {
        let state = match supported {
            Some(_) => VersionState::Known {
                version: version.into(),
            },
            None => VersionState::CouldNotTell {
                reason: ProbeFailure::UnrecognizedOutput,
            },
        };
        (state, Some(supported == Some(true)))
    }))
    .collect()
}

fn probe_login(
    harness: Harness,
    version: &VersionState,
    login: LoginState,
    codex_supported: Option<bool>,
) -> LoginState {
    if harness == Harness::Codex
        && codex_supported == Some(false)
        && matches!(
            version,
            VersionState::CouldNotTell {
                reason: ProbeFailure::UnrecognizedOutput
            }
        )
    {
        // When Codex's version cannot be parsed, discovery never runs the login probe.
        LoginState::CouldNotTell {
            reason: ProbeFailure::VersionUnavailable,
        }
    } else {
        login
    }
}

fn assert_admission(
    entry: &mut InspectedHarness,
    environment: &Environment,
    codex_supported: Option<bool>,
) {
    use super::super::versions::check_floors;

    let harness = entry.report.harness;
    let installation = &entry.report.installations[0];
    let can_launch = matches!(installation.login, LoginState::SignedIn { .. })
        && entry.evidence[0].launch_failure.is_none()
        && environment.path.is_empty();
    check_floors(std::slice::from_mut(entry));
    let outcome = select(&Search::new(environment).unwrap(), entry, None);
    let reported = entry.report.readiness();
    assert_eq!(reported.ready(), outcome.is_ok());
    if let Err(reason) = outcome {
        assert_eq!(
            matches!(reported, Readiness::UpdateNeeded { .. }),
            reason.update_needed()
        );
    }
    if harness == Harness::Codex
        && let Some(supported) = codex_supported
    {
        assert_eq!(
            reported.ready(),
            can_launch && supported,
            "{:?}",
            entry.report
        );
    }
}

fn assert_probe_facts(installation: &Installation, login: LoginState, version: &VersionState) {
    assert_eq!(installation.login, login);
    if matches!(version, VersionState::Known { .. }) {
        // The floor can reclassify a known version while preserving its reported release.
        assert_eq!(installation.version.release(), version.release());
    } else {
        assert_eq!(&installation.version, version);
    }
}

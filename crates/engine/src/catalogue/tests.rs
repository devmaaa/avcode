use std::path::PathBuf;

use avcode_events::{
    CatalogueModel, HarnessDiscovery, Installation, LoginKind, LoginState, ProbeFailure, Readiness,
    ReasoningLevel, VersionState,
};

use super::*;

fn model(id: &str, levels: Option<&[&str]>) -> CatalogueModel {
    CatalogueModel {
        id: id.into(),
        label: String::new(),
        description: None,
        reasoning_levels: levels.map(|ids| ids.iter().map(|id| (*id).into()).collect()),
        default_reasoning_level: None,
    }
}

fn level(id: &str) -> ReasoningLevel {
    ReasoningLevel {
        id: id.into(),
        label: String::new(),
        description: None,
    }
}

fn codex(version: Option<&str>) -> HarnessCatalogue {
    let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Harness {
        harness: Harness::Codex,
    });
    catalogue.models = vec![model("large", None)];
    catalogue.harness_version = version.map(str::to_owned);
    catalogue
}

fn discovered(harness: Harness, version: VersionState) -> DiscoveryResult {
    DiscoveryResult::Completed {
        warning: None,
        harnesses: vec![HarnessDiscovery {
            harness,
            installations: vec![Installation {
                executable: PathBuf::from("/bin/harness"),
                real_path: PathBuf::from("/bin/harness"),
                version,
                readiness: Readiness::Ready,
                login: LoginState::SignedIn {
                    kind: LoginKind::Unspecified,
                },
            }],
            ..HarnessDiscovery::default()
        }],
    }
}

#[test]
fn levels_read_as_words() {
    for (id, label) in [
        ("low", "Low"),
        ("xhigh", "Xhigh"),
        ("extra_high", "Extra High"),
        ("very-low", "Very Low"),
        ("", ""),
        ("max", "Max"),
    ] {
        assert_eq!(level_label(id), label, "{id}");
    }
}

#[test]
fn ids_that_cannot_go_back_to_a_harness_are_invalid() {
    for (id, valid) in [
        ("gpt-large", true),
        ("claude-opus[1m]", true),
        ("", false),
        ("   ", false),
        ("line\nbreak", false),
        (&"x".repeat(200), true),
        (&"x".repeat(201), false),
    ] {
        assert_eq!(valid_id(id), valid, "{id:?}");
    }
}

#[test]
fn a_report_is_bounded_before_it_is_kept() {
    let mut report = HarnessCatalogue::empty(CatalogueKey::Scripted);
    report.reasoning_levels = vec![level("low"), level("low"), level("bad\u{7}"), level("high")];
    report.models = vec![
        model("large", Some(&["high", "missing", "high"])),
        model("large", None),
        model("", None),
        CatalogueModel {
            label: "  Quick\tone  ".into(),
            description: Some("   ".into()),
            default_reasoning_level: Some("high".into()),
            ..model("quick", Some(&["low"]))
        },
    ];
    report.default_model = Some("unlisted".into());
    report.default_reasoning_level = Some("missing".into());
    let kept = Catalogues::default().apply(report).unwrap();
    assert_eq!(
        kept.reasoning_levels
            .iter()
            .map(|level| (level.id.as_str(), level.label.as_str()))
            .collect::<Vec<_>>(),
        [("low", "Low"), ("high", "High")]
    );
    assert_eq!(kept.models.len(), 2);
    assert_eq!(kept.models[0].label, "large");
    assert_eq!(kept.models[0].reasoning_levels, Some(vec!["high".into()]));
    assert_eq!(kept.models[1].label, "Quick one");
    assert_eq!(kept.models[1].description, None);
    assert_eq!(kept.models[1].default_reasoning_level, None);
    assert_eq!(kept.default_model, None);
    assert_eq!(kept.default_reasoning_level, None);
}

#[test]
fn only_a_changed_report_is_kept_and_published() {
    let mut catalogues = Catalogues::default();
    let mut report = codex(Some("0.171.0"));
    assert!(catalogues.apply(report.clone()).is_some());
    report.reported_at_ms += 10;
    assert_eq!(catalogues.apply(report.clone()), None);
    report.models.push(model("quick", None));
    assert!(catalogues.apply(report).is_some());
    assert_eq!(catalogues.list()[0].models.len(), 2);
    assert_eq!(
        catalogues.apply(HarnessCatalogue::empty(CatalogueKey::Unknown)),
        None
    );
}

#[test]
fn a_different_release_drops_the_saved_catalogue() {
    let key = CatalogueKey::Harness {
        harness: Harness::Codex,
    };
    let known = |version: &str| VersionState::Known {
        version: version.into(),
    };
    for (saved, found, dropped, version) in [
        (Some("0.171.0"), known("0.171.0"), false, Some("0.171.0")),
        (Some("0.171.0"), known("0.172.0"), true, Some("0.172.0")),
        (None, known("0.172.0"), true, Some("0.172.0")),
        (
            Some("0.171.0"),
            VersionState::UpdateNeeded {
                version: "0.100.0".into(),
                minimum: "0.171.0".into(),
            },
            true,
            Some("0.100.0"),
        ),
        (
            Some("0.171.0"),
            VersionState::CouldNotTell {
                reason: ProbeFailure::TimedOut,
            },
            false,
            None,
        ),
    ] {
        let mut catalogues = Catalogues::new(vec![codex(saved)], Vec::new());
        let emptied = catalogues.discovered(&discovered(Harness::Codex, found), &[], |_| None);
        assert_eq!(
            emptied,
            if dropped {
                vec![HarnessCatalogue {
                    stale: true,
                    ..HarnessCatalogue::empty(key)
                }]
            } else {
                Vec::new()
            }
        );
        assert_eq!(catalogues.get(&key).is_none(), dropped);
        assert_eq!(catalogues.version(Harness::Codex), version);
    }
    let mut catalogues = Catalogues::new(vec![codex(Some("1"))], Vec::new());
    assert!(
        catalogues
            .discovered(&DiscoveryResult::Disabled, &[], |_| None)
            .is_empty()
    );
    assert!(catalogues.get(&key).is_some());
}

#[test]
fn a_driver_asks_only_for_a_catalogue_of_a_known_release_it_lacks() {
    let key = CatalogueKey::Harness {
        harness: Harness::Codex,
    };
    let catalogues = Catalogues::new(vec![codex(Some("0.171.0"))], Vec::new());
    assert!(!catalogues.wanted(&key, None));
    assert!(!catalogues.wanted(&key, Some("0.171.0")));
    assert!(catalogues.wanted(&key, Some("0.172.0")));
    assert!(Catalogues::default().wanted(&key, Some("0.171.0")));
}

#[test]
fn each_driver_reads_its_own_catalogue() {
    let scripted = DriverSpec::Scripted {
        script: "demo".into(),
    };
    for (driver, delegated, key) in [
        (
            DriverSpec::Claude,
            None,
            CatalogueKey::Harness {
                harness: Harness::ClaudeCode,
            },
        ),
        (
            DriverSpec::Codex,
            Some(Harness::ClaudeCode),
            CatalogueKey::Harness {
                harness: Harness::Codex,
            },
        ),
        (
            DriverSpec::Antigravity,
            None,
            CatalogueKey::Harness {
                harness: Harness::Antigravity,
            },
        ),
        (scripted.clone(), None, CatalogueKey::Scripted),
        (
            scripted,
            Some(Harness::Codex),
            CatalogueKey::Prepared {
                harness: Harness::Codex,
            },
        ),
        (DriverSpec::Unknown, None, CatalogueKey::Unknown),
    ] {
        assert_eq!(key_for(&driver, delegated), key);
    }
}

#[test]
fn a_reporter_stamps_the_key_release_and_time() {
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let key = CatalogueKey::Harness {
        harness: Harness::ClaudeCode,
    };
    let reporter = Reporter::new(key, Some("2.1.322".into()), true, sender);
    assert!(reporter.wanted());
    reporter.report(codex(Some("forged")));
    let report = receiver.try_recv().unwrap();
    assert!(report.complete);
    let sent = report.catalogue;
    assert_eq!(sent.key, key);
    assert_eq!(sent.harness_version.as_deref(), Some("2.1.322"));
    assert!(sent.reported_at_ms > 0);
}

#[test]
fn saved_model_choices_go_stale_when_file_or_sign_in_changes() {
    let found = discovered(
        Harness::Codex,
        VersionState::Known {
            version: "0.171.0".into(),
        },
    );
    let original = CatalogueInstallation {
        file: "device:old".into(),
        login: Some(LoginState::SignedIn {
            kind: LoginKind::SubscriptionLogin,
        }),
    };
    for (current, stale) in [
        (original.clone(), false),
        (
            CatalogueInstallation {
                file: "device:new".into(),
                ..original.clone()
            },
            true,
        ),
        (
            CatalogueInstallation {
                login: Some(LoginState::NotSignedIn),
                ..original.clone()
            },
            true,
        ),
        (
            CatalogueInstallation {
                login: None,
                ..original.clone()
            },
            false,
        ),
    ] {
        let mut saved = codex(Some("0.171.0"));
        saved.installation = Some(original.clone());
        let key = saved.key;
        let mut catalogues = Catalogues::new(vec![saved], Vec::new());
        let invalidated = catalogues.discovered(&found, &[], |_| Some(current.clone()));
        assert_eq!(!invalidated.is_empty(), stale);
        assert_eq!(catalogues.get(&key).is_none(), stale);
        assert_eq!(catalogues.list()[0].stale, stale);
        assert_eq!(catalogues.wanted(&key, Some("0.171.0")), stale);
    }
}

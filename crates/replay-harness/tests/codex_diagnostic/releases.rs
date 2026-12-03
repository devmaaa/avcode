use super::{Replay, Stage, Value, fs, json, methods, turn};

const LATER: &str = "0.173.0-alpha.4.1";

#[test]
fn later_prerelease_passes_and_is_reported() {
    let replay = Replay::checked();
    replay.prepare_handshake(
        &format!("codex-cli {LATER}"),
        "Logged in using ChatGPT",
        0,
        &replay.initialize(&format!("avcode/{LATER} (prepared)")),
    );
    let summary = replay.request.run(Stage::Handshake).unwrap();
    assert!(summary.contains(&format!("avcode/{LATER}")), "{summary}");
    assert_eq!(replay.record()["version"], LATER);
    let (_, lines) = replay.trace("handshake.ndjson");
    for event in ["version_verified", "identity_verified"] {
        assert!(
            lines
                .iter()
                .any(|line| line["event"] == event && line["version"] == LATER)
        );
    }

    let mut steps = replay.open(&replay.permission());
    steps.splice(..3, replay.initialize(&format!("avcode/{LATER}")));
    steps.extend([
        replay.expect_turn(),
        super::receipt("{{root}}"),
        super::delta(),
        super::complete(),
    ]);
    replay.prepare_handshake(
        &format!("codex-cli {LATER}"),
        "Logged in using ChatGPT",
        0,
        &steps,
    );
    let summary = replay.request.run(turn(false, 7)).unwrap();
    assert!(
        summary.contains(&format!("Codex {LATER} completed")),
        "{summary}"
    );
}

#[test]
fn an_update_refuses_one_turn_before_login_or_app_server() {
    let replay = Replay::handshaken();
    replay.write_plan(&replay.plan(
        &["--version"],
        &[json!({"stdout":format!("codex-cli {LATER}\n")})],
    ));
    let error = replay.request.run(turn(false, 4)).unwrap_err().to_string();
    assert_eq!(
        error,
        format!(
            "Codex now reports {LATER}. Handshake verified 0.171.0. Start with Describe in a new diagnostic directory."
        )
    );
    assert_eq!(replay.record()["version"], "0.171.0");
    assert_eq!(replay.receipts(), json!([]));
    let (_, lines) = replay.trace("turn-1.ndjson");
    assert!(methods(&lines).is_empty());
    assert_eq!(
        lines
            .iter()
            .filter_map(|line| line["probe"].as_str())
            .collect::<Vec<_>>(),
        ["version", "version"]
    );
}

#[test]
fn the_exact_pin_accepts_only_its_release_and_cannot_change_mid_diagnostic() {
    for found in ["0.171.0", LATER] {
        let mut replay = Replay::new();
        replay.request.required_version = Some("0.171.0".into());
        let description = replay.request.run(Stage::Describe).unwrap();
        assert!(description.contains("exactly 0.171.0"), "{description}");
        replay.request.required_version = None;
        let unpinned = replay.request.run(Stage::Check).unwrap_err().to_string();
        assert!(unpinned.contains("release pin"), "{unpinned}");
        replay.request.required_version = Some("0.171.0".into());
        replay.request.run(Stage::Check).unwrap();
        replay.prepare_handshake(
            &format!("codex-cli {found}"),
            "Logged in using ChatGPT",
            0,
            &replay.initialize(&format!("avcode/{found}")),
        );
        let result = replay.request.run(Stage::Handshake);
        if found == LATER {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("Codex reported {LATER}. This diagnostic requires exactly 0.171.0.")
            );
            let (_, lines) = replay.trace("handshake.ndjson");
            assert!(methods(&lines).is_empty());
            assert_eq!(replay.record()["version"], Value::Null);
        } else {
            assert!(result.unwrap().contains("avcode/0.171.0"));
        }
    }
}

#[test]
fn unsupported_releases_report_the_observed_release_and_the_floor() {
    for found in ["0.171.0-alpha.13.2", "0.170.9"] {
        let replay = Replay::checked();
        replay.prepare_handshake(
            &format!("codex-cli {found}"),
            "Logged in using ChatGPT",
            0,
            &[],
        );
        let error = replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!("Codex reported {found}. The oldest supported Codex release is 0.171.0.")
        );
        assert_eq!(replay.record()["version"], Value::Null);
        let (_, lines) = replay.trace("handshake.ndjson");
        assert!(methods(&lines).is_empty());
    }
}

#[test]
fn version_probe_uses_stderr_only_when_stdout_is_empty() {
    let replay = Replay::checked();
    let login = replay.login_plan(
        "Logged in using ChatGPT",
        0,
        &replay.initialize(&format!("avcode/{LATER}")),
    );
    replay.prepare_version(json!({"stderr":format!("codex-cli {LATER}\r\n")}), &login);
    assert!(
        replay
            .request
            .run(Stage::Handshake)
            .unwrap()
            .contains(LATER)
    );
}

#[test]
fn version_probe_refuses_extra_output_and_redacts_it() {
    for output in [
        json!({"stdout":"codex-cli 0.171.0\ndo-not-record-secret-sample\n"}),
        json!({"stderr":"codex-cli 0.171.0 extra\n"}),
        json!({"stdout":"codex-cli 0.171.0 \n"}),
        json!({"stdout":"0.171.0\n"}),
    ] {
        let replay = Replay::checked();
        replay.prepare_version(
            output,
            &replay.login_plan("Logged in using ChatGPT", 0, &[]),
        );
        let error = replay
            .request
            .run(Stage::Handshake)
            .unwrap_err()
            .to_string();
        assert!(error.contains("as codex-cli <version>"), "{error}");
        let (text, lines) = replay.trace("handshake.ndjson");
        assert!(!text.contains(super::PRIVATE));
        assert!(!error.contains(super::PRIVATE));
        assert!(methods(&lines).is_empty());
    }
}

#[test]
fn earlier_records_require_a_new_directory_and_stay_intact() {
    let replay = Replay::checked();
    let path = replay.request.data_dir.join("stages.json");
    let mut record = replay.record();
    record["format"] = json!(1);
    record["version"] = json!("0.171.0");
    record["handshake"] = json!(true);
    record["turns"] = json!(["uncertain"]);
    record["launch"]
        .as_object_mut()
        .unwrap()
        .remove("required_version");
    let contents = record.to_string();
    fs::write(&path, &contents).unwrap();
    let error = replay.request.run(turn(true, 4)).unwrap_err().to_string();
    assert!(
        error.contains("Start with Describe in a new diagnostic directory"),
        "{error}"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), contents);
    assert!(!replay.request.data_dir.join("turn-2.ndjson").exists());
}

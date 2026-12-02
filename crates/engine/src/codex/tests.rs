//! Runs a quiet app-server session against an accelerated engine clock.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tokio::sync::{mpsc, watch};

use crate::driver::TurnOutput;

use super::*;

#[tokio::test]
async fn a_running_turn_stays_open_through_silence_until_cancelled() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().canonicalize().unwrap();
    let mut session = CodexSession::new(
        CodexConfig::new(quiet_harness(&cwd).unwrap()),
        cwd.to_str().unwrap(),
        ProcessGroups::default(),
        Duration::from_secs(2),
        None,
    )
    .unwrap();
    let (output, mut events) = mpsc::unbounded_channel();
    let (cancel, cancelled) = watch::channel(false);
    let (_mode, modes) = watch::channel(PermissionMode::Ask);
    let running = tokio::spawn(async move {
        session
            .run_turn(
                Prompt::person("Take your time.".into()),
                Turn::new(output, cancelled, modes),
            )
            .await
    });
    loop {
        match events.recv().await.unwrap() {
            TurnOutput::HarnessSessionId { saved, .. } => saved.send(()).unwrap(),
            TurnOutput::Event(ThreadEvent::MessageChunk { .. }) => break,
            _ => {}
        }
    }

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(601)).await;
    let mut running = running;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), &mut running)
            .await
            .is_err()
    );
    tokio::time::resume();
    cancel.send(true).unwrap();
    assert_eq!(running.await.unwrap().unwrap(), StopReason::Cancelled);
}

fn quiet_harness(cwd: &Path) -> io::Result<PathBuf> {
    let recording = include_str!("../../tests/recorded-sessions/codex/quiet.ndjson");
    let frames = recording
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect::<Vec<_>>();
    let [reply, chunk, interrupt_reply, interrupted] = frames.as_slice() else {
        return Err(io::Error::other(
            "expected four frames in the quiet recording",
        ));
    };
    let reply = reply.replace("{{root-3}}", "'\"$root_turn\"'");
    let script = format!(
        r#"#!/bin/sh
read -r initialize
printf '%s\n' '{{"id":1,"result":{{"userAgent":"avcode/0.171.0 (macOS; aarch64)"}}}}'
read -r initialized
read -r thread
printf '{{"id":2,"result":{{"thread":{{"id":"codex-thread"}},"cwd":"%s","approvalPolicy":"untrusted","approvalsReviewer":"user","sandbox":{{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,"excludeTmpdirEnvVar":true,"excludeSlashTmp":true}}}}}}\n' "$PWD"
read -r turn
root_turn=$(printf '%s' "$turn" | sed -n 's/.*"rootTurnId":"\([^"]*\)".*/\1/p')
printf '%s\n' '{reply}' '{chunk}'
read -r interrupt
printf '%s\n' '{interrupt_reply}' '{interrupted}'
read -r finish
"#
    );
    let path = cwd.join("replay-quiet");
    std::fs::write(&path, script)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
    Ok(path)
}

#[tokio::test]
async fn gap_stopping_after_start_reply_does_not_acknowledge_unrecorded_input() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().canonicalize().unwrap();
    let mut session = CodexSession::new(
        CodexConfig::new(quiet_harness(&cwd).unwrap()),
        cwd.to_str().unwrap(),
        ProcessGroups::default(),
        Duration::from_secs(2),
        None,
    )
    .unwrap();
    let (output, mut events) = mpsc::unbounded_channel();
    let (cancel, cancelled) = watch::channel(false);
    let (_mode, modes) = watch::channel(PermissionMode::Ask);
    let running = tokio::spawn(async move {
        session
            .run_turn(
                Prompt {
                    text: "Delegation results".into(),
                    origin: Some(avcode_events::EngineMessageSource::DelegationResults {
                        wake: avcode_events::WakeId("wake-id".into()),
                        delegations: vec![],
                    }),
                },
                Turn::new(output, cancelled, modes).with_wake_receipt(true),
            )
            .await
    });
    let mut received = false;
    while let Some(output) = events.recv().await {
        match output {
            TurnOutput::HarnessSessionId { saved, .. } => saved.send(()).unwrap(),
            TurnOutput::PromptDispatched(saved) => saved.send(true).unwrap(),
            TurnOutput::PromptAccepted => received = true,
            TurnOutput::Event(ThreadEvent::MessageChunk { .. }) => cancel.send(true).unwrap(),
            TurnOutput::QuestionsEnded(done) => {
                let _ = done.send(());
            }
            _ => {}
        }
    }
    assert_eq!(running.await.unwrap().unwrap(), StopReason::Cancelled);
    assert!(!received);
}

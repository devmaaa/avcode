use std::future::{Future, poll_fn};
use std::task::Poll;

use tokio::io::{AsyncWriteExt, duplex};
use tokio::time::timeout;

use super::*;

const PATIENCE: Duration = Duration::from_secs(5);

#[allow(clippy::unwrap_used)]
fn shell(script: &str, groups: &ProcessGroups) -> (Process, Reader) {
    let mut command = Command::new("/bin/sh");
    command.env_clear().args(["-c", script]);
    Process::spawn(groups, &mut command).unwrap()
}

#[tokio::test]
async fn the_process_exit_is_observed_while_a_frame_waits_for_room() {
    let groups = ProcessGroups::default();
    let (process, mut reader) = shell("IFS= read -r go; printf 'last\n'; exit 9", &groups);
    process.input.send_line(b"go".to_vec()).await.unwrap();
    let frame = reader.receive().await.unwrap();
    let pid = reader.group.pid();
    reader
        .while_routing(async {
            leader::wait_for_exit(pid).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        })
        .await;
    assert_eq!(frame, b"last");
    assert!(matches!(reader.drain, ExitDrain::Draining));
    assert!(
        matches!(reader.receive().await, Err(ProcessError::Exit { status: Some(status), .. }) if status.code() == Some(9))
    );
}

#[tokio::test]
async fn a_buffered_reply_is_delivered_when_a_descendant_holds_stdout() {
    let groups = ProcessGroups::default();
    let (process, mut reader) = shell(
        r#"
trap '' TERM
/bin/sleep 30 </dev/null &
printf '{"id":1,"result":"gate"}\n'
IFS= read -r go || exit 4
printf '{"id":2,"result":"last"}\n'
exit 23
"#,
        &groups,
    );
    assert_eq!(
        reader.receive().await.unwrap(),
        br#"{"id":1,"result":"gate"}"#
    );
    process.input.send_line(b"go".to_vec()).await.unwrap();
    assert_eq!(
        reader.receive().await.unwrap(),
        br#"{"id":2,"result":"last"}"#
    );
    assert!(matches!(
        timeout(PATIENCE, reader.receive()).await.unwrap(),
        Err(ProcessError::Exit { status: Some(status), .. }) if status.code() == Some(23)
    ));
}

#[tokio::test]
async fn a_complete_buffered_frame_survives_the_exit_drain_deadline() {
    let groups = ProcessGroups::default();
    let (_process, mut reader) = shell("exec /usr/bin/printf 'first\nlast\n'", &groups);
    assert_eq!(reader.receive().await.unwrap(), b"first");
    timeout(PATIENCE, leader::wait_for_exit(reader.group.pid()))
        .await
        .unwrap()
        .unwrap();
    reader.drain = ExitDrain::Waiting(Instant::now());
    assert_eq!(reader.receive().await.unwrap(), b"last");
    assert!(matches!(
        reader.receive().await,
        Err(ProcessError::Exit { .. })
    ));
}

#[tokio::test]
async fn an_unread_pipe_frame_survives_starvation_after_leader_exit() {
    for already_waiting in [false, true] {
        let groups = ProcessGroups::default();
        let (process, mut reader) =
            shell("printf 'first\\n'; read -r go; printf 'last\\n'", &groups);
        assert_eq!(reader.receive().await.unwrap(), b"first");
        process.input.send_line(b"go".to_vec()).await.unwrap();
        timeout(PATIENCE, leader::wait_for_exit(reader.group.pid()))
            .await
            .unwrap()
            .unwrap();
        // Model a runtime paused after observing exit and before polling stdout.
        tokio::time::pause();
        reader.drain = if already_waiting {
            ExitDrain::Waiting(Instant::now() + EXIT_DRAIN)
        } else {
            ExitDrain::Draining
        };
        tokio::time::advance(EXIT_DRAIN * 2).await;
        assert_eq!(reader.receive().await.unwrap(), b"last");
        if !already_waiting {
            assert!(matches!(reader.drain, ExitDrain::Draining));
        }
        tokio::time::resume();
    }
}

#[tokio::test]
async fn a_late_stdin_writer_cannot_hide_a_buffered_reply_at_exit() {
    let groups = ProcessGroups::default();
    let (process, mut reader) = shell(
        r#"
exec 3<&0
exec 0<&-
printf '{"id":1,"result":"stdin closed"}\n{"id":2,"result":"final"}\n'
IFS= read -r late <&3 || exit 5
[ "$late" = late ] || exit 6
exit 7
"#,
        &groups,
    );
    assert_eq!(
        reader.receive().await.unwrap(),
        br#"{"id":1,"result":"stdin closed"}"#,
    );
    // A duplicate can keep the pipe writable even though fd 0 was closed.
    process.input.send_line(b"late".to_vec()).await.unwrap();
    timeout(PATIENCE, leader::wait_for_exit(reader.group.pid()))
        .await
        .unwrap()
        .unwrap();
    let (writer, peer) = duplex(32);
    drop(peer);
    let closed_input = Input::new(writer);
    let (result, late_write) = tokio::join!(
        reader.receive(),
        closed_input.send_line(b"after close".to_vec())
    );
    assert_eq!(result.unwrap(), br#"{"id":2,"result":"final"}"#);
    let error = late_write.unwrap_err();
    assert!(!error.may_have_written);
    assert_eq!(error.source.kind(), io::ErrorKind::BrokenPipe);
    assert!(matches!(
        reader.receive().await,
        Err(ProcessError::Exit { status: Some(status), .. }) if status.code() == Some(7)
    ));
}

#[tokio::test]
async fn utf8_split_across_reads_and_crlf_preserve_complete_frames() {
    let (mut peer, stdout) = duplex(32);
    let mut lines = Lines::new(stdout);
    peer.write_all(b"{\"text\":\"\xf0\x9f").await.unwrap();
    {
        let pending = lines.next();
        tokio::pin!(pending);
        poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    peer.write_all(b"\xa6\x80\"}\r\n{\"next\":true}\n")
        .await
        .unwrap();
    let first = lines.next().await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&first).unwrap()["text"],
        "🦀"
    );
    assert_eq!(lines.next().await.unwrap().unwrap(), br#"{"next":true}"#);
}

#[tokio::test]
async fn a_large_stderr_burst_between_utf8_fragments_does_not_block_stdout() {
    let groups = ProcessGroups::default();
    let (process, mut reader) = shell(
        r#"
printf '{"text":"\360\237'
printf '%0256000d\nready\n' 0 >&2
IFS= read -r go || exit 4
printf '\246\200"}\r\n'
"#,
        &groups,
    );
    timeout(PATIENCE, reader.stderr.wait_for_tail(b"ready\n"))
        .await
        .unwrap();
    process.input.send_line(b"go".to_vec()).await.unwrap();
    let line = timeout(PATIENCE, reader.receive()).await.unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&line).unwrap()["text"],
        "🦀"
    );
}

#[tokio::test]
async fn damaged_display_text_is_recovered_and_wire_identity_remains_invalid() {
    let groups = ProcessGroups::default();
    let (_process, mut reader) = shell(
        r#"
printf '{"method":"session/update","params":{"text":"a\377b"}}\r\n'
printf '{"method":"session/\377update","params":{"text":"ignored"}}\n'
printf '{"id":"s\377t","result":{"text":"ignored"}}\n'
printf '{"id":2,"result":{"text":"next"}}\n'
"#,
        &groups,
    );
    let receive = |line: Vec<u8>| serde_json::from_slice::<serde_json::Value>(&line);
    assert_eq!(
        receive(reader.receive().await.unwrap()).unwrap()["params"]["text"],
        "a�b"
    );
    assert!(receive(reader.receive().await.unwrap()).is_err());
    assert!(receive(reader.receive().await.unwrap()).is_err());
    assert_eq!(
        receive(reader.receive().await.unwrap()).unwrap()["result"]["text"],
        "next"
    );
}

#[tokio::test]
async fn launcher_diagnostics_remain_safe_and_distinct() {
    let groups = ProcessGroups::default();
    for (diagnostic, expected) in [
        (
            "Error: Missing optional dependency @openai/codex-darwin-arm64 at /private/package",
            LaunchFailure::MissingNativePackage,
        ),
        (
            "error: unexpected argument 'app-server' found at /private/executable",
            LaunchFailure::UnsupportedCommand,
        ),
        (
            "Error: error loading default config after config error: /private/config.toml",
            LaunchFailure::InvalidConfiguration,
        ),
        (
            "env: node: No such file or directory",
            LaunchFailure::MissingInterpreter,
        ),
    ] {
        let mut command = Command::new("/bin/sh");
        command.env_clear().args([
            "-c",
            "printf '%s\\n' \"$1\" >&2; exit 23",
            "test",
            diagnostic,
        ]);
        let (_process, mut reader) = Process::spawn(&groups, &mut command).unwrap();
        let error = reader.receive().await.unwrap_err();
        assert!(
            matches!(error, ProcessError::Launch(kind) if kind == expected),
            "{error:?}"
        );
        assert!(!expected.to_string().contains("/private/"));
    }
}

#[tokio::test]
async fn shutdown_stops_the_owned_group_and_leaves_an_unrelated_group_alone() {
    let groups = ProcessGroups::default();
    let (process, mut reader) = shell("printf 'ready\\n'; exec /bin/sleep 30", &groups);
    let unrelated = ProcessGroups::default();
    let (other_process, mut other_reader) = shell(
        "printf 'ready\\n'; IFS= read -r input; printf '%s\\n' \"$input\"",
        &unrelated,
    );
    assert_eq!(reader.receive().await.unwrap(), b"ready");
    assert_eq!(other_reader.receive().await.unwrap(), b"ready");
    groups.shutdown();
    timeout(PATIENCE, leader::wait_for_exit(reader.group.pid()))
        .await
        .unwrap()
        .unwrap();
    {
        let stopped = reader.receive();
        tokio::pin!(stopped);
        assert!(timeout(Duration::ZERO, &mut stopped).await.is_err());
    }
    reader.stop().await;
    other_process
        .input
        .send_line(b"still alive".to_vec())
        .await
        .unwrap();
    assert_eq!(other_reader.receive().await.unwrap(), b"still alive");
    drop(process);
}

#[tokio::test]
async fn a_partial_stdout_line_preserves_the_exit_status_and_diagnostic() {
    let groups = ProcessGroups::default();
    // Closing stdout before exit exercises the running reader, independently
    // of when the leader poll last ran.
    let (process, mut reader) = shell(
        r#"printf '{"type":'; exec 1>&-; read -r go
printf '%s\n' 'Not logged in · Please run /login' >&2; exit 1"#,
        &groups,
    );
    let (read, _) = tokio::join!(reader.receive(), async {
        // Poll the reader through the partial line before letting the leader exit.
        tokio::task::yield_now().await;
        process.input.send_line(b"go".to_vec()).await.unwrap();
    });
    assert!(
        matches!(read, Err(ProcessError::Exit { status: Some(status), stderr })
        if status.code() == Some(1) && stderr.text().contains("Not logged in"))
    );
}

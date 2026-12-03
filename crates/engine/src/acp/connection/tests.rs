use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::mpsc as blocking;
use std::task::Poll;

use avcode_events::{PermissionMode, StopReason, ThreadEvent};
use serde_json::json;
use tokio::time::advance;

use super::*;
use crate::acp::choice::Choices;
use crate::acp::config::ANTIGRAVITY;
use crate::acp::exchange::Exchange;
use crate::acp::mode::Offer;
use crate::driver::{Turn, TurnOutput};
use crate::harness_process::ProcessGroups;

const LOAD: &str = include_str!("../../../tests/recorded-sessions/acp/load.ndjson");
const QUIET: &str = include_str!("../../../tests/recorded-sessions/acp/quiet-prompt.ndjson");

fn transport() -> Result<(Connection, Inbox, mpsc::Sender<Vec<u8>>), ProcessError> {
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args(["-c", "exec cat >/dev/null"]);
    let (process, reader) = Process::spawn(&ProcessGroups::default(), &mut command)?;
    let (sender, lines) = mpsc::channel(1);
    Ok((Connection::new(process, reader), Inbox::new(lines), sender))
}

fn manually_advance_clock() -> blocking::Sender<()> {
    let (held, release) = blocking::channel();
    // Tokio pauses auto-advance while a blocking task waits. The finite wait
    // lets I/O time out if a broken transport never reaches a checkpoint.
    tokio::task::spawn_blocking(move || {
        let _ = release.recv_timeout(Duration::from_secs(5));
    });
    held
}

fn lines(recording: &str) -> impl Iterator<Item = Vec<u8>> {
    recording
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.as_bytes().to_vec())
}

#[tokio::test(start_paused = true)]
async fn a_prompt_stays_open_past_two_minutes_without_output() {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let (_cancel, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let (output, mut events) = mpsc::unbounded_channel();
    let turn = Turn::new(output, cancelled, mode);
    let mut offer = Offer::parse(&json!({}));
    let mut choices = Choices::default();
    let mut subagents = crate::acp::translate::native::Subagents::default();
    let mut exchange = Exchange::new(
        "acp-thread",
        ANTIGRAVITY.modes,
        (&mut offer, &mut choices),
        &mut subagents,
        (&turn, &connection),
        None,
    );
    let mut run =
        std::pin::pin!(exchange.run(&mut connection, &mut inbox, "Work.", Duration::from_secs(1)));
    let mut recording = lines(QUIET);
    for i in 0..4 {
        sender.send(recording.next().unwrap()).await.unwrap();
        let event = tokio::select! {
            event = events.recv() => event,
            result = &mut run => panic!("prompt ended before the quiet interval: {result:?}"),
        };
        assert!(matches!(
            (i, event),
            (0, Some(TurnOutput::Event(ThreadEvent::ToolCall(_))))
                | (1, Some(TurnOutput::Event(ThreadEvent::ToolCallUpdate(_))))
                | (2, Some(TurnOutput::Event(ThreadEvent::Usage(_))))
                | (3, Some(TurnOutput::Event(ThreadEvent::MessageChunk { .. })))
        ));
    }
    advance(Duration::from_secs(121)).await;
    tokio::select! {
        result = &mut run => panic!("a quiet tool ended the prompt: {result:?}"),
        event = events.recv() => assert!(matches!(event, Some(TurnOutput::Event(ThreadEvent::TurnProgress { stalled: true })))),
    }
    sender.send(br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Work resumed."}}}}"#.to_vec()).await.unwrap();
    tokio::select! {
        result = &mut run => panic!("resumed work ended the prompt: {result:?}"),
        event = events.recv() => assert!(matches!(event, Some(TurnOutput::Event(ThreadEvent::EngineNotice { text })) if text == "avcode is still waiting for Antigravity to finish the prompt.")),
    }
    tokio::select! {
        result = &mut run => panic!("resumed work ended the prompt: {result:?}"),
        event = events.recv() => assert!(matches!(event, Some(TurnOutput::Event(ThreadEvent::TurnProgress { stalled: false })))),
    }
    sender.send(recording.next().unwrap()).await.unwrap();
    assert_eq!(run.await.unwrap(), StopReason::Completed);
}

#[tokio::test(start_paused = true)]
async fn a_slow_cancel_can_use_the_rest_of_the_engine_grace() {
    for reply in [true, false] {
        let result = cancel_at_deadline(reply).await.unwrap();
        if reply {
            assert!(matches!(result, Ok(StopReason::Cancelled)));
        } else {
            assert!(matches!(result, Err(Error::CancelTimeout)));
        }
    }
}

async fn cancel_at_deadline(reply: bool) -> Result<Result<StopReason, Error>, String> {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().map_err(|error| format!("{error:?}"))?;
    let (cancel, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let (output, mut events) = mpsc::unbounded_channel();
    let turn = Turn::new(output, cancelled, mode);
    let mut offer = Offer::parse(&json!({}));
    let mut choices = Choices::default();
    let mut subagents = crate::acp::translate::native::Subagents::default();
    let mut exchange = Exchange::new(
        "acp-thread",
        ANTIGRAVITY.modes,
        (&mut offer, &mut choices),
        &mut subagents,
        (&turn, &connection),
        None,
    );
    let grace = Duration::from_secs(2).saturating_sub(crate::acp::STOP_RESERVE);
    let mut run = std::pin::pin!(exchange.run(&mut connection, &mut inbox, "Work.", grace));
    let first = lines(QUIET).next().ok_or("missing tool update")?;
    sender
        .send(first)
        .await
        .map_err(|error| error.to_string())?;
    tokio::select! {
        event = events.recv() => assert!(matches!(event, Some(TurnOutput::Event(ThreadEvent::ToolCall(_))))),
        result = &mut run => return Err(format!("prompt ended before cancellation: {result:?}")),
    }
    cancel.send_replace(true);
    // Poll the cancellation before advancing the clock that drives its deadline.
    assert!(pending(run.as_mut()).await);
    let elapsed = Duration::from_millis(1200);
    advance(elapsed).await;
    assert!(pending(run.as_mut()).await);
    settle_cancel(&sender, reply, grace - elapsed).await?;
    Ok(run.await)
}

async fn settle_cancel(
    sender: &mpsc::Sender<Vec<u8>>,
    reply: bool,
    remaining: Duration,
) -> Result<(), String> {
    if reply {
        sender
            .send(br#"{"jsonrpc":"2.0","id":1,"result":{"stopReason":"cancelled"}}"#.to_vec())
            .await
            .map_err(|error| error.to_string())
    } else {
        advance(remaining + Duration::from_millis(1)).await;
        Ok(())
    }
}

async fn pending(mut future: Pin<&mut impl Future>) -> bool {
    poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx).is_pending())).await
}

#[tokio::test(start_paused = true)]
async fn each_replay_line_renews_the_load_deadline() {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let mut run = std::pin::pin!(inbox.control(
        &mut connection,
        "session/load",
        json!({"sessionId":"acp-thread"})
    ));
    let mut recording = lines(LOAD);
    for _ in 0..2 {
        sender.send(recording.next().unwrap()).await.unwrap();
        // The single-slot channel is empty once the driver reads the line.
        tokio::select! {
            result = &mut run => panic!("load ended during replay: {result:?}"),
            permit = sender.reserve() => drop(permit.unwrap()),
        }
        advance(Duration::from_secs(10)).await;
        tokio::select! {
            biased;
            result = &mut run => panic!("load ended between replay lines: {result:?}"),
            () = tokio::task::yield_now() => {}
        }
    }
    let response = serde_json::from_slice::<Value>(&recording.next().unwrap()).unwrap();
    let response = json!({"jsonrpc":"2.0","id":1,"result":response["result"]});
    sender
        .send(response.to_string().into_bytes())
        .await
        .unwrap();
    assert!(run.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_stalled_load_has_a_control_deadline() {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let mut run = std::pin::pin!(inbox.control(
        &mut connection,
        protocol::LOAD,
        json!({"sessionId":"acp-thread"})
    ));
    sender.send(lines(LOAD).next().unwrap()).await.unwrap();
    tokio::select! {
        result = &mut run => panic!("load ended before the replay stalled: {result:?}"),
        permit = sender.reserve() => drop(permit.unwrap()),
    }
    advance(CONTROL_WAIT + Duration::from_secs(1)).await;
    tokio::select! {
        biased;
        result = &mut run => assert!(matches!(result, Err(Error::TimedOut(protocol::LOAD)))),
        () = tokio::task::yield_now() => panic!("a stalled load did not time out"),
    }
}

#[tokio::test]
async fn a_full_pre_prompt_drain_requires_an_empty_open_inbox() {
    let (connection, _, _) = transport().unwrap();
    let (send, lines) = mpsc::channel(QUEUE + 1);
    let mut inbox = Inbox::new(lines);
    for _ in 0..QUEUE {
        send.try_send(b"{}".to_vec()).unwrap();
    }
    send.try_send(br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"root","update":{"sessionUpdate":"current_mode_update","currentModeId":"auto"}}}"#.to_vec()).unwrap();
    assert!(matches!(
        inbox.ready_updates(&connection).await,
        Err(Error::ModeUnverified)
    ));
    inbox.ready_updates(&connection).await.unwrap();

    drop(send);
    assert!(inbox.ready_updates(&connection).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn gap_reply_without_prompt_response_stops_uncertain() {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let (_stop, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let (output, mut events) = mpsc::unbounded_channel();
    let turn = Turn::new(output, cancelled, mode);
    let mut offer = Offer::parse(&json!({}));
    let mut choices = Choices::default();
    let mut subagents = crate::acp::translate::native::Subagents::default();
    let mut exchange = Exchange::new(
        "acp-thread",
        ANTIGRAVITY.modes,
        (&mut offer, &mut choices),
        &mut subagents,
        (&turn, &connection),
        None,
    );
    let mut run =
        std::pin::pin!(exchange.run(&mut connection, &mut inbox, "Work.", Duration::from_secs(1)));
    sender.send(br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done."}}}}"#.to_vec()).await.unwrap();
    tokio::select! {
        event = events.recv() => assert!(matches!(event, Some(TurnOutput::Event(ThreadEvent::MessageChunk { .. })))),
        result = &mut run => panic!("ended while activity was arriving: {result:?}"),
    }
    advance(Duration::from_secs(60 * 60 + 1)).await;
    tokio::select! {
        biased;
        result = &mut run => assert!(format!("{result:?}").contains("CompletionUnconfirmed")),
        () = tokio::task::yield_now() => panic!("missing response left the turn open"),
    }
}

#[tokio::test(start_paused = true)]
async fn gap_continuous_load_replay_has_a_wall_deadline() {
    let _clock = manually_advance_clock();
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let mut run = std::pin::pin!(inbox.control(
        &mut connection,
        protocol::LOAD,
        json!({"sessionId":"acp-thread"}),
    ));
    let line = lines(LOAD).next().unwrap();
    for _ in 0..12 {
        sender.send(line.clone()).await.unwrap();
        tokio::select! {
            result = &mut run => panic!("load ended before the wall deadline: {result:?}"),
            permit = sender.reserve() => drop(permit.unwrap()),
        }
        advance(Duration::from_secs(10)).await;
    }
    tokio::select! {
        biased;
        result = &mut run => assert!(format!("{result:?}").contains("ReplayDeadline")),
        () = tokio::task::yield_now() => panic!("continuous replay exceeded its wall deadline"),
    }
}

#[tokio::test]
async fn one_acp_frame_over_the_event_cap_saves_its_prefix_and_keeps_reading() {
    use crate::driver::output_budget::OutputBudget;
    let (mut connection, mut inbox, sender) = transport().unwrap();
    let (_cancel, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let (output, mut events) = mpsc::unbounded_channel();
    // ACP's addressed chunks produce at most two events. Lower the
    // per-frame cap to exercise overflow with a valid transport frame.
    let budget = OutputBudget::with_frame_event_cap(1);
    let turn = Turn::new(output, cancelled, mode).with_output_budget(budget);
    let mut offer = Offer::parse(&json!({}));
    let mut choices = Choices::default();
    let mut subagents = crate::acp::translate::native::Subagents::default();
    let mut exchange = Exchange::new(
        "acp-thread",
        ANTIGRAVITY.modes,
        (&mut offer, &mut choices),
        &mut subagents,
        (&turn, &connection),
        None,
    );
    let work = exchange.run(&mut connection, &mut inbox, "Work.", Duration::from_secs(1));
    let replay = async {
        sender.send(br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","messageId":"first","content":{"type":"text","text":"Incomplete"}}}}"#.to_vec()).await.unwrap();
        assert!(matches!(
            events.recv().await,
            Some(TurnOutput::BoundedEvent(ThreadEvent::MessageItem { .. }, _))
        ));
        assert!(matches!(events.recv().await,
            Some(TurnOutput::Event(ThreadEvent::EngineNotice { text })) if text.contains("output is incomplete")
        ));
        sender.send(br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-thread","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Following frame"}}}}"#.to_vec()).await.unwrap();
        assert!(matches!(events.recv().await,
            Some(TurnOutput::BoundedEvent(ThreadEvent::MessageChunk { text }, _)) if text == "Following frame"
        ));
        sender
            .send(br#"{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}"#.to_vec())
            .await
            .unwrap();
    };
    let (result, ()) = Box::pin(timeout(Duration::from_secs(5), async {
        tokio::join!(work, replay)
    }))
    .await
    .unwrap();
    assert_eq!(result.unwrap(), StopReason::Completed);
}

#[tokio::test]
async fn a_partial_wake_keeps_its_possible_delivery_receipt() {
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args([
        "-c",
        "dd bs=4096 count=1 of=/dev/null 2>/dev/null; exec 0<&-; sleep 10",
    ]);
    let (process, reader) = Process::spawn(&ProcessGroups::default(), &mut command).unwrap();
    let mut connection = Connection::new(process, reader);
    let mut inbox = connection.attach().await.unwrap();
    let (_cancel, cancelled) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let (output, mut events) = mpsc::unbounded_channel();
    let turn = Turn::new(output, cancelled, mode).with_wake_receipt(true);
    let mut offer = Offer::parse(&json!({}));
    let mut choices = Choices::default();
    let mut subagents = crate::acp::translate::native::Subagents::default();
    let mut exchange = Exchange::new(
        "acp-thread",
        ANTIGRAVITY.modes,
        (&mut offer, &mut choices),
        &mut subagents,
        (&turn, &connection),
        None,
    );
    let wake = "x".repeat(2 * 1024 * 1024);
    let run = exchange.run(&mut connection, &mut inbox, &wake, Duration::from_secs(1));
    let mut run = Box::pin(run);
    let dispatched = tokio::select! {
        event = events.recv() => event,
        result = &mut run => panic!("the wake finished before saving dispatch: {result:?}"),
    };
    let Some(TurnOutput::PromptDispatched(saved)) = dispatched else {
        panic!("the wake did not record possible delivery");
    };
    saved.send(true).unwrap();
    let failure = run.await.unwrap_err();
    assert!(
        matches!(failure, Error::Process(error) if matches!(error.as_ref(),
            ProcessError::Write(write) if write.may_have_written
        ))
    );
    assert!(
        events.try_recv().is_err(),
        "a partial write cannot undo or acknowledge dispatch"
    );
}

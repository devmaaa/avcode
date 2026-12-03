//! Exercises the byte limit independently of the command count.

use avcode_events::{Seq, ThreadEvent, ThreadId, ThreadLogEntry};

use super::*;

#[test]
fn pressure_on_read_bytes_leaves_room_for_a_correlated_stop_reply() {
    let (sender, mut reader) = channel();
    let thread = ThreadId::new("thread");
    for id in 1..=3 {
        let request = Some(RequestId(id));
        sender
            .admit(&mut Command::ReplayThread {
                thread: thread.clone(),
                after: None,
                page: None,
                request,
            })
            .unwrap();
        sender.publish_from_writer(EngineEvent::ThreadReplay {
            thread: thread.clone(),
            entries: vec![ThreadLogEntry {
                seq: Seq::FIRST,
                time_ms: 1,
                event: ThreadEvent::MessageChunk {
                    text: "x".repeat(11 * 1024 * 1024),
                },
            }],
            request,
        });
    }
    sender
        .admit(&mut Command::CancelTurn {
            thread: thread.clone(),
            request: Some(RequestId(4)),
        })
        .unwrap();
    sender.publish_from_writer(EngineEvent::TurnStopAccepted {
        thread: Some(thread),
        request: RequestId(4),
    });

    for id in [1, 2] {
        assert!(matches!(
            reader.try_recv(),
            Some(EngineEvent::ThreadReplay { request: Some(RequestId(request)), .. })
                if request == id
        ));
    }
    assert!(matches!(
        reader.try_recv(),
        Some(EngineEvent::CommandRejected {
            kind: RejectionKind::Busy,
            request: Some(RequestId(3)),
            ..
        })
    ));
    assert!(matches!(
        reader.try_recv(),
        Some(EngineEvent::TurnStopAccepted {
            request: RequestId(4),
            ..
        })
    ));
}

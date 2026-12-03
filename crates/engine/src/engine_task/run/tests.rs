//! Exercises the command inbox at the handoff from a completed slice.

use avcode_events::{Command, RequestId};

use super::*;
use crate::turn_stop::TurnStops;

#[tokio::test]
async fn s2_commands_from_the_final_slice_precede_prepared_dispatch() {
    let thread = ThreadId::new("preparing");
    let (send, mut commands) = mpsc::unbounded_channel();
    let mut incoming_ahead = 0;
    let stops = TurnStops::default();
    stops
        .send(
            &send,
            Command::ListThreads {
                request: RequestId(1),
                include_archived: false,
            },
            None,
        )
        .unwrap();
    stops
        .send(
            &send,
            Command::DeleteThread {
                thread: thread.clone(),
                request: Some(RequestId(2)),
            },
            None,
        )
        .unwrap();
    let mut preparation = Preparations::default();
    let id = thread.clone();
    let finished = preparation.tasks.spawn(async move { (id, Ok(())) });
    while !finished.is_finished() {
        tokio::task::yield_now().await;
    }
    assert!(matches!(
        next_input(&mut commands, &mut preparation, true, &mut incoming_ahead).await,
        Some(Input::PreparationDone(..))
    ));
    preparation.ready.push_back(thread);
    stops
        .send(
            &send,
            Command::ListThreads {
                request: RequestId(3),
                include_archived: false,
            },
            None,
        )
        .unwrap();
    for expected in [1, 2] {
        let Some(Input::Incoming(incoming)) =
            next_input(&mut commands, &mut preparation, true, &mut incoming_ahead).await
        else {
            panic!("prepared work overtook queued command {expected}");
        };
        assert_eq!(incoming.command.request_id(), Some(RequestId(expected)));
    }
    assert!(matches!(
        next_input(&mut commands, &mut preparation, true, &mut incoming_ahead).await,
        Some(Input::Prepared)
    ));
}

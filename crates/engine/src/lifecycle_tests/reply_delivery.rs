//! A caller can fill the command reply reserve without losing its stream.

use super::*;

#[tokio::test]
async fn sixty_five_stops_while_the_reader_is_busy_keep_the_stream_open() {
    let (engine, mut events) = start(make_engine_config()).unwrap();
    create(&engine, 1, None);
    let thread = started(&mut events, 1).await;
    let cancel = |request| Command::CancelTurn {
        thread: thread.clone(),
        request: Some(RequestId(request)),
    };
    for request in 2..66 {
        engine.send(cancel(request)).unwrap();
    }
    // The app still has not taken any of the Stop replies. Busy is reported
    // synchronously, before this late command can have any effect.
    assert_eq!(engine.send(cancel(66)), Err(EngineSendError::Busy));

    let replies = within(async {
        let mut replies = std::collections::HashSet::new();
        while replies.len() < 64 {
            let event = events.recv().await.expect("the event stream closed");
            if let Some(id) = event.request_id() {
                assert!(replies.insert(id), "a command replied twice");
            }
        }
        replies
    })
    .await;
    assert_eq!(replies, (2..66).map(RequestId).collect());
    engine.send(cancel(66)).unwrap();
    assert_eq!(
        next_reply(&mut events).await.request_id(),
        Some(RequestId(66))
    );
    engine
        .send(Command::ListHarnessCatalogues {
            request: RequestId(1000),
        })
        .unwrap();
    assert!(matches!(
        next_reply(&mut events).await,
        EngineEvent::HarnessCatalogues {
            request: RequestId(1000),
            ..
        }
    ));
}

pub(super) async fn next_reply(events: &mut EngineEvents) -> EngineEvent {
    observe(events, |event| event.request_id().is_some()).await
}

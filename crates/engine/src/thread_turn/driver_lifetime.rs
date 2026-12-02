//! Polls the driver and its stop deadline independently of log writes.

use super::*;
use crate::driver::Prompt;
use tokio::sync::watch;

pub(super) async fn run(
    session: &mut Option<Box<dyn DriverSession>>,
    prompt: Prompt,
    driver_turn: Turn,
    stop: &TurnStop,
    grace: Duration,
    ended: oneshot::Sender<TurnExit>,
) {
    let budget = driver_turn.output_budget().unwrap_or_default();
    let exit = if let Some(session) = session.as_mut() {
        tokio::select! {
            biased;
            () = budget.wait_forced() => TurnExit::StopOutputLimit,
            () = deadline(stop, grace) => TurnExit::ForcedStop,
            result = session.run_turn(prompt, driver_turn) => TurnExit::Returned(result),
        }
    } else {
        TurnExit::Returned(Err(DriverError::new("the driver session has been retired")))
    };
    let exit = if budget.forced() {
        TurnExit::StopOutputLimit
    } else {
        exit
    };
    stop.finish();
    if matches!(exit, TurnExit::ForcedStop | TurnExit::StopOutputLimit) {
        drop(session.take());
    }
    let _ = ended.send(exit);
}

async fn deadline(stop: &TurnStop, grace: Duration) {
    let mut requests = stop.requests();
    let requested = requests
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|stop| *stop);
    let Some(deadline) = requested.and_then(|at| at.checked_add(grace)) else {
        return std::future::pending().await;
    };
    if Instant::now() < deadline {
        tokio::time::sleep_until(deadline).await;
    }
}

pub(super) async fn wait_for_stop(stopping: &mut watch::Receiver<Option<Instant>>) {
    let _ = stopping.wait_for(Option::is_some).await;
}

//! Starts the engine, sends one prompt to a scripted thread and prints every
//! engine event as a line of JSON, until the turn ends.
//!
//! ```sh
//! cargo run -p avcode-engine --example headless
//! cargo run -p avcode-engine --example headless -- --fast   # no delays
//! ```
//!
//! It is also a proof of the boundary: everything the engine says is
//! serializable, and the caller needs no Tokio runtime of its own.

use std::io::Write as _;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use avcode_engine::{EngineConfig, MARKDOWN_TOUR};
use avcode_events::{Command, DriverSpec, EngineEvent, PermissionMode, RequestId, ThreadEvent};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let fast = std::env::args().any(|arg| arg == "--fast");
    let config = EngineConfig::default().script_delay_factor(if fast { 0.0 } else { 1.0 });
    let (engine, mut events) = avcode_engine::start(config)?;
    let mut out = std::io::stdout().lock();

    engine.send(Command::StartThread {
        choice: Default::default(),
        initial_prompt: None,
        request: RequestId(1),
        driver: DriverSpec::Scripted {
            script: MARKDOWN_TOUR.into(),
        },
        parent: None,
        working_directory: None,
        permission_mode: PermissionMode::default(),
    })?;

    while let Some(event) = block_on(events.recv()) {
        writeln!(out, "{}", serde_json::to_string(&event)?)?;
        match event {
            EngineEvent::ThreadStarted { thread, .. } => engine.send(Command::SendPrompt {
                request: None,
                thread: thread.id,
                text: "Show me how a streamed answer looks.".into(),
            })?,
            EngineEvent::Thread { entry, .. }
                if matches!(entry.event, ThreadEvent::TurnEnd { .. }) =>
            {
                break;
            }
            EngineEvent::CommandRejected { reason, .. } => return Err(reason.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Runs one future to completion on this thread, with no runtime at all.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

//! Charges translated output until the recorder finishes using it.

use std::sync::{Arc, Mutex, MutexGuard};

use avcode_events::ThreadEvent;
use tokio::sync::watch;

use crate::event_delivery::serialized_size;

// A driver can translate several thousand small chunks while finishing one
// control exchange. Keep room for that burst as well as a hard byte limit.
pub(crate) const MAX_EVENTS: usize = 8192;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct OutputBudget {
    usage: Arc<Mutex<Usage>>,
    exceeded: watch::Sender<bool>,
}

#[derive(Default, Debug)]
struct Usage {
    events: usize,
    bytes: usize,
}

#[derive(Debug)]
pub(crate) struct Reservation {
    usage: Arc<Mutex<Usage>>,
    size: usize,
}

impl Default for OutputBudget {
    fn default() -> Self {
        Self {
            usage: Arc::default(),
            exceeded: watch::Sender::new(false),
        }
    }
}

impl OutputBudget {
    pub(crate) fn reserve(&self, event: &ThreadEvent) -> Option<Reservation> {
        if self.exceeded() {
            return None;
        }
        let size = serialized_size(event);
        let mut usage = lock(&self.usage);
        if usage.events == MAX_EVENTS || size > MAX_BYTES - usage.bytes {
            self.exceeded.send_replace(true);
        }
        if self.exceeded() {
            return None;
        }
        usage.events += 1;
        usage.bytes += size;
        Some(Reservation {
            usage: self.usage.clone(),
            size,
        })
    }

    pub(crate) fn exceeded(&self) -> bool {
        *self.exceeded.borrow()
    }

    pub(crate) async fn wait(&self) {
        let _ = self
            .exceeded
            .subscribe()
            .wait_for(|exceeded| *exceeded)
            .await;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut usage = lock(&self.usage);
        usage.events -= 1;
        usage.bytes -= self.size;
    }
}

fn lock(usage: &Mutex<Usage>) -> MutexGuard<'_, Usage> {
    usage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

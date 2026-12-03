//! Scoped measurements of decoded thread log reads in test stores.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use avcode_events::ThreadLogEntry;

use crate::Store;

#[derive(Clone, Copy, Debug, Default)]
pub struct ReadCounts {
    pub rows: usize,
    pub peak_json_bytes: usize,
}

static COUNTS: Mutex<Option<HashMap<PathBuf, ReadCounts>>> = Mutex::new(None);

fn counts() -> MutexGuard<'static, Option<HashMap<PathBuf, ReadCounts>>> {
    COUNTS.lock().unwrap_or_else(|error| error.into_inner())
}

#[derive(Debug)]
pub struct CountReads(PathBuf);

impl CountReads {
    pub fn start(path: &Path) -> Self {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        counts()
            .get_or_insert_with(HashMap::new)
            .insert(path.clone(), ReadCounts::default());
        Self(path)
    }

    pub fn take(&self) -> ReadCounts {
        counts()
            .as_mut()
            .and_then(|counts| counts.get_mut(&self.0))
            .map(std::mem::take)
            .unwrap_or_default()
    }
}

impl Drop for CountReads {
    fn drop(&mut self) {
        if let Some(counts) = counts().as_mut() {
            counts.remove(&self.0);
        }
    }
}

pub(crate) fn measure(store: &Store, entries: &[ThreadLogEntry]) {
    if let Some(path) = &store.writable_path
        && let Some(measurement) = counts().as_mut().and_then(|counts| counts.get_mut(path))
    {
        accumulate(measurement, entries);
    }
}

fn accumulate(measurement: &mut ReadCounts, entries: &[ThreadLogEntry]) {
    measurement.rows += entries.len();
    let bytes = entries
        .iter()
        .map(|entry| serde_json::to_vec(&entry.event).map_or(0, |json| json.len()))
        .sum();
    measurement.peak_json_bytes = measurement.peak_json_bytes.max(bytes);
}

pub(crate) fn measure_connection(connection: &rusqlite::Connection, entries: &[ThreadLogEntry]) {
    if let Some(path) = connection.path()
        && let Some(measurement) = counts()
            .as_mut()
            .and_then(|counts| counts.get_mut(Path::new(path)))
    {
        accumulate(measurement, entries);
    }
}

#[derive(Default)]
struct SliceMeasurements {
    elapsed: Vec<Duration>,
    pause: Option<Duration>,
}

static SLICES: Mutex<Option<HashMap<PathBuf, SliceMeasurements>>> = Mutex::new(None);

#[derive(Debug)]
pub struct CountSlices(PathBuf);

impl CountSlices {
    pub fn start(path: &Path) -> Self {
        Self::attach(path, None)
    }

    /// Gives scheduling tests time to observe preparation on fast filesystems.
    pub fn start_paced(path: &Path, pause: Duration) -> Self {
        Self::attach(path, Some(pause))
    }

    fn attach(path: &Path, pause: Option<Duration>) -> Self {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        SLICES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(
                path.clone(),
                SliceMeasurements {
                    pause,
                    ..Default::default()
                },
            );
        Self(path)
    }

    pub fn take(&self) -> Vec<Duration> {
        SLICES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_mut()
            .and_then(|slices| slices.get_mut(&self.0))
            .map(|slices| std::mem::take(&mut slices.elapsed))
            .unwrap_or_default()
    }

    pub fn pause_after_slice(path: &Path) -> Option<Duration> {
        SLICES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .and_then(|slices| slices.get(path))
            .and_then(|slices| slices.pause)
    }
}

impl Drop for CountSlices {
    fn drop(&mut self) {
        if let Some(slices) = SLICES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_mut()
        {
            slices.remove(&self.0);
        }
    }
}

pub(crate) fn measure_slice(connection: &rusqlite::Connection, elapsed: Duration) {
    if let Some(path) = connection.path()
        && let Some(slices) = SLICES
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_mut()
            .and_then(|slices| slices.get_mut(Path::new(path)))
    {
        slices.elapsed.push(elapsed);
    }
}

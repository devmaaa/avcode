use std::cell::Cell;

use super::*;

#[test]
fn more_edits_cannot_postpone_the_first_edits_deadline() {
    let first = Instant::now();
    let now = Cell::new(first);
    let mut arrivals = [100, 275].into_iter();
    let saved = wait_until_due(
        Message::Save(first),
        || now.get(),
        |wait| {
            assert_eq!(now.get() + wait, first + Duration::from_millis(300));
            if let Some(ms) = arrivals.next() {
                now.set(first + Duration::from_millis(ms));
                Ok(Message::Save(now.get()))
            } else {
                now.set(now.get() + wait);
                Err(mpsc::RecvTimeoutError::Timeout)
            }
        },
    );
    assert!(matches!(saved, Message::Save(at) if at == first));
    assert_eq!(now.get() - first, Duration::from_millis(300));
}

#[test]
fn busy_retries_share_one_budget_after_the_save_is_due() {
    let first = Instant::now();
    let due = first + SAVE_INTERVAL;
    let now = Cell::new(due);
    let attempts = Cell::new(0);
    let result = retry_busy(
        || {
            attempts.set(attempts.get() + 1);
            assert!(
                now.get() <= due + Duration::from_millis(50),
                "the retry budget was reset"
            );
            Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            ))
        },
        || now.get(),
        |wait| {
            assert!(wait > Duration::ZERO && wait <= Duration::from_millis(5));
            now.set(now.get() + wait);
        },
    );
    assert_eq!(
        result.unwrap_err().sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy)
    );
    assert!(attempts.get() > 1);
    assert_eq!(now.get() - first, Duration::from_millis(350));
}

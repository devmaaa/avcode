use super::*;

#[test]
fn generated_frame_and_recorder_sequences_stay_within_the_marks() {
    exercise_sequence(false);
    exercise_sequence(true);
}

fn exercise_sequence(stopping: bool) {
    let mut seed: u32 = 291;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed as usize
    };
    let mut queued = std::collections::VecDeque::new();
    let mut charge = Charge::default();
    let mut held = false;
    let mut holds = 0;
    let mut resumes = 0;
    for _ in 0..65_536 {
        match decide(charge, Marks::default(), held, stopping) {
            Flow::ForceStop => {
                assert!(stopping);
                assert!(charge.reaches(HARD));
                break;
            }
            Flow::Hold => {
                holds += usize::from(!held);
                held = true;
                // The only thing permitted to change the charge is draining it.
                let size = queued.pop_front().unwrap();
                charge = Charge::new(charge.events - 1, charge.bytes - size);
            }
            Flow::Read => {
                resumes += usize::from(held);
                assert!(!held || !charge.exceeds(LOW));
                held = false;
                let size = 1 + next() % 4096;
                if stopping && charge.add(size).exceeds(HARD) {
                    assert_eq!(
                        decide(charge.add(size), Marks::default(), held, stopping),
                        Flow::ForceStop
                    );
                    break;
                }
                charge = charge.add(size);
                queued.push_back(size);
                assert_bound(charge, stopping);
            }
        }
        assert!((resumes..=resumes + 1).contains(&holds));
    }
    if !stopping {
        assert!(resumes > 1);
    }
}

fn assert_bound(charge: Charge, stopping: bool) {
    assert!(charge.events <= HIGH.events + 1 || stopping);
    assert!(charge.bytes <= HIGH.bytes + 4096 || stopping);
    assert!(charge.events <= HARD.events);
    assert!(charge.bytes <= HARD.bytes);
}

#[tokio::test(start_paused = true)]
async fn a_long_hold_pauses_silence_and_announces_saving_once() {
    use crate::driver::{Turn, TurnOutput};
    use avcode_events::{PermissionMode, ThreadEvent};
    use tokio::sync::{mpsc, watch};

    let (sender, mut output) = mpsc::unbounded_channel();
    let (cancel, stopped) = watch::channel(false);
    let (_mode, mode) = watch::channel(PermissionMode::Ask);
    let budget = OutputBudget::default();
    let turn = Turn::new(sender, stopped, mode).with_output_budget(budget.clone());
    let deadline = turn.silence_now() + Duration::from_secs(90);
    let charge: Vec<_> = (0..HIGH.events)
        .map(|_| budget.reserve(1, false).unwrap())
        .collect();
    let until = turn.silence_until(Some(deadline));
    let ready = turn.output_ready();
    tokio::pin!(ready, until);
    tokio::select! {
        () = &mut ready => panic!("output was held"),
        () = &mut until => panic!("silence was paused"),
        () = tokio::time::sleep(Duration::from_secs(180)) => {}
    }
    assert!(matches!(output.try_recv(),
        Ok(TurnOutput::Event(ThreadEvent::EngineNotice { text })) if text == "avcode is still saving output."
    ));
    assert!(output.try_recv().is_err());
    drop(charge);
    ready.await;

    let charges: Vec<_> = (0..HIGH.events)
        .map(|_| budget.reserve(1, false).unwrap())
        .collect();
    tokio::select! {
        () = &mut until => panic!("silence was paused again"),
        () = turn.output_ready() => panic!("output was held again"),
        () = tokio::time::sleep(Duration::from_secs(180)) => {}
    }
    assert!(output.try_recv().is_err());
    cancel.send_replace(true);
    turn.output_ready().await;
    assert!(!budget.forced());
    drop(charges);
    until.await;
}

#[test]
fn the_event_and_byte_caps_force_stop_only_when_stopping() {
    for size in [1, 4096] {
        let budget = OutputBudget::default();
        let mut charged = Vec::new();
        while !budget.forced() {
            charged.push(budget.reserve(size, true).unwrap());
        }
        assert_eq!(charged.len(), if size == 1 { 8192 } else { 4096 });
    }
}

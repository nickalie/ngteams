//! The unit tests of `chat_writes.rs`: the chat is read again after an own reaction only once its row went out, as
//! the outbox tells it. Made-up rows only.

use std::collections::VecDeque;
use std::sync::Mutex;

use teams_store::OutboxKind;

use super::*;

fn row(state: OutboxState) -> OutboxEntry {
    OutboxEntry {
        id: 7,
        run_id: 1,
        client_message_id: "cm7".to_owned(),
        conversation_id: Some("19:made-up@thread.v2".to_owned()),
        kind: OutboxKind::AddReaction,
        payload: String::new(),
        state,
        attempts: 0,
        attempts_at_resend: 0,
        failed_checks: 0,
        not_before: None,
        last_error: None,
        message_id: None,
        created_at: 1,
        updated_at: 1,
        unreadable_seen_at: None,
    }
}

/// How many times the chat is read when the outbox tells `told` one after another, then none.
fn reads_when_told(first: OutboxState, told: &[OutboxState], wait: Duration) -> usize {
    let told: Mutex<VecDeque<OutboxEntry>> = Mutex::new(told.iter().map(|state| row(*state)).collect());
    let look = |_| {
        let next = told.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
        async move { next }
    };
    let reads = Mutex::new(0);
    let read = || async {
        *reads.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap_or_else(|_| unreachable!());
    runtime.block_on(read_once_out(row(first), wait, look, read));
    reads.into_inner().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn a_reaction_that_goes_out_reads_the_chat_once() {
    let wait = Duration::from_secs(5);
    assert_eq!(
        reads_when_told(OutboxState::Pending, &[OutboxState::Sending, OutboxState::Sent], wait),
        1
    );
    assert_eq!(reads_when_told(OutboxState::Sent, &[], wait), 1);
}

#[test]
fn a_reaction_that_fails_is_gone_or_takes_too_long_reads_nothing() {
    let wait = Duration::from_secs(5);
    assert_eq!(reads_when_told(OutboxState::Pending, &[OutboxState::Failed], wait), 0);
    assert_eq!(reads_when_told(OutboxState::Pending, &[], wait), 0);
    assert_eq!(reads_when_told(OutboxState::Denied, &[], wait), 0);
    assert_eq!(
        reads_when_told(
            OutboxState::Pending,
            &[OutboxState::Pending, OutboxState::Sent],
            Duration::ZERO
        ),
        0
    );
}

//! The engine's thread in a debug build: a chat opened while the push channel's first catch-up waits on a read is
//! synced on top of that catch-up, which once overflowed the thread's 2 MiB stack. The engine runs in a child
//! process with a smaller stack, so the deepest path keeps a margin.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "the shared diagnostic helpers also serve other integration tests"
)]
mod common;

use std::process::{Command, Stdio};

use teams_core::engine::Event;
use teams_mock::{ChatServiceMock, Hold, LAB_A, synthetic_chat};
use teams_proto::Cloud;

/// Set in the child that runs the engine: a stack overflow aborts that process only, and the parent says so.
const CHILD: &str = "NGTEAMS_ENGINE_STACK_CHILD";
/// The child's threads' stack: an eighth of Rust's default 2 MiB.
const SMALL_STACK: &str = "262144";

#[test]
fn a_chat_opened_while_the_pushed_catch_up_waits_syncs_on_a_small_stack() {
    if std::env::var_os(CHILD).is_some() {
        opened_while_catch_up_waits();
        return;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_chat_opened_while_the_pushed_catch_up_waits_syncs_on_a_small_stack",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("RUST_MIN_STACK", SMALL_STACK)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the engine's process ended with {}\n--- stdout\n{stdout}\n--- stderr\n{stderr}",
        output.status
    );
    assert!(stdout.contains("1 passed"), "the child ran no test\n{stdout}\n{stderr}");
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn opened_while_catch_up_waits() {
    let mock = ChatServiceMock::start().await.unwrap();
    mock.add_synthetic_chats(8);
    let front = mock.start_front().unwrap();
    let trouter = mock.start_trouter().unwrap();
    let held = hold_messages(&mock, &synthetic_chat(7));
    let dir = tempfile::tempdir().unwrap();
    let mut handle = common::native_at(
        &mock,
        &trouter,
        LAB_A,
        ["Ada", "Bob"],
        dir.path(),
        (&Cloud::Microsoft, front.origin()),
    );
    assert!(held.wait_entered(common::WAIT));
    let synced = tokio::time::timeout(common::WAIT, handle.sync_conversation(synthetic_chat(0)))
        .await
        .expect("the opened chat was synced while the catch-up waited")
        .unwrap();
    assert_eq!(synced.inserted, 1, "{synced:?}");
    assert!(held.release());
    common::event(&mut handle, |event| {
        matches!(event, Event::CaughtUp { .. }).then_some(())
    })
    .await;
    handle.shutdown();
}

fn hold_messages(mock: &ChatServiceMock, chat: &str) -> Hold {
    let plain = format!("/{chat}/messages");
    let encoded = format!("/{}/messages", chat.replace(':', "%3A").replace('@', "%40"));
    mock.hold(move |target| {
        let path = target.split('?').next().unwrap_or_default();
        path.ends_with(&plain) || path.ends_with(&encoded)
    })
}

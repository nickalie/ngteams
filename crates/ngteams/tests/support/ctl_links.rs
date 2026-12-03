//! A link the app doesn't open is logged by its scheme alone, never more of its text; a chat link is looked for again
//! while an account catches up. Every link is made up.

use super::*;

#[test]
fn an_unrecognised_link_is_named_by_its_usual_scheme_alone() {
    assert_eq!(scheme("msteams:/l/chat/0/0?users=someone@example.test"), "msteams");
    assert_eq!(scheme("  HTTPS://example.test/a-private-path  "), "https");
    assert_eq!(scheme("http://example.test/"), "http");
    for other in ["https", "ftp://example.test/", "msteamsx:/l/chat", "not a link", ""] {
        assert_eq!(scheme(other), "other", "{other:?}");
    }
}

/// `looked_again` over made-up looks: `catching_up` says what each read of the wait gives, a look sets it to
/// `after_look` and finds something only on look `found_on`. Gives what it found, the looks and the pauses.
fn looked(catching_up: bool, after_look: bool, found_on: Option<usize>) -> (Option<usize>, usize, usize) {
    use std::cell::Cell;
    let (waiting, looks, pauses) = (Cell::new(catching_up), Cell::new(0), Cell::new(0));
    let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let found = runtime
        .block_on(looked_again(
            || Ok(waiting.get()),
            || {
                looks.set(looks.get() + 1);
                waiting.set(after_look);
                let look = looks.get();
                std::future::ready(Ok((found_on == Some(look)).then_some(look)))
            },
            || {
                pauses.set(pauses.get() + 1);
                std::future::ready(())
            },
        ))
        .unwrap();
    (found, looks.get(), pauses.get())
}

#[test]
fn a_catch_up_that_ends_during_a_look_gets_one_more_look() {
    assert_eq!(looked(true, false, Some(2)), (Some(2), 2, 1));
    assert_eq!(looked(true, false, None), (None, 2, 1));
}

#[test]
fn after_the_catch_up_a_chat_is_looked_for_once() {
    assert_eq!(looked(false, false, Some(2)), (None, 1, 0));
    assert_eq!(looked(false, false, Some(1)), (Some(1), 1, 0));
}

#[test]
fn while_no_catch_up_comes_a_chat_is_looked_for_until_the_tries_end() {
    let tries = FIRST_CATCH_UP.0;
    assert_eq!(looked(true, true, None), (None, tries, tries - 1));
    assert_eq!(looked(true, true, Some(3)), (Some(3), 3, 2));
}

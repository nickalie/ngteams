//! The chat list's parts that need no engine (`chats.rs`): the order of the favourites and the chats, the empty chats,
//! the cache's marks, presence and kinds. Made-up chats only.

use teams_core::{Availability, ChatListing, NOTES};
use teams_store::{Conversation, ConversationKind};

use super::{Built, ChatKind, Face, Presence, Rows, Source, arrange};
use crate::session::{Change, ConnectionState};

fn built(id: &str, preview: &str, unread: u64) -> Built {
    Built {
        id: id.to_owned(),
        kind: ChatKind::Group,
        name: id.to_owned(),
        faces: Vec::new(),
        preview: preview.to_owned(),
        last_activity: Some(1),
        unread,
        partner: None,
        people: vec!["8:orgid:b".to_owned()],
        nameless: vec!["8:orgid:b".to_owned()],
        from: Source::default(),
    }
}

fn ids(rows: &[Built]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

#[test]
fn favourites_go_first_in_their_order_and_empty_chats_only_once_opened() {
    let rows = vec![
        built("a", "hi", 0),
        built("empty", "", 0),
        built("fav", "yo", 0),
        built("empty-unread", "", 1),
        built("opened", "", 0),
    ];
    let listing = ChatListing {
        favorites: Some(vec![NOTES.to_owned(), "fav".to_owned(), "gone".to_owned()]),
        empty: vec!["empty".to_owned(), "empty-unread".to_owned(), "opened".to_owned()],
    };
    let notes = built(NOTES, "", 0);
    let (favorites, chats) = arrange(
        rows,
        &listing,
        Some(notes),
        &["opened".to_owned(), "missing".to_owned()],
    );
    assert_eq!(ids(&favorites), vec![NOTES, "fav"]);
    assert_eq!(ids(&chats), vec!["a", "empty-unread", "opened"]);
    let (favorites, chats) = arrange(vec![built("a", "hi", 0)], &ChatListing::default(), None, &[]);
    assert!(favorites.is_empty());
    assert_eq!(ids(&chats), vec!["a"]);
}

#[test]
fn the_cache_keeps_a_rename_until_the_row_has_the_name() {
    let rows = Rows::default();
    rows.note(&Change::Person {
        mri: "8:orgid:b".to_owned(),
    });
    rows.note(&Change::Conversations);
    rows.note(&Change::Messages {
        conversation: "a".to_owned(),
    });
    rows.note(&Change::Typing {
        conversation: "a".to_owned(),
        who: None,
        on: true,
    });
    rows.note(&Change::Connection {
        state: ConnectionState::Connected,
    });
    rows.start();
    let nameless = built("a", "hi", 0);
    rows.keep(std::slice::from_ref(&nameless));
    assert!(rows.state.lock().unwrap().renamed.contains("8:orgid:b"));
    let named = Built {
        nameless: Vec::new(),
        ..nameless
    };
    rows.keep(&[named]);
    assert!(rows.state.lock().unwrap().renamed.is_empty());
    rows.opened("x");
    rows.opened("x");
    assert_eq!(rows.opened_list(), vec!["x".to_owned()]);
}

#[test]
fn each_availability_has_its_badge_and_each_conversation_its_kind() {
    let cases = [
        (Availability::Available, Presence::Available),
        (Availability::AvailableIdle, Presence::Available),
        (Availability::Busy, Presence::Busy),
        (Availability::BusyIdle, Presence::Busy),
        (Availability::DoNotDisturb, Presence::DoNotDisturb),
        (Availability::Away, Presence::Away),
        (Availability::BeRightBack, Presence::BeRightBack),
        (Availability::Offline, Presence::Offline),
        (Availability::Other("Focusing".to_owned()), Presence::Unknown),
        (Availability::Unknown, Presence::Unknown),
    ];
    for (availability, presence) in cases {
        assert_eq!(Presence::of(&availability), presence);
    }
    assert_eq!(ChatKind::of_kind(&ConversationKind::OneToOne), ChatKind::OneToOne);
    assert_eq!(ChatKind::of_kind(&ConversationKind::Meeting), ChatKind::Meeting);
    assert_eq!(ChatKind::of_kind(&ConversationKind::Channel), ChatKind::Other);
}

fn conversation(id: &str) -> Conversation {
    Conversation {
        id: id.to_owned(),
        kind: ConversationKind::Group,
        topic: None,
        version: 0,
        last_activity: None,
    }
}

#[test]
fn a_mark_noted_before_a_load_builds_its_row_again() {
    let rows = Rows::default();
    let kept = Built {
        people: Vec::new(),
        nameless: Vec::new(),
        ..built("a", "hi", 0)
    };
    rows.keep(&[
        kept.clone(),
        Built {
            id: "b".to_owned(),
            ..kept
        },
    ]);
    let from = Source::default();
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_some());
    rows.note(&Change::Conversation { id: "a".to_owned() });
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_none());
    assert!(rows.kept(&conversation("b"), &from, &marks).is_some());
    // the next load keeps it again: the mark went with the load that took it
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_some());
    rows.note(&Change::Conversations);
    let marks = rows.start();
    assert!(rows.kept(&conversation("b"), &from, &marks).is_none());
    // a mark noted during a load counts too
    let marks = rows.start();
    rows.note(&Change::Messages {
        conversation: "b".to_owned(),
    });
    assert!(rows.kept(&conversation("b"), &from, &marks).is_none());
}

#[test]
fn a_fallback_name_gives_a_blank_face_and_a_bot_its_head() {
    assert_eq!(Face::named("Ann Lee", true).initials, "AL");
    let blank = Face::named("Unknown user", false);
    assert_eq!(blank.initials, "");
    assert_eq!(blank.colour, Face::of("Unknown user").colour);
    assert!(!blank.bot);
    let bot = Face::bot();
    assert!(bot.bot);
    assert_eq!(bot.initials, "");
}

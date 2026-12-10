//! The chat list's parts that need no engine (`chats.rs`): the order of the favourites and the chats, the empty chats,
//! the cache's marks, presence and kinds. Made-up chats only.

use std::collections::HashMap;

use teams_app::chat_text::{Clock, HourCycle};
use teams_core::{Availability, ChatListing, NOTES};
use teams_store::{Conversation, ConversationKind};

use super::{Built, ChatKind, Face, Presence, Rows, Source, alone, arrange, halves, one_to_one, shown, unread_chats};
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
        muted: Vec::new(),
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
fn the_listing_s_muted_chats_show_muted_and_the_rail_count_leaves_them_and_the_notes_out() {
    let clock = Clock::in_zone(0, "UTC", 0, HourCycle::TwentyFour);
    let mut notes = built(NOTES, "", 2);
    notes.kind = ChatKind::Notes;
    let mut partnered = built("a", "hi", 3);
    partnered.partner = Some("8:orgid:b".to_owned());
    let favorites = [notes, built("fav", "yo", 1)];
    let chats = [partnered, built("read", "ok", 0), built("quiet", "sh", 4)];
    let presence = HashMap::from([("8:orgid:b".to_owned(), Presence::Busy)]);
    let listing = ChatListing {
        muted: vec!["quiet".to_owned()],
        ..ChatListing::default()
    };
    let (favorites, chats) = (
        shown(&favorites, &listing, &presence, &clock),
        shown(&chats, &listing, &presence, &clock),
    );
    assert_eq!(
        chats.iter().map(|row| row.muted).collect::<Vec<_>>(),
        [false, false, true]
    );
    assert!(favorites.iter().all(|row| !row.muted));
    assert_eq!(chats[0].presence, Presence::Busy);
    assert_eq!(chats[1].presence, Presence::Unknown);
    assert_eq!(unread_chats(&favorites, &chats), 2);
    let unmuted = shown(&[built("quiet", "sh", 4)], &ChatListing::default(), &presence, &clock);
    assert_eq!(unread_chats(&favorites, &unmuted), 2);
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
    let nameless = built("a", "hi", 0);
    rows.keep(std::slice::from_ref(&nameless), rows.start());
    assert!(rows.state.lock().unwrap().renamed.contains("8:orgid:b"));
    let named = Built {
        nameless: Vec::new(),
        ..nameless
    };
    rows.keep(&[named], rows.start());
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

fn kept_rows(rows: &Rows) {
    let kept = Built {
        people: Vec::new(),
        nameless: Vec::new(),
        ..built("a", "hi", 0)
    };
    rows.keep(
        &[
            kept.clone(),
            Built {
                id: "b".to_owned(),
                ..kept
            },
        ],
        rows.start(),
    );
}

#[test]
fn a_mark_noted_before_a_load_builds_its_row_again() {
    let rows = Rows::default();
    kept_rows(&rows);
    let from = Source::default();
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_some());
    rows.keep(&[], marks);
    kept_rows(&rows);
    rows.note(&Change::Conversation { id: "a".to_owned() });
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_none());
    assert!(rows.kept(&conversation("b"), &from, &marks).is_some());
    rows.keep(&[], marks);
    kept_rows(&rows);
    // the next load keeps it again: the mark went with the load that kept its rows
    let marks = rows.start();
    assert!(rows.kept(&conversation("a"), &from, &marks).is_some());
    rows.keep(&[], marks);
    kept_rows(&rows);
    rows.note(&Change::Conversations);
    let marks = rows.start();
    assert!(rows.kept(&conversation("b"), &from, &marks).is_none());
    rows.keep(&[], marks);
    kept_rows(&rows);
    // a mark noted during a load counts too
    let marks = rows.start();
    rows.note(&Change::Messages {
        conversation: "b".to_owned(),
    });
    assert!(rows.kept(&conversation("b"), &from, &marks).is_none());
}

#[test]
fn a_load_that_stops_before_it_keeps_its_rows_gives_its_marks_back() {
    let rows = Rows::default();
    kept_rows(&rows);
    let from = Source::default();
    rows.note(&Change::Conversation { id: "a".to_owned() });
    rows.note(&Change::Conversations);
    // the app cancels the load: its marks go back
    drop(rows.start());
    let marks = rows.start();
    assert!(marks.all_stale);
    assert!(marks.stale.contains("a"));
    drop(marks);
    rows.note(&Change::Messages {
        conversation: "b".to_owned(),
    });
    let marks = rows.start();
    assert!(marks.all_stale);
    assert!(marks.stale.contains("a") && marks.stale.contains("b"));
    rows.keep(&[], marks);
    let marks = rows.start();
    assert!(!marks.all_stale && marks.stale.is_empty());
    assert!(rows.kept(&conversation("a"), &from, &marks).is_none());
}

#[test]
fn a_fallback_name_gives_a_blank_face_and_a_bot_its_head() {
    assert_eq!(Face::named(Some("Ann Lee"), "Unknown user").initials, "AL");
    let blank = Face::named(None, "Unknown user");
    assert_eq!(blank.initials, "");
    assert_eq!(blank.colour, Face::of("Unknown user").colour);
    assert!(!blank.bot);
    let bot = Face::bot();
    assert!(bot.bot);
    assert_eq!(bot.initials, "");
}

const PEER: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
const BOT: &str = "28:00000000-0000-4000-8000-00000000000c";

#[test]
fn a_one_to_one_row_shows_its_peer_s_face_a_blank_one_or_a_bot_s_head() {
    let named = one_to_one(PEER.to_owned(), Some("Ann Lee".to_owned()), Vec::new(), Vec::new());
    assert_eq!(named.faces, vec![Face::of("Ann Lee")]);
    assert_eq!(named.partner.as_deref(), Some(PEER));
    let nameless = one_to_one(PEER.to_owned(), None, Vec::new(), Vec::new());
    assert_eq!(nameless.name, super::unnamed(PEER));
    // the colour of the nameless sender's face in the chat's messages
    assert_eq!(nameless.faces, vec![Face::named(None, super::unnamed(PEER))]);
    let bot = one_to_one(BOT.to_owned(), None, Vec::new(), Vec::new());
    assert_eq!(bot.faces, vec![Face::bot()]);
    assert!(bot.partner.is_none());
}

#[test]
fn a_chat_without_others_or_with_a_nameless_member_shows_blank_faces() {
    let lone = alone(None);
    assert_eq!(lone.name, "Chat");
    assert_eq!(lone.faces, vec![Face::named(None, "Chat")]);
    assert_eq!(alone(Some("Plans")).faces, vec![Face::of("Plans")]);
    let faces = halves(&[
        (PEER.to_owned(), Some("Ann Lee".to_owned())),
        (BOT.to_owned(), None),
        ("8:orgid:c".to_owned(), Some("Cy Dee".to_owned())),
    ]);
    assert_eq!(faces.len(), 2);
    assert_eq!(faces[0].initials, "AL");
    assert_eq!(faces[1].initials, "");
    assert!(!faces[1].bot);
}

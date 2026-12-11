//! Teams and channels end to end against an in-process own server: the teams list with a team of the peer, a channel's
//! posts with a post's replies summed up, the post's thread, a new post and a reply, the mention picker with the
//! channel and its team, a channel mention as the peer reads it, and the mark read of a channel. Made-up users only;
//! nothing leaves loopback.

#[expect(dead_code, reason = "this binary does not ask for a setup code")]
mod support;

#[expect(dead_code, reason = "this binary sends no picture")]
#[path = "support/peer.rs"]
mod peer;

use std::sync::Arc;
use std::time::{Duration, Instant};

use peer::Peer;
use support::own_server::{self, OwnServer, PASSWORD};
use support::{TestResult, block_on, config, within, xor_platform};
use teams_mobile::{
    AccountSession, CHANNEL_LABEL, ChannelKind, ChatItem, ChatPage, ChatView, ClockRecord, Draft, FirstRunChoices,
    MentionRange, MentionTarget, MessageRow, Mobile, OwnServerForm, OwnSignInEnd, TEAM_LABEL, TeamList, TeamRow,
    TeamsState, ViewPlace,
};
use teams_store::Message;

const ONE: &str = "one@example.test";
const PEER: &str = "peer@example.test";
const TEAM_NAME: &str = "Made-up Team";
const WAIT: Duration = Duration::from_secs(60);

fn clock() -> ClockRecord {
    ClockRecord {
        now_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX)),
        zone: "UTC".to_owned(),
        utc_offset_minutes: 0,
        twelve_hour: false,
    }
}

struct World {
    _dir: tempfile::TempDir,
    server: OwnServer,
    _mobile: Arc<Mobile>,
    session: Arc<AccountSession>,
    peer: Peer,
    one: String,
    team: String,
    plans: String,
}

/// The account One signed in, and the peer's team with One on it: its General channel and "Plans".
fn world() -> TestResult<World> {
    let server = OwnServer::start()?;
    server.add_admin()?;
    let one = server.add_user(ONE, "One Example")?;
    server.add_user(PEER, "Peer Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    block_on(mobile.confirm_first_run(FirstRunChoices {
        send_typing: false,
        send_read_receipts: false,
        send_presence: true,
    }))?;
    let form = OwnServerForm {
        address: server.origin.clone(),
        ca_file: server.ca_file.display().to_string(),
    };
    let account = match block_on(mobile.own_sign_in(None, form, ONE.to_owned(), PASSWORD.to_owned()))? {
        OwnSignInEnd::Signed { account } => account,
        other => return Err(format!("not signed in: {other:?}").into()),
    };
    let peer = Peer::start(&server, PEER, "Peer Example")?;
    let (team, group) = peer.make_team(TEAM_NAME, &[one.as_str()])?;
    let plans = peer.make_channel(&team, &group, "Plans")?;
    let session = block_on(mobile.account(account.id))?;
    listed(&session, |list| {
        team_of(list, &team).is_some_and(|row| row.channels.iter().any(|channel| channel.id == plans))
    })?;
    Ok(World {
        _dir: dir,
        server,
        _mobile: mobile,
        session,
        peer,
        one,
        team,
        plans,
    })
}

fn until<T>(what: &str, mut read: impl FnMut() -> TestResult<Option<T>>) -> TestResult<T> {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(found) = read()? {
            return Ok(found);
        }
        if Instant::now() > deadline {
            return Err(format!("{what} did not come").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn listed(session: &AccountSession, wanted: impl Fn(&TeamList) -> bool) -> TestResult<TeamList> {
    until("the teams", || {
        let list = within(session.teams())??;
        Ok(wanted(&list).then_some(list))
    })
}

fn team_of<'a>(list: &'a TeamList, id: &str) -> Option<&'a TeamRow> {
    list.teams.iter().find(|team| team.id == id)
}

fn page_until(view: &ChatView, wanted: impl Fn(&ChatPage) -> bool) -> TestResult<ChatPage> {
    until("the page", || {
        let _ = within(view.sync())?;
        let page = within(view.page(clock()))??;
        Ok(wanted(&page).then_some(page))
    })
}

fn messages(page: &ChatPage) -> Vec<&MessageRow> {
    page.items
        .iter()
        .filter_map(|item| match item {
            ChatItem::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn draft(text: &str) -> Draft {
    Draft {
        text: text.to_owned(),
        ..Draft::default()
    }
}

/// The message of the peer's store in `conversation` that `wanted` takes, once the peer synced it.
fn peer_sees(peer: &Peer, conversation: &str, wanted: impl Fn(&Message) -> bool) -> TestResult<Message> {
    until("the peer's copy", || {
        let _ = block_on(peer.requests().sync_conversation(conversation.to_owned()));
        let page = block_on(peer.requests().messages(conversation.to_owned(), None, 50))?;
        Ok(page.messages.into_iter().find(|message| wanted(message)))
    })
}

#[test]
fn the_list_shows_the_team_and_its_channels_with_the_unread_one() -> TestResult {
    let world = world()?;
    let list = listed(&world.session, |list| {
        team_of(list, &world.team).is_some_and(|team| team.channels.len() == 2)
    })?;
    assert_eq!(list.state, TeamsState::Listed);
    assert_eq!(list.note, None);
    let team = team_of(&list, &world.team).ok_or("the team")?;
    assert_eq!(team.name, TEAM_NAME);
    assert_eq!(team.initials, "MT");
    assert!(!team.archived);
    let general = &team.channels[0];
    assert!(general.general && general.shown);
    assert_eq!(general.id, world.team);
    assert!(
        team.channels
            .iter()
            .all(|channel| channel.kind == ChannelKind::Standard)
    );

    world.peer.send(&world.plans, "A made-up post")?;
    let list = listed(&world.session, |list| {
        team_of(list, &world.team).is_some_and(|team| team.unread)
    })?;
    let plans = team_of(&list, &world.team)
        .and_then(|team| team.channels.iter().find(|channel| channel.id == world.plans))
        .ok_or("Plans")?;
    assert_eq!(plans.unread, 1);

    let view = world.session.open_channel(world.plans.clone());
    page_until(&view, |page| !messages(page).is_empty())?;
    assert!(within(view.read())??);
    listed(&world.session, |list| {
        team_of(list, &world.team).is_some_and(|team| !team.unread)
    })?;
    assert_eq!(within(world.session.team_picture(world.team.clone()))??, None);
    Ok(())
}

fn shows_the_post_with_one_reply(page: &ChatPage, post: &str, reply: &str) -> TestResult {
    assert_eq!(page.place, ViewPlace::Channel);
    let header = page.channel.as_ref().ok_or("the channel's header")?;
    assert_eq!((header.name.as_str(), header.team_name.as_str()), ("Plans", TEAM_NAME));
    assert_eq!(header.post, None);
    let shown = messages(page);
    assert_eq!(shown.len(), 1, "a channel shows its posts only");
    assert_eq!(
        page.newest.as_deref(),
        Some(post),
        "a hidden reply is not the newest row"
    );
    assert_eq!(
        page.newest_readable.as_deref(),
        Some(reply),
        "a receipt can go for the hidden reply"
    );
    let replies = shown[0].replies.as_ref().ok_or("the replies")?;
    assert_eq!((replies.count, replies.label.as_str()), (1, "1 reply"));
    assert_eq!(replies.faces.len(), 1);
    assert!(shown[0].actions.reply);
    Ok(())
}

#[test]
fn a_channel_shows_its_posts_and_a_post_its_thread_where_a_reply_goes() -> TestResult {
    let world = world()?;
    let post = world.peer.send(&world.plans, "The made-up plan")?;
    let reply = world.peer.reply(&world.plans, &post, "A first made-up reply")?;
    let view = world.session.open_channel(world.plans.clone());
    let page = page_until(&view, |page| {
        messages(page)
            .iter()
            .any(|message| message.id == post && message.replies.is_some())
    })?;
    shows_the_post_with_one_reply(&page, &post, &reply)?;

    let thread = world.session.open_thread(world.plans.clone(), post.clone());
    let page = page_until(&thread, |page| messages(page).len() == 2)?;
    assert_eq!(page.place, ViewPlace::Thread);
    assert!(page.beginning);
    assert_eq!(
        page.channel.as_ref().and_then(|header| header.post.clone()),
        Some(post.clone())
    );
    assert!(messages(&page).iter().all(|message| !message.actions.reply));
    assert!(!within(thread.read())??);

    within(thread.send(draft("A made-up reply of One"), None))??;
    let reply = peer_sees(&world.peer, &world.plans, |message| {
        message.content.contains("A made-up reply of One")
    })?;
    let roots = block_on(world.peer.requests().reply_roots(world.plans.clone()))?;
    assert!(
        roots.contains(&(reply.id, post.clone())),
        "the reply is in the post's thread"
    );
    page_until(&thread, |page| messages(page).len() == 3)?;

    within(view.send(draft("A made-up post of One"), None))??;
    peer_sees(&world.peer, &world.plans, |message| {
        message.content.contains("A made-up post of One")
    })?;
    let page = page_until(&view, |page| messages(page).len() == 2)?;
    let first = messages(&page)
        .into_iter()
        .find(|message| message.id == post)
        .ok_or("the post")?;
    assert_eq!(first.replies.as_ref().map(|replies| replies.count), Some(2));
    Ok(())
}

#[test]
fn the_picker_offers_the_channel_and_its_team() -> TestResult {
    let world = world()?;
    let view = world.session.open_channel(world.plans.clone());
    within(view.sync())??;
    let offered = until("the channel's picker", || {
        let found = within(view.mention_candidates(String::new()))??;
        Ok(found
            .iter()
            .any(|candidate| candidate.kind == MentionTarget::Channel)
            .then_some(found))
    })?;
    let people: Vec<&str> = offered
        .iter()
        .filter(|candidate| candidate.kind == MentionTarget::Person)
        .map(|candidate| candidate.name.as_str())
        .collect();
    assert_eq!(people, ["Peer Example"]);
    let channel = offered
        .iter()
        .find(|candidate| candidate.kind == MentionTarget::Channel)
        .ok_or("the channel")?;
    assert_eq!(
        (channel.mri.as_str(), channel.name.as_str()),
        (world.plans.as_str(), "Plans")
    );
    assert_eq!(channel.detail.as_deref(), Some(CHANNEL_LABEL));
    let team = offered
        .iter()
        .find(|candidate| candidate.kind == MentionTarget::Team)
        .ok_or("the team")?;
    assert_eq!(
        (team.mri.as_str(), team.detail.as_deref()),
        (world.team.as_str(), Some(TEAM_LABEL))
    );
    let only_team = within(view.mention_candidates("team".to_owned()))??;
    assert_eq!(
        only_team.iter().map(|candidate| candidate.kind).collect::<Vec<_>>(),
        [MentionTarget::Team]
    );
    Ok(())
}

/// The names of the people that the picker of `view` offers, once it offers the channel.
fn people_offered(view: &ChatView) -> TestResult<Vec<String>> {
    within(view.sync())??;
    let offered = until("the channel's picker", || {
        let found = within(view.mention_candidates(String::new()))??;
        Ok(found
            .iter()
            .any(|candidate| candidate.kind == MentionTarget::Channel)
            .then_some(found))
    })?;
    Ok(offered
        .into_iter()
        .filter(|candidate| candidate.kind == MentionTarget::Person)
        .map(|candidate| candidate.name)
        .collect())
}

#[test]
fn a_standard_channel_s_picker_offers_its_team_s_people_and_a_private_one_not_the_team_s() -> TestResult {
    let world = world()?;
    let third = world.server.add_user("third@example.test", "Third Example")?;
    let (team, group) = world
        .peer
        .make_team("Second Made-up Team", &[world.one.as_str(), third.as_str()])?;
    let standard = world.peer.make_channel(&team, &group, "Open")?;
    let one = format!("8:orgid:{}", world.one);
    let private = world
        .peer
        .make_private_channel(&team, &group, "Closed", &[one.as_str()])?;
    let list = listed(&world.session, |list| {
        team_of(list, &team).is_some_and(|row| row.channels.iter().any(|channel| channel.id == private))
    })?;
    let kind = team_of(&list, &team)
        .and_then(|row| row.channels.iter().find(|channel| channel.id == private))
        .map(|channel| channel.kind);
    assert_eq!(kind, Some(ChannelKind::Private));

    let mut in_team = people_offered(&world.session.open_channel(standard))?;
    in_team.sort();
    assert_eq!(in_team, ["Peer Example", "Third Example"]);
    // not the team's roster; the engine keeps no channel's members yet (docs/backlog/private-channel-members.md)
    let in_channel = people_offered(&world.session.open_channel(private))?;
    assert!(!in_channel.iter().any(|name| name == "Third Example"), "{in_channel:?}");
    Ok(())
}

#[test]
fn a_mention_of_the_channel_and_of_its_team_reaches_the_peer() -> TestResult {
    let world = world()?;
    let view = world.session.open_channel(world.plans.clone());
    within(view.sync())??;
    let mention = Draft {
        mentions: vec![
            MentionRange {
                start: 0,
                end: 5,
                mri: world.plans.clone(),
                kind: MentionTarget::Channel,
            },
            MentionRange {
                start: 10,
                end: 22,
                mri: world.team.clone(),
                kind: MentionTarget::Team,
            },
        ],
        ..draft("Plans and Made-up Team, look")
    };
    within(view.send(mention, None))??;
    let seen = peer_sees(&world.peer, &world.plans, |message| message.content.contains("look"))?;
    let properties = seen.properties.unwrap_or_default();
    assert!(properties.contains(r#"mentionType\":\"channel"#), "{properties}");
    assert!(properties.contains(r#"mentionType\":\"team"#), "{properties}");

    let page = page_until(&view, |page| !messages(page).is_empty())?;
    let own = messages(&page)
        .into_iter()
        .find(|message| message.own)
        .ok_or("the own post")?;
    let loaded = within(view.edit_draft(own.id.clone()))??.ok_or("the post's draft")?;
    let kinds: Vec<MentionTarget> = loaded.mentions.iter().map(|mention| mention.kind).collect();
    assert_eq!(kinds, [MentionTarget::Channel, MentionTarget::Team]);

    let elsewhere = Draft {
        mentions: vec![MentionRange {
            start: 0,
            end: 5,
            mri: world.plans.clone(),
            kind: MentionTarget::Channel,
        }],
        ..draft("Plans in a thread")
    };
    let general = world.session.open_channel(world.team.clone());
    assert!(
        within(general.send(elsewhere, None))?.is_err(),
        "a mention of another channel is refused"
    );
    Ok(())
}

# Notification settings

How browser Teams keeps the options of Settings, "Notifications and activity" (task 1255 capture, 2026-12-02, lab a).
The native types are in `crates/teams-proto/src/notification_settings.rs` and `status_contacts.rs`. The engine part
is `crates/teams-core/src/notification_settings.rs`.

## Where each option lives

- **On the server, in `userPersonalSettings`.** It is an own property of the account in the chat service, one JSON
  text. Teams reads it with the other own properties (`GET v1/users/ME/properties`). An account that never saved
  one has no such field, or the known empty-account 404. For each change Teams puts the whole object back:
  `PUT v1/users/ME/properties?name=userPersonalSettings` with `{"userPersonalSettings": "<JSON text>"}`. The service
  answers 200 and pushes `CustomUserProperties` with the changed property to the account's other endpoints.
- **On the server, in `userGraphSettings`.** The two Calendar options live under the Calendar app
  (`ef56c0de-36fc-4ef8-b417-3d82ba9d073c`), the same property that an activity item's "Turn off <app>" writes.
- **On the device.** The dismiss time, the position and the size of a notification are in the browser's local
  storage. No request carries them.
- **In the contact list of the middle tier.** The status notifications ("Presence") are tagged contacts. See
  [Status notifications](#status-notifications).

A write keeps each key that it does not change, also a key that the client does not know. The native client reads
the object fresh before each write (in the outbox), changes the keys of one option, and puts the whole object back.
If the read fails or a category has an unknown shape, it writes nothing.

## The keys

The object has categories: `toastSettings`, `soundsSettings`, `emailSettings`, `chatSettings` and
`activityGenerationSettings`. A switch with "On"/"Off" values stores the strings `"On"` and `"Off"`.

| Option | Key | Values (default) |
| --- | --- | --- |
| Mute all notifications (except for calls and meetings) | `toastSettings.muteGenericNotifications` | On, Off (Off) |
| Always allow urgent and priority contact notifications | `toastSettings.allowUrgentNotifications` | On, Off (On); enabled only while muted |
| Play sounds with notifications | `soundsSettings.alertSound` | `All`, `Off` (All) |
| its sound | `toastSettings.alertSoundType` | Default, Vibe, Nudge, Tap, Flick, Pluck, Summon, Ping (Default) |
| Play sounds with urgent and priority contact notifications | `toastSettings.PlayNotificationSoundsForUrgentAndPriority` | On, Off (On) |
| its sound | `toastSettings.alertUrgentSoundType` | `DefaultUrgent` (label Default), Prioritize, Escalate, Alarm |
| Play sounds with incoming calls, requests to join, and meeting start notifications | `soundsSettings.incomingCallsAndMeetingStartSound` | On, Off (On) |
| Play sounds when I'm busy or in a meeting | `toastSettings.PlayNotificationSoundsWhenBusyOrInMeetings` | On, Off (On) |
| Show message and content previews in notifications | `toastSettings.ShowPreviewInToasts` | On, Off (On) |
| Show notifications during calls and meetings | `toastSettings.MuteNotificationsDuringMeetings` | absent or `Off` shows them, `On` hides them |
| Missed activity emails | `emailSettings.EmailNotificationDelay` | `Immediately` (As soon as possible), `Every10Mins`, `Hourly` (default), `EveryEightHours`, `Daily`, `Never` (Off) |
| Meeting start notifications | `toastSettings.MeetingWentLiveNotification` | true, false (true) |
| Show meeting join bar | `toastSettings.liveMeetingStatusBanner` | true, false (true) |
| Meet now start notifications | `toastSettings.HuddleStartedNotification` | true, false (false) |
| Meeting chat notifications for meetings I've accepted | `chatSettings.meetingChatNotificationForAcceptedMeetings` | see below (Unmute) |
| ... for meetings marked as tentative or no response | `chatSettings.meetingChatNotificationForTentativeMeetings` | see below (Mute until I join or send a message) |

The meeting chat choices are `MeetingsManuallyUnmuted` (Mute), `MeetingsUserIsInvitedTo` (Unmute) and
`MeetingsUserParticipatesIn` (Mute until I join or send a message). When Meeting start notifications goes on, Teams
also sets `activityGenerationSettings.MeetingWentLiveNotification` and `emailSettings.MeetingWentLiveNotification`
to true.

### The activity types and the three-level rule

The "Chats and channels" dropdowns each name one or two activity types. Each type has a boolean under
`activityGenerationSettings`, `toastSettings` and `emailSettings`:

| Option | Activity types | Default |
| --- | --- | --- |
| Chat message notifications (Off or Show in banner) | `Chat` | Show in banner |
| Channel and team @mentions | `Mention_Team`, `Visible_ChannelMention_v2` | Show in Activity and banner |
| Tag @mentions | `Mention_Tag` | Show in Activity and banner |
| Everyone in chat @mentions | `MentionInChat_Everyone` | Show in Activity and banner |
| Personal @mentions (no Off) | `Mention_Person`, `MentionInChat_Person_v2` | Show in Activity and banner |
| Replies to followed threads and posts | `Reply`, `ReplyToReply` | Show in Activity and banner |
| Likes and reactions | `Like`, `LikeInChat_v2` | Show in Activity and banner |
| Posts in all shown channels | `Visible_ChannelNewMessage_v2` | Off |
| its Include replies checkbox | `Visible_ChannelReplyMessage_v2` | unchecked; enabled when the posts are not Off |

The three-level rule sets each type of an option:

- **Show in Activity and banner**: the generation, the toast and the email are true.
- **Show in Activity**: the generation is true, the toast and the email are false.
- **Off**: the generation is false, the toast and the email stay as they were. For the channel posts, Off sets all
  three false, for the posts and for the replies.

The native client reads a level from the first type of an option: the generation false is Off, the toast false is
Show in Activity, any other is a banner. An absent type has the default.

The "@Mentions" switch: Off sets the generation, the toast and the email of every mention type false, and the
generation of `Global_Mention` false. On sets the generation of every mention type and of `Global_Mention` true, and
the toast and the email true for the personal mention types only. The other mention dropdowns then show "Show in
Activity". The native client reads the switch from `activityGenerationSettings.Global_Mention`.

A value in a form that no capture showed reads as its default, and the native client lists its key as unfamiliar
(`NotificationSettings::unfamiliar`). It keeps the value until the user changes that option.

### Calendar

The Calendar options are dropdowns of "Show in Activity and banner", "Show in Activity" and "Off". Each sets the
generation and the toast of its activity types under the Calendar app in `userGraphSettings`:

- **New invites, updates and cancellations sent to me**: `privateMeetingCreated`, `privateMeetingUpdated`,
  `privateMeetingCanceled`, the same three for `channelMeeting` and `delegateMeeting`, `privateMeetingForwarded`,
  `channelMeetingForwarded` and `channelMeetingForwardedWithoutOrganizer`.
- **When people forward meetings I've organized**: `privateMeetingForwardedNotification` and its
  `WithAttendee`, `WithTwoAttendee` and `WithAttendeeAndTotal` forms.

A banner sets both true, Show in Activity sets the toast false, Off sets both false. No entry for the app is "Show in
Activity", the default. The capture named the types in short form: their exact spelling is the native client's
reading of it.

## Web-only rows

"Show notifications on the desktop when my Teams tab is not in view" and "Keep my current status when I'm active
outside of Teams on the web" are options of the web client only. The desktop client does not show them.

## Status notifications

"Presence", "Manage notifications" opens "Manage status notifications": a list of people whose status changes give
a notification when they become available or go offline. Teams keeps the list as the account's contacts on the middle
tier. A contact whose `systemTags` holds `{"displayName": "Tagged"}` is followed.

- **The list**: `GET beta/contactsv3/?pageSize=200`, and later reads with `&deltaToken=<token>`. The answer is
  `{"value": [<contact>, ...], "deltaToken": "<token>"}`. A contact has `id`, `mri`, `defaultEmail`, `names` and
  `systemTags`. The native client reads the whole list each time and sends no delta token.
- **Add people**: Teams finds a person with the people search, then sends `POST beta/contactsv3/` with
  `{"mri": "<mri>", "names": [], "webAccounts": [{"userId": "OID:<object id>@<tenant>", "service": "Profile",
  "source": "Profile"}], "systemTags": [{"displayName": "Tagged"}]}`. The answer is the contact with its `id`. Teams
  then shows "You are now following the presence of <name>". The native client names the account's tenant, read from
  its token.
- **Turn off notifications for <name>**: `PATCH beta/contactsv3/<id>?isConcatenatedId=false` with `{"id": "<id>",
  "mri": "<mri>", "defaultEmail": "<address>", "systemTags": [{"displayName": "Tagged", "action": "Delete"}]}`.

These writes change only the account's own contact list. The person is not told. A person's name in the list comes
from the profile lookups, not from the contact.

## In the native client

- The engine keeps a copy of the settings. It reads them at the first ask. After that, it reads them again at each
  catch-up, after each settings write settles, and when a `CustomUserProperties` push names `userPersonalSettings` or
  `userGraphSettings`. An engine that nobody asked sends no settings read. A read that changes the copy is told as
  `Event::NotificationSettings`.
- The app's alerts ask for the settings, and read the status follows, only after the engine reached the service
  (its push channel connected, or a catch-up ran). An engine that never connects asks for no token.
- Each change is an outbox row (`Command::NotificationSetting`), one lane with the other settings writes. A write
  whose outcome is unknown is not sent again. The read after it shows whether it arrived.
- Read-only mode refuses each of these writes before the read.
- The client shows and saves these options, but does not obey them yet: the urgent and priority contact options,
  "Show meeting join bar" and "Likes and reactions" ([backlog](../backlog/notification-options-shown-only.md)).

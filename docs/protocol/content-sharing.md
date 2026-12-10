# Content sharing: PowerPoint Live in a meeting

How a meeting participant presents a deck through Teams' content sharing modality, and what another participant's web
client does to show it. Observed on 2026-12-10 with `proto-lab run meeting-steps` (a scheduled meeting of lab accounts
a and b, a presenting a synthetic three-slide deck from its OneDrive, b attending), and checked against a debug log of
a real meeting the account attended. Captures stay outside the repository; every id, host number and file below is a
placeholder. Synthetic fixtures: `tests/fixtures/calling/meeting/states.json` (`content_sharing_*`).

Content sharing is not a screen share. No call leg changes: no renegotiation, no `applicationsharing-video` line
sends (every participant's sharing line stays `recvonly`), and no service participant streams the slides as video.
The share is a session of the Content Sharing Service (CSS, `css-<region>-prod-aks.css.skype.com`, reached through the
flight proxy as `ep/<css host>/contentshare/<share>`), and the slides are drawn by PowerPoint for the web in a frame of
the client's page. A viewer that draws no web page sees nothing of it.

## The presenter's side, briefly

Share → PowerPoint Live lists recent decks; Browse OneDrive and Browse my computer pick another (an upload goes to the
presenter's OneDrive, `Microsoft Teams Chat Files`). Starting it adds the modality at the conversation's `addModality`
link, after which CSS keeps the session state (`contentshare/<share>/updateSessionState` on each slide change). The
presenter's own stage shows the deck with the slide controls, its notes ("Visible only to you") and the thumbnails;
the toolbar gains a red **Stop sharing**, which asks "Stop presenting?" ("This will end the presentation for everyone")
before it ends the session.

## How the attendee learns of it

1. **`conversationUpdate`.** The conversation's `activeModalities` gains `contentSharing` (absent before; the other
   members are `call`, `groupChat`, `lobby`, `realTimeActivityFeed`):

   ```
   "contentSharing": {
     "sessionId": "<guid>",
     "contentSharingCorrelationId": "<guid>",
     "identifier": "<base64 JSON, below>",
     "presenter": {"id": "<presenter's MRI>", "displayName": null, "endpointId": "<zero guid>",
                   "participantId": "<guid>", "propertyBag": null, "resourceId": null, "languageId": null,
                   "hidden": false},
     "subject": "<the deck's file name>",
     "sessionState": null,
     "links": {
       "contentSharingController": "…/ep/<conv host>/conv/<conversation>/joinModality?controller=<URL-encoded CSS link>&i&e",
       "removeParticipantSession": "…/ep/<css host>/contentshare/<share>/removeParticipantSession"
     }
   }
   ```

   The presenter's `displayName` is `null` in both the lab and the real meeting: the client names the presenter from
   the roster. The same object comes in the join's `epconv` answer when the share already runs.

2. **`rosterUpdate`.** Each endpoint gets `contentSharing.sessionInformation`: `role` (`presenter` for the presenting
   endpoint, `attendee` for everyone else), `contentSharingController` (the CSS link itself, not the `joinModality`
   one), `contentSharingSessionId`, `contentSharingCorrelationId`, `subject` and `identifier`.

3. **Stop.** CSS posts `contentSharingEnd` to the callback the attendee registered (below), with
   `contentSharingTransactionEnd: {code: 0, subCode: 60006, phrase: "…ended as present left the session."}`, then a
   `conversationUpdate` comes whose `activeModalities` has no `contentSharing` member. A `conversationUpdate` without
   `activeModalities` says nothing of the share.

### The identifier

`identifier` is base64 of a JSON object about the file: `type` (`ppt` for PowerPoint Live), `name`, `id` (site, list
and item ids joined), `url` and `webUrl` (SharePoint links), `canonicalFileUrl`, `fileGetUrl` (a SharePoint
`download.aspx` link **carrying a `tempauth` credential** that lets anyone holding it fetch the file), `wacUrl`
(PowerPoint for the web's `PowerPointFrame.aspx`), `bootstrapperUrl`, `snapPresentationUrl` (a snapshot download on
`<region>-dc.snap.officeapps.live.com`), `siteId`, `listItemUniqueId`, `substrateId`, `etag`, `fileSize`,
`majorVersion`, `source` (`upload`), timings and flags. Because of `fileGetUrl`, the identifier is a secret: it must
never reach a log, a trace or the repository. ngteams reads only its `type`.

## What the attendee sends

All through the flight proxy with the account's IC3 token (audience `https://ic3.teams.office.com`), the token the
client already uses for the conversation:

| When | Request | Body | Answer |
| --- | --- | --- | --- |
| the share starts | `POST ep/<css host>/contentshare/<share>` (the roster's CSS link; the `joinModality` link was not used) | `contentSharing.links`: `sessionUpdate` and `sessionEnd` (two new Trouter callbacks of the call agent, `…/conversation/contentSharingUpdate/` and `…/contentSharingEnd/`), `brokerPublish` (the call's broker link); `participants.from`: the attendee's MRI, name, endpoint and participant ids, `languageId` | `200`, the share as in the conversation |
| right after | `POST ep/<css host>/contentshare/<share>/sync/<id>` | `participants.from` | `200` |

CSS then posts `contentSharingUpdate` to the `sessionUpdate` callback whenever the presenter moves: the share again with
`sequenceNumber`, `operationId` and `sessionState`, a JSON string holding `updateType` (`Nav`), `slideIndex` (from 0),
`timeLineMappings` (animation steps), `privateViewingEnabled` (attendees may browse on their own), the requesting
participant and Teams metadata.

## How the attendee's client draws it

The web client form-posts `usc.pods.officeapps.live.com/slideshow.aspx` into a sandboxed frame (`allow-same-origin
allow-scripts allow-popups allow-forms`). The form carries the identifier's `fileGetUrl` (with its `tempauth`) and
`snapPresentationUrl`, the file's name, size, ids and etag, the meeting, call, endpoint and participant ids, the user
and tenant ids, `ispresenter=false`, `co=anonymous`, `powerpointview=ChromelessView`, the starting slide and many
feature flags, among them `enableScreenShareFallback=false`. No bearer token goes with it: the frame is anonymous to
Office, authorized only by the `tempauth` in the file link. The frame then talks to `<region>-dc.pods.officeapps.live.com`
and `<region>-region.present.officeapps.live.com/items` (plain JSON posts, no credentials, no WebSocket) and renders
the slides itself.

What the attendee sees (browser Teams, two people in the meeting):

- **Loading.** The stage stays the people's view for a few seconds; the presenter's own stage shows a "PowerPoint
  Live" title over the PowerPoint mark ("Busy making things look effortless…"). Desktop Teams shows the same title and
  mark on the attendee's stage while it loads and, after a while, "This is taking a bit longer than expected. You can
  continue to wait or try rejoining."
- **Loaded.** The slide fills the stage, letterboxed on the stage's ground; the people move to a column of tiles on
  the right (with many people the web client shows them in a paged strip above the slide instead, the account's own
  tile at its right end). Under the slide: `<  1 of 3  >` (the attendee can browse slides privately), a thumbnails
  button and a view settings button, shown once the pointer has moved over the slide.
- **Toolbar.** **Take control** joins the toolbar's left end (Take control, Chat, People, Raise, React, View, Notes,
  Apps, More | Camera, Mic, Share | Leave).
- **Stop.** The slide goes and the stage returns to the people's view.

The presenter's slide changes could not be driven in the headless capture (clicks into the cross-origin frame did
not land), so how a `contentSharingUpdate` reaches the frame (a message from the host page, or the frame's own
`present.officeapps.live.com` traffic) is still open.

## What ngteams does

ngteams reads the conversation's `activeModalities.contentSharing` (start, another presenter, stop) into
`MeetingState::content` (`teams-call`), and the call stage shows the share in the stage's main area with the people
in the strip beside it, as for a screen share, the presenter named. It sends nothing to CSS and draws no slides yet:
the stage shows the PowerPoint Live mark, who presents which deck, and that the slides show in Teams on the web.

### Drawing the slides: the design

Microsoft offers attendees no fallback without a web page: the frame's form turns the screen share fallback off, no
participant streams the slides, and the deck's own links are SharePoint and PowerPoint for the web pages. Drawing the
slides natively would mean fetching the deck with the `tempauth` link and rendering `.pptx` ourselves, which browser
Teams never does. So the slides take a web engine, isolated the way the sign-in window is:

- **A slide worker.** `ngteams-web` (the WPE worker `teams-wpe-client` drives) gains a second role beside sign-in: it
  loads one local page that form-posts `slideshow.aspx` exactly as the web client does and shows the frame it gets.
  `ngteams` still links no WebKit; it draws the worker's frames in the stage through an `ExternalSurface`, as
  `teams-signin`'s view does, and forwards the pointer and keys over the slide.
- **Its guard.** The worker's egress proxy and host gate allow only what the web client's frame reached:
  `*.pods.officeapps.live.com`, `*.present.officeapps.live.com`, `*.snap.officeapps.live.com`, the account's own
  SharePoint host for the `download.aspx` link, and the CDNs the frame loads its scripts from. No account token is
  handed to the worker: the frame needs none.
- **Its secret.** The identifier (with its `tempauth`) goes from the engine to the worker over the worker's own pipe
  only for the form, and never into a log, a trace or the worker's own log; the guard's request log drops the
  `tempauth` query of the `download.aspx` link it decides.
- **Following the presenter.** The attendee registers with CSS as the web client does (`contentshare/<share>` with its
  own `sessionUpdate`/`sessionEnd` callbacks, then `sync`), with the IC3 token it already sends to the conversation,
  and passes each `contentSharingUpdate`'s slide to the frame (how is open, above).

This touches the design invariant that the sign-in window is the only Microsoft page and its worker's only job: a
second page role, with its own allowlist, runs in the same isolated worker. Everything else (no WebKit in `ngteams`,
every page request decided and logged by the guard, the egress proxy as the page's only way out) holds.

## Open questions

- How the slide frame follows the presenter (above).
- Whiteboard and Excel Live: not captured. Their `identifier.type` is unknown; ngteams shows them as a generic share.
- Take control: not captured.

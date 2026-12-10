# A large call's gallery should look like Teams': a set number of tiles, an overflow tile, Large gallery

In a 27-person meeting, ngteams' call stage draws a tile for every participant (a 7-row grid), and only the 9 that
have a receiving video line show video (`GROUP_SLOTS`, `crates/teams-core/src/calling/media.rs`). Since video moves to
whoever speaks (`crates/teams-core/src/calling/gallery.rs`), the speaker gets video, but the stage still shows 18
avatar tiles among the 9 videos.

Teams, as generally known (not yet captured with proto-lab):

- Gallery shows a set number of tiles (desktop: 4/9/16/49 by a setting and the window's size; the browser fewer);
  the rest go to an overflow tile at the end ("+N" with avatars). People with cameras on and who spoke last are put
  on the visible tiles.
- Large gallery (View) shows up to 49 videos, in pages with < > arrows past that.

Seen in the user's Teams desktop in that meeting (2026-12-10) while a PowerPoint Live share held the stage: the
participants in a right-hand column, 2 tiles wide and 8 rows (16 a page), a "1/2" pager with < > arrows under it, the
account's own video pinned below the pager, each tile with only a mic-off mark.

Browser Teams in the same meeting, with the PowerPoint Live share loaded: the participants in a strip above the
stage, 9 video tiles with < > arrows at both ends paging it, the account's own video at the strip's right end outside
the paged part. Nine tiles a page matches its nine receiving lines: paging (and who speaks) decides who gets them.

To do: capture browser Teams in a large lab call (how many tiles, the overflow tile and what clicking it does, whether
Large gallery exists in the browser and how many receiving lines it offers then), then build the same: the visible
tiles to match the receiving lines, the overflow tile, and Large gallery if the browser has it. Until then a camera that never speaks gets no line while the lines are all held by cameras that are on; paging is
what lets the user bring it up. Whether the mixer takes
more than nine receiving lines is not known; check it before raising `GROUP_SLOTS`. The lab has three accounts, so a
live check of more than three cameras needs the mock or the own server's mixer.

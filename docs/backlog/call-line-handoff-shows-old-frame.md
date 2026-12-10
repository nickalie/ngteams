# A receiving line handed to a new speaker shows the old participant's last frames under the new name

When `Gallery::follow_speakers` (`crates/teams-core/src/calling/gallery.rs`) gives a line to another participant, the
view names the new owner at once, but the UI keeps frames by line only (`VideoFeed::picture`,
`crates/teams-ui/src/video.rs`, fresh for `STALE`): until the mixer's first frame of the new source comes, the stage
(`call_stage/gallery.rs` `face_of`) draws the old owner's frames, the ones already in flight too, under the new owner's
name. It happens only in calls with more cameras than receiving lines, for under a second to two.

Fix: carry the line's source (or an assignment generation) with each frame, and have a tile show only frames of the
source its participant was asked for; show the face until one comes. Found by the revmux round `since-395a1ab3/01`.

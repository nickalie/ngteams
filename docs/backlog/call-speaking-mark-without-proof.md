# A speaker whose client is not known to pause has no mark while another source is heard

In a group call, a name in the packets of the mix marks a person only on proof (`Voices`,
`crates/teams-core/src/calling/gallery/voices.rs`): the mixer named their client only now and then in a silence, the mix
stopped right after their speech twice, or no other source is heard. Without proof nobody is marked, because no mark is
better than a mark on a wrong person. These speakers have no mark:

- a person who says their first words while another person speaks, or less than 650 ms after. The mark comes when they
  are the only source, or after the mix stopped twice right after their speech (their second pause in a quiet call);
- a person whose client sends its silence (a phone, an older ngteams), while another source is heard;
- each person without proof, while a muted client that sends its silence is in the call (an older ngteams does this).

Two earlier rules covered the first and the third case. They used a name that was missing for a time, and the mute state
of the roster. Both also occur when a client connects slowly, loses packets or mutes, so they marked wrong persons.

Fix: the captures show no level for each source, so first capture a call with a phone and see what its packets and the
roster tell of it. Add a rule only for a sign that the mixer sends, never for one that is missing. Found by the revmux
rounds of task 1594.

One wrong mark is left: a client that is known to pause, whose microphone then picks up a steady noise loud enough to
pass its own DTX (about -45 dBFS in Opus). It sends that noise as sound, so the person is marked while another speaks,
until the mix is quiet for a second. The web client marks them too.

Teams' mixer sends nothing while nobody sends it sound, and goes on while a client sends its silence (seen with an
ngteams client that did, not with a phone). A phone looks like a client that pauses only if its line stalls, or it
mutes and stops to send, within 0.8 s after its speech, two times, with less than a second of its silence between them,
and the roster doesn't tell the mute within two seconds. The proof goes once it is named through a quiet second.

A mark can also go off for 50 to 100 ms while its person speaks on. This occurs if another source is heard and two looks
in a row (50 ms apart) find no new packet of the person. Then 250 ms pass between two names, and `NAME_HOLD` is 200 ms.
No live call was measured for this. A hold of 300 ms covers it, but it also keeps the mark 100 ms longer on a person who
stopped. Measure in a live call how often it occurs before you change the hold.

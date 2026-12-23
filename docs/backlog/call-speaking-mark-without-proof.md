# A speaker whose client is not known to pause has no mark while another source is heard

In a group call, a name in the packets of the mix marks a person only on proof (`Voices`,
`crates/teams-core/src/calling/gallery/voices.rs`): the mixer named their client only now and then in a silence, or no
other source is heard. Without proof nobody is marked, because no mark is better than a mark on a wrong person. These
speakers have no mark:

- a person who says their first words while another person speaks, or less than 650 ms after. The mark comes when they
  are the only source, or after their first pause of about one second;
- a person whose client sends its silence (a phone, an older ngteams), while another source is heard;
- each person without proof, while a muted client that sends its silence is in the call (an older ngteams does this).

Two earlier rules covered the first and the third case. They used a name that was missing for a time, and the mute state
of the roster. Both also occur when a client connects slowly, loses packets or mutes, so they marked wrong persons.

Fix: the captures show no level for each source, so first capture a call with a phone and see what its packets and the
roster tell of it. Add a rule only for a sign that the mixer sends, never for one that is missing. Found by the revmux
rounds of task 1594.

One wrong mark is left: a client that is known to pause, whose microphone then picks up a steady noise loud enough to
pass its own DTX (about -45 dBFS in Opus). It sends that noise as sound, so the person is marked while another speaks,
until the mix is quiet for a second. The web client marks them too. It is also not known if Teams' mixer leaves out
packets of a quiet mix (DTX): then a client that sends its silence would look like one that pauses.

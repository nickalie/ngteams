# The roster of an attach's answer is not read for the recording and caption bot

When a group call rings, the answer to the `attach` gives who is in the call (`additionalActionResponses[0].output.roster`).
`Calls::attached` (`crates/teams-call/src/machine.rs`) reads only the people from it. The answer of a start or a join
(`meeting_answered`) and each roster update (`roster_updated`) also go to `service_roster`, which finds the bot that
records, transcribes or captions.

If a person is added to a group call that is already recorded, and the answer lists the bot, the client shows no
recording or transcription until the entry of the bot changes. No capture shows yet if the answer lists the bot.

Fix: first capture the ring of a group call that is already recorded. If the bot is in the roster, keep the roster of the
answer as it came, and give it to `service_roster` when the account answers. Found by the revmux rounds of task 1594.

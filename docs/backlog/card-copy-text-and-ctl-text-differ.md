# The copy of a card and the ngteamsctl text of a card are different

The "Copy" of a message's menu copies a card's text with `teams_proto::chat::card::plain_words`. A mouse selection
in a card copies the texts as drawn (`card_view::texts`, through `drawn_card_texts` of the chat view). `ngteamsctl`
and the search index read it with `card::text` (`Lines`). The three walk the same card model with different rules:
facts (`title value` against `title: value`), markdown, hidden columns, actions and tables. A change that makes the
readers the same must include all three.

Do: make `plain_words` use `Lines`, with the date and time text as a parameter (the view shows local time, the ctl
UTC). Then remove `collect_words`, and update the server e2e tests that call `plain_words`.

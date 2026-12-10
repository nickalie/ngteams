//! The reactions of a message and the reactions Teams offers, as the desktop shows them (`teams_ui::reactions`).
//!
//! - **The catalog** ([`reaction_catalog`]) is `teams-app`'s, the one the desktop's picker draws from: its categories
//!   in Teams' order, each reaction once per picture, as the desktop's picker offers them. A reaction is its emoji as
//!   text: the phone draws it in the system's emoji font.
//! - **A key** names its reaction by its id in the catalog, with the skin tone Teams appends (`yes-tone2`); a key that
//!   the catalog does not hold shows as itself and cannot be picked ([`glyph`]).
//! - **A message's chips** ([`chips`]): one per key, in the order the keys were first set, with the count of people and
//!   whether the account is one of them.
//! - **The quick reactions** ([`quick_reactions`]): the account's most used that Teams offers, then Teams' own, six in
//!   all, as the phone's long press shows them.

use std::collections::HashMap;
use std::sync::OnceLock;

use teams_app::reactions::{CATALOG, DEFAULT_QUICK_REACTIONS, Line, reaction};
use teams_store::Reaction;

/// How many quick reactions the long press shows.
pub const QUICK: usize = 6;

/// A reaction that the picker offers.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReactionChoice {
    /// The key Teams sends for it.
    pub key: String,
    /// Its emoji as text.
    pub glyph: String,
    /// What it is ("Grinning face with big eyes").
    pub description: String,
}

/// One of the picker's categories.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReactionCategory {
    pub title: String,
    pub reactions: Vec<ReactionChoice>,
}

/// A reaction on a message: its key, its emoji, how many people set it, and whether the account is one of them.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ReactionChip {
    pub key: String,
    pub glyph: String,
    pub count: u32,
    pub mine: bool,
    /// Whether Teams offers it: a chip of another key only shows, a tap does not set it.
    pub offered: bool,
}

/// Each reaction of the catalog by its id: its code points as text, whether it takes a skin tone, and its description.
struct Known {
    glyph: String,
    description: &'static str,
}

/// The catalog read once: its reactions by id, and its categories with the ids the picker offers.
struct Catalog {
    by_id: HashMap<&'static str, Known>,
    categories: Vec<(&'static str, Vec<&'static str>)>,
}

fn catalog() -> &'static Catalog {
    static CATALOG_READ: OnceLock<Catalog> = OnceLock::new();
    CATALOG_READ.get_or_init(|| {
        let mut catalog = Catalog {
            by_id: HashMap::new(),
            categories: Vec::new(),
        };
        let mut pictures = std::collections::HashSet::new();
        for line in teams_app::reactions::lines(CATALOG) {
            match line {
                Line::Category(title) => catalog.categories.push((title, Vec::new())),
                Line::Reaction([id, points, _, offset, length, description]) => {
                    let glyph = points
                        .split(' ')
                        .filter_map(|point| u32::from_str_radix(point, 16).ok().and_then(char::from_u32))
                        .collect();
                    catalog.by_id.insert(id, Known { glyph, description });
                    let pickable = !length.is_empty() && pictures.insert(offset);
                    if let (true, Some((_, ids))) = (pickable, catalog.categories.last_mut()) {
                        ids.push(id);
                    }
                }
            }
        }
        catalog
    })
}

/// A key as text: its emoji (in the skin tone it carries) when the catalog holds it, else the key itself.
#[must_use]
pub fn glyph(key: &str) -> String {
    let Some((id, tone)) = reaction(key) else {
        return key.to_owned();
    };
    let Some(known) = catalog().by_id.get(id) else {
        return key.to_owned();
    };
    if tone == 0 {
        return known.glyph.clone();
    }
    // the tone modifier follows the first code point
    let modifier = char::from_u32(0x1F3FA + u32::from(tone)).unwrap_or_default();
    let mut chars = known.glyph.chars().filter(|c| !matches!(c, '\u{FE0E}' | '\u{FE0F}'));
    chars.next().into_iter().chain([modifier]).chain(chars).collect()
}

/// Whether Teams offers `key`: the catalog holds it.
#[must_use]
pub fn offers(key: &str) -> bool {
    reaction(key).is_some()
}

fn choice(key: &str) -> ReactionChoice {
    let description = reaction(key)
        .and_then(|(id, _)| catalog().by_id.get(id))
        .map_or(key, |known| known.description);
    ReactionChoice {
        key: key.to_owned(),
        glyph: glyph(key),
        description: description.to_owned(),
    }
}

/// Every reaction that the picker offers, in Teams' categories and order.
#[uniffi::export]
#[must_use]
pub fn reaction_catalog() -> Vec<ReactionCategory> {
    catalog()
        .categories
        .iter()
        .map(|(title, ids)| ReactionCategory {
            title: (*title).to_owned(),
            reactions: ids.iter().map(|id| choice(id)).collect(),
        })
        .collect()
}

/// The quick reactions: the `frequent` keys that Teams offers, then Teams' own, [`QUICK`] in all, each once.
#[must_use]
pub fn quick_reactions(frequent: &[String]) -> Vec<ReactionChoice> {
    let mut quick: Vec<String> = Vec::with_capacity(QUICK);
    let offered = frequent.iter().map(String::as_str).filter(|key| offers(key));
    for key in offered.chain(DEFAULT_QUICK_REACTIONS) {
        if quick.len() == QUICK {
            break;
        }
        if !quick.iter().any(|known| known == key) {
            quick.push(key.to_owned());
        }
    }
    quick.iter().map(|key| choice(key)).collect()
}

/// The chips of a message's `reactions` (see the module docs); `me` is the account.
#[must_use]
pub fn chips(reactions: &[Reaction], me: &str) -> Vec<ReactionChip> {
    let mut sorted: Vec<&Reaction> = reactions.iter().collect();
    sorted.sort_by_key(|reaction| reaction.time);
    let mut chips: Vec<ReactionChip> = Vec::new();
    for reaction in sorted {
        let at = chips
            .iter()
            .position(|chip| chip.key == reaction.key)
            .unwrap_or_else(|| {
                chips.push(ReactionChip {
                    key: reaction.key.clone(),
                    glyph: glyph(&reaction.key),
                    count: 0,
                    mine: false,
                    offered: offers(&reaction.key),
                });
                chips.len() - 1
            });
        chips[at].count = chips[at].count.saturating_add(1);
        chips[at].mine |= reaction.user == me;
    }
    chips
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(key: &str, user: &str, time: i64) -> Reaction {
        Reaction {
            key: key.to_owned(),
            user: user.to_owned(),
            time,
        }
    }

    #[test]
    fn a_key_is_its_emoji_in_its_tone_or_itself() {
        assert_eq!(glyph("like"), "\u{1f44d}");
        let yes = glyph("yes");
        let toned = glyph("yes-tone2");
        assert_eq!(toned.chars().next(), yes.chars().next());
        assert_eq!(toned.chars().nth(1), Some('\u{1f3fc}'));
        assert_eq!(glyph("like-tone2"), "like-tone2");
        assert_eq!(glyph("heart"), "\u{2764}\u{fe0f}");
        assert_eq!(glyph("made-up"), "made-up");
        assert_eq!(glyph("like-tone9"), "like-tone9");
        assert!(offers("laugh"));
        assert!(!offers("made-up"));
    }

    #[test]
    fn the_catalog_is_teams_categories_each_reaction_once_per_picture() {
        let categories = reaction_catalog();
        assert_eq!(categories.len(), 9);
        assert_eq!(categories[0].title, "Smileys");
        let first = &categories[0].reactions[0];
        assert_eq!(first.key, "1f603_grinningfacewithbigeyes");
        assert_eq!(first.description, "Grinning face with big eyes");
        // "happyface" has the same picture as the first: the picker offers it once
        assert!(!categories[0].reactions.iter().any(|choice| choice.key == "happyface"));
        assert!(categories.iter().all(|category| !category.reactions.is_empty()));
    }

    #[test]
    fn the_quick_reactions_are_the_frequent_ones_then_teams_own() {
        let keys = |frequent: &[&str]| {
            let frequent: Vec<String> = frequent.iter().map(|key| (*key).to_owned()).collect();
            quick_reactions(&frequent)
                .into_iter()
                .map(|choice| choice.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&[]), DEFAULT_QUICK_REACTIONS);
        assert_eq!(
            keys(&["rofl", "made-up", "heart"]),
            ["rofl", "heart", "like", "laugh", "surprised", "sad"]
        );
        assert_eq!(choice("made-up").description, "made-up");
    }

    #[test]
    fn the_chips_count_each_key_in_the_order_it_was_first_set() {
        let chips = chips(
            &[
                set("heart", "8:orgid:b", 30),
                set("like", "8:orgid:a", 10),
                set("like", "8:orgid:me", 20),
                set("made-up", "8:orgid:a", 40),
            ],
            "8:orgid:me",
        );
        let summary: Vec<(&str, u32, bool, bool)> = chips
            .iter()
            .map(|chip| (chip.key.as_str(), chip.count, chip.mine, chip.offered))
            .collect();
        assert_eq!(
            summary,
            [
                ("like", 2, true, true),
                ("heart", 1, false, true),
                ("made-up", 1, false, false)
            ]
        );
        assert_eq!(chips[0].glyph, "\u{1f44d}");
    }
}

//! The initials an avatar shows in place of a picture: the rule is `teams_app::chat_text`'s, the phone app's too.

pub use teams_app::chat_text::{first_initial, initials, team_initials};

/// `initials` as the kit's avatar is handed them: the kit makes its own of the name it gets. Of one word it keeps the
/// first letter, and keeps a second only when the first is one byte, so initials not in ASCII ("ИП") must come apart.
#[must_use]
pub(crate) fn kit_name(initials: &str) -> String {
    let letters: Vec<String> = initials.chars().map(String::from).collect();
    letters.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kit_is_handed_each_initial_apart() {
        assert_eq!(kit_name("CN"), "C N");
        assert_eq!(kit_name("ИП"), "И П");
        assert_eq!(kit_name("C"), "C");
        assert_eq!(kit_name(""), "");
    }
}

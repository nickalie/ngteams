/// A Russian count's form of the words after it (CLDR's plural rule for Russian integers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// 1, 21, 31… but not 11: «1 сообщение».
    One,
    /// 2–4, 22–24… but not 12–14: «3 сообщения».
    Few,
    /// 0, 5–20, 25–30…: «5 сообщений».
    Many,
}

/// The form of the words after `count` in Russian.
#[must_use]
pub fn russian_form(count: u64) -> Form {
    let (last, last_two) = (count % 10, count % 100);
    if last == 1 && last_two != 11 {
        Form::One
    } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
        Form::Few
    } else {
        Form::Many
    }
}

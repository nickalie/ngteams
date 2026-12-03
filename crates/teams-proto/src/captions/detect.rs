//! The caption service's `LanguageMismatch` event names the language it heard as a language code (`de`), not as a
//! spoken-language locale. Teams' calling configuration maps each code to its locales (`languageLocaleMappings`); this
//! is that table as captured on 2026-12-01. A code outside it stays unknown: the client does not switch for it.
use super::SPOKEN_LANGUAGES;

/// Each detected language code and the spoken-language locales it covers, the default locale first.
const LANGUAGE_LOCALES: &[(&str, &[&str])] = &[
    ("ar", &["ar-sa", "ar-ae"]),
    ("da", &["da-dk"]),
    ("de", &["de-de", "de-ch"]),
    ("en", &["en-us", "en-gb", "en-in", "en-ca", "en-au", "en-nz"]),
    ("es", &["es-mx", "es-es"]),
    ("fi", &["fi-fi"]),
    ("fil", &["fil-ph"]),
    ("fr", &["fr-fr", "fr-ca"]),
    ("hi", &["hi-in"]),
    ("is", &["is-is"]),
    ("it", &["it-it"]),
    ("ja", &["ja-jp"]),
    ("kk", &["kk-kz"]),
    ("ko", &["ko-kr"]),
    ("ms", &["ms-my"]),
    ("mt", &["mt-mt"]),
    ("nb", &["nb-no"]),
    ("nl", &["nl-nl", "nl-be"]),
    ("pl", &["pl-pl"]),
    ("pt", &["pt-br", "pt-pt"]),
    ("ru", &["ru-ru"]),
    ("sv", &["sv-se"]),
    ("zh", &["zh-cn", "zh-tw"]),
    ("zhh", &["zh-hk"]),
    ("cs", &["cs-cz"]),
    ("tr", &["tr-tr"]),
    ("vi", &["vi-vn"]),
    ("th", &["th-th"]),
    ("he", &["he-il"]),
    ("uk", &["uk-ua"]),
    ("el", &["el-gr"]),
    ("hu", &["hu-hu"]),
    ("ro", &["ro-ro"]),
    ("sk", &["sk-sk"]),
    ("cy", &["cy-gb"]),
    ("ca", &["ca-es"]),
    ("lt", &["lt-lt"]),
    ("bg", &["bg-bg"]),
    ("lv", &["lv-lv"]),
    ("et", &["et-ee"]),
    ("hr", &["hr-hr"]),
    ("sl", &["sl-si"]),
    ("sq", &["sq-al"]),
    ("id", &["id-id"]),
    ("sr", &["sr-rs"]),
];

/// The spoken-language locales a detected language covers, the default first; empty for a code the table lacks.
/// A detected value that is itself an offered spoken language covers only itself.
#[must_use]
pub fn detected_locales(detected: &str) -> Vec<&'static str> {
    let detected = detected.to_ascii_lowercase();
    if let Some((code, _)) = SPOKEN_LANGUAGES.iter().find(|(code, _)| *code == detected) {
        return vec![*code];
    }
    LANGUAGE_LOCALES
        .iter()
        .find(|(code, _)| *code == detected)
        .map(|(_, locales)| {
            locales
                .iter()
                .copied()
                .filter(|locale| SPOKEN_LANGUAGES.iter().any(|(code, _)| code == locale))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the service heard a known language that `current` does not cover. An unknown code is never a mismatch.
#[must_use]
pub fn is_mismatch(detected: &str, current: &str) -> bool {
    let locales = detected_locales(detected);
    !locales.is_empty() && !locales.iter().any(|locale| locale.eq_ignore_ascii_case(current))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_code_maps_to_its_offered_locales() {
        assert_eq!(detected_locales("DE"), ["de-de", "de-ch"]);
        assert_eq!(detected_locales("zhh"), ["zh-hk"]);
        assert_eq!(detected_locales("en-gb"), ["en-gb"]);
        // Icelandic is mapped but no spoken language offers it
        assert!(detected_locales("is").is_empty());
        assert!(detected_locales("xx").is_empty());
    }

    #[test]
    fn only_a_known_language_outside_the_current_locale_is_a_mismatch() {
        assert!(is_mismatch("de", "en-us"));
        assert!(!is_mismatch("en", "en-gb"));
        assert!(!is_mismatch("xx", "en-us"));
        assert!(!is_mismatch("is", "en-us"));
    }

    #[test]
    fn every_locale_in_the_table_has_the_form_of_a_spoken_language() {
        for (_, locales) in LANGUAGE_LOCALES {
            assert!(!locales.is_empty());
            for locale in *locales {
                assert!(locale.contains('-') && *locale == locale.to_ascii_lowercase());
            }
        }
    }
}

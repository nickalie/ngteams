//! The web addresses in plain text, as Teams makes links of them: an address the user types or pastes is sent as a
//! link (`docs/protocol/chat.md`, "Lines and links"), and an address in a received message's plain text is drawn as
//! one.
//!
//! - **What starts an address**: `https://`, `http://` or `www.` (any case), at the start of the text or after a
//!   character that is not a letter, a digit or one of `.`, `/`, `@`, `-`, `_`.
//! - **What ends it**: whitespace, a control character, `<`, `>` or `"`. Then the punctuation at its end (`.`, `,`,
//!   `:`, `;`, `!`, `?`, `'`) and closing brackets are not part of it: Teams' box linked `x?r=(2` of `x?r=(2),`.
//! - **What it links to**: the address as written, `www.` given the scheme `https://` as Teams' box gives it;
//!   only one that parses as an `http` or `https` URL with a host. Thus no other scheme (`javascript:`, `data:`,
//!   `file:`) is ever a link.

use std::ops::Range;

use url::Url;

/// The scheme a `www.` address links to.
const WWW_SCHEME: &str = "https://";

/// The longest address made a link, in bytes.
const MAX_ADDRESS: usize = 4096;

/// What starts an address, lowercase.
const STARTS: [&str; 3] = ["https://", "http://", "www."];

/// The punctuation that a sentence puts after an address, and the closing brackets around one.
const TRAILING: [char; 10] = ['.', ',', ':', ';', '!', '?', '\'', ')', ']', '}'];

/// An address found in text: where it is and what it links to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundLink {
    /// Its bytes in the text.
    pub range: Range<usize>,
    pub href: String,
}

/// The addresses in `text`, in their order (see the module docs).
#[must_use]
pub fn find_links(text: &str) -> Vec<FoundLink> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut at = 0;
    // every start in one word ends where it does, so the word is scanned and trimmed once: the cost stays linear
    let mut word = 0..0;
    let mut word_address_end = 0;
    while let Some(start) = next_start(text, &lower, at) {
        if start >= word.end {
            word = start..start + word_len(&text[start..]);
            word_address_end = address_end(text, start, word.end);
        }
        let end = word_address_end.max(start);
        match href_of(&text[start..end]) {
            Some(href) => {
                found.push(FoundLink {
                    range: start..end,
                    href,
                });
                at = end;
            }
            None => at = start + 1,
        }
    }
    found
}

/// Where the next address starts, at `from` or after it; `lower` is `text` in ASCII lowercase.
fn next_start(text: &str, lower: &str, from: usize) -> Option<usize> {
    (from..text.len()).find(|&index| {
        text.is_char_boundary(index)
            && STARTS.iter().any(|start| lower[index..].starts_with(start))
            && text[..index].chars().next_back().is_none_or(starts_after)
    })
}

/// Whether an address can start after `character`.
fn starts_after(character: char) -> bool {
    !(character.is_alphanumeric() || matches!(character, '.' | '/' | '@' | '-' | '_'))
}

/// The length in bytes of the word at the start of `text`: up to what ends an address.
fn word_len(text: &str) -> usize {
    text.char_indices()
        .find(|&(_, character)| ends_address(character))
        .map_or(text.len(), |(end, _)| end)
}

/// Where the address at `start` ends, its word ending at `word_end`: the punctuation at the word's end left out.
fn address_end(text: &str, start: usize, word_end: usize) -> usize {
    let mut address = &text[start..word_end];
    while let Some(last) = address.chars().next_back().filter(|last| TRAILING.contains(last)) {
        address = &address[..address.len() - last.len_utf8()];
    }
    start + address.len()
}

fn ends_address(character: char) -> bool {
    character.is_whitespace() || character.is_control() || matches!(character, '<' | '>' | '"')
}

/// What `address` links to, if it is an `http` or `https` URL with a host.
fn href_of(address: &str) -> Option<String> {
    if address.len() > MAX_ADDRESS {
        return None;
    }
    let href = if address.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("www.")) {
        format!("{WWW_SCHEME}{address}")
    } else {
        address.to_owned()
    };
    let url = Url::parse(&href).ok()?;
    let host = url.host_str().filter(|host| !host.is_empty() && !host.ends_with('.'))?;
    (matches!(url.scheme(), "http" | "https") && host != "www").then_some(href)
}

//! The compose box's shared rules (`teams_app::compose`): the address a link is made to, and the links the renderer
//! opens.

use teams_app::compose::{link_address, opens};

#[test]
fn a_link_s_address_gets_a_scheme_the_renderer_opens() {
    assert_eq!(link_address("example.com/a").as_deref(), Some("https://example.com/a"));
    assert_eq!(
        link_address("http://example.com").as_deref(),
        Some("http://example.com")
    );
    assert_eq!(
        link_address("HTTPS://example.com").as_deref(),
        Some("HTTPS://example.com")
    );
    assert_eq!(link_address("me@example.com").as_deref(), Some("mailto:me@example.com"));
    assert_eq!(
        link_address("mailto:me@example.com").as_deref(),
        Some("mailto:me@example.com")
    );
    assert_eq!(
        link_address("example.com/@me").as_deref(),
        Some("https://example.com/@me")
    );
}

#[test]
fn a_link_s_address_that_opens_nothing_safe_is_refused() {
    assert_eq!(link_address("javascript:alert(1)"), None);
    assert_eq!(link_address("JavaScript:alert(1)"), None);
    assert_eq!(link_address("ftp://example.com"), None);
    assert_eq!(link_address("example .com"), None);
    assert_eq!(link_address(""), None);
}

#[test]
fn the_renderer_opens_only_http_https_and_mailto() {
    assert!(opens(" HTTPS://example.com") && opens("http://example.com") && opens("mailto:me@example.com"));
    assert!(!opens("tel:123") && !opens("example.com"));
}

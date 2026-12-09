//! Web search helpers: URL encoding and the search URL.

pub const LENS_URL: &str = "https://lens.google.com/";
pub const DEFAULT_SEARCH_TEMPLATE: &str = "https://www.google.com/search?q={query}";

/// Longest query we put into a URL; browsers and servers reject very long URLs.
const MAX_ENCODED_QUERY: usize = 1800;

/// Percent-encodes `s` as a URL query value (RFC 3986 unreserved characters are kept,
/// spaces become `+`).
pub fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Builds the search URL for `text`. Whitespace (including line breaks from OCR) is
/// collapsed and the query is truncated so the URL stays usable.
pub fn search_url(template: &str, text: &str) -> String {
    let template = if template.contains("{query}") {
        template
    } else {
        DEFAULT_SEARCH_TEMPLATE
    };
    let mut query = String::new();
    for word in text.split_whitespace() {
        let candidate_len = encode_query(&query).len() + encode_query(word).len() + 1;
        if candidate_len > MAX_ENCODED_QUERY {
            break;
        }
        if !query.is_empty() {
            query.push(' ');
        }
        query.push_str(word);
    }
    // A single enormous word still has to fit.
    while encode_query(&query).len() > MAX_ENCODED_QUERY {
        query.pop();
    }
    template.replace("{query}", &encode_query(&query))
}

/// Whether a browser window title belongs to the Google Lens page. Lens may open as its own
/// page ("Google Lens") or as a dialog on the Google start page, whose title is just "Google".
/// The browser name at the end of the title is ignored.
pub fn is_lens_page_title(title: &str) -> bool {
    let normalized = title.replace(['\u{2013}', '\u{2014}'], "-").to_lowercase();
    let page = normalized.split(" - ").next().unwrap_or("").trim();
    page == "google" || page == "lens" || page.starts_with("google lens")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_lens_page_titles() {
        for title in [
            "Google Lens - Google Chrome",
            "Google - https://www.google.com/ - Google Chrome",
            "Google \u{2014} Mozilla Firefox",
            "Google - Profile 1 \u{2013} Microsoft Edge",
            "Lens",
        ] {
            assert!(is_lens_page_title(title), "{title}");
        }
        for title in [
            "",
            "Unbenannt - Google Chrome",
            "Google Docs - Google Chrome",
            "Lens cleaning tips - Google Chrome",
            "Explorer",
        ] {
            assert!(!is_lens_page_title(title), "{title}");
        }
    }

    #[test]
    fn encodes_reserved_and_non_ascii() {
        assert_eq!(encode_query("a b&c=d"), "a+b%26c%3Dd");
        assert_eq!(encode_query("Grüße"), "Gr%C3%BC%C3%9Fe");
        assert_eq!(encode_query("A-z_0.9~"), "A-z_0.9~");
    }

    #[test]
    fn search_url_collapses_whitespace() {
        let url = search_url(DEFAULT_SEARCH_TEMPLATE, "hello\r\n  world  &more");
        assert_eq!(url, "https://www.google.com/search?q=hello+world+%26more");
    }

    #[test]
    fn search_url_truncates_long_text() {
        let text = "word ".repeat(2000);
        let url = search_url(DEFAULT_SEARCH_TEMPLATE, &text);
        assert!(url.len() < 1900);
        assert!(url.contains("word+word"));
        let one = "x".repeat(5000);
        assert!(search_url(DEFAULT_SEARCH_TEMPLATE, &one).len() < 1900);
    }

    #[test]
    fn invalid_template_falls_back_to_default() {
        assert!(
            search_url("https://example.com/", "x").starts_with("https://www.google.com/search?q=")
        );
        assert_eq!(
            search_url("https://duckduckgo.com/?q={query}", "a b"),
            "https://duckduckgo.com/?q=a+b"
        );
    }
}

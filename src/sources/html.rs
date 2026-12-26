//! Small helpers for reading HTML with `scraper`.

/// Collapses every run of whitespace (including no-break spaces and the
/// line breaks sites use for formatting) into single spaces and trims.
#[must_use]
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '\u{a0}' {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// The text of an element, with whitespace collapsed.
#[must_use]
pub fn text(element: scraper::ElementRef<'_>) -> String {
    clean(&element.text().collect::<String>())
}

/// The first descendant matching `selector`, if any.
#[must_use]
pub fn first<'a>(
    root: scraper::ElementRef<'a>,
    selector: &scraper::Selector,
) -> Option<scraper::ElementRef<'a>> {
    root.select(selector).next()
}

/// A selector, for constants. Panics only on a programming error, since the
/// selectors in this crate are literals covered by tests.
#[must_use]
pub fn sel(expression: &'static str) -> scraper::Selector {
    scraper::Selector::parse(expression).expect("selector literal must be valid")
}

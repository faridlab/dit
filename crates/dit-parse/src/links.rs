//! The wiki links a Markdown text makes: `[[Q2R7VN8]]` to an issue,
//! `[[docs/flows/auth-session]]` to a page. Read from the parsed document,
//! so a link inside a code block or inline code — an example, not a
//! reference — is not one.

use comrak::nodes::NodeValue;
use comrak::{parse_document, Arena};

use crate::fmt::dit_options;

/// Every link target in `markdown`, as written before any `|title`, trimmed,
/// each once, in the order they first appear.
pub fn wiki_links(markdown: &str) -> Vec<String> {
    let arena = Arena::new();
    let options = dit_options();
    let root = parse_document(&arena, markdown, &options);
    let mut out: Vec<String> = Vec::new();
    for node in root.descendants() {
        if let NodeValue::WikiLink(link) = &node.data.borrow().value {
            let target = link.url.trim().to_owned();
            if !target.is_empty() && !out.contains(&target) {
                out.push(target);
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_from_prose_lists_and_tables() {
        let text = "See [[Q2R7VN8]] first.\n\n- then [[docs/flows/auth-session]]\n\n| a | b |\n|---|---|\n| [[MCZTEC0]] | x |\n";
        assert_eq!(
            wiki_links(text),
            ["Q2R7VN8", "docs/flows/auth-session", "MCZTEC0"]
        );
    }

    #[test]
    fn a_title_after_the_pipe_is_not_part_of_the_target() {
        assert_eq!(wiki_links("[[Q2R7VN8|the login issue]]"), ["Q2R7VN8"]);
    }

    #[test]
    fn code_is_an_example_not_a_link() {
        let text = "Write `[[Q2R7VN8]]` to link.\n\n```\n[[MCZTEC0]]\n```\n\n    [[TF8QWTJ]]\n";
        assert!(wiki_links(text).is_empty(), "{:?}", wiki_links(text));
    }

    #[test]
    fn each_target_is_listed_once_in_first_seen_order() {
        assert_eq!(
            wiki_links("[[B000000]] [[A000000]] [[B000000]]"),
            ["B000000", "A000000"]
        );
    }

    #[test]
    fn text_without_links_has_none() {
        assert!(wiki_links("plain [text](https://example.com) and [x]").is_empty());
    }
}

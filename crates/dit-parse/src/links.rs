//! The wiki links a Markdown text makes: `[[Q2R7VN8]]` to an issue,
//! `[[docs/flows/auth-session]]` to a page. Read from the parsed document,
//! so a link inside a code block or inline code — an example, not a
//! reference — is not one.

use comrak::nodes::{AstNode, NodeValue};
use comrak::{parse_document, Arena};

use crate::fmt::dit_options;

/// Every link target in `markdown`, as written before any `|title`, trimmed,
/// each once, in the order they first appear.
pub fn wiki_links(markdown: &str) -> Vec<String> {
    let arena = Arena::new();
    let options = dit_options();
    let mut out = Vec::new();
    collect_links(parse_document(&arena, markdown, &options), &mut out);
    out
}

/// The link targets written under one heading: from the heading whose text
/// is `heading` (ASCII case ignored) to the next one of the same or a higher
/// level. What a page says in a named section — `## Supersedes` — as opposed
/// to what it mentions anywhere.
pub fn links_under_heading(markdown: &str, heading: &str) -> Vec<String> {
    let arena = Arena::new();
    let options = dit_options();
    let root = parse_document(&arena, markdown, &options);
    let mut out = Vec::new();
    let mut inside: Option<u8> = None;
    for block in root.children() {
        if let NodeValue::Heading(h) = &block.data.borrow().value {
            if inside.is_none_or(|level| h.level <= level) {
                let named = text_of(block).trim().eq_ignore_ascii_case(heading);
                inside = named.then_some(h.level);
            }
        }
        if inside.is_some() {
            collect_links(block, &mut out);
        }
    }
    out
}

fn collect_links<'a>(node: &'a AstNode<'a>, out: &mut Vec<String>) {
    for node in node.descendants() {
        if let NodeValue::WikiLink(link) = &node.data.borrow().value {
            let target = link.url.trim().to_owned();
            if !target.is_empty() && !out.contains(&target) {
                out.push(target);
            }
        }
    }
}

fn text_of<'a>(node: &'a AstNode<'a>) -> String {
    node.descendants()
        .filter_map(|n| match &n.data.borrow().value {
            NodeValue::Text(text) => Some(text.to_string()),
            _ => None,
        })
        .collect()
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

    #[test]
    fn links_under_a_heading_stop_at_the_next_heading() {
        let text =
            "## Supersedes\n\n[[docs/a]] and [[docs/b.md]]\n\n## Applies to\n\n[[Q2R7VN8]]\n";
        assert_eq!(
            links_under_heading(text, "Supersedes"),
            ["docs/a", "docs/b.md"]
        );
        assert_eq!(links_under_heading(text, "applies to"), ["Q2R7VN8"]);
    }

    #[test]
    fn a_deeper_heading_stays_inside_the_section() {
        let text = "## Supersedes\n\n### Notes\n\n- [[docs/a]]\n\n# Next\n\n[[docs/b]]\n";
        assert_eq!(links_under_heading(text, "Supersedes"), ["docs/a"]);
    }

    #[test]
    fn a_missing_heading_has_no_links() {
        assert!(links_under_heading("[[docs/a]]\n", "Supersedes").is_empty());
        let code = "## Supersedes\n\nWrite `[[docs/a]]`.\n\n```\n[[docs/b]]\n```\n";
        assert!(links_under_heading(code, "Supersedes").is_empty());
    }
}

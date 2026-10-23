//! The `dit-note` fence (proposal Part 2, N4.5): a fact with its why,
//! pinned to what it describes — a code symbol, a range of lines, or a git
//! branch — so `dit doctor` can say when the pin moved. A whole file is
//! deliberately not a pin: it would flag the note stale on every unrelated
//! edit, and stale warnings nobody believes are worse than none. Parsing and
//! writing only; the checking is the facade's, at `dit doctor`.

use crate::flowshape::fences;

pub const NOTE_FENCE: &str = "dit-note";

/// What a note is pinned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotePin {
    /// A symbol a code root's file defines: fresh while the file still
    /// defines it, wherever it moved inside the file. The robust pin.
    Symbol {
        root: String,
        path: String,
        name: String,
    },
    /// A range of lines in a repository file, by the git blob sha of their
    /// bytes: fresh while exactly those lines are unchanged. The precise
    /// pin — and the fragile one, because an insertion above the range
    /// shifts it onto new content.
    Lines {
        path: String,
        start: u32,
        end: u32,
        hash: String,
    },
    /// A git branch: fresh while the branch exists; merged or deleted is
    /// stale. For notes that describe work in flight.
    Branch { name: String },
}

impl NotePin {
    /// One pin as the fence writes it: `symbol <root>:<path> <name>`,
    /// `lines <path> <a>-<b> <sha>`, `branch <name>`.
    pub fn written(&self) -> String {
        match self {
            NotePin::Symbol { root, path, name } => format!("symbol {root}:{path} {name}"),
            NotePin::Lines {
                path,
                start,
                end,
                hash,
            } => format!("lines {path} {start}-{end} {hash}"),
            NotePin::Branch { name } => format!("branch {name}"),
        }
    }

    /// Read one pin as `dit docs note --pin` takes it: the fence's own form
    /// (`symbol web:src/hooks.ts useThing`, `lines src/x.py 10-18`,
    /// `branch feature/x`), with or without the leading `pin:`. `None` for
    /// anything else. The `lines` hash may be absent here — only the writer
    /// can compute it, and it fills it in.
    pub fn parse_pin(spec: &str) -> Option<NotePin> {
        let spec = spec.trim().strip_prefix("pin:").unwrap_or(spec);
        Self::parse(spec, false)
    }

    /// Read one pin line; `None` for anything else. A page must carry the
    /// `lines` hash; the writer's command line may leave it out.
    fn parse(line: &str, require_hash: bool) -> Option<NotePin> {
        let trimmed = line.trim();
        let mut words = trimmed
            .strip_prefix("pin:")
            .unwrap_or(trimmed)
            .split_whitespace();
        match words.next()? {
            "symbol" => {
                let target = words.next()?;
                let name = words
                    .next()?
                    .trim_end_matches(|c: char| !c.is_alphanumeric());
                let (root, path) = target.split_once(':')?;
                (!root.is_empty() && !path.is_empty() && !name.is_empty()).then(|| {
                    NotePin::Symbol {
                        root: root.to_owned(),
                        path: path.to_owned(),
                        name: name.to_owned(),
                    }
                })
            }
            "lines" => {
                let path = words.next()?;
                let range = words.next()?;
                let hash = words.next().unwrap_or_default();
                let (start, end) = range.split_once('-')?;
                let (Ok(start), Ok(end)) = (start.parse(), end.parse()) else {
                    return None;
                };
                let hash_ok = !require_hash || hash.len() >= 7;
                (start >= 1 && end >= start && hash_ok).then(|| NotePin::Lines {
                    path: path.to_owned(),
                    start,
                    end,
                    hash: hash.to_owned(),
                })
            }
            "branch" => {
                let name = words.next()?;
                (!name.is_empty()).then(|| NotePin::Branch {
                    name: name.to_owned(),
                })
            }
            _ => None,
        }
    }
}

/// The note pins in a page, with the 1-based line each fence starts on.
pub fn note_pins(body: &str) -> Vec<(usize, NotePin)> {
    fences(body)
        .into_iter()
        .filter(|f| f.info == NOTE_FENCE)
        .filter_map(|f| {
            f.body
                .lines()
                .find_map(|l| NotePin::parse(l, true))
                .map(|pin| (f.line, pin))
        })
        .collect()
}

/// The fence text `dit docs note` writes for a pin.
pub fn note_fence(pin: &NotePin) -> String {
    format!("```{NOTE_FENCE}\npin: {}\n```", pin.written())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn every_pin_form_round_trips() {
        for pin in [
            NotePin::Symbol {
                root: "web".into(),
                path: "src/crud/hooks.ts".into(),
                name: "useThing".into(),
            },
            NotePin::Lines {
                path: "src/lib/api.ts".into(),
                start: 10,
                end: 18,
                hash: "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".into(),
            },
            NotePin::Branch {
                name: "feature/units".into(),
            },
        ] {
            let page = format!("# A note\n\n{}\n\n## Why\n", note_fence(&pin));
            assert_eq!(note_pins(&page), [(3, pin.clone())], "{page}");
        }
    }

    #[test]
    fn the_writer_takes_a_pin_without_its_hash() {
        assert_eq!(
            NotePin::parse_pin("lines src/lib/api.ts 10-18"),
            Some(NotePin::Lines {
                path: "src/lib/api.ts".into(),
                start: 10,
                end: 18,
                hash: String::new()
            })
        );
        assert_eq!(
            NotePin::parse_pin("pin: symbol web:src/hooks.ts useThing"),
            Some(NotePin::Symbol {
                root: "web".into(),
                path: "src/hooks.ts".into(),
                name: "useThing".into()
            })
        );
        // A page must carry the hash: one without it is not a pin.
        assert!(note_pins("```dit-note\npin: lines a.ts 1-2\n```\n").is_empty());
    }

    #[test]
    fn a_line_without_a_pin_is_not_a_note() {
        assert!(note_pins("```dit-note\npinned loosely\n```\n").is_empty());
        assert!(note_pins("```dit-note\npin: elsewhere x\n```\n").is_empty());
        assert!(note_pins("```dit-note\npin: lines a.ts 18-10 hash\n```\n").is_empty());
        assert!(note_pins("no fence\n").is_empty());
    }
}

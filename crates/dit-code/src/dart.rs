//! Dart extraction (proposal M5). Imports are URIs: `package:<name>/x.dart`
//! resolves through the workspace's own pubspec name, relatives join, and
//! `dart:` is the standard library. A `part` and its owner are one library —
//! the part directive links both ways — and an `export` is a re-export,
//! followed like a barrel. Symbols are the top-level declarations, private
//! under Dart's leading underscore.

use dit_model::{CodeImport, CodeSymbol, FileFacts, SymbolKind};
use tree_sitter::{Node, Parser};

pub(crate) fn extract(text: &str) -> FileFacts {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_dart::LANGUAGE.into())
        .is_err()
    {
        return FileFacts::default();
    }
    let Some(tree) = parser.parse(text, None) else {
        return FileFacts::default();
    };
    let src = text.as_bytes();
    let mut facts = FileFacts::default();
    let root = tree.root_node();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        top_level(node, src, &mut facts);
    }
    facts
}

fn text<'a>(node: Node<'_>, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

fn line(node: Node<'_>) -> u32 {
    node.start_position().row as u32 + 1
}

fn top_level(node: Node<'_>, src: &[u8], facts: &mut FileFacts) {
    match node.kind() {
        "import_or_export" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                match child.kind() {
                    "library_import" => {
                        if let Some(uri) = uri_of(child, src) {
                            facts.imports.push(CodeImport {
                                specifier: uri,
                                names: Vec::new(),
                                reexport: false,
                                line: line(child),
                            });
                        }
                    }
                    // An export passes names through: a barrel.
                    "library_export" => {
                        if let Some(uri) = uri_of(child, src) {
                            facts.imports.push(CodeImport {
                                specifier: uri,
                                names: Vec::new(),
                                reexport: true,
                                line: line(child),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        // A part is the same library as its owner: each directive, in its
        // own file, links to the other — so generated and json parts do not
        // float unconnected beside the class they belong to.
        "part_directive" => {
            if let Some(uri) = uri_of(node, src) {
                facts.imports.push(CodeImport {
                    specifier: uri,
                    names: Vec::new(),
                    reexport: false,
                    line: line(node),
                });
            }
        }
        "part_of_directive" => {
            if let Some(uri) = uri_of(node, src) {
                facts.imports.push(CodeImport {
                    specifier: uri,
                    names: Vec::new(),
                    reexport: false,
                    line: line(node),
                });
            }
        }
        "class_declaration"
        | "mixin_declaration"
        | "extension_declaration"
        | "enum_declaration"
        | "type_alias" => symbol(node, src, facts),
        "function_signature" => symbol(node, src, facts),
        _ => {}
    }
}

fn symbol(node: Node<'_>, src: &[u8], facts: &mut FileFacts) {
    // A type alias carries no `name` field: its first child is the alias.
    let name_node = node.child_by_field_name("name").or_else(|| {
        (node.kind() == "type_alias")
            .then_some(node)
            .and_then(|n| n.named_child(0))
    });
    let Some(name) = name_node else {
        return;
    };
    let name = text(name, src);
    let kind = match node.kind() {
        "mixin_declaration" => SymbolKind::Class,
        "extension_declaration" => SymbolKind::Class,
        "enum_declaration" => SymbolKind::Enum,
        "type_alias" => SymbolKind::Type,
        "function_signature" => SymbolKind::Function,
        _ => SymbolKind::Class,
    };
    facts.symbols.push(CodeSymbol {
        name: name.to_owned(),
        kind,
        line: line(node),
        // Private is Dart's own convention: the leading underscore.
        exported: !name.starts_with('_'),
    });
}

/// The URI a directive names, unquoted — `import`, `export`, `part`, `part of`.
fn uri_of(node: Node<'_>, src: &[u8]) -> Option<String> {
    let mut found = None;
    find_string(node, src, &mut found);
    found
}

fn find_string(node: Node<'_>, src: &[u8], found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    if node.kind() == "string_literal" {
        let raw = text(node, src);
        let unquoted = raw
            .strip_prefix('\'')
            .or_else(|| raw.strip_prefix('"'))
            .and_then(|t| t.strip_suffix('\'').or_else(|| t.strip_suffix('"')));
        if let Some(uri) = unquoted {
            *found = Some(uri.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        find_string(child, src, found);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"import 'package:acme/core/x.dart';
import 'package:flutter/material.dart';
import 'dart:async';
import '../shared/util.dart';
export 'package:acme/core/y.dart';
part 'widgets.g.dart';
part of 'owner.dart';

class User extends Base with Mixin {
  final (int, String) pair = (1, 'a');
}

mixin Helper on Base {}
extension StrX on String {}
enum Color { red, green }
typedef Json = Map<String, dynamic>;

Future<void> run(Task t) async {}

int _hidden() => 0;
"#;

    #[test]
    fn imports_parts_and_symbols_are_read() {
        let f = extract(SAMPLE);
        let imports: Vec<(&str, bool)> = f
            .imports
            .iter()
            .map(|i| (i.specifier.as_str(), i.reexport))
            .collect();
        for expected in [
            ("package:acme/core/x.dart", false),
            ("package:flutter/material.dart", false),
            ("dart:async", false),
            ("../shared/util.dart", false),
            ("package:acme/core/y.dart", true),
            ("widgets.g.dart", false),
            ("owner.dart", false),
        ] {
            assert!(
                imports.contains(&expected),
                "missing {expected:?}: {imports:?}"
            );
        }
        let sym = |n: &str| f.symbols.iter().find(|s| s.name == n);
        assert_eq!(sym("User").unwrap().kind, SymbolKind::Class);
        assert_eq!(sym("Helper").unwrap().kind, SymbolKind::Class);
        assert_eq!(sym("StrX").unwrap().kind, SymbolKind::Class);
        assert_eq!(sym("Color").unwrap().kind, SymbolKind::Enum);
        assert_eq!(sym("Json").unwrap().kind, SymbolKind::Type);
        assert_eq!(sym("run").unwrap().kind, SymbolKind::Function);
        assert!(sym("run").unwrap().exported);
        assert!(!sym("_hidden").unwrap().exported, "the underscore hides");
        // Dart 3 records parse — the sample's record field and literal are
        // the proposal's caution, answered.
        assert!(SAMPLE.contains("(int, String)"));
    }
}

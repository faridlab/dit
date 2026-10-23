//! Python extraction. Imports are read wherever they sit — function-local
//! ones break import cycles, `TYPE_CHECKING` ones are real dependencies for
//! blast radius — and a `from` import becomes one row per name, because each
//! name can resolve to a different file. The import's form is carried in the
//! specifier: `a.b.c` for `import a.b.c`, `a.b:C` for `from a.b import C`,
//! dots kept for relative forms.

use std::collections::HashMap;

use dit_model::{
    path_shaped, CodeCall, CodeConst, CodeImport, CodeRelation, CodeRoute, CodeString, CodeSymbol,
    FileFacts, RelationKind, SymbolKind,
};
use tree_sitter::{Node, Parser};

pub(crate) fn extract(text: &str) -> FileFacts {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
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
    let mut dunder_all: Option<Vec<String>> = None;
    for node in root.named_children(&mut cursor) {
        top_level(node, src, &mut facts, &mut dunder_all);
    }
    collect_imports(root, src, &mut facts.imports);
    facts.routes = routes(root, src);
    collect_calls(root, src, &mut facts.calls);
    collect_strings(root, src, &mut facts.strings);
    // `__all__` is the module's own word on what it exports; when it stands,
    // it replaces the underscore rule, and a name it lists is a re-export
    // even when imported.
    if let Some(all) = dunder_all {
        for symbol in &mut facts.symbols {
            symbol.exported = all.contains(&symbol.name);
        }
        for import in &mut facts.imports {
            import.reexport |= import.names.iter().any(|n| all.contains(n));
        }
    }
    facts
}

fn text<'a>(node: Node<'_>, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

fn line(node: Node<'_>) -> u32 {
    node.start_position().row as u32 + 1
}

/// Python is public by default; only a leading underscore keeps a name for
/// the module itself.
fn exported(name: &str) -> bool {
    !name.starts_with('_')
}

fn top_level(
    node: Node<'_>,
    src: &[u8],
    facts: &mut FileFacts,
    dunder_all: &mut Option<Vec<String>>,
) {
    // Decorators wrap the definition; what is defined is inside.
    if node.kind() == "decorated_definition" {
        if let Some(inner) = node.child_by_field_name("definition") {
            top_level(inner, src, facts, dunder_all);
        }
        return;
    }
    match node.kind() {
        "function_definition" => {
            if let Some(name) = name_of(node, src) {
                facts.symbols.push(CodeSymbol {
                    name: name.to_owned(),
                    kind: SymbolKind::Function,
                    line: line(node),
                    exported: exported(name),
                });
            }
        }
        "class_definition" => class(node, src, facts),
        "type_alias_statement" => {
            if let Some(left) = node.child_by_field_name("left") {
                let name = last_segment(text(left, src));
                facts.symbols.push(CodeSymbol {
                    name: name.to_owned(),
                    kind: SymbolKind::Type,
                    line: line(node),
                    exported: exported(name),
                });
            }
        }
        "expression_statement" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.kind() == "assignment" {
                    assignment(child, src, facts, dunder_all);
                }
            }
        }
        _ => {}
    }
}

fn name_of<'a>(node: Node<'_>, src: &'a [u8]) -> Option<&'a str> {
    node.child_by_field_name("name").map(|n| text(n, src))
}

fn last_segment(dotted: &str) -> &str {
    dotted.rsplit('.').next().unwrap_or(dotted)
}

/// `class C(Base, Mixin, metaclass=Meta)`: a Class by default, an Enum or an
/// Interface by the base it names; each plain base is an `Inherits` edge.
fn class(node: Node<'_>, src: &[u8], facts: &mut FileFacts) {
    let Some(name) = name_of(node, src) else {
        return;
    };
    let mut bases: Vec<String> = Vec::new();
    if let Some(supers) = node.child_by_field_name("superclasses") {
        let mut cursor = supers.walk();
        for base in supers.named_children(&mut cursor) {
            // `metaclass=` and friends configure the class; they are not
            // heritage.
            if base.kind() == "keyword_argument" {
                continue;
            }
            if base.kind() == "identifier" || base.kind() == "attribute" {
                bases.push(last_segment(text(base, src)).to_owned());
            }
        }
    }
    let kind = if bases.iter().any(|b| {
        matches!(
            b.as_str(),
            "Enum" | "IntEnum" | "StrEnum" | "IntFlag" | "Flag"
        )
    }) {
        SymbolKind::Enum
    } else if bases.iter().any(|b| b == "Protocol") {
        SymbolKind::Interface
    } else {
        SymbolKind::Class
    };
    facts.symbols.push(CodeSymbol {
        name: name.to_owned(),
        kind,
        line: line(node),
        exported: exported(name),
    });
    for base in bases {
        if base != "Enum"
            && base != "IntEnum"
            && base != "StrEnum"
            && base != "IntFlag"
            && base != "Flag"
            && base != "Protocol"
        {
            facts.relations.push(CodeRelation {
                from: name.to_owned(),
                to: base,
                kind: RelationKind::Inherits,
            });
        }
    }
}

/// A module-level assignment: a constant, a type alias, or `__all__`, the
/// module's own export list.
fn assignment(
    node: Node<'_>,
    src: &[u8],
    facts: &mut FileFacts,
    dunder_all: &mut Option<Vec<String>>,
) {
    let Some(left) = node.child_by_field_name("left") else {
        return;
    };
    if left.kind() != "identifier" {
        return;
    }
    let name = text(left, src);
    if name == "__all__" {
        if let Some(right) = node.child_by_field_name("right") {
            *dunder_all = string_list(right, src);
        }
        return;
    }
    let annotated_type = node
        .child_by_field_name("type")
        .map(|t| text(t, src).trim())
        .unwrap_or_default();
    let kind = if annotated_type == "TypeAlias" {
        SymbolKind::Type
    } else {
        SymbolKind::Const
    };
    facts.symbols.push(CodeSymbol {
        name: name.to_owned(),
        kind,
        line: line(node),
        exported: exported(name),
    });
    if let Some(value) = node
        .child_by_field_name("right")
        .and_then(|v| string_value(v, src))
    {
        facts.consts.push(CodeConst {
            name: name.to_owned(),
            value,
        });
    }
}

/// A list or tuple of string literals — the shape `__all__` takes.
fn string_list(node: Node<'_>, src: &[u8]) -> Option<Vec<String>> {
    if node.kind() != "list" && node.kind() != "tuple" {
        return None;
    }
    let mut cursor = node.walk();
    let mut out = Vec::new();
    for item in node.named_children(&mut cursor) {
        if item.kind() == "string" {
            out.push(string_value(item, src)?);
        } else {
            return None;
        }
    }
    Some(out)
}

/// Every import, anywhere in the tree — the two statements, and their forms.
/// `from __future__ import …` is its own node kind, so it needs no rule of
/// its own: nothing reads it.
fn collect_imports(node: Node<'_>, src: &[u8], out: &mut Vec<CodeImport>) {
    match node.kind() {
        "import_statement" => {
            let mut cursor = node.walk();
            for name in node.children_by_field_name("name", &mut cursor) {
                // `import a.b.c` / `import a.b.c as m`: the module as
                // written; the alias is local and names nothing.
                let dotted = match name.kind() {
                    "dotted_name" => text(name, src).to_owned(),
                    "aliased_import" => name
                        .child_by_field_name("name")
                        .map(|d| text(d, src).to_owned())
                        .unwrap_or_default(),
                    _ => continue,
                };
                if dotted.is_empty() {
                    continue;
                }
                out.push(CodeImport {
                    specifier: dotted,
                    names: Vec::new(),
                    reexport: false,
                    line: line(node),
                });
            }
        }
        "import_from_statement" => {
            let module_node = node.child_by_field_name("module_name");
            let Some(module) = module_node.map(|m| module_text(m, src)) else {
                return;
            };
            let mut cursor = node.walk();
            for name in node
                .named_children(&mut cursor)
                .filter(|c| Some(c.id()) != module_node.map(|m| m.id()))
            {
                match name.kind() {
                    "dotted_name" => {
                        let n = text(name, src);
                        out.push(CodeImport {
                            specifier: format!("{module}:{n}"),
                            names: vec![n.to_owned()],
                            reexport: false,
                            line: line(node),
                        });
                    }
                    // `from x import Y as E`: the alias is local, except in
                    // the explicit re-export form `Y as Y`.
                    "aliased_import" => {
                        let (Some(original), Some(alias)) = (
                            name.child_by_field_name("name"),
                            name.child_by_field_name("alias"),
                        ) else {
                            continue;
                        };
                        let original = text(original, src);
                        out.push(CodeImport {
                            specifier: format!("{module}:{original}"),
                            names: vec![original.to_owned()],
                            reexport: text(alias, src) == original,
                            line: line(node),
                        });
                    }
                    "wildcard_import" => {
                        out.push(CodeImport {
                            specifier: format!("{module}:*"),
                            names: vec!["*".to_owned()],
                            reexport: false,
                            line: line(node),
                        });
                    }
                    _ => {}
                }
            }
        }
        _ => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                collect_imports(child, src, out);
            }
        }
    }
}

/// The module half of a from-import: a dotted name, or a relative import
/// whose dots are kept (`.`, `..pkg.mod`).
fn module_text(node: Node<'_>, src: &[u8]) -> String {
    if node.kind() == "relative_import" {
        return text(node, src).to_owned();
    }
    text(node, src).to_owned()
}

/// The routes decorators declare (proposal M4): `@router.get("/users/{id}")`,
/// with the router's own `APIRouter(prefix=…)` in front. A prefix given where
/// the router is mounted (`include_router(…, prefix=…)`) lives in another
/// file and is a documented blind spot.
pub(crate) fn routes(root: Node<'_>, src: &[u8]) -> Vec<CodeRoute> {
    const VERBS: [&str; 7] = ["get", "post", "put", "delete", "patch", "options", "head"];
    // Each router this module declares, by variable name, with its prefix.
    let mut prefixes: HashMap<String, String> = HashMap::new();
    let mut cursor = root.walk();
    for statement in root.named_children(&mut cursor) {
        // A module-level statement is an `expression_statement` wrapping the
        // assignment itself.
        let assignment = statement
            .named_child(0)
            .filter(|c| c.kind() == "assignment");
        let Some(assignment) = assignment else {
            continue;
        };
        let (Some(name), Some(value)) = (
            assignment.child_by_field_name("left"),
            assignment.child_by_field_name("right"),
        ) else {
            continue;
        };
        if name.kind() != "identifier" {
            continue;
        }
        let call = value;
        let function = call
            .child_by_field_name("function")
            .filter(|f| text(*f, src) == "APIRouter");
        let Some(_function) = function else { continue };
        for arguments in call.child_by_field_name("arguments") {
            let mut args = arguments.walk();
            for argument in arguments.named_children(&mut args) {
                if argument.kind() != "keyword_argument" {
                    continue;
                }
                let (Some(key), Some(value)) = (
                    argument.child_by_field_name("name"),
                    argument.child_by_field_name("value"),
                ) else {
                    continue;
                };
                if text(key, src) == "prefix" && value.kind() == "string" {
                    if let Some(prefix) = string_value(value, src) {
                        prefixes.insert(
                            text(name, src).to_owned(),
                            prefix.trim_end_matches('/').to_owned(),
                        );
                    }
                }
            }
        }
    }
    // The decorators, anywhere in the file.
    let mut out = Vec::new();
    collect_routes(root, src, &prefixes, &mut out, &VERBS);
    out
}

fn collect_routes(
    node: Node<'_>,
    src: &[u8],
    prefixes: &HashMap<String, String>,
    out: &mut Vec<CodeRoute>,
    verbs: &[&str],
) {
    if node.kind() == "decorated_definition" {
        let mut cursor = node.walk();
        for decorator in node
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "decorator")
        {
            let Some(call) = decorator.named_child(0).filter(|c| c.kind() == "call") else {
                continue;
            };
            let Some(function) = call.child_by_field_name("function") else {
                continue;
            };
            if function.kind() != "attribute" {
                continue;
            }
            let (Some(object), Some(verb)) = (
                function.child_by_field_name("object"),
                function.child_by_field_name("attribute"),
            ) else {
                continue;
            };
            if object.kind() != "identifier" || !verbs.contains(&text(verb, src)) {
                continue;
            }
            let Some(arguments) = call.child_by_field_name("arguments") else {
                continue;
            };
            let mut args = arguments.walk();
            let Some(path) = arguments
                .named_children(&mut args)
                .find(|a| a.kind() == "string")
                .and_then(|a| string_value(a, src))
            else {
                continue;
            };
            let prefix = prefixes
                .get(text(object, src))
                .map(String::as_str)
                .unwrap_or_default();
            out.push(CodeRoute {
                verb: text(verb, src).to_owned(),
                path: format!("{prefix}{path}"),
                line: line(decorator),
            });
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_routes(child, src, prefixes, out, verbs);
    }
}

fn collect_calls(node: Node<'_>, src: &[u8], out: &mut Vec<CodeCall>) {
    if node.kind() == "call" {
        if let Some(function) = node.child_by_field_name("function") {
            if let Some(name) = callee_name(function, src) {
                out.push(CodeCall {
                    callee: name,
                    line: line(node),
                });
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_calls(child, src, out);
    }
}

/// `helper` → `helper`; `obj.method` → `obj.method`; deeper chains keep
/// their last two segments (`a.b.c` → `b.c`).
fn callee_name(node: Node<'_>, src: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" => Some(text(node, src).to_owned()),
        "attribute" => {
            let attribute = node.child_by_field_name("attribute")?;
            let object = node.child_by_field_name("object")?;
            let last = match object.kind() {
                "identifier" => text(object, src).to_owned(),
                "attribute" => object
                    .child_by_field_name("attribute")
                    .map(|a| text(a, src).to_owned())
                    .unwrap_or_default(),
                _ => return None,
            };
            if last.is_empty() {
                return None;
            }
            Some(format!("{last}.{}", text(attribute, src)))
        }
        _ => None,
    }
}

fn collect_strings(node: Node<'_>, src: &[u8], out: &mut Vec<CodeString>) {
    if node.kind() == "string" {
        if let Some(t) = string_value(node, src).filter(|t| path_shaped(t)) {
            out.push(CodeString {
                text: t,
                line: line(node),
            });
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_strings(child, src, out);
    }
}

/// A string's value with f-string interpolations rewritten: `{name}` (a
/// plain or dotted identifier) becomes `${name}`, any other expression
/// `${}` — the rule the other extractors share, so a constant can be put
/// back at query time.
fn string_value(node: Node<'_>, src: &[u8]) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let mut cursor = node.walk();
    let parts: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
    let mut out = String::new();
    for child in parts {
        match child.kind() {
            "string_content" => out.push_str(text(child, src)),
            "interpolation" => {
                let mut inner = child.walk();
                let expr = child
                    .named_children(&mut inner)
                    .next()
                    .map(|e| text(e, src).trim().to_owned())
                    .unwrap_or_default();
                let plain = !expr.is_empty()
                    && expr
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphabetic() || c == '_')
                    && expr
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
                let placeholder = if plain {
                    format!("${{{expr}}}")
                } else {
                    "${}".to_owned()
                };
                out.push_str(&placeholder);
            }
            _ => {}
        }
    }
    Some(out)
}

/// Python `__init__.py` re-exports every from-import: mark them, so `users`
/// follows a package's barrel. Applied for the path, not in `extract`,
/// because the same blob cached under another name is not an `__init__`.
pub fn note_init_reexports(facts: &mut FileFacts) {
    for import in &mut facts.imports {
        import.reexport |= import.specifier.contains(':');
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"from __future__ import annotations

import os
import numpy as np
from acme.domain import model, logic
from acme.service.gate import run_gate as gate, check
from acme.types import Y as Y
from . import helpers
from ..pkg.mod import Thing
from acme.types import *

BASE = "api/v1/users"
PATH = f"{BASE}/items/{item_id}"

type UserId = int
X: TypeAlias = int

class User(Base, metaclass=Meta):
    pass

class Color(str, Enum):
    RED = "ok"

class Repo(Protocol):
    def load(self): ...

def make(x):
    def inner():
        import json
        from typing import TYPE_CHECKING
        if TYPE_CHECKING:
            from acme.models import Account
        return json.loads(x)
    user = User(x)
    return inner()

async def fetch(client):
    return await client.get("api/v1/users")

def _hidden():
    pass

__all__ = ["make", "User"]
"#;

    #[test]
    fn imports_are_read_in_their_forms_wherever_they_sit() {
        let f = extract(SAMPLE);
        let imports: Vec<(&str, &[String], bool)> = f
            .imports
            .iter()
            .map(|i| (i.specifier.as_str(), i.names.as_slice(), i.reexport))
            .collect();
        for expected in [
            ("os", &[][..], false),
            ("numpy", &[][..], false),
            ("acme.domain:model", &["model".to_owned()][..], false),
            ("acme.domain:logic", &["logic".to_owned()][..], false),
            (
                "acme.service.gate:run_gate",
                &["run_gate".to_owned()][..],
                false,
            ),
            ("acme.service.gate:check", &["check".to_owned()][..], false),
            ("acme.types:Y", &["Y".to_owned()][..], true),
            (".:helpers", &["helpers".to_owned()][..], false),
            ("..pkg.mod:Thing", &["Thing".to_owned()][..], false),
            ("acme.types:*", &["*".to_owned()][..], false),
            ("json", &[][..], false),
            (
                "typing:TYPE_CHECKING",
                &["TYPE_CHECKING".to_owned()][..],
                false,
            ),
            ("acme.models:Account", &["Account".to_owned()][..], false),
        ] {
            assert!(
                imports
                    .iter()
                    .any(|(s, n, r)| *s == expected.0 && *n == expected.1 && *r == expected.2),
                "missing {expected:?} in {imports:?}"
            );
        }
        assert!(
            !imports.iter().any(|(s, ..)| s.contains("annotations")),
            "__future__ is not an import: {imports:?}"
        );
    }

    #[test]
    fn symbols_kinds_and_dunder_all_are_read() {
        let f = extract(SAMPLE);
        let sym = |n: &str| f.symbols.iter().find(|s| s.name == n);
        assert_eq!(sym("make").unwrap().kind, SymbolKind::Function);
        assert_eq!(sym("User").unwrap().kind, SymbolKind::Class);
        assert_eq!(sym("Color").unwrap().kind, SymbolKind::Enum);
        assert_eq!(sym("Repo").unwrap().kind, SymbolKind::Interface);
        assert_eq!(sym("X").unwrap().kind, SymbolKind::Type);
        assert_eq!(sym("UserId").unwrap().kind, SymbolKind::Type);
        assert_eq!(sym("BASE").unwrap().kind, SymbolKind::Const);
        // `__all__` replaces the underscore rule: what it lists is exported,
        // and what it leaves out is not, underscore or no.
        assert!(sym("make").unwrap().exported);
        assert!(!sym("fetch").unwrap().exported, "not in __all__");
        assert!(!sym("_hidden").unwrap().exported);
        // A name listed in `__all__` and imported is a re-export.
        assert!(
            f.imports
                .iter()
                .any(|i| i.specifier == "acme.types:Y" && i.reexport),
            "the explicit re-export form"
        );
    }

    #[test]
    fn heritage_calls_strings_and_consts_are_read() {
        let f = extract(SAMPLE);
        let rel: Vec<(&str, &str)> = f
            .relations
            .iter()
            .map(|r| (r.from.as_str(), r.to.as_str()))
            .collect();
        assert_eq!(rel, [("User", "Base"), ("Color", "str")], "{rel:?}");
        let calls: Vec<&str> = f.calls.iter().map(|c| c.callee.as_str()).collect();
        for c in ["inner", "json.loads", "client.get"] {
            assert!(calls.contains(&c), "missing call {c}: {calls:?}");
        }
        assert!(calls.contains(&"User"), "a constructor is a call");
        let strings: Vec<&str> = f.strings.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            strings,
            ["api/v1/users", "${BASE}/items/${item_id}", "api/v1/users"],
            "{strings:?}"
        );
        assert_eq!(
            f.consts,
            [
                CodeConst {
                    name: "BASE".into(),
                    value: "api/v1/users".into()
                },
                CodeConst {
                    name: "PATH".into(),
                    value: "${BASE}/items/${item_id}".into()
                },
            ],
            "a module-level string — an f-string whole — is a constant; `int` is not"
        );
    }

    #[test]
    #[test]
    fn decorator_routes_are_declared_with_their_prefixes() {
        let f = extract(
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/api/v1/jobs\")\n\n@router.get(\"/{job_id}/assets\")\ndef list_assets(job_id: str):\n    pass\n\n@bare.post(\"/raise-422\")\ndef raise_422():\n    pass\n",
        );
        assert_eq!(
            f.routes,
            [
                CodeRoute {
                    verb: "get".into(),
                    path: "/api/v1/jobs/{job_id}/assets".into(),
                    line: 5
                },
                CodeRoute {
                    verb: "post".into(),
                    path: "/raise-422".into(),
                    line: 9
                },
            ]
        );
    }

    #[test]
    fn an_f_string_expression_becomes_an_empty_placeholder() {
        let f = extract("u = client.get(f\"{BASE}/x/{a + b}\")\n");
        let strings: Vec<&str> = f.strings.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(strings, ["${BASE}/x/${}"], "{strings:?}");
    }

    #[test]
    fn init_files_reexport_their_from_imports_for_the_path() {
        let mut f = extract("from .models import User\nimport os\n");
        assert!(!f.imports[0].reexport);
        note_init_reexports(&mut f);
        assert!(f.imports[0].reexport, "a from-import in __init__.py");
        assert!(!f.imports[1].reexport, "a plain import is not a re-export");
    }
}

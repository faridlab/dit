//! Import resolution: a specifier as written, to the file it names in the
//! same code root — or `External` for a package, or `Unresolved` when the
//! extractor cannot tell. Never a guess.

use std::collections::{HashMap, HashSet};

use dit_model::CodeLang;

/// Where an import leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    File(String),
    /// A package or crate outside this code root (`react`, `std`).
    External,
    /// Looks local but names no file here.
    Unresolved,
    /// A Kotlin wildcard import of a package in this root: it names every
    /// file of the package, and which of them it uses is read from the
    /// importer's calls, not from the import.
    Package,
}

/// What Kotlin resolution needs: imports name declarations, not files.
#[derive(Debug, Default)]
pub struct KotlinIndex {
    /// Fully qualified top-level declaration → the file declaring it.
    pub decls: HashMap<String, String>,
    /// Every package declared in the root.
    packages: HashSet<String>,
    /// The first two segments of each package — the reverse-domain prefix
    /// a project owns, which tells an unresolved import from a library.
    prefixes: HashSet<String>,
}

impl KotlinIndex {
    pub fn add_package(&mut self, package: &str) {
        if self.packages.insert(package.to_owned()) {
            self.prefixes.insert(prefix(package));
        }
    }

    pub fn add_decl(&mut self, package: &str, name: &str, path: &str) {
        self.add_package(package);
        self.decls
            .entry(format!("{package}.{name}"))
            .or_insert_with(|| path.to_owned());
    }

    fn is_internal(&self, qualified: &str) -> bool {
        self.prefixes.contains(&prefix(qualified))
    }
}

fn prefix(qualified: &str) -> String {
    qualified
        .splitn(3, '.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".")
}

/// The files of one code root, and its TypeScript path aliases.
#[derive(Debug)]
pub struct RootIndex<'a> {
    pub files: &'a HashSet<String>,
    /// `(pattern, target)` from `tsconfig.json` `paths`, e.g. `("@/*", "src/*")`.
    pub aliases: &'a [(String, String)],
    pub kotlin: &'a KotlinIndex,
    /// The directories Python imports resolve under, as prefixes (`""` is
    /// the code root itself), in order.
    pub python_roots: &'a [String],
    /// First segments of installed dependencies (from `requirements*.txt`,
    /// `pyproject.toml`): never resolved locally, even when a local folder
    /// shares the name.
    pub python_external: &'a HashSet<String>,
    /// The name in `pubspec.yaml` — `package:<name>/x.dart` resolves to
    /// `lib/x.dart` only for the workspace's own package. Empty when the
    /// root is not a Dart package.
    pub dart_package: &'a str,
}

/// Resolve one specifier written in `from`.
pub fn resolve(lang: CodeLang, from: &str, specifier: &str, root: &RootIndex<'_>) -> Resolved {
    match lang {
        CodeLang::TypeScript | CodeLang::Tsx => resolve_ts(from, specifier, root),
        CodeLang::Rust => resolve_rust(from, specifier, root),
        CodeLang::Kotlin => resolve_kotlin(specifier, root.kotlin),
        CodeLang::Python => resolve_python(from, specifier, root),
        CodeLang::Dart => resolve_dart(from, specifier, root),
    }
}

/// `a.b.C` → the file declaring `C` in package `a.b`; `a.b.C.Inner` or
/// `a.b.C.member` → the file declaring `C`; `a.b.*` → the package.
fn resolve_kotlin(spec: &str, k: &KotlinIndex) -> Resolved {
    if let Some(pkg) = spec.strip_suffix(".*") {
        if k.packages.contains(pkg) {
            return Resolved::Package;
        }
        if let Some(file) = k.decls.get(pkg) {
            return Resolved::File(file.clone());
        }
    } else {
        let mut candidate = spec;
        loop {
            if let Some(file) = k.decls.get(candidate) {
                return Resolved::File(file.clone());
            }
            match candidate.rsplit_once('.') {
                Some((parent, _)) => candidate = parent,
                None => break,
            }
        }
    }
    if k.is_internal(spec) {
        Resolved::Unresolved
    } else {
        Resolved::External
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// Dart resolution (proposal M5): `package:<name>/x.dart` is the
/// workspace's own package when `name` is the pubspec name — `lib/x.dart` —
/// and an external one otherwise; `dart:` is the standard library; anything
/// else is relative to the importing file.
fn resolve_dart(from: &str, specifier: &str, root: &RootIndex<'_>) -> Resolved {
    if let Some(rest) = specifier.strip_prefix("package:") {
        let Some((package, path)) = rest.split_once('/') else {
            return Resolved::External;
        };
        if !root.dart_package.is_empty() && package == root.dart_package {
            let stem = format!("lib/{path}");
            return root
                .files
                .contains(&stem)
                .then(|| Resolved::File(stem))
                .unwrap_or(Resolved::Unresolved);
        }
        return Resolved::External;
    }
    if specifier.starts_with("dart:") {
        return Resolved::External;
    }
    // Everything without a scheme is a relative URI — Dart allows the
    // leading `./` to be omitted, as `part 'main.g.dart'` always does.
    let stem = normalise(parent(from), specifier);
    stem.and_then(|stem| root.files.contains(&stem).then_some(stem))
        .map_or(Resolved::Unresolved, Resolved::File)
}

/// Python resolution, strict like the interpreter: no dropping segments, no
/// guessing. The import's form is carried in the specifier — `a.b.c` for
/// `import a.b.c`, `a.b:C` for `from a.b import C`, leading dots kept for
/// relative forms — because the two forms resolve differently.
fn resolve_python(from: &str, specifier: &str, root: &RootIndex<'_>) -> Resolved {
    let (module, name) = match specifier.split_once(':') {
        Some((m, n)) => (m, Some(n)),
        None => (specifier, None),
    };
    let dots = module.chars().take_while(|c| *c == '.').count();
    let body = &module[dots..];
    if dots > 0 {
        // One dot is the importing file's own directory, each extra climbs
        // one; past the top of the repository is past every code root.
        let mut dir = parent(from).to_owned();
        for _ in 1..dots {
            match dir.rsplit_once('/') {
                Some((up, _)) => dir = up.to_owned(),
                None => return Resolved::Unresolved,
            }
        }
        return resolve_under(&dir, body, name, root).unwrap_or(Resolved::Unresolved);
    }
    // A listed dependency never resolves locally, even when a local folder
    // shares its name — it is checked before the roots, not after.
    let head = body.split('.').next().unwrap_or_default();
    if root.python_external.contains(head) {
        return Resolved::External;
    }
    for prefix in root.python_roots {
        if let Some(found) = resolve_under(prefix, body, name, root) {
            return found;
        }
    }
    // Nothing under any root: a local first segment that names nothing is
    // unresolved; anything else is an unlisted package.
    let local = root.python_roots.iter().any(|prefix| {
        let head_path = if prefix.is_empty() {
            head.to_owned()
        } else {
            format!("{prefix}/{head}")
        };
        python_module_file(&head_path, root.files).is_some()
            || namespace_dir(&head_path, root.files)
    });
    if local {
        Resolved::Unresolved
    } else {
        Resolved::External
    }
}

/// Resolve one import form under one directory: `M(x)` — the module file —
/// first, then for a from-import the module of the name taken, then the
/// module's own file, then a namespace package exactly.
fn resolve_under(
    dir: &str,
    body: &str,
    name: Option<&str>,
    root: &RootIndex<'_>,
) -> Option<Resolved> {
    let files = root.files;
    let dotted = if body.is_empty() {
        dir.to_owned()
    } else if dir.is_empty() {
        body.replace('.', "/")
    } else {
        format!("{dir}/{}", body.replace('.', "/"))
    };
    match name {
        // `import a.b.c` and `from a.b import *`: the module, or the package.
        None | Some("*") => python_module_file(&dotted, files)
            .map(Resolved::File)
            .or_else(|| namespace_dir(&dotted, files).then_some(Resolved::Package)),
        // `from a.b import C`: a submodule first, then a name inside the
        // module — the one order that differs from CPython, and only when an
        // `__init__.py` binds a name that is also a submodule. A namespace
        // directory alone names nothing.
        Some(n) => {
            let full = if dotted.is_empty() {
                n.to_owned()
            } else {
                format!("{dotted}/{n}")
            };
            python_module_file(&full, files)
                .map(Resolved::File)
                .or_else(|| python_module_file(&dotted, files).map(Resolved::File))
                .or_else(|| namespace_dir(&full, files).then_some(Resolved::Package))
        }
    }
}

/// `M(x)`: the module file for a repository-relative path — `x.py`, `x.pyi`
/// or `x/__init__.py`, taking `.py` when both stubs exist.
fn python_module_file(path: &str, files: &HashSet<String>) -> Option<String> {
    [
        format!("{path}.py"),
        format!("{path}.pyi"),
        format!("{path}/__init__.py"),
    ]
    .into_iter()
    .find(|candidate| files.contains(candidate))
}

/// `N(x)`: a namespace package directory — code somewhere under it, and no
/// `__init__.py` of its own (PEP 420), so it holds modules, not names.
fn namespace_dir(path: &str, files: &HashSet<String>) -> bool {
    if path.is_empty() {
        return false;
    }
    let prefix = format!("{path}/");
    files.iter().any(|f| f.starts_with(&prefix)) && !files.contains(&format!("{prefix}__init__.py"))
}

/// Join and normalise `a/b/../c` → `a/c`; `None` when it climbs out of the root.
fn normalise(base: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

const TS_EXTS: [&str; 7] = [".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mts", ".mjs"];

fn ts_candidates(stem: &str, files: &HashSet<String>) -> Option<String> {
    if files.contains(stem) {
        return Some(stem.to_owned());
    }
    // `./client.js` written for a `client.ts` source (ESM-style specifiers).
    for js in [".js", ".jsx", ".mjs"] {
        if let Some(base) = stem.strip_suffix(js) {
            for ext in [".ts", ".tsx", ".mts"] {
                let c = format!("{base}{ext}");
                if files.contains(&c) {
                    return Some(c);
                }
            }
        }
    }
    for ext in TS_EXTS {
        let c = format!("{stem}{ext}");
        if files.contains(&c) {
            return Some(c);
        }
    }
    for ext in TS_EXTS {
        let c = format!("{stem}/index{ext}");
        if files.contains(&c) {
            return Some(c);
        }
    }
    None
}

fn resolve_ts(from: &str, spec: &str, root: &RootIndex<'_>) -> Resolved {
    if spec.starts_with('.') {
        return normalise(parent(from), spec)
            .and_then(|stem| ts_candidates(&stem, root.files))
            .map_or(Resolved::Unresolved, Resolved::File);
    }
    for (pattern, target) in root.aliases {
        let hit = match (pattern.strip_suffix('*'), target.strip_suffix('*')) {
            (Some(pre), Some(tpre)) => spec.strip_prefix(pre).map(|rest| format!("{tpre}{rest}")),
            _ if spec == pattern => Some(target.clone()),
            _ => None,
        };
        if let Some(stem) = hit {
            return normalise("", &stem)
                .and_then(|stem| ts_candidates(&stem, root.files))
                .map_or(Resolved::Unresolved, Resolved::File);
        }
    }
    Resolved::External
}

/// The directory a Rust file's child modules live in: `lib.rs`, `main.rs`
/// and `mod.rs` own their directory; `x.rs` owns `x/`.
fn module_dir(file: &str) -> String {
    let (dir, name) = file.rsplit_once('/').unwrap_or(("", file));
    match name {
        "lib.rs" | "main.rs" | "mod.rs" => dir.to_owned(),
        other => {
            let stem = other.strip_suffix(".rs").unwrap_or(other);
            if dir.is_empty() {
                stem.to_owned()
            } else {
                format!("{dir}/{stem}")
            }
        }
    }
}

/// The file that defines the module a directory stands for.
fn module_file(dir: &str, files: &HashSet<String>) -> Option<String> {
    for c in [
        format!("{dir}/lib.rs"),
        format!("{dir}/main.rs"),
        format!("{dir}/mod.rs"),
    ] {
        if files.contains(&c) {
            return Some(c);
        }
    }
    let c = format!("{dir}.rs");
    files.contains(&c).then_some(c)
}

/// `crates/dit-core/src/…` → `crates/dit-core/src`: the nearest `src` above
/// holding a crate root.
fn crate_src(from: &str, files: &HashSet<String>) -> Option<String> {
    let mut dir = parent(from);
    loop {
        if dir.ends_with("src") || dir == "src" {
            let lib = format!("{dir}/lib.rs");
            let main = format!("{dir}/main.rs");
            if files.contains(&lib) || files.contains(&main) {
                return Some(dir.to_owned());
            }
        }
        if dir.is_empty() {
            return None;
        }
        dir = parent(dir);
    }
}

/// The `src` of a sibling crate named `ident` (`dit_model` → `…/dit-model/src`).
fn sibling_crate(ident: &str, files: &HashSet<String>) -> Option<String> {
    files
        .iter()
        .filter_map(|f| f.strip_suffix("/src/lib.rs"))
        .find(|dir| {
            dir.rsplit('/')
                .next()
                .is_some_and(|n| n.replace('-', "_") == ident)
        })
        .map(|dir| format!("{dir}/src"))
}

fn resolve_rust(from: &str, spec: &str, root: &RootIndex<'_>) -> Resolved {
    let files = root.files;
    let mut segs: Vec<&str> = spec.split("::").filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return Resolved::Unresolved;
    }
    // The directory the remaining segments are resolved under, and the file
    // that module itself is defined in.
    let (mut dir, mut file) = match segs[0] {
        "crate" => {
            let Some(src) = crate_src(from, files) else {
                return Resolved::Unresolved;
            };
            let f = module_file(&src, files);
            (src, f)
        }
        "self" => (module_dir(from), Some(from.to_owned())),
        "super" => {
            let here = module_dir(from);
            let up = parent(&here).to_owned();
            let f = module_file(&up, files);
            (up, f)
        }
        ident => match sibling_crate(ident, files) {
            Some(src) => {
                let f = module_file(&src, files);
                (src, f)
            }
            None => return Resolved::External,
        },
    };
    segs.remove(0);
    for seg in segs {
        if seg == "super" {
            dir = parent(&dir).to_owned();
            file = module_file(&dir, files);
            continue;
        }
        let next = format!("{dir}/{seg}");
        match module_file(&next, files) {
            Some(f) => {
                dir = next;
                file = Some(f);
            }
            // Not a module: an item inside the module reached so far.
            None => break,
        }
    }
    file.map_or(Resolved::Unresolved, Resolved::File)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn typescript_relative_alias_index_and_packages() {
        let files = set(&[
            "src/crud/hooks.ts",
            "src/crud/RecordSurface.tsx",
            "src/desks/people/views.tsx",
            "src/desks/people/verbs/index.ts",
            "src/lib/api/client.ts",
        ]);
        let aliases = vec![("@/*".to_owned(), "src/*".to_owned())];
        let root = RootIndex {
            files: &files,
            aliases: &aliases,
            kotlin: &KotlinIndex::default(),
            python_roots: &[],
            python_external: &HashSet::new(),
            dart_package: "",
        };
        let from = "src/desks/people/PayrollRunsPage.tsx";
        let r = |spec: &str| resolve(CodeLang::Tsx, from, spec, &root);
        assert_eq!(
            r("./views"),
            Resolved::File("src/desks/people/views.tsx".into())
        );
        assert_eq!(
            r("./verbs"),
            Resolved::File("src/desks/people/verbs/index.ts".into())
        );
        assert_eq!(
            r("../../crud/hooks"),
            Resolved::File("src/crud/hooks.ts".into())
        );
        assert_eq!(
            r("@/crud/RecordSurface"),
            Resolved::File("src/crud/RecordSurface.tsx".into())
        );
        assert_eq!(
            r("@/lib/api/client.js"),
            Resolved::File("src/lib/api/client.ts".into())
        );
        assert_eq!(r("react"), Resolved::External);
        assert_eq!(r("@mantine/core"), Resolved::External);
        assert_eq!(r("./missing"), Resolved::Unresolved);
        assert_eq!(r("@/nowhere"), Resolved::Unresolved);
    }

    #[test]
    fn rust_crate_self_super_modules_and_sibling_crates() {
        let files = set(&[
            "crates/dit-core/src/lib.rs",
            "crates/dit-core/src/agent.rs",
            "crates/dit-core/src/morse.rs",
            "crates/dit-core/src/flow/mod.rs",
            "crates/dit-core/src/flow/board.rs",
            "crates/dit-model/src/lib.rs",
            "crates/dit-model/src/code.rs",
        ]);
        let root = RootIndex {
            files: &files,
            aliases: &[],
            kotlin: &KotlinIndex::default(),
            python_roots: &[],
            python_external: &HashSet::new(),
            dart_package: "",
        };
        let lib = "crates/dit-core/src/lib.rs";
        let r = |from: &str, spec: &str| resolve(CodeLang::Rust, from, spec, &root);
        assert_eq!(
            r(lib, "self::agent"),
            Resolved::File("crates/dit-core/src/agent.rs".into())
        );
        assert_eq!(
            r(lib, "self::flow"),
            Resolved::File("crates/dit-core/src/flow/mod.rs".into())
        );
        assert_eq!(
            r(lib, "crate::morse"),
            Resolved::File("crates/dit-core/src/morse.rs".into())
        );
        // An item path resolves to the module that holds the item.
        assert_eq!(
            r(lib, "crate::flow::board::Board"),
            Resolved::File("crates/dit-core/src/flow/board.rs".into())
        );
        assert_eq!(
            r("crates/dit-core/src/flow/board.rs", "super"),
            Resolved::File("crates/dit-core/src/flow/mod.rs".into())
        );
        assert_eq!(
            r("crates/dit-core/src/flow/mod.rs", "self::board"),
            Resolved::File("crates/dit-core/src/flow/board.rs".into())
        );
        assert_eq!(
            r(lib, "dit_model"),
            Resolved::File("crates/dit-model/src/lib.rs".into())
        );
        assert_eq!(
            r(lib, "dit_model::code"),
            Resolved::File("crates/dit-model/src/code.rs".into())
        );
        assert_eq!(r(lib, "std::path"), Resolved::External);
        assert_eq!(
            r(lib, "crate::nowhere::deep"),
            Resolved::File("crates/dit-core/src/lib.rs".into())
        );
    }

    #[test]
    fn python_resolves_strictly_under_its_roots() {
        let files = set(&[
            "api/router.py",
            // a regular package: an __init__ and modules beside it
            "pkg/__init__.py",
            "pkg/mod.py",
            "pkg/other.py",
            // a namespace tree: no __init__ anywhere (PEP 420)
            "ns/sub/thing.py",
            "ns/other/deep.py",
            // a second source root, like a tests/ tree
            "testing/tests/common_utils_test.py",
            // a local folder named like an installed package
            "airbyte/pipelines/main.py",
            "acme/domain/model.py",
            "acme/domain/logic.py",
        ]);
        let roots = vec!["".to_owned(), "testing".to_owned()];
        let mut external = HashSet::new();
        external.insert("airbyte".to_owned());
        let root = RootIndex {
            files: &files,
            aliases: &[],
            kotlin: &KotlinIndex::default(),
            python_roots: &roots,
            python_external: &external,
            dart_package: "",
        };
        let r = |from: &str, spec: &str| resolve(CodeLang::Python, from, spec, &root);

        // The import form: a module file, a namespace package exactly, an
        // installed dependency — never a shorter prefix of what was written.
        assert_eq!(
            r("api/router.py", "acme.domain.model"),
            Resolved::File("acme/domain/model.py".into())
        );
        assert_eq!(
            r("api/router.py", "ns.sub"),
            Resolved::Package,
            "a namespace directory is a package"
        );
        assert_eq!(
            r("api/router.py", "ns.sub.thing"),
            Resolved::File("ns/sub/thing.py".into())
        );
        assert_eq!(r("api/router.py", "os"), Resolved::External);
        assert_eq!(
            r("api/router.py", "acme.domain.model.typo.X"),
            Resolved::Unresolved,
            "no dropping segments to find something"
        );
        assert_eq!(
            r("api/router.py", "airbyte"),
            Resolved::External,
            "a listed dependency wins over a local folder of the same name"
        );

        // The from form: a submodule first, then a name inside the module.
        assert_eq!(
            r("api/router.py", "acme.domain:model"),
            Resolved::File("acme/domain/model.py".into()),
            "a submodule"
        );
        assert_eq!(
            r("api/router.py", "acme.domain.model:Thing"),
            Resolved::File("acme/domain/model.py".into()),
            "a name inside that module"
        );
        assert_eq!(
            r("api/router.py", "pkg:mod"),
            Resolved::File("pkg/mod.py".into())
        );
        assert_eq!(
            r("api/router.py", "ns:name"),
            Resolved::Unresolved,
            "a namespace package holds no names"
        );
        assert_eq!(
            r("api/router.py", "ns:sub"),
            Resolved::Package,
            "from a import b, where b is a namespace directory"
        );
        assert_eq!(
            r("api/router.py", "acme.domain:*"),
            Resolved::Package,
            "a star from a namespace package"
        );

        // Relative forms: one dot is the importing file's directory, each
        // extra dot climbs one, past the top is unresolved.
        assert_eq!(
            r("pkg/mod.py", ".:other"),
            Resolved::File("pkg/other.py".into())
        );
        assert_eq!(
            r("ns/other/deep.py", "..sub.thing:X"),
            Resolved::File("ns/sub/thing.py".into())
        );
        assert_eq!(r("pkg/mod.py", "...far:X"), Resolved::Unresolved);

        // A second root: tests import their own helpers under it.
        assert_eq!(
            r(
                "testing/tests/common_utils_test.py",
                "tests.common_utils_test"
            ),
            Resolved::File("testing/tests/common_utils_test.py".into())
        );
    }

    #[test]
    fn python_resolves_under_a_src_root() {
        let files = set(&["src/app/main.py", "src/app/svc.py"]);
        let roots = vec!["src".to_owned()];
        let root = RootIndex {
            files: &files,
            aliases: &[],
            kotlin: &KotlinIndex::default(),
            python_roots: &roots,
            python_external: &HashSet::new(),
            dart_package: "",
        };
        let r = |spec: &str| resolve(CodeLang::Python, "src/app/main.py", spec, &root);
        assert_eq!(r("app.main"), Resolved::File("src/app/main.py".into()));
        assert_eq!(r("app"), Resolved::Package);
        assert_eq!(r("app.svc:run"), Resolved::File("src/app/svc.py".into()));
        assert_eq!(r("flask"), Resolved::External);
        assert_eq!(r("app.gone"), Resolved::Unresolved, "the head is local");
    }

    #[test]
    fn dart_resolves_package_relative_and_standard_library() {
        let files = set(&["lib/core/x.dart", "lib/main.dart", "lib/widgets.g.dart"]);
        let package = "acme".to_owned();
        let root = RootIndex {
            files: &files,
            aliases: &[],
            kotlin: &KotlinIndex::default(),
            python_roots: &[],
            python_external: &HashSet::new(),
            dart_package: &package,
        };
        let r = |spec: &str| resolve(CodeLang::Dart, "lib/main.dart", spec, &root);
        assert_eq!(
            r("package:acme/core/x.dart"),
            Resolved::File("lib/core/x.dart".into())
        );
        assert_eq!(r("package:acme/gone.dart"), Resolved::Unresolved);
        assert_eq!(r("package:flutter/material.dart"), Resolved::External);
        assert_eq!(r("dart:async"), Resolved::External);
        assert_eq!(r("./core/x.dart"), Resolved::File("lib/core/x.dart".into()));
    }

    #[test]
    fn kotlin_imports_resolve_by_declaration() {
        let files = HashSet::new();
        let mut k = KotlinIndex::default();
        k.add_package("com.acme.ui");
        k.add_decl("com.acme.data", "Repo", "src/data/Repo.kt");
        let root = RootIndex {
            files: &files,
            aliases: &[],
            kotlin: &k,
            python_roots: &[],
            python_external: &HashSet::new(),
            dart_package: "",
        };
        let r = |s: &str| resolve(CodeLang::Kotlin, "src/ui/A.kt", s, &root);
        assert_eq!(
            r("com.acme.data.Repo"),
            Resolved::File("src/data/Repo.kt".into())
        );
        assert_eq!(
            r("com.acme.data.Repo.Companion"),
            Resolved::File("src/data/Repo.kt".into())
        );
        assert_eq!(r("com.acme.data.*"), Resolved::Package);
        assert_eq!(r("com.acme.data.Gone"), Resolved::Unresolved);
        assert_eq!(r("kotlinx.coroutines.launch"), Resolved::External);
    }
}

//! Fails when an item of a non-test trait implementation has no doc comment.
//!
//! `missing_docs` and `clippy::missing_docs_in_private_items` skip the items of `impl Trait for T`
//! blocks; this lint closes that gap. It walks each crate's module tree from `src/lib.rs` and
//! `src/main.rs`, so `tests/`, benches and examples are out of scope, and it skips every item
//! whose `cfg` is false in a build without `test` and without the `test-utils` feature.
//!
//! Usage: `doc-lint [REPO_ROOT]`, checking the crates under `REPO_ROOT/{bin,crates}/*`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use syn::{Attribute, Expr, ExprLit, ImplItem, Item, Lit, Meta, Token, punctuated::Punctuated};

/// One undocumented trait implementation item.
#[derive(Debug, PartialEq, Eq)]
struct Finding {
    /// Source file holding the item.
    file: PathBuf,
    /// One-based line of the item's name.
    line: usize,
    /// `Trait::item`, naming the trait by its last path segment.
    name: String,
}

/// Lints every crate under the repository root given as the first argument (default `.`).
fn main() -> ExitCode {
    let root = std::env::args_os().nth(1).map_or_else(|| PathBuf::from("."), PathBuf::from);
    let mut findings = Vec::new();
    let mut errors = Vec::new();
    for crate_root in crate_roots(&root) {
        lint_file(&crate_root, parent_dir(&crate_root), &mut findings, &mut errors);
    }
    for error in &errors {
        eprintln!("error: {error}");
    }
    for Finding { file, line, name } in &findings {
        eprintln!("{}:{line}: trait impl item `{name}` has no doc comment", file.display());
    }
    if findings.is_empty() && errors.is_empty() {
        return ExitCode::SUCCESS;
    }
    eprintln!(
        "doc-lint: {} undocumented trait impl item(s); document each one's contract with `///`",
        findings.len()
    );
    ExitCode::FAILURE
}

/// Returns the `src/lib.rs` and `src/main.rs` files of every crate in `root/{bin,crates}/*`.
fn crate_roots(root: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for group in ["bin", "crates"] {
        let Ok(entries) = fs::read_dir(root.join(group)) else { continue };
        for entry in entries.flatten() {
            for file in ["src/lib.rs", "src/main.rs"] {
                let path = entry.path().join(file);
                if path.is_file() {
                    roots.push(path);
                }
            }
        }
    }
    roots.sort();
    roots
}

/// Lints `file` and its children, using `module_dir` for ordinary module declarations and
/// recording unreadable or unparsable files in `errors`.
fn lint_file(
    file: &Path,
    module_dir: &Path,
    findings: &mut Vec<Finding>,
    errors: &mut Vec<String>,
) {
    let parsed = fs::read_to_string(file)
        .map_err(|e| e.to_string())
        .and_then(|src| syn::parse_file(&src).map_err(|e| e.to_string()));
    match parsed {
        Ok(ast) if !is_test_only(&ast.attrs) => {
            lint_items(&ast.items, file, module_dir, parent_dir(file), findings, errors)
        }
        Ok(_) => {}
        Err(error) => errors.push(format!("{}: {error}", file.display())),
    }
}

/// Returns the physical directory containing a source file.
fn parent_dir(file: &Path) -> &Path {
    file.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// Lints `items` from `file`, whose `mod name;` declarations resolve in `module_dir` and whose
/// `#[path]` attributes resolve from `path_dir`.
fn lint_items(
    items: &[Item],
    file: &Path,
    module_dir: &Path,
    path_dir: &Path,
    findings: &mut Vec<Finding>,
    errors: &mut Vec<String>,
) {
    for item in items {
        match item {
            Item::Impl(imp) if imp.trait_.is_some() && !is_test_only(&imp.attrs) => {
                let trait_name = imp
                    .trait_
                    .as_ref()
                    .and_then(|(_, path, _)| path.segments.last())
                    .map_or_else(String::new, |segment| segment.ident.to_string());
                for impl_item in &imp.items {
                    let (attrs, ident) = match impl_item {
                        ImplItem::Fn(f) => (&f.attrs, &f.sig.ident),
                        ImplItem::Const(c) => (&c.attrs, &c.ident),
                        ImplItem::Type(t) => (&t.attrs, &t.ident),
                        _ => continue,
                    };
                    if !is_test_only(attrs) && !has_doc_text(attrs) {
                        findings.push(Finding {
                            file: file.to_path_buf(),
                            line: ident.span().start().line,
                            name: format!("{trait_name}::{ident}"),
                        });
                    }
                }
            }
            Item::Mod(module) if !is_test_only(&module.attrs) => {
                let dir = module_dir.join(module.ident.to_string());
                let path = path_attr(&module.attrs).map(|path| path_dir.join(path));
                if let Some((_, inline)) = &module.content {
                    let dir = path.as_deref().unwrap_or(&dir);
                    lint_items(inline, file, dir, dir, findings, errors);
                } else if let Some(path) = path {
                    // A file chosen by `#[path]` owns its parent's directory, like `mod.rs`.
                    lint_file(&path, parent_dir(&path), findings, errors);
                } else if dir.with_extension("rs").is_file() {
                    lint_file(&dir.with_extension("rs"), &dir, findings, errors);
                } else {
                    lint_file(&dir.join("mod.rs"), &dir, findings, errors);
                }
            }
            _ => {}
        }
    }
}

/// Requires doc text on the item, including doc text supplied by a macro such as `include_str!`.
fn has_doc_text(attrs: &[Attribute]) -> bool {
    find_active_attr(attrs, |attr| match attr {
        Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
            Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) if text.value().trim().is_empty() => {
                None
            }
            _ => Some(()),
        },
        _ => None,
    })
    .is_some()
}

/// Returns the value of a `#[path = "..."]` attribute.
fn path_attr(attrs: &[Attribute]) -> Option<String> {
    find_active_attr(attrs, |attr| match attr {
        Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        },
        _ => None,
    })
}

/// Returns whether a `cfg` attribute limits the item to test builds.
fn is_test_only(attrs: &[Attribute]) -> bool {
    find_active_attr(attrs, |attr| match attr {
        Meta::List(list) if list.path.is_ident("cfg") => {
            let cfg = list.parse_args::<Meta>().ok()?;
            (production_value(&cfg) == Some(false)).then_some(())
        }
        _ => None,
    })
    .is_some()
}

/// Finds the first matching attribute that is active for all non-test configurations.
fn find_active_attr<T>(attrs: &[Attribute], select: impl Fn(&Meta) -> Option<T>) -> Option<T> {
    attrs.iter().find_map(|attr| find_active_meta(&attr.meta, &select))
}

/// Applies `select` to a direct attribute or recursively to a definitely active `cfg_attr`.
fn find_active_meta<T>(attr: &Meta, select: &impl Fn(&Meta) -> Option<T>) -> Option<T> {
    match attr {
        Meta::List(list) if list.path.is_ident("cfg_attr") => {
            let args =
                list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
            let mut args = args.iter();
            if production_value(args.next()?) != Some(true) {
                return None;
            }
            args.find_map(|attr| find_active_meta(attr, select))
        }
        _ => select(attr),
    }
}

/// Evaluates a `cfg` predicate for a production build, where `test` and the `test-utils` feature
/// are off. Returns `None` when the value depends on any other option, such as `target_os`.
fn production_value(cfg: &Meta) -> Option<bool> {
    match cfg {
        Meta::Path(path) if path.is_ident("test") => Some(false),
        Meta::NameValue(nv) if nv.path.is_ident("feature") => match &nv.value {
            Expr::Lit(ExprLit { lit: Lit::Str(name), .. }) if name.value() == "test-utils" => {
                Some(false)
            }
            _ => None,
        },
        Meta::List(list) => {
            let args =
                list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
            let values: Vec<_> = args.iter().map(production_value).collect();
            // `all` is decided by any false argument and `any` by any true one.
            let combine = |decisive: bool| {
                if values.contains(&Some(decisive)) {
                    Some(decisive)
                } else {
                    values.iter().all(Option::is_some).then_some(!decisive)
                }
            };
            match list.path.get_ident()?.to_string().as_str() {
                "not" => values.first().copied().flatten().map(|value| !value),
                "all" => combine(false),
                "any" => combine(true),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lint_tree(name: &str, files: &[(&str, &str)]) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("doc-lint-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (path, src) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, src).unwrap();
        }
        let (mut findings, mut errors) = (Vec::new(), Vec::new());
        for root in crate_roots(&dir) {
            lint_file(&root, parent_dir(&root), &mut findings, &mut errors);
        }
        fs::remove_dir_all(&dir).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        findings.into_iter().map(|f| format!("{}:{}", f.name, f.line)).collect()
    }

    #[test]
    fn flags_only_undocumented_production_trait_impl_items() {
        let lib = r#"
mod a;
#[cfg(test)]
mod tests;
mod inline {
    mod b;
}
struct S;
impl Default for S {
    fn default() -> Self { S }
}
impl Iterator for S {
    /// Documented.
    type Item = u8;
    /// Documented.
    fn next(&mut self) -> Option<u8> { None }
}
impl S {
    fn inherent(&self) {}
}
#[cfg(any(test, feature = "test-utils"))]
impl Clone for S {
    fn clone(&self) -> Self { S }
}
#[cfg(not(test))]
impl PartialEq for S {
    fn eq(&self, _: &Self) -> bool { true }
}
#[cfg(any(test, target_os = "linux"))]
impl Debug for S {
    fn fmt(&self) {}
}
#[cfg(all(test, unix))]
impl Hash for S {
    fn hash(&self) {}
}
#[cfg(feature = "testnet")]
impl Ord for S {
    fn cmp(&self) {}
}
impl AsRef<u8> for S {
    #[doc(hidden)]
    fn as_ref(&self) -> &u8 { &0 }
}
impl Borrow<u8> for S {
    #[doc(alias = "get")]
    fn borrow(&self) -> &u8 { &0 }
}
mod nested {
    #[path = "adapted.rs"]
    mod c;
}
"#;
        let a = "struct A;\nimpl From<u8> for A {\n    type X = u8;\n    fn from(_: u8) -> Self { A }\n}\n";
        let b = "struct B;\nimpl Drop for B {\n    fn drop(&mut self) {}\n}\n";
        let tests = "struct T;\nimpl Drop for T {\n    fn drop(&mut self) {}\n}\n";
        let c = "struct C;\nimpl Clone for C {\n    fn clone(&self) -> Self { C }\n}\n";
        let found = lint_tree(
            "production",
            &[
                ("crates/x/src/lib.rs", lib),
                ("crates/x/src/a.rs", a),
                ("crates/x/src/inline/b/mod.rs", b),
                ("crates/x/src/tests.rs", tests),
                ("crates/x/src/nested/adapted.rs", c),
            ],
        );
        assert_eq!(
            found,
            [
                "From::X:3",
                "From::from:4",
                "Drop::drop:3",
                "Default::default:10",
                "PartialEq::eq:27",
                "Debug::fmt:31",
                "Ord::cmp:39",
                "AsRef::as_ref:43",
                "Borrow::borrow:47",
                "Clone::clone:3"
            ]
        );
    }

    #[test]
    fn resolves_submodules_using_the_path_override() {
        let found = lint_tree(
            "paths",
            &[
                ("crates/x/src/lib.rs", "#[path = \"platform/linux.rs\"] mod platform; mod outer;"),
                ("crates/x/src/platform/linux.rs", "mod child;"),
                (
                    "crates/x/src/platform/child.rs",
                    "struct A; impl Drop for A { fn drop(&mut self) {} }",
                ),
                ("crates/x/src/outer.rs", "#[path = \"renamed\"] mod nested { mod child; }"),
                (
                    "crates/x/src/renamed/child.rs",
                    "struct A; impl Default for A { fn default() -> Self { A } }",
                ),
            ],
        );
        assert_eq!(found, ["Drop::drop:1", "Default::default:1"]);
    }

    #[test]
    fn honors_module_cfg_and_active_cfg_attrs() {
        let lib = r#"
mod fixtures;
#[cfg_attr(not(test), cfg(test))]
mod missing_in_production;
#[cfg_attr(not(test), path = "production.rs")]
mod implementation;
"#;
        let fixtures = "#![cfg(test)]\nstruct A; impl Drop for A { fn drop(&mut self) {} }";
        let production = r#"
struct A;
impl Default for A {
    #[cfg_attr(not(test), doc = "Creates a default A.")]
    fn default() -> Self { A }
}
impl Drop for A {
    fn drop(&mut self) {}
}
"#;
        let found = lint_tree(
            "module-cfg",
            &[
                ("crates/x/src/lib.rs", lib),
                ("crates/x/src/fixtures.rs", fixtures),
                ("crates/x/src/production.rs", production),
            ],
        );
        assert_eq!(found, ["Drop::drop:8"]);
    }
}

//! Which files and gear attributes a build compiles.
//!
//! The rule under test: a module is absent only when *every* `mod` declaration
//! that reaches its file is certainly off. Rival declarations of one name are
//! alternatives, and an inline or `#[path]`-redirected declaration does not
//! reach the default file at all.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;

fn rust_file(relative: &str, src: &str) -> RustFile {
    RustFile {
        path: PathBuf::from(relative),
        relative: PathBuf::from(relative),
        ast: syn::parse_file(src).expect("fixture parses"),
    }
}

fn features(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

/// The relative paths a build enabling `on` compiles.
fn built(files: &[RustFile], on: &[&str]) -> Vec<String> {
    files_in_build(files, &features(on))
        .unwrap_or_else(|| files.to_vec())
        .iter()
        .map(|f| f.relative.display().to_string())
        .collect()
}

/// The struct of the one gear a build enabling `on` locates.
fn located(files: &[RustFile], on: &[&str]) -> String {
    locate_gear_attribute_in_build(files, "fixture", None, Some(&features(on)))
        .expect("one gear in this build")
        .struct_ident
}

const GEAR: &str = "#[toolkit::gear(name = \"g\")] pub struct G;";

/// `store.rs` behind `pg`, and a redirected in-memory alternative behind
/// `not(pg)`. Each file is in exactly the builds its own declaration is on;
/// pooling the two gates made `store.rs` absent from every build.
#[test]
fn a_redirected_alternative_does_not_gate_the_default_file() {
    let files = [
        rust_file(
            "lib.rs",
            r#"
            #[cfg(feature = "pg")]
            mod store;
            #[cfg(not(feature = "pg"))]
            #[path = "store_mem.rs"]
            mod store;
            "#,
        ),
        rust_file("store.rs", ""),
        rust_file("store_mem.rs", ""),
    ];
    assert_eq!(built(&files, &["pg"]), ["lib.rs", "store.rs"]);
    assert_eq!(built(&files, &[]), ["lib.rs", "store_mem.rs"]);
}

/// An inline `mod store { .. }` pulls in no file, so its `cfg` says nothing
/// about `store.rs`.
#[test]
fn an_inline_alternative_does_not_gate_the_file() {
    let files = [
        rust_file(
            "lib.rs",
            r#"
            #[cfg(feature = "pg")]
            mod store;
            #[cfg(not(feature = "pg"))]
            mod store {}
            "#,
        ),
        rust_file("store.rs", ""),
    ];
    assert_eq!(built(&files, &["pg"]), ["lib.rs", "store.rs"]);
    assert_eq!(built(&files, &[]), ["lib.rs"]);
}

/// A module declared by both crate roots is in the build when either
/// declaration is on.
#[test]
fn a_module_declared_by_lib_and_main_is_in_when_either_declaration_is() {
    let files = [
        rust_file("lib.rs", "#[cfg(feature = \"x\")] mod gear;"),
        rust_file("main.rs", "mod gear;"),
        rust_file("gear.rs", GEAR),
    ];
    assert_eq!(built(&files, &[]), ["lib.rs", "main.rs", "gear.rs"]);
    let sites = gear_attribute_sites(&files);
    assert!(!sites[0].absent_from(&features(&[])));
    assert!(sites[0].module_gated, "one declaration on the way is gated");

    let both_gated = [
        rust_file("lib.rs", "#[cfg(feature = \"x\")] mod gear;"),
        rust_file("main.rs", "#[cfg(feature = \"y\")] mod gear;"),
        rust_file("gear.rs", GEAR),
    ];
    let sites = gear_attribute_sites(&both_gated);
    assert!(sites[0].absent_from(&features(&[])));
    assert!(!sites[0].absent_from(&features(&["y"])));
}

/// The located gear follows the declaration that reaches its file, not every
/// declaration of the same name: with `pg` the gear in `store.rs` is the one
/// the build has, and without it the rival.
#[test]
fn the_located_gear_follows_the_declaration_that_reaches_its_file() {
    let files = [
        rust_file(
            "lib.rs",
            r#"
            #[cfg(feature = "pg")]
            mod store;
            #[cfg(not(feature = "pg"))]
            mod store {}
            #[cfg(not(feature = "pg"))]
            mod other;
            "#,
        ),
        rust_file(
            "store.rs",
            "#[toolkit::gear(name = \"pg\")] pub struct PgGear;",
        ),
        rust_file(
            "other.rs",
            "#[toolkit::gear(name = \"mem\")] pub struct MemGear;",
        ),
    ];
    assert_eq!(located(&files, &["pg"]), "PgGear");
    assert_eq!(located(&files, &[]), "MemGear");
}

/// The redirect resolves against the declaring file's directory, nested
/// modules included.
#[test]
fn a_redirect_in_a_nested_module_resolves_against_its_directory() {
    let files = [
        rust_file("lib.rs", "mod infra;"),
        rust_file(
            "infra/mod.rs",
            r#"
            #[cfg(feature = "pg")]
            mod store;
            #[cfg(not(feature = "pg"))]
            #[path = "./mem/../store_mem.rs"]
            mod store;
            "#,
        ),
        rust_file("infra/store.rs", ""),
        rust_file("infra/store_mem.rs", ""),
    ];
    assert_eq!(
        built(&files, &[]),
        ["lib.rs", "infra/mod.rs", "infra/store_mem.rs"]
    );
}

/// An unknown term does not end `all` / `any` early: `all(unix, off)` is
/// certainly false, `any(unix, on)` certainly true, and `any(unix, off)`
/// unknown, which keeps the file.
#[test]
fn an_unknown_term_does_not_decide_all_or_any() {
    let files = [
        rust_file(
            "lib.rs",
            r#"
            #[cfg(all(unix, feature = "off"))] mod a;
            #[cfg(any(unix, feature = "on"))] mod b;
            #[cfg(any(unix, feature = "off"))] mod c;
            #[cfg(all(feature = "on", not(feature = "off")))] mod d;
            "#,
        ),
        rust_file("a.rs", ""),
        rust_file("b.rs", ""),
        rust_file("c.rs", ""),
        rust_file("d.rs", ""),
    ];
    assert_eq!(built(&files, &["on"]), ["lib.rs", "b.rs", "c.rs", "d.rs"]);
}

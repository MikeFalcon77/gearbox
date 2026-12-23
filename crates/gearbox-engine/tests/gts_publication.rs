//! A `gts_publication(...)` is a consumption of the publisher's registry.
//!
//! The runtime wires a non-empty publication as a consumer registration of the
//! publishing gear on the publisher's `PROVIDER` (gears-rust `host_runtime.rs`
//! `wire_registry_clients`): settings under that gear's own `consumer_wiring`,
//! the client in that gear's own hub view, startup blocked on admission. So the
//! catalogue carries it as a requirement of that gear -- a plugin's as much as
//! a host's -- which the resolver binds like any other.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gearbox_engine::{SourceRoot, load_catalogue};
use gearbox_ir::{Catalogue, GearId, Requirement, SourceId};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const REGISTRY: &str = "types-registry/PlatformTypesRegistryApi@v1";

const SDK: &str = r#"cargo(crate_name = "types-registry-sdk", lib = "types_registry_sdk", path = "../types-registry-sdk")"#;

fn write_crate(root: &Path, dir: &str, gdl: Option<&str>, files: &[(&str, &str)]) {
    let krate = root.join(dir);
    std::fs::create_dir_all(krate.join("src")).unwrap();
    std::fs::write(
        krate.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{dir}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [lib]\nname = \"{}\"\npath = \"src/lib.rs\"\n",
            dir.replace('-', "_")
        ),
    )
    .unwrap();
    for (path, text) in files {
        std::fs::write(krate.join("src").join(path), text).unwrap();
    }
    if let Some(gdl) = gdl {
        std::fs::write(krate.join("gear.gdl"), gdl).unwrap();
    }
}

fn description(name: &str, extra: &str) -> String {
    let lib = name.replace('-', "_");
    format!(
        r#"
gear(
    maturity = "stable",
    name = "{name}",
    description = "d",
    category = "core-functionality",
    visibility = "internal",
    package = cargo(crate_name = "{name}", lib = "{lib}", path = "."),
    {extra}
)
"#
    )
}

/// The registry SDK and its gear, plus one publishing gear per `(name,
/// attribute arguments, description extra, extra Rust attributes)`.
fn catalogue(publishers: &[(&str, &str, &str, &str)]) -> Catalogue {
    let nth = NEXT.fetch_add(1, Ordering::Relaxed);
    let root: PathBuf =
        std::env::temp_dir().join(format!("gbx-gts-publication-{}-{nth}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    write_crate(
        &root,
        "types-registry-sdk",
        None,
        &[
            (
                "lib.rs",
                "pub mod publication;\n\
                 #[toolkit::contract(gear = \"types-registry\", version = \"v1\")]\n\
                 pub trait PlatformTypesRegistryApi: Send + Sync {}\n",
            ),
            (
                "publication.rs",
                "pub type Registry = dyn crate::PlatformTypesRegistryApi;\n\
                 pub const PROVIDER: &str = \"types-registry\";\n",
            ),
        ],
    );
    write_crate(
        &root,
        "types-registry",
        Some(&description(
            "types-registry",
            &format!(
                "provides = [provide(contract = \"PlatformTypesRegistryApi\", \
                 rust = \"types_registry_sdk::PlatformTypesRegistryApi\", sdk = {SDK})],"
            ),
        )),
        &[(
            "lib.rs",
            "#[toolkit::provides(contract = types_registry_sdk::PlatformTypesRegistryApi, local = Self::local)]\n\
             #[toolkit::gear(name = \"types-registry\", capabilities = [system])]\n\
             pub struct TypesRegistry;\n",
        )],
    );
    for (name, args, extra, attrs) in publishers {
        let ident: String = name
            .split('-')
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect::<String>())
                    .unwrap_or_default()
            })
            .collect();
        write_crate(
            &root,
            name,
            Some(&description(name, extra)),
            &[(
                "lib.rs",
                &format!(
                    "{attrs}\n#[toolkit::gear(name = \"{name}\", {args})]\npub struct {ident};\n"
                ),
            )],
        );
    }
    let source = SourceRoot::open(SourceId::new("demo").unwrap(), &root).unwrap();
    load_catalogue(&[source]).catalogue
}

fn registry_requirements<'a>(catalogue: &'a Catalogue, gear: &str) -> Vec<&'a Requirement> {
    catalogue
        .gear(&GearId::new(gear).unwrap())
        .unwrap_or_else(|| panic!("{gear}: {:#?}", catalogue.diagnostics))
        .consumes
        .iter()
        .filter(|r| r.contract().is_some_and(|c| c.as_str() == REGISTRY))
        .collect()
}

#[test]
fn a_publication_requires_the_registry_from_its_provider() {
    let catalogue = catalogue(&[("settings", "gts_publication(crates = [crate])", "", "")]);
    let gear = catalogue.gear(&GearId::new("settings").unwrap()).unwrap();
    assert_eq!(
        gear.gts_publication
            .as_ref()
            .and_then(|p| p.registry.as_ref())
            .map(gearbox_ir::ContractId::as_str),
        Some(REGISTRY),
        "{:#?}",
        catalogue.diagnostics
    );
    let found = registry_requirements(&catalogue, "settings");
    assert_eq!(found.len(), 1, "{:#?}", gear.consumes);
    let requirement = found[0];
    assert_eq!(
        requirement.id.as_str(),
        "settings#contract.gts-publication[0]"
    );
    assert_eq!(
        requirement.declared_provider().map(GearId::as_str),
        Some("types-registry")
    );
    assert!(requirement.critical, "admission blocks startup");
    assert!(
        !catalogue.diagnostics.has_errors(),
        "{:#?}",
        catalogue.diagnostics
    );
}

#[test]
fn a_plugins_publication_is_its_own_requirement() {
    // The plugin shape (gears-rust oidc-authn-plugin): entities only, no
    // `consumes`, no `deps`. Its wiring is read under its own name.
    let catalogue = catalogue(&[(
        "demo-plugin",
        "gts_publication(entities = Self::plugin_instance)",
        "",
        "",
    )]);
    let found = registry_requirements(&catalogue, "demo-plugin");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].requester.as_str(), "demo-plugin");
}

#[test]
fn a_declared_consumption_is_not_doubled() {
    let catalogue = catalogue(&[(
        "consumer",
        "gts_publication(crates = [crate])",
        &format!(
            "consumes = [consume(contract = \"PlatformTypesRegistryApi\", \
             rust = \"types_registry_sdk::PlatformTypesRegistryApi\", sdk = {SDK})],"
        ),
        "#[toolkit::consumes(contract = types_registry_sdk::PlatformTypesRegistryApi, from = \"types-registry\")]",
    )]);
    let found = registry_requirements(&catalogue, "consumer");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].id.as_str(),
        "consumer#contract.consumes[0]",
        "the gear's own declaration stands"
    );
}

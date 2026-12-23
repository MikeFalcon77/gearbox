//! A Rust provider its description does not declare (GBX0216).
//!
//! `#[toolkit::provides]` is the fact: the runtime registers the provider and
//! binds consumers to it whatever `gear.gdl` says. The catalogue used to drop
//! it silently, so a product selecting the provider was told nothing provides
//! the contract. gears-rust's `types-registry` is the live case: its
//! description declares no `provide(...)`, and authn-resolver's consumes
//! `PlatformTypesRegistryApi` from it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gearbox_engine::{SourceRoot, load_catalogue};
use gearbox_ir::{Catalogue, Diagnostic, DiagnosticCode, GearId, Severity, SourceId, Transport};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn manifest(name: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [lib]\nname = \"{}\"\npath = \"src/lib.rs\"\n",
        name.replace('-', "_")
    )
}

fn description(name: &str, lib: &str, extra: &str) -> String {
    format!(
        r#"
gear(
    maturity = "stable",
    name = "{name}",
    description = "d",
    category = "core-functionality",
    visibility = "internal",
    package = cargo(crate_name = "{lib}", lib = "{lib}", path = "."),
    {extra}
)
"#
    )
}

const SDK: &str = r#"cargo(crate_name = "thing-sdk", lib = "thing_sdk", path = "../thing-sdk")"#;

fn write_crate(root: &Path, dir: &str, gdl: Option<&str>, lib_rs: &str) {
    let krate = root.join(dir);
    std::fs::create_dir_all(krate.join("src")).unwrap();
    std::fs::write(krate.join("Cargo.toml"), manifest(dir)).unwrap();
    std::fs::write(krate.join("src/lib.rs"), lib_rs).unwrap();
    if let Some(gdl) = gdl {
        std::fs::write(krate.join("gear.gdl"), gdl).unwrap();
    }
}

/// An SDK, a provider whose description is `provider_extra`, and -- when
/// `with_consumer` -- a consumer whose description locates the contract.
fn catalogue(provider_extra: &str, with_consumer: bool) -> Catalogue {
    let nth = NEXT.fetch_add(1, Ordering::Relaxed);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "gbx-undescribed-provide-{}-{nth}",
        std::process::id()
    ));
    drop(std::fs::remove_dir_all(&root));
    write_crate(
        &root,
        "thing-sdk",
        None,
        "#[toolkit::contract(gear = \"provider\", version = \"v1\")]\n\
         pub trait ThingApi: Send + Sync {}\n",
    );
    write_crate(
        &root,
        "provider",
        Some(&description("Provider", "provider", provider_extra)),
        "#[toolkit::provides(contract = thing_sdk::ThingApi, local = Self::local)]\n\
         #[toolkit::gear(name = \"provider\", capabilities = [system])]\n\
         pub struct Provider;\n",
    );
    if with_consumer {
        write_crate(
            &root,
            "consumer",
            Some(&description(
                "Consumer",
                "consumer",
                &format!(
                    "consumes = [consume(contract = \"ThingApi\", rust = \"thing_sdk::ThingApi\", \
                     sdk = {SDK})],"
                ),
            )),
            "#[toolkit::consumes(contract = thing_sdk::ThingApi, from = \"provider\")]\n\
             #[toolkit::gear(name = \"consumer\", capabilities = [system])]\n\
             pub struct Consumer;\n",
        );
    }
    let source = SourceRoot::open(SourceId::new("demo").unwrap(), &root).unwrap();
    load_catalogue(&[source]).catalogue
}

fn reports(catalogue: &Catalogue) -> Vec<&Diagnostic> {
    catalogue
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::ValidateUndescribedProvide)
        .collect()
}

fn provided(catalogue: &Catalogue) -> Vec<(String, Vec<Transport>)> {
    catalogue
        .gear(&GearId::new("provider").unwrap())
        .expect("the provider is in the catalogue")
        .provides
        .iter()
        .map(|p| {
            (
                p.contract.to_string(),
                p.transports.iter().copied().collect(),
            )
        })
        .collect()
}

#[test]
fn an_undescribed_provider_is_projected_and_reported() {
    let catalogue = catalogue("", true);
    // As the attribute says: `transports` omitted is `[local]`.
    assert_eq!(
        provided(&catalogue),
        [("provider/ThingApi@v1".to_owned(), vec![Transport::Local])]
    );
    let found = reports(&catalogue);
    assert_eq!(found.len(), 1, "{:#?}", catalogue.diagnostics);
    let d = found[0];
    assert_eq!(d.severity, Severity::Warning);
    assert!(
        d.message.starts_with(
            "gear `provider` carries `#[toolkit::provides(contract = ThingApi)]`, and its \
             description declares no `provide(contract = \"ThingApi\")`"
        ),
        "{}",
        d.message
    );
    // Anchored on the provider's description, which is where the fix goes.
    let at = d.location.as_ref().expect("located");
    assert!(at.uri.ends_with("provider/gear.gdl"), "{at:?}");
    let help = d.help.as_deref().expect("help");
    assert!(
        help.contains("rust = \"thing_sdk::ThingApi\"") && help.contains("\"thing-sdk\""),
        "the locators the consumer's description already gives: {help}"
    );
    assert!(
        !catalogue.diagnostics.has_errors(),
        "{:#?}",
        catalogue.diagnostics
    );
}

#[test]
fn a_described_provider_is_not_reported() {
    let catalogue = catalogue(
        &format!(
            "provides = [provide(contract = \"ThingApi\", rust = \"thing_sdk::ThingApi\", \
             sdk = {SDK}, local = \"Self::local\")],"
        ),
        true,
    );
    assert!(
        reports(&catalogue).is_empty(),
        "{:#?}",
        catalogue.diagnostics
    );
    // Once: the declared record, not a second projected copy.
    assert_eq!(
        provided(&catalogue),
        [("provider/ThingApi@v1".to_owned(), vec![Transport::Local])]
    );
}

#[test]
fn a_contract_no_description_locates_is_left_alone() {
    // No description names the SDK, so there is no contract to stand the
    // provider on -- and no consumer edge in the catalogue that could need it.
    let catalogue = catalogue("", false);
    assert!(
        reports(&catalogue).is_empty(),
        "{:#?}",
        catalogue.diagnostics
    );
    assert!(provided(&catalogue).is_empty());
}

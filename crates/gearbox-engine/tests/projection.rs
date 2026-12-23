//! The merge, against the real `gears-rust` tree.
//!
//! These assert the half of each fact that comes from Rust, on facts that
//! appear in **no** `gear.gdl`. That is the whole point of ADR
//! `cpt-gearbox-adr-macro-projected-catalogue`: if these pass while the
//! descriptions stay silent about capabilities and dependencies, each fact is
//! authored exactly once.
//!
//! Skipped when the sibling checkout is absent, so the suite still runs
//! standalone.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::path::PathBuf;

use gearbox_engine::{SourceRoot, load_catalogue};
use gearbox_ir::{Catalogue, DiagnosticCode, GearId, RuntimeCap, Severity, SourceId};

#[path = "common/corpus.rs"]
mod corpus_support;
#[path = "common/upstream_drift.rs"]
mod upstream_drift;

fn gears_rust() -> Option<PathBuf> {
    corpus_support::root()
}

fn catalogue() -> Option<Catalogue> {
    let root = gears_rust()?;
    let source = SourceRoot::open(SourceId::new("gears-rust").unwrap(), root)
        .unwrap_or_else(|error| panic!("the discovered corpus must be readable: {error}"));
    Some(load_catalogue(&[source]).catalogue)
}

macro_rules! require_tree {
    () => {
        match catalogue() {
            Some(c) => c,
            None => {
                eprintln!("skipping: ../gears-rust not present");
                return;
            }
        }
    };
}

fn gid(s: &str) -> GearId {
    GearId::new(s).unwrap()
}

#[test]
fn the_slice_loads_without_unexpected_diagnostics() {
    let catalogue = require_tree!();
    let problems: Vec<String> = catalogue
        .diagnostics
        .iter()
        // A local fork legitimately has a different remote URL. This test checks
        // projection, while the source-origin diagnostic remains visible in CLI.
        .filter(|d| d.code != DiagnosticCode::GdlSourceMismatch)
        // Runtime-gap hints (such as EB's deliberate local Cluster dependency)
        // describe deployment choices rather than malformed source projection.
        .filter(|d| d.severity != Severity::Hint)
        // Known in gears-rust's main. The storage plugin's description says its
        // impl lands with the storage primitives and that Gearbox notes the gap
        // until then; cluster names a chart it does not ship. Drop each line
        // once gears-rust no longer reports it.
        .filter(|d| {
            !(d.code == DiagnosticCode::PluginImplMissing
                && d.message.contains("`quota-enforcement-storage-plugin`"))
        })
        .filter(|d| {
            !(d.code == DiagnosticCode::GdlUnitChartMissing && d.message.starts_with("`cluster`"))
        })
        // Descriptions gears-rust has not updated after changing the Rust; each
        // is listed, explained and checked in `common/upstream_drift.rs`.
        .filter(|d| !upstream_drift::is_known(d))
        .map(|d| format!("[{}] {}", d.code, d.message))
        .collect();
    assert!(
        problems.is_empty(),
        "unexpected diagnostics:\n{}",
        problems.join("\n")
    );
    upstream_drift::assert_still_reported(catalogue.diagnostics.iter());
    // Every gear with code in gears-rust's main (809ae6dba): fifty-eight,
    // plugins included.
    //
    // The assertion above is the one that matters -- every description and
    // not one diagnostic between them. The count is here so that a corpus
    // moving underneath the suite is found in one place rather than inferred
    // from a stranger failure elsewhere.
    assert_eq!(
        catalogue.gears.len(),
        58,
        "the slice gears: {:?}",
        catalogue.gears.keys().collect::<Vec<_>>()
    );
}

#[test]
fn identity_is_projected_from_the_gear_attribute() {
    // No gear.gdl contains an `id`; every one of these came from
    // #[toolkit::gear(name = "...")].
    let catalogue = require_tree!();
    for expected in [
        "api-gateway",
        "grpc-hub",
        "service-discovery",
        "authn-resolver",
        "types-registry",
        "cluster",
        "api-contracts",
        "api-contracts-consumer",
    ] {
        assert!(
            catalogue.gears.contains_key(&gid(expected)),
            "`{expected}` should have been projected from its gear attribute"
        );
    }
}

#[test]
fn capabilities_and_dependencies_are_projected() {
    let catalogue = require_tree!();
    let gateway = catalogue.gear(&gid("api-gateway")).expect("api-gateway");

    // From `capabilities = [rest_host, rest, stateful]`, in the IR's canonical
    // order rather than declaration order.
    assert_eq!(
        gateway.runtime_caps.iter().copied().collect::<Vec<_>>(),
        [RuntimeCap::Rest, RuntimeCap::RestHost, RuntimeCap::Stateful]
    );

    // From `deps = [grpc_hub]`, snake to kebab as the macro does.
    assert_eq!(
        gateway
            .colocated_deps
            .iter()
            .map(GearId::as_str)
            .collect::<Vec<_>>(),
        ["grpc-hub"]
    );

    // The gateway reaches authn-resolver through a consumed contract now
    // (`#[toolkit::consumes(contract = AuthNResolverApi, from = "authn-resolver")]`),
    // not through `deps`: a severable edge, so it is in `consumes` and the
    // link-time closure stops at grpc-hub.
    assert_eq!(
        gateway
            .consumes
            .iter()
            .filter_map(|r| r.contract().map(gearbox_ir::ContractId::as_str))
            .collect::<Vec<_>>(),
        ["authn-resolver/AuthNResolverApi@v1"]
    );
    let closure = catalogue.colocation_closure(&gid("api-gateway"));
    assert!(
        !closure.contains(&gid("authn-resolver")) && !closure.contains(&gid("types-registry")),
        "a consumed provider is not linked: {closure:?}"
    );
}

#[test]
fn lifecycle_is_projected_including_its_absences() {
    let catalogue = require_tree!();

    let gateway = catalogue.gear(&gid("api-gateway")).unwrap();
    let lc = gateway
        .lifecycle
        .as_ref()
        .expect("api-gateway has a lifecycle");
    assert_eq!(lc.entry.as_deref(), Some("serve"));
    assert_eq!(lc.stop_timeout.as_deref(), Some("30s"));
    assert!(lc.await_ready, "the bare `await_ready` flag form");

    // grpc-hub declares lifecycle(entry, await_ready) with NO stop_timeout.
    // Projecting a default here would invent a fact.
    let hub = catalogue.gear(&gid("grpc-hub")).unwrap();
    let lc = hub.lifecycle.as_ref().expect("grpc-hub has a lifecycle");
    assert_eq!(lc.stop_timeout, None, "absent, not defaulted");
    assert!(lc.await_ready);

    // **A gear that declares no lifecycle at all**, which is the "absences"
    // half of this claim's name: `None` here must mean the attribute said
    // nothing, not that the projector gave up.
    //
    // This used to name `types-registry`, which gained a lifecycle on
    // 2026-09-21. The claim is about the projection, not about that gear, so it
    // moves to one that still has none -- `authn-resolver`, whose attribute
    // carries `name`, `deps` and `capabilities` and stops there.
    assert!(
        catalogue
            .gear(&gid("authn-resolver"))
            .unwrap()
            .lifecycle
            .is_none(),
        "a gear whose attribute declares no lifecycle must project none"
    );
}

#[test]
fn the_client_trait_is_projected() {
    let catalogue = require_tree!();
    assert_eq!(
        catalogue
            .gear(&gid("service-discovery"))
            .unwrap()
            .client_trait
            .as_deref(),
        Some("cf_system_sdks::directory::DirectoryClient")
    );
    assert!(
        catalogue
            .gear(&gid("api-gateway"))
            .unwrap()
            .client_trait
            .is_none()
    );
}

#[test]
fn every_contract_owner_in_the_corpus_is_a_name_the_catalogue_declares() {
    // The inertness guard for GBX0317. The check that owner names resolve is
    // only worth having if it stays quiet on the tree it will actually see, and
    // the three owners here -- `api-contracts`, `authz-resolver`, `cluster` --
    // are all described. A red here means either a real dangling owner or a
    // check that over-reaches.
    let catalogue = require_tree!();
    let unknown: Vec<&str> = catalogue
        .diagnostics
        .iter()
        .filter(|d| d.code == gearbox_ir::DiagnosticCode::TopologyUnknownContractOwner)
        .map(|d| d.message.as_str())
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
}

#[test]
fn contract_identity_is_projected_from_the_contract_attribute() {
    // No gear.gdl states a version or a kind; every major came from
    // #[toolkit::contract(gear, version)] plus the trait-name suffix.
    //
    // `AuthZResolverApi@v1` is the platform's first real contract in this
    // catalogue -- the two `PaymentApi` majors are the example pair. It arrived
    // with `authz-resolver`'s description and is what makes an installation's
    // surface projectable rather than restated: the contract is read out of the
    // SDK, and the description only names the trait as a join key. Cluster's
    // four coordination contracts arrived when the gear published them as gRPC
    // providers (gears-rust ADR-0010 section 4). AuthN's and the two registry
    // contracts arrived when gears moved those edges from `deps` to
    // `#[toolkit::consumes]`, and descriptions began to `provide` and `consume`
    // them (api-gateway and settings-service consume `AuthNResolverApi`;
    // authn-resolver and resource-group consume the registry's).
    let catalogue = require_tree!();
    let ids: Vec<&str> = catalogue
        .contracts
        .keys()
        .map(gearbox_ir::ContractId::as_str)
        .collect();
    assert_eq!(
        ids,
        [
            "api-contracts/PaymentApi@v1",
            "api-contracts/PaymentApi@v2",
            "authn-resolver/AuthNResolverApi@v1",
            "authz-resolver/AuthZResolverApi@v1",
            "cluster/ClusterCacheApi@v1",
            "cluster/ClusterProfileApi@v1",
            "cluster/DistributedLockApi@v1",
            "cluster/LeaderElectionApi@v1",
            "types-registry/PlatformTypesRegistryApi@v1",
            "types-registry/TypesRegistryApi@v1",
        ]
    );

    let v2 = catalogue
        .contracts
        .values()
        .find(|c| c.version.major() == 2)
        .expect("v2");
    assert_eq!(v2.base_name, "PaymentApi", "the trailing major is stripped");
    assert_eq!(
        v2.rust_path, "api_contracts_sdk::PaymentApiV2",
        "but the path keeps it"
    );
    assert_eq!(v2.owner.as_str(), "api-contracts");
    assert!(v2.remote_capable(), "Api kind, from the suffix");
    // The REST projection is declared, so it survives the merge.
    assert_eq!(v2.rest.as_ref().unwrap().base_path, "/api-contracts/v2");
    assert!(v2.rest.as_ref().unwrap().require_full_coverage);
}

#[test]
fn a_gts_publication_is_a_consumption_of_the_registry_its_publisher_wires() {
    // settings-service writes `gts_publication(...)` with no `publisher`, so the
    // model's default applies, and that module in types-registry-sdk says
    // `pub type Registry = dyn crate::PlatformTypesRegistryApi;` and
    // `PROVIDER = "types-registry"`. The runtime wires that client as a
    // consumption of the publishing gear before `init`, so the catalogue
    // carries one -- for a plugin too: oidc-authn-plugin publishes its plugin
    // instance and consumes nothing else.
    let catalogue = require_tree!();
    let registry = "types-registry/PlatformTypesRegistryApi@v1";
    for publisher in ["settings-service", "oidc-authn-plugin"] {
        let gear = catalogue.gear(&gid(publisher)).unwrap();
        let publication = gear
            .gts_publication
            .as_ref()
            .unwrap_or_else(|| panic!("{publisher} publishes GTS documents"));
        assert_eq!(publication.publisher, "::types_registry_sdk::publication");
        assert_eq!(
            publication
                .registry
                .as_ref()
                .map(gearbox_ir::ContractId::as_str),
            Some(registry)
        );
        let requirement = gear
            .consumes
            .iter()
            .find(|r| r.contract().is_some_and(|c| c.as_str() == registry))
            .unwrap_or_else(|| panic!("{publisher} consumes the registry: {:?}", gear.consumes));
        assert_eq!(
            requirement.id.as_str(),
            format!("{publisher}#contract.gts-publication[0]")
        );
        assert_eq!(
            requirement.declared_provider().map(GearId::as_str),
            Some("types-registry")
        );
    }
    // authn-resolver declares the same consumption itself, and keeps only that.
    let authn = catalogue.gear(&gid("authn-resolver")).unwrap();
    assert_eq!(
        authn
            .consumes
            .iter()
            .filter(|r| r.contract().is_some_and(|c| c.as_str() == registry))
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["authn-resolver#contract.consumes[0]"]
    );
    // A system gear may not publish (the model refuses it), and does not.
    assert!(
        catalogue
            .gear(&gid("types-registry"))
            .unwrap()
            .gts_publication
            .is_none()
    );
}

#[test]
fn a_feature_gated_second_gear_does_not_make_its_crate_ambiguous() {
    // cf-api-contracts declares `api-contracts` in every build and
    // `api-contracts-grpc` only under `grpc-server`
    // (`#[cfg(feature = "grpc-server")] pub mod grpc_gear;`), which its
    // defaults do not enable. The description has no `attr`, and in the build
    // it states there is one gear to describe.
    let catalogue = require_tree!();
    let gear = catalogue
        .gear(&gid("api-contracts"))
        .expect("api-contracts");
    assert_eq!(gear.package.lib_ident, "cf_api_contracts");
    assert!(
        catalogue.gear(&gid("api-contracts-grpc")).is_none(),
        "the gated gear has no description and is not invented"
    );
    // Nor does its code count against `api-contracts`: only `grpc_gear.rs`
    // resolves `AuthNResolverApi`, and that module is not in the build.
    assert!(
        !catalogue.diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::ValidateUndeclaredClientUse
                && d.message.starts_with("`api-contracts`")
        }),
        "{:#?}",
        catalogue.diagnostics
    );

    // The same crate, scanned without the build: both attributes are
    // candidates, and the locator still refuses to choose between them.
    let root = gears_rust().unwrap();
    let files =
        gearbox_project::scan_crate(&root.join("examples/toolkit/api-contracts/api-contracts"))
            .expect("scan api-contracts");
    let err = gearbox_project::locate_gear_attribute(&files, "api-contracts", None)
        .expect_err("two attributes, no build to evaluate");
    assert!(err.to_string().contains("declares 2 gears"), "{err}");

    // What the feature would compile is on the gear, for a product to answer.
    assert_eq!(
        gear.feature_gears,
        [(
            "grpc-server".to_owned(),
            vec!["api-contracts-grpc".to_owned()]
        )]
        .into()
    );
}

#[test]
fn a_product_selecting_the_gated_feature_is_told_what_it_compiles() {
    // `gear.gdl` offers `feature("grpc-server")`, and its header says the
    // feature adds a second gear. A product taking it would link and register
    // `api-contracts-grpc`, which nothing describes: GBX0327, at resolve.
    let catalogue = require_tree!();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../products/payments-demo/product.gdl");
    let mut intent = gearbox_engine::product::load_product(&path, None)
        .intent
        .expect("the product evaluates");
    let dev = gearbox_ir::ProfileId::new("dev").unwrap();
    let gated = |intent: &gearbox_ir::ProductIntent| -> Vec<String> {
        gearbox_engine::resolve::resolve(&catalogue, intent, &dev)
            .diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::TopologyFeatureCompilesUnplannedGear)
            .map(|d| d.message.clone())
            .collect()
    };
    assert_eq!(gated(&intent), Vec::<String>::new(), "the described build");

    intent
        .selected_gears
        .iter_mut()
        .find(|s| s.gear.as_str() == "api-contracts")
        .unwrap()
        .features
        .push("grpc-server".to_owned());
    let found = gated(&intent);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with(
            "`api-contracts` selects the Cargo feature `grpc-server`, which compiles the gear \
             `api-contracts-grpc` in the same crate; no description in the catalogue declares it"
        ),
        "{}",
        found[0]
    );
}

#[test]
fn declared_facts_survive_the_merge() {
    let catalogue = require_tree!();
    let gateway = catalogue.gear(&gid("api-gateway")).unwrap();

    assert_eq!(gateway.display_name, "API Gateway");
    assert_eq!(gateway.category.as_deref(), Some("api-ingress"));
    // The endpoint's real config key -- a runtime-configuration fact with no
    // Rust attribute to own it.
    assert_eq!(gateway.serves[0].config_key.as_deref(), Some("bind_addr"));
    assert_eq!(gateway.serves[0].default_port, Some(8087));

    // The lib idents that cannot be derived, because those crates have no [lib].
    assert_eq!(
        catalogue
            .gear(&gid("api-contracts"))
            .unwrap()
            .package
            .lib_ident,
        "cf_api_contracts"
    );
}

#[test]
fn a_multi_gear_crate_needs_an_attr_and_says_so() {
    // mini-chat declares three gears in one crate. Without `attr` the locator
    // must refuse and list the candidates -- guessing would silently project
    // the wrong gear's facts.
    let Some(root) = gears_rust() else {
        eprintln!("skipping: ../gears-rust not present");
        return;
    };
    let crate_dir = root.join("gears/mini-chat/mini-chat");
    let files = gearbox_project::scan_crate(&crate_dir).expect("scan mini-chat");

    let err = gearbox_project::locate_gear_attribute(&files, "mini-chat", None)
        .expect_err("three gears must be ambiguous");
    let message = err.to_string();
    assert!(message.contains("declares 3 gears"), "{message}");
    assert!(
        message.contains("src/gear.rs"),
        "candidates listed: {message}"
    );
    assert!(message.contains("attr ="), "the remedy is named: {message}");

    // Narrowed, it resolves to exactly one.
    let site = gearbox_project::locate_gear_attribute(&files, "mini-chat", Some("src/gear.rs"))
        .expect("narrowing resolves it");
    let projected = gearbox_project::project_gear(&site).expect("parse");
    assert_eq!(projected.name, "mini-chat");
    assert_eq!(projected.struct_ident, "MiniChatGear");
}

#[test]
fn an_attr_that_escapes_the_crate_is_refused() {
    let Some(root) = gears_rust() else { return };
    let files = gearbox_project::scan_crate(&root.join("gears/system/api-gateway")).unwrap();
    let err = gearbox_project::locate_gear_attribute(
        &files,
        "api-gateway",
        Some("../../../etc/passwd.rs"),
    )
    .expect_err("an escaping attr must be refused");
    assert!(err.to_string().contains("escapes the crate root"), "{err}");
}

#[test]
fn the_catalogue_is_deterministic() {
    let a = require_tree!();
    let b = catalogue().expect("second load");
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap(),
        "two loads of the same tree must be byte-identical"
    );
}

//! A host publishing GTS documents to a registry it spawns (GBX0419).
//!
//! The runtime admits every non-empty publication during the host's
//! preparation and spawns its children afterwards, so a publication whose
//! registry is a spawned child reached with no static endpoint is refused
//! before any gear runs (gears-rust `host_runtime.rs`
//! `check_child_registry_dependency`). Hand-built, because the shape needs a
//! publisher, its registry and a placement that splits them, and nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

#[path = "support/resolve_fixtures.rs"]
mod support;

use gearbox_engine::resolve::{Resolution, resolve};
use gearbox_ir::{
    Catalogue, ContractId, DiagnosticCode, Discovery, GtsPublicationDecl, ProductIntent, ProfileId,
    RequirementId, Severity,
};
use support::{catalogue_with_declared_edge, descriptor, gid, kubernetes, pin, self_hosted};

/// The contract `host` consumes from `provider` in the fixture.
fn registry() -> ContractId {
    ContractId::new("provider/Thing@v1").unwrap()
}

fn publication(crates: &[&str], registry: Option<ContractId>) -> GtsPublicationDecl {
    GtsPublicationDecl {
        crates: crates.iter().map(|c| (*c).to_owned()).collect(),
        entities: None,
        publisher: "::provider_sdk::publication".to_owned(),
        registry,
    }
}

/// `host` consumes `provider/Thing@v1` -- explicitly, as `authn-resolver`
/// does -- and publishes to it when `publication` is given.
fn catalogue(publication: Option<GtsPublicationDecl>) -> Catalogue {
    let mut catalogue = catalogue_with_declared_edge();
    let host = catalogue.gears.get_mut(&gid("host")).unwrap();
    assert_eq!(
        host.consumes[0].contract(),
        Some(&registry()),
        "the fixture's edge is the registry edge"
    );
    host.gts_publication = publication;
    catalogue.gears.insert(gid("other"), descriptor("other"));
    catalogue
}

/// The same edge as the catalogue projects it from a publication alone: the
/// synthetic `#contract.gts-publication[0]` requirement.
fn catalogue_with_synthetic_requirement() -> Catalogue {
    let mut catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let host = catalogue.gears.get_mut(&gid("host")).unwrap();
    host.consumes[0].id = RequirementId::new("host#contract.gts-publication[0]").unwrap();
    catalogue
}

/// Self-hosted, the host `host`, and `provider` spawned as the anchor of the
/// worker `registry`.
fn split() -> ProductIntent {
    let mut intent = self_hosted(&["host", "provider"], Discovery::Static, Some("target"));
    pin(&mut intent, "registry", "provider", 1);
    intent
}

fn local(catalogue: &Catalogue, intent: &ProductIntent) -> Resolution {
    resolve(catalogue, intent, &ProfileId::new("local").unwrap())
}

fn refusals(resolution: &Resolution) -> Vec<String> {
    resolution
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::PublicationToSpawnedRegistry)
        .map(|d| {
            assert_eq!(d.severity, Severity::Error);
            assert!(d.help.is_some(), "an error names its remedy");
            d.message.clone()
        })
        .collect()
}

/// The precondition every negative case depends on: the edge really is a
/// remote binding from the host into the spawned registry.
fn assert_split(resolution: &Resolution) {
    let binding = resolution
        .bindings
        .iter()
        .find(|b| b.consumer == gid("host") && b.contract == registry())
        .expect("the registry edge is bound");
    assert!(binding.is_remote(), "{binding:?}");
    assert!(binding.endpoint.is_none(), "{binding:?}");
    assert_eq!(binding.provider_application.as_str(), "registry");
    let host = resolution
        .partition
        .applications
        .iter()
        .find(|a| a.name == binding.consumer_application)
        .unwrap();
    assert_eq!(host.kind, gearbox_ir::ApplicationKind::Host);
}

#[test]
fn an_explicit_registry_consumption_into_a_spawned_registry_is_refused() {
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let resolution = local(&catalogue, &split());
    assert_split(&resolution);
    let refused = refusals(&resolution);
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert!(
        refused[0].contains("`host`") && refused[0].contains("`registry`"),
        "{}",
        refused[0]
    );
}

#[test]
fn the_synthetic_publication_requirement_is_refused_the_same() {
    let resolution = local(&catalogue_with_synthetic_requirement(), &split());
    assert_split(&resolution);
    assert_eq!(refusals(&resolution).len(), 1);
}

#[test]
fn entities_alone_make_a_publication_non_empty() {
    let mut decl = publication(&[], Some(registry()));
    decl.entities = Some("crate::entities".to_owned());
    let resolution = local(&catalogue(Some(decl)), &split());
    assert_eq!(refusals(&resolution).len(), 1);
}

#[test]
fn an_empty_publication_waits_on_nothing() {
    let resolution = local(
        &catalogue(Some(publication(&[], Some(registry())))),
        &split(),
    );
    assert_split(&resolution);
    assert!(refusals(&resolution).is_empty());
}

#[test]
fn a_gear_that_publishes_nothing_is_a_plain_consumer() {
    let resolution = local(&catalogue(None), &split());
    assert_split(&resolution);
    assert!(refusals(&resolution).is_empty());
}

#[test]
fn a_publication_to_another_registry_is_not_this_edge() {
    let other = ContractId::new("other/Registry@v1").unwrap();
    for registry in [Some(other), None] {
        let resolution = local(
            &catalogue(Some(publication(&["crate"], registry))),
            &split(),
        );
        assert_split(&resolution);
        assert!(refusals(&resolution).is_empty());
    }
}

#[test]
fn a_registry_bound_local_is_reached_in_process() {
    // The remedy the diagnostic names: the registry follows its publisher
    // into the host, and the publication is admitted in-process.
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let mut intent = self_hosted(&["host", "provider"], Discovery::Static, Some("target"));
    intent.bindings.push(gearbox_ir::BindingIntent {
        consumer: gid("host"),
        contract: registry(),
        mode: gearbox_ir::BindingMode::Local,
        transport: None,
        endpoint: None,
        critical: None,
        profiles: std::collections::BTreeSet::new(),
        declared_at: None,
    });
    let resolution = local(&catalogue, &intent);
    let binding = resolution
        .bindings
        .iter()
        .find(|b| b.consumer == gid("host") && b.contract == registry())
        .expect("the registry edge is bound");
    assert!(!binding.is_remote(), "{binding:?}");
    assert!(refusals(&resolution).is_empty());
}

#[test]
fn the_unpinned_default_split_is_refused_too() {
    // With no placement at all, the provider of a severable edge anchors a
    // worker of its own: the same spawned child, reached the same way.
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let intent = self_hosted(&["host", "provider"], Discovery::Static, Some("target"));
    let resolution = local(&catalogue, &intent);
    assert!(
        resolution
            .bindings
            .iter()
            .any(|b| b.consumer == gid("host") && b.contract == registry() && b.is_remote()),
        "{:#?}",
        resolution.bindings
    );
    assert_eq!(refusals(&resolution).len(), 1);
}

#[test]
fn a_registry_sharing_another_gears_worker_also_starts_too_late() {
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let mut intent = self_hosted(
        &["host", "provider", "other"],
        Discovery::Static,
        Some("target"),
    );
    pin(&mut intent, "registry", "other", 1);
    intent
        .application_pins
        .last_mut()
        .unwrap()
        .include
        .insert(gid("provider"));
    let resolution = local(&catalogue, &intent);
    assert!(
        resolution
            .bindings
            .iter()
            .any(|b| b.consumer == gid("host") && b.is_remote()),
        "the edge still crosses into the worker"
    );
    assert_eq!(refusals(&resolution).len(), 1);
}

#[test]
fn a_publisher_in_a_worker_spawns_nothing() {
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    let mut intent = split();
    intent.selected_gears.push(intent.selected_gears[0].clone());
    intent.selected_gears.last_mut().unwrap().gear = gid("other");
    pin(&mut intent, "publisher", "host", 1);
    let resolution = local(&catalogue, &intent);
    assert!(
        resolution.bindings.iter().any(|b| b.consumer == gid("host")
            && b.consumer_application.as_str() == "publisher"
            && b.is_remote()),
        "{:#?}",
        resolution.bindings
    );
    assert!(refusals(&resolution).is_empty());
}

#[test]
fn an_orchestrated_profile_spawns_nothing() {
    let catalogue = catalogue(Some(publication(&["crate"], Some(registry()))));
    for discovery in [Discovery::Static, Discovery::Directory] {
        let mut intent = kubernetes(&["host", "provider"], discovery);
        pin(&mut intent, "registry", "provider", 1);
        let resolution = resolve(&catalogue, &intent, &ProfileId::new("prod").unwrap());
        assert!(
            resolution
                .bindings
                .iter()
                .any(gearbox_ir::ResolvedBinding::is_remote),
            "{discovery:?}: the edge is split"
        );
        assert!(refusals(&resolution).is_empty(), "{discovery:?}");
    }
}

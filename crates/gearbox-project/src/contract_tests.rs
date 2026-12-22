//! Tests for contract projection, and especially for transports.
//!
//! Transports are the interesting half: they are projected from which
//! projection traits exist beside the base, which the contract-binding design
//! calls a compile-time guarantee. A contract with no `*Rest` trait is provably
//! local, and no amount of description can make it remote.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::path::PathBuf;

use gearbox_ir::Transport;

use super::*;
use crate::scan::scan_crate;
use crate::test_corpus::require;

fn file(src: &str) -> RustFile {
    RustFile {
        path: PathBuf::from("fixture.rs"),
        relative: PathBuf::from("fixture.rs"),
        ast: syn::parse_file(src).expect("fixture parses"),
    }
}

/// The contracts of a projection that rejected nothing.
fn accepted(projection: &ContractProjection) -> Vec<ProjectedContract> {
    assert!(
        projection.rejected.is_empty(),
        "the model rejected: {:?}",
        projection.rejected
    );
    projection.contracts.clone()
}

/// The one rejection of a projection, as its message.
fn rejection(projection: &ContractProjection) -> String {
    assert_eq!(projection.rejected.len(), 1, "{projection:?}");
    projection.rejected[0].error.to_string()
}

fn transports_of(contracts: &[ProjectedContract], ident: &str) -> Vec<&'static str> {
    contracts
        .iter()
        .find(|c| c.trait_ident == ident)
        .unwrap_or_else(|| panic!("no contract `{ident}`"))
        .transports
        .iter()
        .map(|t| t.as_str())
        .collect()
}

/// The api-contracts SDK from the sibling checkout, if present.
fn api_contracts_sdk() -> Option<Vec<RustFile>> {
    let dir = crate::test_corpus::corpus("examples/toolkit/api-contracts/api-contracts-sdk")?;
    Some(scan_crate(&dir).unwrap_or_else(|e| panic!("scan api-contracts-sdk: {e}")))
}

#[test]
fn a_contract_with_no_projection_is_local_only() {
    let src = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingExtension: Send + Sync {}
    "#;
    let contracts = accepted(&project_contracts(&[file(src)]));
    assert_eq!(
        transports_of(&contracts, "ThingExtension"),
        vec!["local"],
        "no projection trait means provably local; the structure of the code \
         rules out a remote binding, so the catalogue must too"
    );
}

#[test]
fn a_rest_projection_adds_rest() {
    let src = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi: Send + Sync {}
        pub trait ThingApiRest: ThingApi {}
    "#;
    let contracts = accepted(&project_contracts(&[file(src)]));
    assert_eq!(transports_of(&contracts, "ThingApi"), vec!["local", "rest"]);
}

#[test]
fn a_projection_must_actually_extend_the_base() {
    // A coincidentally-named trait that does not extend the base is not a
    // projection. Believing it were would put a transport in the catalogue that
    // no client can be generated for.
    let src = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi: Send + Sync {}
        pub trait ThingApiRest: Send + Sync {}
    "#;
    let contracts = accepted(&project_contracts(&[file(src)]));
    assert_eq!(transports_of(&contracts, "ThingApi"), vec!["local"]);
}

#[test]
fn versioned_projections_attach_to_their_own_major() {
    // `PaymentApiV2Rest` belongs to `PaymentApiV2`, not to `PaymentApi`. Getting
    // this wrong would give v1 a transport that only v2 has.
    let src = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi: Send + Sync {}
        #[toolkit::contract(gear = "g", version = "v2")]
        pub trait ThingApiV2: Send + Sync {}
        pub trait ThingApiV2Rest: ThingApiV2 {}
    "#;
    let contracts = accepted(&project_contracts(&[file(src)]));
    assert_eq!(transports_of(&contracts, "ThingApi"), vec!["local"]);
    assert_eq!(
        transports_of(&contracts, "ThingApiV2"),
        vec!["local", "rest"]
    );

    // The identity fields, which no test asserted even though every fixture
    // declares them. `gear` and `version` come from the attribute; `kind` from
    // the trait name's suffix, through the IR so GDL and the macro cannot
    // disagree about what `...Api` means.
    let v2 = contracts
        .iter()
        .find(|c| c.trait_ident == "ThingApiV2")
        .expect("v2 is projected");
    assert_eq!(v2.gear, "g");
    assert_eq!(v2.version, "v2");
    assert_eq!(v2.kind, gearbox_ir::ContractKind::Api);
    assert_eq!(
        v2.base_name, "ThingApi",
        "the trailing major is stripped, so v1 and v2 are one family"
    );
}

/// A rejected declaration is reported, not skipped: skipping would drop a
/// contract the SDK really declares, and every `provide` and `consume` naming
/// that trait would then read as pointing at a trait nobody wrote.
#[test]
fn a_contract_attribute_with_no_version_is_an_error_not_a_skip() {
    let src = r#"
        #[toolkit::contract(gear = "g")]
        pub trait ThingApi: Send + Sync {}
    "#;
    let err = rejection(&project_contracts(&[file(src)]));
    assert!(err.contains("version"), "got: {err}");
}

#[test]
fn a_contract_attribute_with_no_gear_is_an_error_too() {
    let src = r#"
        #[toolkit::contract(version = "v1")]
        pub trait ThingApi: Send + Sync {}
    "#;
    let err = rejection(&project_contracts(&[file(src)]));
    assert!(err.contains("gear"), "got: {err}");
}

/// A transport ident this does not model used to be dropped from the set, so the
/// provider came back with fewer transports than the attribute lists -- a
/// provider quietly reading as local-only, which is the plausible wrong answer
/// `project_provides` refuses everywhere else.
#[test]
fn an_unmodelled_transport_ident_is_reported_not_dropped() {
    let parsed = syn::parse_file(
        r"
        #[toolkit::provides(contract = sdk::ThingApi, local = Self::f, transports = [local, quic])]
        pub struct G;
        ",
    )
    .expect("fixture parses");
    let attrs = match parsed.items.first().expect("one item") {
        syn::Item::Struct(s) => s.attrs.clone(),
        other => panic!("expected a struct, got {other:?}"),
    };
    let err = project_provides(&attrs).unwrap_err();
    assert!(err.to_string().contains("quic"), "got: {err}");
}

#[test]
fn real_tree_v1_has_grpc_and_v2_does_not() {
    // The decisive case, and the reason transports must not be declared:
    // api-contracts-sdk has PaymentApiRest, PaymentApiGrpc and PaymentApiV2Rest
    // -- but no PaymentApiV2Grpc.
    let files = require!(api_contracts_sdk());
    let contracts = accepted(&project_contracts(&files));

    assert_eq!(
        transports_of(&contracts, "PaymentApi"),
        vec!["local", "rest", "grpc"],
        "v1 has both projections"
    );
    assert_eq!(
        transports_of(&contracts, "PaymentApiV2"),
        vec!["local", "rest"],
        "v2 has no gRPC projection, so gRPC is not available for it"
    );
}

#[test]
fn transport_order_is_stable() {
    // The set is ordered by the IR's own enum order, not by declaration order,
    // so a catalogue built from the same tree is byte-identical.
    let a = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi: Send + Sync {}
        pub trait ThingApiGrpc: ThingApi {}
        pub trait ThingApiRest: ThingApi {}
    "#;
    let b = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi: Send + Sync {}
        pub trait ThingApiRest: ThingApi {}
        pub trait ThingApiGrpc: ThingApi {}
    "#;
    assert_eq!(
        transports_of(&accepted(&project_contracts(&[file(a)])), "ThingApi"),
        transports_of(&accepted(&project_contracts(&[file(b)])), "ThingApi"),
    );
    assert_eq!(
        transports_of(&accepted(&project_contracts(&[file(a)])), "ThingApi"),
        vec![
            Transport::Local.as_str(),
            Transport::Rest.as_str(),
            Transport::Grpc.as_str()
        ],
    );
}

// ---------------------------------------------------------------- provides

fn provides(src: &str) -> Vec<ProjectedProvide> {
    let file = syn::parse_file(src).expect("fixture parses");
    let attrs = match file.items.first().expect("one item") {
        syn::Item::Struct(s) => s.attrs.clone(),
        other => panic!("expected a struct, got {other:?}"),
    };
    project_provides(&attrs).expect("attributes parse")
}

#[test]
fn a_provider_states_the_transports_it_wires_up() {
    // Distinct from what the contract *could* support: the sdk may declare a
    // gRPC projection while this provider leaves it behind an opt-in feature.
    let got = provides(
        r"
        #[toolkit::provides(
            contract   = api_contracts_sdk::PaymentApi,
            local      = Self::build_local,
            transports = [local, rest],
        )]
        pub struct ApiContracts;
    ",
    );
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].contract_ident, "PaymentApi");
    assert_eq!(
        got[0]
            .transports
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>(),
        vec!["local", "rest"]
    );
}

#[test]
fn stacked_provides_are_read_separately() {
    let got = provides(
        r"
        #[toolkit::provides(contract = sdk::PaymentApi, local = Self::v1, transports = [local, rest])]
        #[toolkit::provides(contract = sdk::PaymentApiV2, local = Self::v2, transports = [local])]
        pub struct ApiContracts;
    ",
    );
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].contract_ident, "PaymentApi");
    assert_eq!(got[1].contract_ident, "PaymentApiV2");
}

/// The model's rule, and a change from the hand-written parser, which added
/// `local` to every provider. The macro takes an explicit list as written, so a
/// REST- or gRPC-only provider generates no local factory and the catalogue
/// must not claim one.
#[test]
fn an_explicit_transport_list_is_taken_as_written() {
    let got = provides(
        r"
        #[toolkit::provides(contract = sdk::ThingApi, transports = [rest])]
        pub struct G;
    ",
    );
    assert_eq!(
        got[0].transports.iter().copied().collect::<Vec<_>>(),
        [Transport::Rest]
    );

    let grpc_only = provides(
        r"
        #[toolkit::provides(contract = cluster_sdk::contract::ClusterCacheApi, transports = [grpc])]
        pub struct G;
    ",
    );
    assert!(!grpc_only[0].transports.contains(&Transport::Local));
}

#[test]
fn an_omitted_transport_list_means_local_only() {
    let got = provides(
        r"
        #[toolkit::provides(contract = sdk::ThingApi, local = Self::build)]
        pub struct G;
    ",
    );
    assert_eq!(
        got[0].transports.iter().copied().collect::<Vec<_>>(),
        [Transport::Local]
    );
}

/// `local` is in the list, so the macro needs a factory for it; a provider
/// without one does not compile, and is not read as one.
#[test]
fn a_local_transport_without_a_factory_is_an_error() {
    let file = syn::parse_file(
        "#[toolkit::provides(contract = sdk::ThingApi, transports = [local])] pub struct G;",
    )
    .unwrap();
    let attrs = match file.items.first().unwrap() {
        syn::Item::Struct(s) => s.attrs.clone(),
        _ => unreachable!(),
    };
    let err = project_provides(&attrs).unwrap_err();
    assert!(err.to_string().contains("local"), "got: {err}");
}

/// The list form, which the hand-written parser could not read at all: it
/// expected one path after `contract =`. Top-level `transports` applies to
/// every entry that does not set its own.
#[test]
fn one_provides_attribute_can_list_several_contracts() {
    let got = provides(
        r"
        #[toolkit::provides(
            contract = [sdk::AApi(local = Self::a), sdk::BApi(local = Self::b, transports = [local, grpc])],
            transports = [local, rest],
        )]
        pub struct G;
    ",
    );
    let read: Vec<(&str, Vec<Transport>)> = got
        .iter()
        .map(|p| {
            (
                p.contract_ident.as_str(),
                p.transports.iter().copied().collect(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("AApi", vec![Transport::Local, Transport::Rest]),
            ("BApi", vec![Transport::Local, Transport::Grpc]),
        ]
    );
}

/// The contract-macro spellings are the model's: `toolkit_contract::provides`
/// counts, and `gears_toolkit::provides` -- a Gearbox-only addition -- does not.
#[test]
fn provides_is_matched_by_the_models_spellings() {
    let file = syn::parse_file(
        r"
        #[toolkit_contract::provides(contract = sdk::AApi, local = Self::a)]
        #[gears_toolkit::provides(contract = sdk::BApi, local = Self::b)]
        #[provides(contract = sdk::CApi, local = Self::c)]
        pub struct G;
        ",
    )
    .unwrap();
    let attrs = match file.items.first().unwrap() {
        syn::Item::Struct(s) => s.attrs.clone(),
        _ => unreachable!(),
    };
    let idents: Vec<String> = project_provides(&attrs)
        .unwrap()
        .into_iter()
        .map(|p| p.contract_ident)
        .collect();
    assert_eq!(idents, ["AApi", "CApi"]);
}

/// An argument the model does not know is the model's error, at that
/// argument -- not dropped so the rest of the attribute can be read.
#[test]
fn an_unknown_provides_argument_is_an_error_at_that_argument() {
    let file = syn::parse_file(
        "#[toolkit::provides(contract = sdk::ThingApi, local = Self::f, arrives_later = 1)] pub struct G;",
    )
    .unwrap();
    let attrs = match file.items.first().unwrap() {
        syn::Item::Struct(s) => s.attrs.clone(),
        _ => unreachable!(),
    };
    let err = project_provides(&attrs).unwrap_err();
    assert!(err.to_string().contains("arrives_later"), "got: {err}");
    let at = err.span().start();
    assert_eq!((at.line, at.column), (1, 63), "at `arrives_later`");
}

/// The model reads `contract = ...` as an expression path, where generic
/// arguments need a turbofish; the hand-written parser read a type path and
/// accepted `sdk::ThingApi<T>`. The macro is what the tree compiles against, so
/// the written-as-type form is now refused rather than quietly projected.
#[test]
fn a_generic_contract_path_is_refused_as_the_macro_refuses_it() {
    let file = syn::parse_file(
        "#[toolkit::provides(contract = sdk::ThingApi<u8>, local = Self::f)] pub struct G;",
    )
    .unwrap();
    let attrs = match file.items.first().unwrap() {
        syn::Item::Struct(s) => s.attrs.clone(),
        _ => unreachable!(),
    };
    assert!(project_provides(&attrs).is_err());
}

#[test]
fn an_unreadable_provides_is_an_error_not_a_silent_local_only() {
    // The failure mode this guards: an earlier draft swallowed the parse error
    // and returned a provider with only `local`, which looks plausible and is
    // wrong. Refusing is what makes the mistake visible.
    let file = syn::parse_file(
        r"
        #[toolkit::provides(local = Self::f, transports = [local, rest])]
        pub struct G;
    ",
    )
    .unwrap();
    let attrs = match file.items.first().unwrap() {
        syn::Item::Struct(s) => s.attrs.clone(),
        _ => unreachable!(),
    };
    let err = project_provides(&attrs).unwrap_err();
    assert!(err.to_string().contains("contract"), "got: {err}");
}

#[test]
fn the_real_provider_offers_less_than_the_contract_allows() {
    // The case that caught the original mistake. api-contracts-sdk declares
    // PaymentApiGrpc, so gRPC is possible for v1 -- but the gear's own attribute
    // says `[local, rest]`, because the gRPC client is behind an opt-in feature.
    // Projecting the contract's possibilities as the provider's offer would put
    // a binding in the catalogue that the build does not produce.
    let files = require!(api_contracts_sdk());
    let contracts = accepted(&project_contracts(&files));
    assert!(
        transports_of(&contracts, "PaymentApi").contains(&"grpc"),
        "the contract can support gRPC"
    );

    let gear = crate::test_corpus::corpus("examples/toolkit/api-contracts/api-contracts")
        .expect("gear crate");
    let gear_files = scan_crate(&gear).expect("scan");
    let attrs: Vec<syn::Attribute> = gear_files
        .iter()
        .flat_map(|f| f.ast.items.iter())
        .filter_map(|i| match i {
            syn::Item::Struct(s) => Some(s.attrs.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let offered = project_provides(&attrs).expect("attributes parse");

    let v1 = offered
        .iter()
        .find(|p| p.contract_ident == "PaymentApi")
        .expect("v1 is provided");
    assert!(
        !v1.transports.contains(&Transport::Grpc),
        "the provider does not wire gRPC, whatever the contract allows"
    );
}

fn consumes_of(src: &str) -> syn::Result<Vec<crate::contract::ProjectedConsume>> {
    let file = syn::parse_file(src).expect("fixture parses");
    match file.items.first().expect("one item") {
        syn::Item::Struct(s) => crate::contract::project_consumes(&s.ident, &s.attrs),
        other => panic!("expected a struct, got {other:?}"),
    }
}

fn consumes(src: &str) -> Vec<crate::contract::ProjectedConsume> {
    consumes_of(src).expect("attributes parse")
}

#[test]
fn a_consumers_from_is_read_verbatim_and_the_attributes_stack() {
    // Both spellings the corpus actually carries, on one struct: the consumer
    // example declares two majors of one family from the same gear.
    let got = consumes(
        r#"
        #[toolkit::gear(name = "api-contracts-consumer", capabilities = [rest])]
        #[toolkit::consumes(contract = api_contracts_sdk::PaymentApi, from = "api-contracts")]
        #[toolkit::consumes(contract = api_contracts_sdk::PaymentApiV2, from = "api-contracts")]
        pub struct ApiContractsConsumer;
        "#,
    );
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].contract_ident, "PaymentApi");
    assert_eq!(got[1].contract_ident, "PaymentApiV2");
    // Verbatim: this is a directory lookup key and normalising it would make
    // the generated override key miss the one the runtime reads.
    assert!(got.iter().all(|c| c.from == "api-contracts"));
    assert!(got.iter().all(|c| c.resolving_client.is_none()));
}

#[test]
fn the_third_argument_is_projected_rather_than_dropped() {
    let got = consumes(
        r#"
        #[consumes(
            contract = sdk::ThingApi,
            from = "provider",
            resolving_client = sdk::rest::ThingApiRestResolvingClient,
        )]
        pub struct G;
        "#,
    );
    assert_eq!(
        got[0].resolving_client.as_deref(),
        Some("sdk::rest::ThingApiRestResolvingClient")
    );
}

#[test]
fn a_consumes_with_no_from_is_a_parse_error_rather_than_a_guess() {
    // The macro requires `from`, so a crate without it does not build; reading
    // it as absent would invent a consumption pointing nowhere.
    let err =
        consumes_of("#[toolkit::consumes(contract = sdk::ThingApi)] pub struct G;").unwrap_err();
    assert!(err.to_string().contains("from"), "{err}");
}

/// `transport` was not read at all by the hand-written parser, so a gRPC
/// consumer projected exactly like a REST one.
#[test]
fn a_consumers_transport_is_projected_and_defaults_to_rest() {
    let got = consumes(
        r#"
        #[toolkit::consumes(contract = sdk::AApi, from = "a")]
        #[toolkit::consumes(contract = sdk::BApi, from = "b", transport = grpc)]
        pub struct G;
        "#,
    );
    assert_eq!(
        got.iter().map(|c| c.transport).collect::<Vec<_>>(),
        [Transport::Rest, Transport::Grpc]
    );
}

/// The list form, with a top-level `from` and `transport` that each entry
/// inherits unless it sets its own -- the model applies the defaults.
#[test]
fn one_consumes_attribute_can_list_several_contracts() {
    let got = consumes(
        r#"
        #[toolkit::consumes(
            from = "registry",
            contract = [sdk::PlatformApi, sdk::TenantApi(from = "tenants", transport = grpc)],
        )]
        pub struct G;
        "#,
    );
    let read: Vec<(&str, &str, Transport)> = got
        .iter()
        .map(|c| (c.contract_ident.as_str(), c.from.as_str(), c.transport))
        .collect();
    assert_eq!(
        read,
        [
            ("PlatformApi", "registry", Transport::Rest),
            ("TenantApi", "tenants", Transport::Grpc),
        ]
    );
}

/// The macro gives a gear one client per contract, so a contract consumed by
/// two stacked attributes is an error at the upper one.
#[test]
fn a_contract_consumed_twice_is_an_error() {
    assert!(
        consumes_of(
            r#"
            #[toolkit::consumes(contract = sdk::AApi, from = "a")]
            #[toolkit::consumes(contract = sdk::AApi, from = "b")]
            pub struct G;
            "#,
        )
        .is_err()
    );
}

// ------------------------------------------------------------ naming rules

fn contract_named(name: &str, version: &str) -> ContractProjection {
    let src = format!(
        "#[toolkit::contract(gear = \"g\", version = \"{version}\")]\npub trait {name}: Send + Sync {{}}\n"
    );
    project_contracts(&[file(&src)])
}

/// The vectors the IR once tested its own copy of the macro's rule against.
/// The copy and that test are gone; the projection asks the model, and these
/// pin the outcomes the catalogue depends on.
#[test]
fn contracts_classify_by_suffix_ignoring_the_major_marker() {
    use gearbox_ir::ContractKind::{Api, Backend, Embedded, Extension};
    for (name, version, kind, base) in [
        ("PaymentApi", "v1", Api, "PaymentApi"),
        ("PaymentApiV2", "v2", Api, "PaymentApi"),
        ("FooBackendV10", "v10", Backend, "FooBackend"),
        ("FooEmbeddedV2", "v2", Embedded, "FooEmbedded"),
        ("FooExtensionV2", "v2", Extension, "FooExtension"),
        (
            "TypesRegistryEmbedded",
            "v1",
            Embedded,
            "TypesRegistryEmbedded",
        ),
    ] {
        let contract = accepted(&contract_named(name, version)).remove(0);
        assert_eq!(contract.kind, kind, "{name}");
        assert_eq!(contract.base_name, base, "{name}");
    }
}

/// A name with no contract-type suffix is the macro's compile error. It used
/// to vanish from the projection without a word; now it is reported where the
/// trait name is written, and nothing about it is guessed.
#[test]
fn a_name_with_no_contract_suffix_is_rejected_at_the_name() {
    for name in [
        "PaymentServiceV2",
        "PaymentClient",
        "PaymentApiRest",
        "Payment",
    ] {
        let projection = contract_named(name, "v1");
        assert!(projection.contracts.is_empty(), "{name}");
        let err = rejection(&projection);
        assert!(err.contains("suffix"), "{name}: {err}");
        let at = projection.rejected[0].error.span().start();
        assert_eq!((at.line, at.column), (2, 10), "{name}: at the trait name");
    }
}

/// A `V<digits>` marker that disagrees with `version` is the macro's compile
/// error too. It used to be projected anyway with the declared version; now
/// it is reported, and the declaration is not half-believed.
#[test]
fn a_marker_that_disagrees_with_version_is_rejected() {
    let projection = contract_named("PaymentApiV2", "v1");
    assert!(projection.contracts.is_empty());
    assert!(rejection(&projection).contains("v2"));
}

/// One rejected trait does not take the crate's other contracts with it.
#[test]
fn a_rejected_contract_does_not_hide_its_neighbours() {
    let projection = project_contracts(&[file(
        r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait PaymentService: Send + Sync {}
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait PaymentApi: Send + Sync {}
        "#,
    )]);
    assert_eq!(projection.rejected.len(), 1);
    assert_eq!(projection.contracts.len(), 1);
    assert_eq!(projection.contracts[0].trait_ident, "PaymentApi");
}

/// ADR-0007 keeps a v1 name unmarked when v2 is added beside it, so an
/// unmarked name is unconstrained by `version`.
#[test]
fn an_unmarked_name_is_unconstrained_by_version() {
    let contract = accepted(&contract_named("PaymentApi", "v2")).remove(0);
    assert_eq!(contract.version, "v2");
}

/// A contract trait may itself be generic; nothing about its identity changes.
#[test]
fn a_generic_contract_trait_projects() {
    let src = r#"
        #[toolkit::contract(gear = "g", version = "v1")]
        pub trait ThingApi<T: Send>: Send + Sync {}
        pub trait ThingApiRest<T: Send>: ThingApi<T> {}
    "#;
    let contracts = accepted(&project_contracts(&[file(src)]));
    assert_eq!(transports_of(&contracts, "ThingApi"), vec!["local", "rest"]);
}

#[test]
fn an_unknown_contract_argument_is_rejected_at_that_argument() {
    let projection = project_contracts(&[file(
        r#"#[toolkit::contract(gear = "g", version = "v1", arrives_later = "x")]
pub trait ThingApi: Send + Sync {}"#,
    )]);
    assert!(projection.contracts.is_empty());
    rejection(&projection);
    let at = projection.rejected[0].error.span().start();
    assert_eq!((at.line, at.column), (1, 48), "at `arrives_later`");
}

#[test]
fn the_contract_attribute_is_matched_by_the_models_spellings() {
    let contracts = accepted(&project_contracts(&[file(
        r#"
        #[toolkit_contract::contract(gear = "g", version = "v1")]
        pub trait AApi: Send + Sync {}
        #[contract(gear = "g", version = "v1")]
        pub trait BApi: Send + Sync {}
        #[gears_toolkit::contract(gear = "g", version = "v1")]
        pub trait CApi: Send + Sync {}
        "#,
    )]));
    let idents: Vec<&str> = contracts.iter().map(|c| c.trait_ident.as_str()).collect();
    assert_eq!(idents, ["AApi", "BApi"]);
}

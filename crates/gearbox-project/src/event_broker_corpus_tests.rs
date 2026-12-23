//! Event Broker -- and a gRPC-only provider -- read from the real `gears-rust`
//! tree.
//!
//! The gear that broke the hand-written parser: its `#[toolkit::gear]` carries
//! a second nested list, `gts_publication(...)`, beside `lifecycle(...)`, and
//! its `#[toolkit::consumes]` uses the list form. Before the toolkit model the
//! first failed with "expected `=`" and the gear did not project at all.
//!
//! The same shapes are pinned by fixtures in `gear_tests`, so ordinary CI covers
//! them without the sibling checkout. This test is the check that the fixtures
//! still describe the real source: it skips when the corpus is not reachable,
//! and `GEARBOX_CORPUS_REQUIRED=1` makes that a failure.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use gearbox_ir::Transport;

use crate::attribute::gear_attribute_sites;
use crate::scan::scan_crate;
use crate::test_corpus::{corpus, require};

const GEAR: &str = "gears/system/event-broker/event-broker";
const SDK: &str = "gears/system/event-broker/event-broker-sdk";

#[test]
fn the_real_event_broker_gear_projects() {
    let dir = require!(corpus(GEAR));
    let files = scan_crate(&dir).unwrap_or_else(|e| panic!("scan {GEAR}: {e}"));
    let sites = gear_attribute_sites(&files);
    assert_eq!(sites.len(), 1, "Event Broker declares one gear: {sites:?}");
    let gear = crate::gear::project_gear(&sites[0])
        .unwrap_or_else(|e| panic!("the real Event Broker gear does not project: {e}"));

    assert_eq!(gear.name, "event-broker");
    assert_eq!(gear.struct_ident, "EventBrokerModule");
    for cap in ["db", "rest", "stateful"] {
        assert!(
            gear.runtime_caps.iter().any(|c| c == cap),
            "`{cap}` missing from {:?}",
            gear.runtime_caps
        );
    }
    assert!(
        gear.lifecycle
            .as_ref()
            .and_then(|l| l.entry.as_deref())
            .is_some(),
        "lifecycle(...) is read: {:?}",
        gear.lifecycle
    );
    assert!(
        gear.gts_publication.is_some() && gear.unmodelled.is_empty(),
        "gts_publication(...) is read and carried, not a parse failure or a gap: {:?} {:?}",
        gear.gts_publication,
        gear.unmodelled
    );

    // The list form of `#[toolkit::consumes]`: exactly two clients, both REST,
    // both owned by the gear (the attribute sits above `#[toolkit::gear]`).
    let consumed: Vec<(&str, &str, Transport, &str)> = gear
        .consumes
        .iter()
        .map(|c| {
            (
                c.contract_ident.as_str(),
                c.from.as_str(),
                c.transport,
                c.owner_gear.as_str(),
            )
        })
        .collect();
    assert_eq!(
        consumed,
        [
            (
                "AuthZResolverApi",
                "authz-resolver",
                Transport::Rest,
                "event-broker"
            ),
            (
                "PlatformTypesRegistryApi",
                "types-registry",
                Transport::Rest,
                "event-broker"
            ),
        ],
        "Event Broker's two REST clients"
    );
}

/// Every `#[toolkit::contract]` in the SDK reads through the model: nothing
/// rejected, so nothing a provide or consume names is missing.
#[test]
fn the_real_event_broker_sdk_projects() {
    let dir = require!(corpus(SDK));
    let files = scan_crate(&dir).unwrap_or_else(|e| panic!("scan {SDK}: {e}"));
    let projection = crate::contract::project_contracts(&files);
    assert!(
        projection.rejected.is_empty(),
        "the model rejects declarations in the real Event Broker SDK: {:?}",
        projection
            .rejected
            .iter()
            .map(|r| format!("{}: {}", r.location().uri, r.error))
            .collect::<Vec<_>>()
    );
}

/// A real provider that offers gRPC and nothing else, read from the corpus.
///
/// The change in meaning this pins: the hand-written parser added `local` to
/// every provider, so a gRPC-only one claimed an in-process binding the macro
/// never generates. The model takes an explicit list as written. Searched for
/// rather than named, so the test follows the provider if it moves; it fails if
/// the corpus no longer has one, because then the claim is untested.
#[test]
fn a_real_grpc_only_provider_has_no_local_transport() {
    let root = require!(crate::test_corpus::corpus_root());
    let mut grpc_only = Vec::new();
    let crates = walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some("target" | ".git" | "node_modules")
            )
        })
        .filter_map(Result::ok)
        .filter(|e| e.file_name() == "Cargo.toml")
        .filter_map(|e| e.path().parent().map(std::path::Path::to_path_buf));
    for dir in crates {
        let Ok(files) = scan_crate(&dir) else {
            continue;
        };
        for item in files.iter().flat_map(|f| f.ast.items.iter()) {
            let syn::Item::Struct(s) = item else { continue };
            let provides = crate::contract::project_provides(&s.attrs)
                .unwrap_or_else(|e| panic!("{}: {} does not project: {e}", dir.display(), s.ident));
            for provide in provides {
                if provide.transports.iter().eq([Transport::Grpc].iter()) {
                    grpc_only.push(format!("{} ({})", provide.contract_ident, s.ident));
                }
            }
        }
    }
    eprintln!(
        "gRPC-only providers in the corpus: {}",
        grpc_only.join(", ")
    );
    assert!(
        !grpc_only.is_empty(),
        "no gRPC-only provider found in the corpus, so the rule is untested"
    );
}

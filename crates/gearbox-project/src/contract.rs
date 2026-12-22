//! Projecting contract identity from `#[toolkit::contract]`.
//!
//! A contract's gear, version and kind are owned by the SDK crate that declares
//! the trait, not by whoever provides or consumes it. That is why `sdk` remains
//! a declared field in `gear.gdl`: it tells the projector which crate to scan,
//! which is not the same as restating what it will find there.
//!
//! None of the four attributes is parsed here. `#[toolkit::contract]`,
//! `#[toolkit::provides]` and `#[toolkit::consumes]` are read by
//! `toolkit_macro_model` -- the library the macros themselves parse with -- and
//! so are the naming rules: the kind from the trait-name suffix, the trailing
//! `V<digits>` marker, the default transports, who owns a consumer's client.
//! This module maps the model's records onto the catalogue's types.
//!
//! What remains local is not an attribute: which `*Rest` / `*Grpc` projection
//! traits sit beside a contract (see [`ProjectedContract::transports`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gearbox_ir::{ContractKind, Transport};
use toolkit_macro_model::contract::consumes::{ConsumedContract, ConsumesDecl, owner_gear};
use toolkit_macro_model::contract::provides::{ProvidedContract, ProvidesDecl};
use toolkit_macro_model::contract::{ContractDecl, is_contract_attribute, strip_version_suffix};

use crate::scan::RustFile;

/// A contract as its own `#[toolkit::contract]` declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedContract {
    /// The trait identifier as written, e.g. `PaymentApiV2`. The join key a
    /// `provide`/`consume` uses to find this.
    pub trait_ident: String,
    /// The base name with any trailing major marker stripped, e.g. `PaymentApi`.
    pub base_name: String,
    /// `gear = "..."` -- the owning gear.
    pub gear: String,
    /// `version = "..."`, exactly as written.
    pub version: String,
    /// Derived from the trait name's suffix.
    pub kind: ContractKind,
    /// Which transports this contract can actually be bound over.
    ///
    /// Projected from which projection traits exist beside the base, never
    /// declared. The contract-binding design calls this a compile-time
    /// guarantee: "the absence of a transport projection is a compile-time
    /// guarantee that the contract is local-only [...] An Extension with no
    /// projection is provably local" (`toolkit-contract-binding/DESIGN.md`).
    ///
    /// Declaring it would let a description claim a remote binding that
    /// provably cannot exist, which is the one thing the structure of the code
    /// already rules out.
    pub transports: BTreeSet<Transport>,
    /// The file it was found in, relative to the crate's `src/`.
    pub relative: std::path::PathBuf,
}

/// A toolkit declaration the model rejects, where it was written.
///
/// The macro rejects the same declaration, so the crate does not compile; the
/// error is the model's own, at the offending token, and `path` is the file it
/// is in so a diagnostic can point there
/// ([`crate::attribute::source_location`]).
#[derive(Debug, Clone)]
pub struct RejectedDeclaration {
    pub path: PathBuf,
    pub error: syn::Error,
}

impl RejectedDeclaration {
    /// Where the model put the error.
    #[must_use]
    pub fn location(&self) -> gearbox_ir::Location {
        crate::attribute::source_location(&self.path, self.error.span())
    }
}

/// What a scan of an SDK crate's `#[toolkit::contract]` traits found.
#[derive(Debug, Clone, Default)]
pub struct ContractProjection {
    /// Every contract the model accepts, sorted by trait ident.
    pub contracts: Vec<ProjectedContract>,
    /// Every contract declaration the model rejects, in scan order.
    pub rejected: Vec<RejectedDeclaration>,
}

/// What one `#[toolkit::provides]` on a gear states.
///
/// Distinct from [`ProjectedContract::transports`], and the distinction matters:
/// the SDK's projection traits say which transports the *contract* could be
/// bound over, while this says which of them *this provider* actually wires up.
/// `api-contracts` is the live example -- `PaymentApiGrpc` exists, so gRPC is
/// possible, but the gear declares `transports = [local, rest]` because the
/// gRPC client sits behind an opt-in Cargo feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedProvide {
    /// The contract trait's ident, from the `contract = path::Trait` argument
    /// or one entry of `contract = [..]`.
    pub contract_ident: String,
    /// The transports this provider wires up, as the model resolves them:
    /// `[local]` when `transports` is omitted, and otherwise exactly the list
    /// written -- a gRPC-only provider has no in-process form, and recording
    /// one would claim a local binding the macro never generates.
    pub transports: BTreeSet<Transport>,
}

impl ProjectedProvide {
    /// The catalogue's view of one model entry.
    pub(crate) fn from_model(entry: &ProvidedContract) -> syn::Result<Self> {
        Ok(Self {
            contract_ident: entry.contract_ident()?.to_string(),
            transports: entry
                .transports
                .iter()
                .copied()
                .map(provided_transport)
                .collect(),
        })
    }
}

const fn provided_transport(
    transport: toolkit_macro_model::contract::provides::Transport,
) -> Transport {
    use toolkit_macro_model::contract::provides::Transport as Model;
    match transport {
        Model::Local => Transport::Local,
        Model::Rest => Transport::Rest,
        Model::Grpc => Transport::Grpc,
    }
}

/// Every `#[toolkit::provides]` in `attrs`, one entry per provided contract.
///
/// The attribute stacks, and one attribute may list several contracts
/// (`contract = [A(..), B(..)]`), so this returns a flat list in declaration
/// order.
///
/// # Errors
/// Returns the model's error rather than skipping an attribute it rejects. An
/// earlier draft swallowed it, and the result was a provider that quietly came
/// back as local-only -- a plausible answer, and the wrong one. A transport or
/// an argument the model does not know is such an error.
pub fn project_provides(attrs: &[syn::Attribute]) -> syn::Result<Vec<ProjectedProvide>> {
    let mut out = Vec::new();
    for attr in attrs {
        if !is_contract_attribute(attr, "provides") {
            continue;
        }
        for entry in &ProvidesDecl::from_attribute(attr)?.contracts {
            out.push(ProjectedProvide::from_model(entry)?);
        }
    }
    Ok(out)
}

/// What one `#[toolkit::consumes]` states.
///
/// The mirror of [`ProjectedProvide`], and new: the engine had never read this
/// attribute at all. `ProjectedGear` carried no `consumes`, so the only
/// statement of which gear a consumption points at was the description's
/// `consume(from_ = ...)`, and nothing compared the two -- while the runtime
/// reads the attribute's spelling and only the attribute's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedConsume {
    /// The contract trait's ident, from the `contract = path::Trait` argument.
    /// The join key against [`ProjectedContract::trait_ident`], exactly as
    /// [`ProjectedProvide::contract_ident`] is.
    pub contract_ident: String,
    /// `from = "..."`, verbatim. The macro emits this as `dep_gear` and the
    /// runtime uses it as a directory lookup key, so it must not be normalised
    /// on the way through.
    pub from: String,
    /// `resolving_client = path::Type`, as written; `None` when none is.
    ///
    /// The written override only: the default the macro derives from the
    /// contract path and [`transport`](Self::transport) is the model's to
    /// compute, and nothing here joins on it.
    pub resolving_client: Option<String>,
    /// `transport = rest | grpc`, as the model resolves it (`rest` when
    /// omitted): which resolving client the consumer is generated with.
    pub transport: Transport,
    /// The gear the runtime registers this client for, and so the config key
    /// `gears.<owner_gear>.clients.consumes.<from>`.
    ///
    /// The model's `owner_gear`: the declared `name` when `#[toolkit::gear]` is
    /// written *below* this attribute (it has not expanded yet), otherwise the
    /// kebab-case of the struct identifier. GBX0206 reports one that is not
    /// the gear's name, because the override key is then unreachable.
    pub owner_gear: String,
}

impl ProjectedConsume {
    /// The catalogue's view of one model entry, top-level defaults applied.
    pub(crate) fn from_model(entry: &ConsumedContract, owner_gear: &str) -> syn::Result<Self> {
        Ok(Self {
            contract_ident: entry.contract_ident()?.to_string(),
            from: entry.from.clone(),
            resolving_client: entry.resolving_client.as_ref().map(crate::gear::path_text),
            transport: consumed_transport(entry.transport),
            owner_gear: owner_gear.to_owned(),
        })
    }
}

/// A consumed contract's client is always remote.
const fn consumed_transport(
    transport: toolkit_macro_model::contract::consumes::Transport,
) -> Transport {
    use toolkit_macro_model::contract::consumes::Transport as Model;
    match transport {
        Model::Rest => Transport::Rest,
        Model::Grpc => Transport::Grpc,
    }
}

/// Every `#[toolkit::consumes]` among `attrs`, the attributes of the gear item
/// named `ident` (a struct or an enum), one entry per consumed contract.
///
/// Stacks the same way `#[toolkit::provides]` does, and one attribute may list
/// several contracts (`contract = [A(from = ..), B(from = ..)]`, which is how
/// Event Broker writes it). Each attribute is read against the attributes
/// written below it, as the macro expands it: that decides its owner, and a
/// contract consumed twice is an error because the gear would get one client
/// for both.
///
/// A `#[cfg(...)]`-gated attribute is read as unconditional, the same
/// limitation [`project_provides`] has and `ProjectedGear::conditional` records
/// for the gear attribute itself. No corpus gear does it.
///
/// # Errors
/// Returns the model's error rather than skipping an attribute it rejects, for
/// the reason [`project_provides`] does.
pub fn project_consumes(
    ident: &syn::Ident,
    attrs: &[syn::Attribute],
) -> syn::Result<Vec<ProjectedConsume>> {
    let mut out = Vec::new();
    for (index, attr) in attrs.iter().enumerate() {
        if !is_contract_attribute(attr, "consumes") {
            continue;
        }
        let below = &attrs[index + 1..];
        let owner = owner_gear(ident, below);
        for entry in &ConsumesDecl::from_attribute(attr, below)?.contracts {
            out.push(ProjectedConsume::from_model(entry, &owner)?);
        }
    }
    Ok(out)
}

/// Whether `item_trait` extends `base` -- i.e. names it as a supertrait.
///
/// Checked rather than trusting the name: `PaymentApiRest: PaymentApi` is a
/// projection, while a coincidentally-named trait that does not extend the base
/// is not one, and treating it as one would put a transport in the catalogue
/// that no client can be generated for.
fn extends(item_trait: &syn::ItemTrait, base: &str) -> bool {
    item_trait.supertraits.iter().any(|bound| match bound {
        syn::TypeParamBound::Trait(t) => t.path.segments.last().is_some_and(|s| s.ident == base),
        _ => false,
    })
}

/// Every `*Rest` / `*Grpc` projection trait in the crate, keyed by the base
/// ident it projects.
///
/// Collected in one pass before the contract loop. Asking each contract to walk
/// every item of every file made `project_contracts` quadratic in contract
/// count, and an SDK crate with n contracts scanned its whole tree n times.
fn projection_traits(files: &[RustFile]) -> BTreeMap<String, BTreeSet<Transport>> {
    let mut out: BTreeMap<String, BTreeSet<Transport>> = BTreeMap::new();
    for file in files {
        for item in &file.ast.items {
            let syn::Item::Trait(candidate) = item else {
                continue;
            };
            let ident = candidate.ident.to_string();
            // `PaymentApi` -> `PaymentApiRest`; `PaymentApiV2` -> `PaymentApiV2Rest`.
            let (base, transport) = if let Some(base) = ident.strip_suffix("Rest") {
                (base, Transport::Rest)
            } else if let Some(base) = ident.strip_suffix("Grpc") {
                (base, Transport::Grpc)
            } else {
                continue;
            };
            // Checked rather than trusting the name, for the reason `extends`
            // gives: a coincidentally-named trait that does not extend the base
            // is not a projection.
            if extends(candidate, base) {
                out.entry(base.to_owned()).or_default().insert(transport);
            }
        }
    }
    out
}

/// Which transports a contract can be bound over, from the traits beside it.
///
/// `Local` is unconditional: the base trait is the in-process binding, and a
/// compile-time implementation always satisfies it. Each remote transport is
/// present only if its projection trait exists *and* extends the base.
fn transports_of(
    projections: &BTreeMap<String, BTreeSet<Transport>>,
    base: &str,
) -> BTreeSet<Transport> {
    let mut out = BTreeSet::new();
    out.insert(Transport::Local);
    if let Some(found) = projections.get(base) {
        out.extend(found.iter().copied());
    }
    out
}

const fn contract_kind(kind: toolkit_macro_model::contract::ContractKind) -> ContractKind {
    use toolkit_macro_model::contract::ContractKind as Model;
    match kind {
        Model::Api => ContractKind::Api,
        Model::Embedded => ContractKind::Embedded,
        Model::Backend => ContractKind::Backend,
        Model::Extension => ContractKind::Extension,
    }
}

/// Every `#[toolkit::contract]` trait in a scanned SDK crate.
///
/// Read by the model's [`ContractDecl`], which checks the arguments and the
/// trait name the way the macro does. A declaration it rejects -- a missing or
/// unknown argument, a name with no contract-type suffix, a `V<digits>` marker
/// that disagrees with `version` -- is not skipped and not patched up: it goes
/// into [`ContractProjection::rejected`] with its location, and every other
/// contract in the crate is still projected, so one bad trait does not turn
/// every `provide` and `consume` in the crate into a reference to a trait
/// nobody wrote.
#[must_use]
pub fn project_contracts(files: &[RustFile]) -> ContractProjection {
    let projections = projection_traits(files);
    let mut out = ContractProjection::default();
    for file in files {
        for item in &file.ast.items {
            let syn::Item::Trait(item_trait) = item else {
                continue;
            };
            for attr in &item_trait.attrs {
                if !is_contract_attribute(attr, "contract") {
                    continue;
                }
                let decl = match ContractDecl::from_attribute(attr, item_trait) {
                    Ok(decl) => decl,
                    Err(error) => {
                        out.rejected.push(RejectedDeclaration {
                            path: file.path.clone(),
                            error,
                        });
                        continue;
                    }
                };
                let trait_ident = decl.trait_name.to_string();
                let base_name = strip_version_suffix(&trait_ident).to_owned();
                // Projections are named after the versioned ident, not the
                // base: `PaymentApiV2Rest`, not `PaymentApiRest`.
                let transports = transports_of(&projections, &trait_ident);
                out.contracts.push(ProjectedContract {
                    trait_ident,
                    base_name,
                    gear: decl.gear,
                    version: decl.version,
                    kind: contract_kind(decl.kind),
                    transports,
                    relative: file.relative.clone(),
                });
            }
        }
    }
    // Sorted so a catalogue built from the same tree is byte-identical.
    out.contracts
        .sort_by(|a, b| a.trait_ident.cmp(&b.trait_ident));
    out
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod contract_tests;

#[cfg(test)]
#[path = "event_broker_corpus_tests.rs"]
mod event_broker_corpus_tests;

//! Projecting `#[toolkit::gear(...)]` and the attributes stacked beside it.
//!
//! The grammar is not here. `toolkit_macro_model` defines what the attribute
//! means -- its arguments, their defaults, the kebab-case rule, how a legacy dep
//! becomes a gear name, which `#[toolkit::consumes]` sees which gear -- and the
//! macro parses with the same library, so this module only maps the model's
//! record onto the catalogue's [`ProjectedGear`] (ADR `toolkit/0006` in
//! `gears-rust`).
//!
//! What the record carries and the catalogue cannot is listed in
//! [`ProjectedGear::unmodelled`] rather than dropped: `ctor` is the one
//! exception, an arbitrary Rust expression with no product meaning.

use std::collections::BTreeSet;

use toolkit_macro_model::gear::{DurationUnit, GearDecl, HumanDuration, Lifecycle, StopTimeout};

use crate::contract::{project_consumes, project_provides};

/// What `lifecycle(...)` said.
///
/// The values are the model's. A key the attribute does not write is `None`,
/// not the runtime default the model fills in: a default recorded as if
/// declared would be a fact nobody stated. `stop_timeout` is also `None` for
/// a `stop_timeout_fn`, which has no value to state and is reported in
/// [`ProjectedGear::unmodelled`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectedLifecycle {
    pub entry: Option<String>,
    pub stop_timeout: Option<String>,
    pub await_ready: bool,
}

/// The facts `#[toolkit::gear]` owns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectedGear {
    /// `name = "..."`, already kebab-case.
    pub name: String,
    /// `deps = [snake_idents]`, converted to the kebab gear names the runtime
    /// uses. These are link-time co-location edges: the macro emits a hidden
    /// re-export per entry, so the crate is physically in the binary.
    pub colocated_deps: Vec<String>,
    /// `capabilities = [...]`, spelled as the macro spells them.
    pub runtime_caps: Vec<String>,
    /// `client = path::To::Trait`.
    pub client_trait: Option<String>,
    pub lifecycle: Option<ProjectedLifecycle>,
    /// The annotated item's identifier.
    ///
    /// A `#[toolkit::consumes]` written below the gear derives its
    /// endpoint-override config key from the kebab-case of this, *not* from
    /// `name`; [`crate::contract::ProjectedConsume::owner_gear`] is that key as the model
    /// computes it, and GBX0206 reports one that is not `name`.
    pub struct_ident: String,
    /// What `#[toolkit::gear]` declares and the catalogue does not carry.
    ///
    /// Recorded rather than dropped so it surfaces as a known gap instead of a
    /// silent omission; `merge` reports it as `GBX0608`. These are arguments
    /// the model reads and [`ProjectedGear`] has no field for:
    /// `lifecycle.stop_timeout_fn`, `lifecycle.ready_warn_after`.
    ///
    /// An argument the model itself does not know is not here: the model
    /// rejects it, as the macro does, and [`project_gear`] returns that error at
    /// the argument. Version skew -- the platform landing an argument before
    /// Gearbox pins a model release that knows it -- is therefore reported as an
    /// error with its location, not as a gap.
    pub unmodelled: Vec<String>,
    /// True when the gear sits under a `#[cfg(...)]` this crate cannot
    /// evaluate, so its presence in a build is conditional.
    ///
    /// Read from two places, because a gear can be gated in two: a `cfg` beside
    /// the gear attribute, and a `cfg` on a `mod` declaration on the way to the
    /// file. The second is the one that was invisible -- `scan_crate` discovers
    /// files by walking directories and never reads the `mod` tree, so a gear
    /// behind `#[cfg(feature = "x")] mod gear;` carries no attribute of its own
    /// to read and used to project as unconditional.
    ///
    /// The limit that remains: a file reached through an explicit `#[path]`, or
    /// through a `mod` nested inside an inline `mod`, is not traced back, so a
    /// `cfg` there is still unobserved. No gear crate writes either.
    pub conditional: bool,
    /// What each sibling `#[toolkit::provides]` states.
    ///
    /// Which transports a provider wires up is stated here, not in GDL and not
    /// by the contract's projection traits: the traits say what is *possible*,
    /// this says what this gear actually offers.
    pub provides: Vec<crate::contract::ProjectedProvide>,

    /// Every `#[toolkit::consumes]` on the gear item.
    ///
    /// The half of the `consumer_wiring` key the runtime actually reads. The
    /// description restates it as `consume(from_ = ...)`, and until this field
    /// existed nothing could tell the two apart.
    pub consumes: Vec<crate::contract::ProjectedConsume>,

    /// Whether only one of this gear may run in an installation.
    ///
    /// A fact about the gear with no capability behind it: the closed set of
    /// seven each stands for a trait the macro asserts, and there is no trait
    /// behind "one of me". Nor is it the per-process rule `RestHost` and
    /// `GrpcHub` carry -- a process can refuse a second of those because it
    /// sees its own gears, and no process sees another.
    ///
    /// So the runtime cannot enforce it and this tool must
    /// (ADR `cpt-gearbox-adr-one-per-installation`).
    pub one_per_installation: bool,

    /// What `gts_publication(...)` declares, the model's default publisher
    /// applied; `None` when the attribute has no such section.
    pub gts_publication: Option<ProjectedGtsPublication>,
}

/// The GTS documents a gear has the runtime publish -- and admit -- before any
/// application `init`, as `gts_publication(...)` declares them.
///
/// A fact about the product and not only about the macro's expansion: the
/// expansion wires the publisher's registry client into the `ClientHub` (a
/// local provider if the process has one, its resolving client otherwise), so
/// a publishing gear needs that registry reachable, and its code may resolve
/// it from the hub without a `#[toolkit::consumes]` of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedGtsPublication {
    /// `crates = [...]` as written, `crate` included.
    pub crates: Vec<String>,
    /// `entities = path`, the function building config-only documents.
    pub entities: Option<String>,
    /// The publisher adapter module: `publisher = ...`, or the model's
    /// default when that is not written.
    pub publisher: String,
}

/// Project the facts `#[toolkit::gear]` owns, and those of the
/// `#[toolkit::provides]` / `#[toolkit::consumes]` stacked beside it.
///
/// The gear attribute is read by [`GearDecl::from_attribute`] with the
/// annotated item's generics, so the rules that need the item --
/// `gts_publication(...)` refused on a generic gear or a system gear -- are the
/// macro's own. That holds for a struct and an enum alike: the gear macro
/// accepts both, and so does the model's entry point. The sibling attributes go
/// through [`crate::contract::project_provides`] and
/// [`crate::contract::project_consumes`], which ask the model the same way: one
/// client per consumed contract, and who owns each consumer's client. Those two
/// macros read a struct only (as does the model's `source::read_struct`), so
/// on an enum gear either is refused at that attribute.
///
/// # Errors
/// Returns the model's [`syn::Error`] when it rejects a declaration, at the
/// offending token: the macro rejects the same declaration, so the crate does
/// not compile either. That includes an argument the model does not know --
/// Gearbox does not drop arguments to get a partial answer.
pub fn project_gear(site: &crate::attribute::AttributeSite<'_>) -> syn::Result<ProjectedGear> {
    let (ident, generics) = match site.item {
        syn::Item::Struct(item) => (&item.ident, &item.generics),
        syn::Item::Enum(item) => {
            refuse_contract_attributes_on_enum(&item.attrs)?;
            (&item.ident, &item.generics)
        }
        // `gear_attribute_sites` locates structs and enums only.
        _ => {
            return Err(syn::Error::new_spanned(
                site.attr,
                "`#[toolkit::gear]` is on an item that is neither a struct nor an enum",
            ));
        }
    };
    let gear = GearDecl::from_attribute(site.attr, generics)?;

    let mut unmodelled = Vec::new();
    let lifecycle = gear
        .lifecycle
        .as_ref()
        .map(|l| project_lifecycle(l, &written_lifecycle_keys(site.attr), &mut unmodelled));
    let gts_publication =
        gear.gts_publication
            .as_ref()
            .map(|publication| ProjectedGtsPublication {
                crates: publication.crates.iter().map(path_text).collect(),
                entities: publication.entities.as_ref().map(path_text),
                publisher: path_text(&publication.publisher),
            });

    let colocated_deps = gear.dep_gear_names();
    Ok(ProjectedGear {
        name: gear.name,
        colocated_deps,
        runtime_caps: gear
            .capabilities
            .iter()
            .map(|c| c.as_str().to_owned())
            .collect(),
        client_trait: gear.client.as_ref().map(path_text),
        lifecycle,
        struct_ident: site.struct_ident.clone(),
        unmodelled,
        // `AttributeSite` carries the item's whole attribute list, so the cfg
        // beside the gear is here to be read; the module half comes from the
        // site because answering it takes the whole scanned tree.
        conditional: crate::attribute::has_cfg(site.item_attrs) || site.module_gated,
        provides: project_provides(site.item_attrs)?,
        consumes: project_consumes(ident, site.item_attrs)?,
        one_per_installation: gear.one_per_installation,
        gts_publication,
    })
}

/// The trait a GTS publisher module's `Registry` alias names, by ident.
///
/// `files` is the publisher's crate and `module` the path below its root
/// (`["publication"]` for `::types_registry_sdk::publication`). The
/// `gts_publication(...)` expansion registers `<publisher>::Registry` in the
/// `ClientHub`, and the default publisher declares it as
/// `pub type Registry = dyn crate::PlatformTypesRegistryApi;`. `None` when the
/// module is not in `files` or declares no `Registry` trait-object alias.
#[must_use]
pub fn project_publisher_registry(
    files: &[crate::scan::RustFile],
    module: &[&str],
) -> Option<String> {
    use std::path::PathBuf;

    // `publication` is `publication.rs` or `publication/mod.rs`; the crate root
    // is `lib.rs`.
    let candidates: Vec<PathBuf> = if module.is_empty() {
        vec![PathBuf::from("lib.rs")]
    } else {
        let stem: PathBuf = module.iter().collect();
        vec![stem.with_extension("rs"), stem.join("mod.rs")]
    };
    files
        .iter()
        .filter(|f| candidates.contains(&f.relative))
        .flat_map(|f| &f.ast.items)
        .find_map(|item| match item {
            syn::Item::Type(alias) if alias.ident == "Registry" => match &*alias.ty {
                syn::Type::TraitObject(object) => object.bounds.iter().find_map(|b| match b {
                    syn::TypeParamBound::Trait(t) => {
                        // Auto traits may precede the registry trait in a dyn alias.
                        let name = t.path.segments.last()?.ident.to_string();
                        match name.as_str() {
                            "Send" | "Sync" | "Unpin" | "UnwindSafe" | "RefUnwindSafe" => None,
                            _ => Some(name),
                        }
                    }
                    _ => None,
                }),
                _ => None,
            },
            _ => None,
        })
}

/// Refuse `#[toolkit::provides]` / `#[toolkit::consumes]` on an enum gear, at
/// the first such attribute.
///
/// Both macros parse their item as a struct, so on an enum the crate does not
/// compile; projecting them anyway would put a provider or a consumer in the
/// catalogue that cannot exist. A plain enum gear is unaffected.
fn refuse_contract_attributes_on_enum(attrs: &[syn::Attribute]) -> syn::Result<()> {
    for attr in attrs {
        for name in ["provides", "consumes"] {
            if toolkit_macro_model::contract::is_contract_attribute(attr, name) {
                return Err(syn::Error::new_spanned(
                    attr,
                    format!(
                        "`#[toolkit::{name}]` is on an enum; the macro reads a struct only, so \
                         this does not compile"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Render a path as source text, without the whitespace `quote` would insert
/// and without generic arguments -- the spelling the catalogue has always
/// recorded for `client = ...` and `resolving_client = ...`.
pub(crate) fn path_text(path: &syn::Path) -> String {
    let leading = if path.leading_colon.is_some() {
        "::"
    } else {
        ""
    };
    let segments: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    format!("{leading}{}", segments.join("::"))
}

/// The catalogue's view of the model's lifecycle: the model's values for the
/// keys the attribute writes, and `None` for the ones it leaves to the
/// runtime's defaults.
fn project_lifecycle(
    lifecycle: &Lifecycle,
    written: &BTreeSet<String>,
    unmodelled: &mut Vec<String>,
) -> ProjectedLifecycle {
    let stop_timeout = match &lifecycle.stop_timeout {
        StopTimeout::Fixed(duration) => written
            .contains("stop_timeout")
            .then(|| duration_text(*duration)),
        // A method evaluated at stop has no value to record.
        StopTimeout::Method(_) => {
            unmodelled.push("lifecycle.stop_timeout_fn".to_owned());
            None
        }
    };
    if lifecycle.ready_warn_after.is_some() {
        unmodelled.push("lifecycle.ready_warn_after".to_owned());
    }
    ProjectedLifecycle {
        entry: written.contains("entry").then(|| lifecycle.entry.clone()),
        stop_timeout,
        await_ready: lifecycle.await_ready,
    }
}

/// The keys written inside the attribute's `lifecycle(...)`.
///
/// Only *which* keys appear, never what they mean: the model has already
/// accepted the attribute and supplies every value. It is needed because the
/// model's [`Lifecycle`] comes with the runtime's defaults filled in, and
/// cannot say whether `"30s"` was written or defaulted.
///
/// Reads key positions only -- the first identifier of each comma-separated
/// entry, at the attribute's top level and then inside the parenthesised
/// `lifecycle` group -- so an identifier inside a value (`client =
/// lifecycle::Api`, `gts_publication(crates = [lifecycle])`) is never taken
/// for the section.
fn written_lifecycle_keys(attr: &syn::Attribute) -> BTreeSet<String> {
    use proc_macro2::{Delimiter, TokenTree};

    let syn::Meta::List(list) = &attr.meta else {
        return BTreeSet::new();
    };
    let mut at_key = true;
    let mut tokens = list.tokens.clone().into_iter().peekable();
    while let Some(token) = tokens.next() {
        match &token {
            TokenTree::Punct(p) if p.as_char() == ',' => {
                at_key = true;
                continue;
            }
            TokenTree::Ident(ident) if at_key && ident == "lifecycle" => {
                if let Some(TokenTree::Group(group)) = tokens.peek()
                    && group.delimiter() == Delimiter::Parenthesis
                {
                    return keys_at_top_level(group.stream());
                }
            }
            _ => {}
        }
        at_key = false;
    }
    BTreeSet::new()
}

/// The first identifier of each comma-separated entry in `stream`.
fn keys_at_top_level(stream: proc_macro2::TokenStream) -> BTreeSet<String> {
    use proc_macro2::TokenTree;

    let mut keys = BTreeSet::new();
    let mut at_key = true;
    for token in stream {
        match token {
            TokenTree::Punct(p) if p.as_char() == ',' => at_key = true,
            TokenTree::Ident(ident) if at_key => {
                keys.insert(ident.to_string());
                at_key = false;
            }
            _ => at_key = false,
        }
    }
    keys
}

/// A duration as the attribute spells it (`"30s"`).
fn duration_text(duration: HumanDuration) -> String {
    let unit = match duration.unit {
        DurationUnit::Millis => "ms",
        DurationUnit::Secs => "s",
        DurationUnit::Mins => "m",
        DurationUnit::Hours => "h",
    };
    format!("{}{unit}", duration.value)
}

#[cfg(test)]
#[path = "gear_tests.rs"]
mod gear_tests;

//! Locating a gear's `#[toolkit::gear]` attribute.
//!
//! The attribute's location is not uniform: of the 44 in `gears-rust`, 34 sit
//! at `src/gear.rs`, 8 at `src/module.rs`, and the rest deeper. A fixed
//! filename would be wrong for a quarter of them.
//!
//! More importantly one crate may declare several gears -- `gears/mini-chat/mini-chat`
//! declares three -- so scanning alone is not always enough, and a description
//! may narrow with `package = cargo(..., attr = "src/...")`. Projection is
//! meaningless until exactly one attribute is identified, so zero matches and
//! several matches are both errors rather than guesses
//! (`cpt-gearbox-fr-attribute-location`).
//!
//! "Several" counts the attributes the described build compiles. A gear in a
//! module behind `#[cfg(feature = "x")]` is not in a build without `x`, so it
//! is not a second candidate there -- that is evaluating the crate's own
//! `cfg`, not choosing between gears ([`locate_gear_attribute_in_build`]).

use std::path::{Path, PathBuf};

use crate::scan::RustFile;

/// One `#[toolkit::gear]` found in a crate.
pub struct AttributeSite<'a> {
    /// Path relative to the crate's `src/`, which is what `attr` narrows on.
    pub relative: PathBuf,
    /// The file as scanned, for a diagnostic that points into it.
    pub path: PathBuf,
    /// 1-based line, for a diagnostic a human will read.
    pub line: usize,
    /// The attribute itself.
    pub attr: &'a syn::Attribute,
    /// The identifier of the item it is attached to (a struct or an enum) --
    /// the one whose kebab-case `#[toolkit::consumes]` derives its config key
    /// from.
    pub struct_ident: String,
    /// The annotated item itself.
    ///
    /// Carried because the toolkit model reads the item, not just its
    /// attributes: its identifier decides who owns a consumer's client, and its
    /// generics decide whether `gts_publication(...)` is allowed.
    pub item: &'a syn::Item,
    /// Every attribute on that item, `#[toolkit::gear]` included.
    ///
    /// Carried because the facts a gear declares are spread across sibling
    /// attributes: `#[toolkit::provides]` states which transports *this
    /// provider* actually wires up, which is a different fact from which
    /// transports the contract could support.
    pub item_attrs: &'a [syn::Attribute],
    /// Whether a `mod` declaration on the way to this file carries a `#[cfg]`.
    ///
    /// Computed here rather than by the caller because it takes the whole
    /// scanned tree to answer: [`crate::scan::scan_crate`] discovers files by
    /// walking directories and never reads the `mod` declarations, so a gear in
    /// a file reached by `#[cfg(feature = "x")] mod gear;` carries no `cfg` of
    /// its own and would read as unconditional. That is precisely the claim
    /// [`crate::gear::ProjectedGear::conditional`] exists to avoid making.
    pub module_gated: bool,
    /// Every `#[cfg(...)]` on the way to this attribute: on each `mod`
    /// declaration that reaches a module on the path to the file, outermost
    /// first, then on the item itself.
    ///
    /// A record for a reader, not the verdict. Two declarations can reach one
    /// module -- `#[cfg(feature = "pg")] mod store;` beside an alternative
    /// `#[cfg(not(feature = "pg"))] #[path = "store_mem.rs"] mod store;`, or
    /// `mod gear;` in both `lib.rs` and `main.rs` -- and those are
    /// alternatives, which a flat list cannot say. [`Self::absent_from`]
    /// evaluates them as such.
    pub gates: Vec<&'a syn::Attribute>,
    /// The declarations reaching each module on the path to the file,
    /// outermost first; what [`Self::absent_from`] evaluates.
    module_path: Vec<Declarations<'a>>,
}

impl AttributeSite<'_> {
    /// Whether a build enabling exactly `features` of this crate certainly does
    /// not compile this attribute.
    ///
    /// Certainly: a gate is evaluated only where its meaning does not depend on
    /// the target -- `feature = "..."` against `features`, `test` as false
    /// (nothing Gearbox builds is a test build), and `all` / `any` / `not` over
    /// those. A gate on anything else (`unix`, `target_os = ...`) is unknown,
    /// and an unknown gate never removes a site: it is in some build, and
    /// treating it as absent would be the guess this module refuses to make.
    ///
    /// A module on the way is absent only when *every* declaration reaching
    /// its file is certainly off ([`path_absent`]).
    #[must_use]
    pub fn absent_from(&self, features: &std::collections::BTreeSet<String>) -> bool {
        path_absent(&self.module_path, features)
            || self
                .item_attrs
                .iter()
                .filter(|a| a.path().is_ident("cfg"))
                .any(|attr| certainly_off(attr, features))
    }
}

/// The files of a crate a build enabling exactly `features` compiles, or
/// `None` when that is all of them.
///
/// A file is left out when some module on the way to it is reached only by
/// `mod` declarations whose `#[cfg(...)]` is certainly false in that build --
/// the rule [`AttributeSite::absent_from`] applies to an attribute, applied to
/// the module tree. An unknown gate keeps the file, and so does a module no
/// declaration this scan reads reaches.
#[must_use]
pub fn files_in_build(
    files: &[RustFile],
    features: &std::collections::BTreeSet<String>,
) -> Option<Vec<RustFile>> {
    let kept: Vec<RustFile> = files
        .iter()
        .filter(|file| !path_absent(&module_path_declarations(files, &file.relative), features))
        .cloned()
        .collect();
    (kept.len() < files.len()).then_some(kept)
}

/// The `mod` declarations that reach one module's file, each as the
/// `#[cfg]`s it carries (empty for an ungated declaration).
type Declarations<'a> = Vec<Vec<&'a syn::Attribute>>;

/// Whether some module on a path is reached only by declarations that are
/// certainly off in a build enabling `features`.
///
/// A module no declaration reaches decides nothing: the scan did not find how
/// the file is pulled in, and "absent" would be a guess.
fn path_absent(path: &[Declarations<'_>], features: &std::collections::BTreeSet<String>) -> bool {
    path.iter().any(|declarations| {
        !declarations.is_empty()
            && declarations
                .iter()
                .all(|cfgs| cfgs.iter().any(|attr| certainly_off(attr, features)))
    })
}

/// Whether one `#[cfg(...)]` is certainly false in a build enabling `features`.
fn certainly_off(attr: &syn::Attribute, features: &std::collections::BTreeSet<String>) -> bool {
    attr.parse_args::<syn::Meta>()
        .is_ok_and(|meta| cfg_holds(&meta, features) == Some(false))
}

/// A `cfg` predicate's value in a non-test build enabling `features`, or
/// `None` when it depends on something else.
fn cfg_holds(meta: &syn::Meta, features: &std::collections::BTreeSet<String>) -> Option<bool> {
    match meta {
        syn::Meta::Path(path) if path.is_ident("test") => Some(false),
        syn::Meta::NameValue(nv) if nv.path.is_ident("feature") => match &nv.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(name),
                ..
            }) => Some(features.contains(&name.value())),
            _ => None,
        },
        syn::Meta::List(list) => {
            let terms = list
                .parse_args_with(
                    syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                )
                .ok()?;
            let values = terms.iter().map(|term| cfg_holds(term, features));
            if list.path.is_ident("all") {
                // False if any term is false, true only if every term is true.
                // An unknown term leaves the answer unknown unless a later term
                // is false, so it cannot stop the walk early.
                fold_to_decider(values, false)
            } else if list.path.is_ident("any") {
                // True if any term is true, false only if every term is false.
                fold_to_decider(values, true)
            } else if list.path.is_ident("not") && terms.len() == 1 {
                cfg_holds(&terms[0], features).map(|v| !v)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// `all` (`decider == false`) or `any` (`decider == true`) over three-valued
/// terms: `decider` as soon as one term is certainly `decider`, unknown when no
/// term is but one is unknown, and the other value when every term is known.
///
/// A loop rather than a `fold` over `Option`: the answer can short-circuit on a
/// decisive term, but an unknown one must not stop the walk -- `all(unix,
/// feature = "off")` is certainly false although its first term is unknown --
/// which is not the early exit `try_fold` offers.
fn fold_to_decider(values: impl Iterator<Item = Option<bool>>, decider: bool) -> Option<bool> {
    let mut unknown = false;
    for value in values {
        match value {
            Some(v) if v == decider => return Some(decider),
            Some(_) => {}
            None => unknown = true,
        }
    }
    (!unknown).then_some(!decider)
}

// Hand-written rather than derived: deriving would dump the attribute's whole
// token stream, which is noise in a test failure. The location and the item are
// what identify a site.
impl std::fmt::Debug for AttributeSite<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttributeSite")
            .field("relative", &self.relative)
            .field("line", &self.line)
            .field("struct_ident", &self.struct_ident)
            .finish_non_exhaustive()
    }
}

/// Why an attribute could not be located.
#[derive(Debug, thiserror::Error)]
pub enum LocateError {
    #[error("no #[toolkit::gear] attribute found in `{scanned}`")]
    NotFound { scanned: String },

    #[error(
        "`{scanned}` declares {} gears; narrow the description with `attr = \"...\"`. Candidates: {}",
        candidates.len(),
        candidates.join(", ")
    )]
    Ambiguous {
        scanned: String,
        candidates: Vec<String>,
    },

    #[error("`attr = \"{0}\"` escapes the crate root")]
    AttrEscapes(String),
}

/// Whether an attribute's *last* segment is `name`, whatever qualifies it.
///
/// For the GTS attributes, which are re-exported from `toolkit_gts` and written
/// `#[toolkit_gts::gts_type_schema(..)]`. The four toolkit attributes are not
/// matched here: which spellings of those count is the toolkit model's rule
/// (`toolkit_macro_model::gear::is_gear_attribute`,
/// `toolkit_macro_model::contract::is_contract_attribute`).
pub(crate) fn is_attribute_named(attr: &syn::Attribute, name: &str) -> bool {
    attr.path()
        .segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

/// Where `span` sits in `path`, as a diagnostic location.
///
/// For a declaration the toolkit model rejects: the model's error carries the
/// span of the offending token, and the place to send a reader is that token
/// in the Rust file, not the description that led Gearbox there. proc-macro2
/// lines are 1-based and LSP lines 0-based; columns are characters in both.
#[must_use]
pub fn source_location(path: &Path, span: proc_macro2::Span) -> gearbox_ir::Location {
    let position = |at: proc_macro2::LineColumn| {
        gearbox_ir::Position::new(
            u32::try_from(at.line.saturating_sub(1)).unwrap_or(u32::MAX),
            u32::try_from(at.column).unwrap_or(u32::MAX),
        )
    };
    gearbox_ir::Location::new(
        gearbox_ir::file_uri(path),
        gearbox_ir::Range::new(position(span.start()), position(span.end())),
    )
}

/// Every `#[toolkit::gear]` in `files`, in scan order.
/// Every `#[toolkit::gear]` in a scanned crate.
///
/// Public because a crate with no `gear.gdl` still has to be searchable: GBX0208
/// asks "does any crate declare this gear", which cannot go through
/// [`locate_gear_attribute`] -- that one requires exactly one attribute and a
/// crate declaring three (`gears/mini-chat/mini-chat`) would come back as an
/// error rather than as three candidates.
#[must_use]
pub fn gear_attribute_sites(files: &[RustFile]) -> Vec<AttributeSite<'_>> {
    all_sites(files)
}

/// The files of a crate that belong to the gear whose attribute is at `site`.
///
/// One crate can declare several gears: `cf-gears-mini-chat` declares its host
/// and two plugins, each attribute in its own directory under
/// `src/infra/plugins/`. Read whole for each of them, the host finds three
/// config structs (GBX0112) and each plugin sees the other's trait impl.
///
/// A file belongs to the gear whose attribute sits in the deepest directory
/// enclosing it; a file no attribute directory encloses is visible to every
/// gear, which is what reading the whole crate already did. `None` means
/// nothing narrows -- one attribute directory, or this gear already owns every
/// file -- so the ordinary single-gear crate costs no copy.
#[must_use]
pub fn files_owned_by(files: &[RustFile], site: &Path) -> Option<Vec<RustFile>> {
    let dirs: std::collections::BTreeSet<PathBuf> = gear_attribute_sites(files)
        .iter()
        .map(|s| s.relative.parent().unwrap_or(Path::new("")).to_path_buf())
        .collect();
    if dirs.len() < 2 {
        return None;
    }
    let mine = site.parent().unwrap_or(Path::new(""));
    let owned: Vec<RustFile> = files
        .iter()
        .filter(|file| {
            dirs.iter()
                .filter(|d| file.relative.starts_with(d))
                .max_by_key(|d| d.components().count())
                .is_none_or(|d| d == mine)
        })
        .cloned()
        .collect();
    (owned.len() < files.len()).then_some(owned)
}

/// Whether any attribute in a list is a `cfg`.
///
/// A gear behind a feature gate is genuinely conditional, and the catalogue
/// cannot tell whether a given build enables it. Recording the fact is honest;
/// silently treating it as unconditional would make the catalogue claim more
/// than it knows.
pub(crate) fn has_cfg(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("cfg"))
}

/// The module idents a scanned file sits under, outermost first.
///
/// `gear.rs` is `["gear"]`, `domain/mod.rs` is `["domain"]`, and
/// `domain/cluster.rs` is `["domain", "cluster"]`. The crate root itself is
/// under nothing, so `lib.rs` and `main.rs` yield an empty chain.
fn module_chain(relative: &std::path::Path) -> Vec<String> {
    let mut chain: Vec<String> = relative
        .parent()
        .into_iter()
        .flat_map(std::path::Path::components)
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => part.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    match relative.file_stem().and_then(|stem| stem.to_str()) {
        // `mod.rs` *is* the module its directory names, so it adds nothing, and
        // a path with no stem names no module either.
        Some("mod") | None => {}
        // Only at the top is `lib.rs` the crate root; deeper down it is an
        // ordinary module that happens to be spelled that way.
        Some("lib" | "main") if chain.is_empty() => {}
        Some(stem) => chain.push(stem.to_owned()),
    }
    chain
}

/// The files that may declare `mod <name>;` for a module nested under `parents`.
///
/// Two candidates at every depth because both spellings are legal, and the
/// scan cannot know which one a crate chose.
fn declaring_files(parents: &[String]) -> Vec<PathBuf> {
    if parents.is_empty() {
        return vec![PathBuf::from("lib.rs"), PathBuf::from("main.rs")];
    }
    module_files(parents)
}

/// The two files a module nested as `chain` may live in.
fn module_files(chain: &[String]) -> Vec<PathBuf> {
    let dir: PathBuf = chain.iter().collect();
    let mut sibling = dir.clone().into_os_string();
    sibling.push(".rs");
    vec![PathBuf::from(sibling), dir.join("mod.rs")]
}

/// `path` with `.` and `..` resolved lexically, or `None` when it climbs out of
/// `src/`.
fn normalized(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => out.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// Whether `module`, declared at the top level of `declaring`, pulls in one of
/// `targets`.
///
/// An inline `mod x { .. }` pulls in no file, so it is never an alternative to
/// `mod x;` -- its own `#[cfg]` says nothing about the file. A `#[path = ".."]`
/// declaration pulls in the file it names, relative to the declaring file's
/// directory, whatever its ident; one without pulls in the file its ident
/// names.
fn reaches(declaring: &RustFile, module: &syn::ItemMod, ident: &str, targets: &[PathBuf]) -> bool {
    if module.content.is_some() {
        return false;
    }
    let redirect = module.attrs.iter().find_map(|a| match &a.meta {
        syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) => Some(s.value()),
            _ => None,
        },
        _ => None,
    });
    match redirect {
        Some(spec) => normalized(
            &declaring
                .relative
                .parent()
                .unwrap_or(Path::new(""))
                .join(spec),
        )
        .is_some_and(|resolved| targets.contains(&resolved)),
        None => module.ident == ident,
    }
}

/// For each module on the path to `relative`, outermost first, the `mod`
/// declarations that reach its file.
///
/// Each declaration is kept with its own `#[cfg]`s rather than pooled with its
/// rivals', because rivals are alternatives: `store.rs` behind
/// `#[cfg(feature = "pg")] mod store;` is in every build with `pg`, whatever an
/// inline or redirected `#[cfg(not(feature = "pg"))] mod store` beside it says.
///
/// Read from the declaring file's top-level items only: reaching a file from a
/// `mod` nested inside an inline `mod` requires an explicit `#[path]`, which no
/// gear crate uses and which this scan does not follow anyway.
fn module_path_declarations<'a>(files: &'a [RustFile], relative: &Path) -> Vec<Declarations<'a>> {
    let chain = module_chain(relative);
    (0..chain.len())
        .map(|depth| {
            let targets = if depth + 1 == chain.len() {
                vec![relative.to_path_buf()]
            } else {
                module_files(&chain[..=depth])
            };
            let mut declarations = Vec::new();
            for candidate in declaring_files(&chain[..depth]) {
                for file in files.iter().filter(|file| file.relative == candidate) {
                    for item in &file.ast.items {
                        if let syn::Item::Mod(module) = item
                            && reaches(file, module, &chain[depth], &targets)
                        {
                            declarations.push(
                                module
                                    .attrs
                                    .iter()
                                    .filter(|a| a.path().is_ident("cfg"))
                                    .collect(),
                            );
                        }
                    }
                }
            }
            declarations
        })
        .collect()
}

fn all_sites(files: &[RustFile]) -> Vec<AttributeSite<'_>> {
    let mut sites = Vec::new();
    for file in files {
        let module_path = module_path_declarations(files, &file.relative);
        let module_cfgs: Vec<&syn::Attribute> =
            module_path.iter().flatten().flatten().copied().collect();
        let module_gated = !module_cfgs.is_empty();
        for item in &file.ast.items {
            let (attrs, ident) = match item {
                syn::Item::Struct(s) => (&s.attrs, &s.ident),
                // The macro takes a gear on an enum too, and the model reads
                // it with the enum's generics.
                syn::Item::Enum(e) => (&e.attrs, &e.ident),
                _ => continue,
            };
            for attr in attrs {
                if toolkit_macro_model::gear::is_gear_attribute(attr) {
                    sites.push(AttributeSite {
                        relative: file.relative.clone(),
                        path: file.path.clone(),
                        // proc-macro2 reports 1-based lines with the
                        // span-locations feature, which is what a reader wants.
                        line: attr.path().segments[0].ident.span().start().line,
                        attr,
                        struct_ident: ident.to_string(),
                        item,
                        item_attrs: attrs,
                        module_gated,
                        gates: module_cfgs
                            .iter()
                            .copied()
                            .chain(attrs.iter().filter(|a| a.path().is_ident("cfg")))
                            .collect(),
                        module_path: module_path.clone(),
                    });
                }
            }
        }
    }
    sites
}

/// Find the one `#[toolkit::gear]` this description refers to.
///
/// `attr` narrows the search to a single file, relative to the crate root (so
/// `src/gear.rs`, not `gear.rs`). Omitting it means "scan the whole tree and
/// require exactly one".
///
/// # Errors
/// Returns [`LocateError`] when the scan yields zero or several attributes, or
/// when `attr` escapes the crate root.
pub fn locate_gear_attribute<'a>(
    files: &'a [RustFile],
    crate_label: &str,
    attr: Option<&str>,
) -> Result<AttributeSite<'a>, LocateError> {
    locate_gear_attribute_in_build(files, crate_label, attr, None)
}

/// [`locate_gear_attribute`], for the build that enables exactly `features` of
/// the crate (see [`crate::CrateManifest::enabled_features`]).
///
/// An attribute that build certainly does not compile is not a candidate
/// ([`AttributeSite::absent_from`]): `cf-api-contracts` declares
/// `api-contracts` in every build and `api-contracts-grpc` in
/// `#[cfg(feature = "grpc-server")] mod grpc_gear;`, and a description of the
/// crate built without that feature describes the one gear the build has. The
/// filter only ever narrows several candidates: when every candidate is gated
/// off, the scan answers as it would without it, so a crate whose single gear
/// sits behind a feature still projects (as conditional). `None` evaluates no
/// gate.
///
/// # Errors
/// As [`locate_gear_attribute`]; an ambiguity lists only the candidates the
/// build compiles.
pub fn locate_gear_attribute_in_build<'a>(
    files: &'a [RustFile],
    crate_label: &str,
    attr: Option<&str>,
    features: Option<&std::collections::BTreeSet<String>>,
) -> Result<AttributeSite<'a>, LocateError> {
    let narrowed: Option<PathBuf> = match attr {
        Some(spec) => Some(crate::scan::narrowing_path(spec).map_err(LocateError::AttrEscapes)?),
        None => None,
    };

    let scanned = match attr {
        Some(spec) => format!("{crate_label} ({spec})"),
        None => format!("{crate_label} (src/)"),
    };

    let mut sites = all_sites(files);
    if let Some(want) = &narrowed {
        sites.retain(|s| &s.relative == want);
    }
    if let Some(features) = features
        && sites.len() > 1
        && sites.iter().any(|s| !s.absent_from(features))
    {
        sites.retain(|s| !s.absent_from(features));
    }

    match sites.len() {
        0 => Err(LocateError::NotFound { scanned }),
        1 => Ok(sites.remove(0)),
        _ => {
            let candidates = sites
                .iter()
                .map(|s| format!("src/{} ({})", s.relative.display(), s.struct_ident))
                .collect();
            Err(LocateError::Ambiguous {
                scanned,
                candidates,
            })
        }
    }
}

#[cfg(test)]
#[path = "attribute_tests.rs"]
mod attribute_tests;

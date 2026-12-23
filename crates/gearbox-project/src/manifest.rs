//! Projecting a crate's identity out of its `Cargo.toml`.
//!
//! Two facts are read, and both are declared in `gear.gdl` because neither can
//! be derived from the other:
//!
//! - the **package name**, which is what a generated `[dependencies]` entry has
//!   to spell;
//! - the **library identifier**, which is what a generated `use ... as _;` line
//!   has to spell.
//!
//! They are not the same string and not mechanically related. A crate with an
//! explicit `[lib] name` uses that; a crate without one takes its library
//! identifier from the package name with dashes turned into underscores, so
//! `cf-api-contracts` is `cf_api_contracts` -- not `api_contracts`, which is
//! what a reader guesses from the directory. Getting it wrong emits a link line
//! that does not compile, which is why the description declares it and this
//! module checks the declaration.
//!
//! A third fact is read and is not checked against anything: the **names in
//! `[features]`**. `use_gear(..., features = [...])` writes Cargo features, and
//! until this was projected the Studio had no way to know which names were
//! real -- so it offered a free-text box, and a typo became a `Cargo.toml`
//! feature that does not exist and a build failure two steps later. Measured
//! before building it: 7 of the 14 gear crates in the corpus declare a
//! `[features]` table, of 2 to 4 entries; the other 7 declare none, which is an
//! answer rather than a gap.
//!
//! A fourth is read for one question only: which of the crate's own features a
//! build turns on ([`CrateManifest::enabled_features`]). A gear module behind
//! `#[cfg(feature = "x")]` exists in a build only when `x` is on, and that is
//! decided by `default` and by what each feature enables -- not by the names.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A crate's identity as its own manifest states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateManifest {
    /// `[package] name`.
    pub package_name: String,
    /// `[lib] name` when present, otherwise the package name with `-` as `_`.
    pub lib_ident: String,
    /// Whether the identifier came from an explicit `[lib]` section.
    ///
    /// Kept because it changes the advice: a mismatch on a crate that declares
    /// `[lib] name` means the description copied the wrong string, while a
    /// mismatch on one that does not means someone derived the identifier from
    /// the directory instead of from the package name.
    pub lib_is_explicit: bool,

    /// The names in `[features]`, in sorted order.
    ///
    /// Every name, uncurated, including the ones a crate declares for its own
    /// test matrix: `types-registry`'s only feature is `integration`, which
    /// gates tests that need a Docker daemon. Deciding which of these an
    /// integrator should be offered is a *declaration* -- the same split ADR
    /// `cpt-gearbox-adr-macro-projected-catalogue` makes for config fields,
    /// where the types are projected and only the selection is declared -- and
    /// there is no such declaration yet. So a client that shows these must say
    /// what they are rather than implying they are all appropriate.
    ///
    /// Empty means the crate declares no features. It is not "unknown": a
    /// manifest that could not be read is an error, not an empty set.
    pub features: BTreeSet<String>,

    /// For each feature, the features *of this crate* it turns on, `default`
    /// included.
    ///
    /// An entry naming another crate (`dep:x`, `x?/f`) is left out: it changes
    /// what that crate compiles, never which `cfg(feature = ...)` of this one
    /// is true. A bare entry stays even when it is an optional dependency's
    /// implicit feature, because `cfg(feature = "that-dep")` is true in exactly
    /// the builds it is on.
    ///
    /// `x/f` is the one cross-crate entry that can: when `x` is an optional
    /// dependency, Cargo enables it as well, and unless some feature spells
    /// `dep:x` that also turns on the implicit feature `x` -- so
    /// `grpc = ["grpc_hub/server"]` makes `cfg(feature = "grpc_hub")` true. It
    /// is recorded as implying `x` in exactly that case. `x?/f` never enables
    /// `x`, and a non-optional `x` has no implicit feature.
    pub implies: BTreeMap<String, BTreeSet<String>>,
}

impl CrateManifest {
    /// The features of this crate a build turns on: `default` when
    /// `default_features`, every name in `requested`, and everything those
    /// imply, transitively.
    ///
    /// Answers "is `cfg(feature = "x")` true in this build" for the crate's own
    /// code. A requested name the crate does not declare is kept: Cargo refuses
    /// that build, and saying `x` is off would be a second, different answer.
    #[must_use]
    pub fn enabled_features(
        &self,
        default_features: bool,
        requested: &[String],
    ) -> BTreeSet<String> {
        let mut pending: Vec<String> = requested.to_vec();
        if default_features && self.implies.contains_key("default") {
            pending.push("default".to_owned());
        }
        let mut enabled = BTreeSet::new();
        while let Some(feature) = pending.pop() {
            if let Some(implied) = self.implies.get(&feature) {
                pending.extend(implied.iter().filter(|f| !enabled.contains(*f)).cloned());
            }
            enabled.insert(feature);
        }
        enabled
    }
}

/// Why a manifest could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("cannot read `{path}`: {message}")]
    Unreadable { path: String, message: String },
    #[error("`{path}` is not valid TOML: {message}")]
    Malformed { path: String, message: String },
    /// No `[package] name`, which a workspace-root manifest legitimately lacks.
    #[error("`{path}` declares no `[package] name`")]
    NoPackage { path: String },
}

/// Read `<dir>/Cargo.toml`.
///
/// # Errors
/// Returns [`ManifestError`] when the file is missing, unparseable, or has no
/// `[package]` section. A virtual workspace manifest hits the last case, and
/// that is worth reporting rather than defaulting: a description pointing at a
/// workspace root instead of at a crate has named the wrong `path`.
pub fn project_manifest(dir: &Path) -> Result<CrateManifest, ManifestError> {
    let path = dir.join("Cargo.toml");
    let display = path.display().to_string();

    // Matched rather than `if let Ok(..)`: an `lstat` that fails for any other
    // reason used to skip the guard and then read the path anyway through
    // `read_to_string`, which *does* follow the link. `scan_crate` refuses on
    // the same call, and the doc above promises a crate is only ever read
    // through a real manifest, so this fails closed too.
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(ManifestError::Unreadable {
                path: display,
                message: "Cargo.toml is a symlink; a crate may only be read through a real \
                          manifest inside its source root"
                    .to_owned(),
            });
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ManifestError::Unreadable {
                path: display,
                message: e.to_string(),
            });
        }
        Err(e) => {
            return Err(ManifestError::Unreadable {
                path: display,
                message: format!("the symlink guard could not be applied: {e}"),
            });
        }
    }

    let text = std::fs::read_to_string(&path).map_err(|e| ManifestError::Unreadable {
        path: display.clone(),
        message: e.to_string(),
    })?;
    let table: toml::Table =
        text.parse()
            .map_err(|e: toml::de::Error| ManifestError::Malformed {
                path: display.clone(),
                message: e.message().to_owned(),
            })?;

    let package_name = table
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or(ManifestError::NoPackage { path: display })?
        .to_owned();

    // `[lib] name` is the only override Cargo honours for the library target's
    // identifier. `[[bin]]` names are irrelevant here: a gear is linked as a
    // library.
    let explicit = table
        .get("lib")
        .and_then(|l| l.get("name"))
        .and_then(toml::Value::as_str)
        .map(ToOwned::to_owned);

    // Computed before the literal so `package_name` can be read here and moved
    // there.
    let lib_is_explicit = explicit.is_some();
    let lib_ident = explicit.unwrap_or_else(|| package_name.replace('-', "_"));

    // The names are the product-facing fact. The values are read only for the
    // features of this crate they turn on (see `implies`); what they turn on in
    // other crates is cargo's business and not a fact about the product.
    let table_of_features = table.get("features").and_then(toml::Value::as_table);
    let features = table_of_features
        .map(|features| features.keys().cloned().collect())
        .unwrap_or_default();
    let implies = table_of_features
        .map(|features| {
            feature_implications(features, &implicit_dependency_features(&table, features))
        })
        .unwrap_or_default();

    Ok(CrateManifest {
        package_name,
        lib_ident,
        lib_is_explicit,
        features,
        implies,
    })
}

/// The entries of every feature's list, as strings.
fn feature_entries(value: &toml::Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
}

/// The optional dependencies that still have an implicit feature of their own
/// name: every optional dependency, `[target.*]` tables included, that no
/// feature names as `dep:x`.
///
/// Keyed by the dependency's key, which is what a feature spells, not by a
/// `package = ".."` it renames.
fn implicit_dependency_features(
    manifest: &toml::Table,
    features: &toml::Table,
) -> BTreeSet<String> {
    let hidden: BTreeSet<&str> = features
        .values()
        .flat_map(feature_entries)
        .filter_map(|entry| entry.strip_prefix("dep:"))
        .collect();
    let tables = std::iter::once(manifest).chain(
        manifest
            .get("target")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flat_map(|targets| targets.values().filter_map(toml::Value::as_table)),
    );
    tables
        .flat_map(|table| {
            ["dependencies", "build-dependencies"]
                .into_iter()
                .filter_map(|section| table.get(section).and_then(toml::Value::as_table))
        })
        .flat_map(|deps| deps.iter())
        .filter(|(_, spec)| {
            spec.get("optional")
                .and_then(toml::Value::as_bool)
                .unwrap_or(false)
        })
        .map(|(key, _)| key.as_str())
        .filter(|key| !hidden.contains(key))
        .map(ToOwned::to_owned)
        .collect()
}

/// For each feature, the features of this crate it turns on (see
/// [`CrateManifest::implies`]).
fn feature_implications(
    features: &toml::Table,
    implicit: &BTreeSet<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    features
        .iter()
        .map(|(name, value)| {
            let own: BTreeSet<String> = feature_entries(value)
                .filter_map(|entry| {
                    if entry.starts_with("dep:") {
                        return None;
                    }
                    match entry.split_once('/') {
                        None => Some(entry.to_owned()),
                        // `x?/f` is weak and never enables `x`.
                        Some((dep, _)) if dep.ends_with('?') => None,
                        Some((dep, _)) => implicit.contains(dep).then(|| dep.to_owned()),
                    }
                })
                .collect();
            (name.clone(), own)
        })
        .collect()
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod manifest_tests;

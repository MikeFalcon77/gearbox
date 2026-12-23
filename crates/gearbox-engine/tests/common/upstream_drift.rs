//! Description drift in gears-rust's main that Gearbox reports, correctly.
//!
//! Each entry is a diagnostic the real tree produces because a `gear.gdl` in
//! gears-rust has not followed a change to its gear's Rust: the Rust is the
//! fact, the description restates it wrongly, and the code is the one meant
//! for exactly that. The fix belongs upstream, in the descriptions named here.
//!
//! Listed per gear and per contract, so nothing else can hide behind an entry,
//! and checked both ways by [`assert_still_reported`]: an entry the tree no
//! longer produces, or produces more than once, fails the suite, so the list
//! shrinks as gears-rust catches up instead of outliving its cause.
//!
//! Recorded against gears-rust main `809ae6dba`.

#![allow(dead_code, reason = "each test binary uses the half it needs")]

use gearbox_ir::{Diagnostic, DiagnosticCode};

/// One drifted description: the code, and the start of its message.
pub struct Drift {
    pub code: DiagnosticCode,
    /// A prefix naming the gear and the fact; enough to tell it from any other
    /// report of the same code.
    pub message: &'static str,
}

/// Every known instance, with why it is upstream's to fix.
pub const KNOWN: &[Drift] = &[
    // The gears moved their registry clients from `deps = [types_registry]` to
    // `#[toolkit::consumes(...)]`, and these descriptions declare no matching
    // `consume(...)`. The runtime wires the edges; the resolver cannot see them.
    Drift {
        code: DiagnosticCode::ValidateConsumerWiringMismatch,
        message: "gear `account-management` carries `#[toolkit::consumes(contract = TypesRegistryApi, from = \"types-registry\")]`",
    },
    Drift {
        code: DiagnosticCode::ValidateConsumerWiringMismatch,
        message: "gear `construct` carries `#[toolkit::consumes(contract = TypesRegistryApi, from = \"types-registry\")]`",
    },
    Drift {
        code: DiagnosticCode::ValidateConsumerWiringMismatch,
        message: "gear `mini-chat` carries `#[toolkit::consumes(contract = PlatformTypesRegistryApi, from = \"types-registry\")]`",
    },
    Drift {
        code: DiagnosticCode::ValidateConsumerWiringMismatch,
        message: "gear `resource-group` carries `#[toolkit::consumes(contract = PlatformTypesRegistryApi, from = \"types-registry\")]`",
    },
    // The same two undeclared consumptions, seen from the code: both gears
    // resolve `dyn TypesRegistryApi`, which their descriptions do not consume.
    // (Their `PlatformTypesRegistryApi` resolutions are covered by the
    // consumption their `gts_publication(...)` makes of it.)
    Drift {
        code: DiagnosticCode::ValidateUndeclaredClientUse,
        message: "`account-management` resolves `dyn TypesRegistryApi` (types-registry/TypesRegistryApi@v1)",
    },
    Drift {
        code: DiagnosticCode::ValidateUndeclaredClientUse,
        message: "`construct` resolves `dyn TypesRegistryApi` (types-registry/TypesRegistryApi@v1)",
    },
    // types-registry's description declares no `provide(...)` for either
    // contract its `#[toolkit::provides]` registers -- harmless while every
    // user linked it through `deps`, and not since authn-resolver's
    // description consumes `PlatformTypesRegistryApi`. The provider is projected
    // from the attribute; only its REST base path and local factory go
    // undescribed.
    Drift {
        code: DiagnosticCode::ValidateUndescribedProvide,
        message: "gear `types-registry` carries `#[toolkit::provides(contract = PlatformTypesRegistryApi)]`",
    },
    Drift {
        code: DiagnosticCode::ValidateUndescribedProvide,
        message: "gear `types-registry` carries `#[toolkit::provides(contract = TypesRegistryApi)]`",
    },
    // `deps` mirrors that no longer match `#[toolkit::gear(deps = [...])]`.
    Drift {
        code: DiagnosticCode::ValidateDependencyMismatch,
        message: "gear `bss-pricing` deps differ: GDL {\"authz-resolver\"}, Rust {\"authz-resolver\", \"settings-service\"}",
    },
    Drift {
        code: DiagnosticCode::ValidateDependencyMismatch,
        message: "gear `construct` deps differ: GDL {\"authz-resolver\", \"types-registry\"}, Rust {\"authz-resolver\", \"graph-storage\"}",
    },
    Drift {
        code: DiagnosticCode::ValidateDependencyMismatch,
        message: "gear `mini-chat` deps differ: GDL {\"authz-resolver\", \"oagw\", \"types-registry\"}, Rust {\"authz-resolver\", \"oagw\"}",
    },
    Drift {
        code: DiagnosticCode::ValidateDependencyMismatch,
        message: "gear `static-mini-chat-audit-plugin` deps differ: GDL {\"types-registry\"}, Rust {}",
    },
    Drift {
        code: DiagnosticCode::ValidateDependencyMismatch,
        message: "gear `static-mini-chat-model-policy-plugin` deps differ: GDL {\"types-registry\"}, Rust {}",
    },
    // event-broker's description exposes `polling`, which `EventBrokerConfig`
    // (`src/config/model.rs`) no longer declares.
    Drift {
        code: DiagnosticCode::ValidateConfigFieldUnknown,
        message: "`EventBrokerConfig` declares no configuration field `polling`",
    },
];

/// Whether `d` is one of the [`KNOWN`] upstream drifts.
#[must_use]
pub fn is_known(d: &Diagnostic) -> bool {
    KNOWN
        .iter()
        .any(|drift| d.code == drift.code && d.message.starts_with(drift.message))
}

/// Fail unless every entry of [`KNOWN`] is reported exactly once.
///
/// Not reported: gears-rust fixed that description, and the entry must go
/// with it. Reported more than once: the entry covers more than the one
/// drift it was written for, and something else is hiding behind it.
pub fn assert_still_reported<'a>(diagnostics: impl IntoIterator<Item = &'a Diagnostic>) {
    let reported: Vec<&Diagnostic> = diagnostics.into_iter().collect();
    let wrong: Vec<String> = KNOWN
        .iter()
        .filter_map(|drift| {
            let times = reported
                .iter()
                .filter(|d| d.code == drift.code && d.message.starts_with(drift.message))
                .count();
            (times != 1).then(|| format!("{times}x [{}] {}", drift.code, drift.message))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "each entry of tests/common/upstream_drift.rs must be reported exactly once; drop an \
         entry gears-rust no longer reports, narrow one that matches more:\n{}",
        wrong.join("\n")
    );
}

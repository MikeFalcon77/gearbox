//! What the platform's attribute says and this tool does not read.
//!
//! One claim, and it exists because a field promised it for months without
//! anyone performing it. `ProjectedGear::unmodelled` records an argument the
//! `#[toolkit::gear]` macro accepts and this parser does not model, and its doc
//! says that is "so a future macro argument surfaces as a known gap instead of a
//! silent omission". It had one writer, no reader outside its own unit test, and
//! no diagnostic code.
//!
//! The attributes are read by the shared toolkit model now, so an argument the
//! model does not know is the model's error at that argument, not a gap. The
//! gap that remains is drift between the model and the catalogue: Rust carrying
//! an argument the model reads and the catalogue has no field for.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml's allow-unwrap-in-tests covers #[test] fns but not the helpers here"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use gearbox_engine::{SourceRoot, load_catalogue};
use gearbox_ir::{Catalogue, DiagnosticCode, GearId, Severity, SourceId};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
     [lib]\nname = \"demo\"\npath = \"src/lib.rs\"\n";

const GEAR_GDL: &str = r#"
gear(
    maturity = "stable",
    name = "Demo",
    description = "d",
    category = "core-functionality",
    visibility = "internal",
    package = cargo(crate_name = "demo", lib = "demo", path = "."),
)
"#;

/// One root holding one gear whose attribute carries `args`.
fn catalogue(args: &str) -> Catalogue {
    let nth = NEXT.fetch_add(1, Ordering::Relaxed);
    let root: PathBuf =
        std::env::temp_dir().join(format!("gbx-projection-gaps-{}-{nth}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    let crate_dir = root.join("demo");
    std::fs::create_dir_all(crate_dir.join("src")).unwrap();
    std::fs::write(crate_dir.join("gear.gdl"), GEAR_GDL).unwrap();
    std::fs::write(crate_dir.join("Cargo.toml"), MANIFEST).unwrap();
    std::fs::write(
        crate_dir.join("src/lib.rs"),
        format!("#[toolkit::gear({args})]\npub struct DemoGear;\n"),
    )
    .unwrap();

    let source = SourceRoot::open(SourceId::new("demo").unwrap(), &root).unwrap();
    load_catalogue(&[source]).catalogue
}

fn found(catalogue: &Catalogue) -> Option<&gearbox_ir::Diagnostic> {
    catalogue
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::GapUnmodelledGearArgument)
}

/// An argument the toolkit model does not know is not a gap any more: the
/// model the macro parses with rejects it, so the crate does not compile, and
/// Gearbox says so at the argument instead of dropping it to read the rest.
#[test]
fn an_argument_the_model_does_not_know_is_an_error_at_that_argument() {
    let catalogue = catalogue(r#"name = "demo", capabilities = [system], something_new = "v""#);
    assert!(found(&catalogue).is_none(), "not a gap: {catalogue:#?}");
    let d = catalogue
        .diagnostics
        .iter()
        .find(|d| d.code == DiagnosticCode::GdlEval)
        .expect("the model's rejection is reported");
    assert_eq!(d.severity, Severity::Error);
    let location = d.location.as_ref().expect("located");
    assert!(location.uri.ends_with("demo/src/lib.rs"), "{location:?}");
    // `#[toolkit::gear(name = "demo", capabilities = [system], something_new`
    assert_eq!(
        (location.range.start.line, location.range.start.character),
        (0, 56),
        "at `something_new`"
    );
    assert!(
        !catalogue.gears.contains_key(&GearId::new("demo").unwrap()),
        "a declaration the macro rejects is not half-read into the catalogue"
    );
}

/// What the model reads and the catalogue has no field for is the gap now.
#[test]
fn an_argument_the_catalogue_cannot_carry_is_reported() {
    let catalogue = catalogue(r#"name = "demo", lifecycle(stop_timeout_fn = "grace")"#);
    let d = found(&catalogue).expect("GBX0608");
    assert_eq!(d.severity, Severity::Warning);
    assert!(
        d.message.contains("lifecycle.stop_timeout_fn"),
        "{}",
        d.message
    );
    // The range's own contract: a claim about another repository has to cite
    // what it read. `every_runtime_gap_code_requires_evidence` enforces the
    // column; this enforces a value in it.
    assert!(d.evidence.is_some(), "{d:?}");
    assert!(d.help.is_some(), "{d:?}");

    // And the gear still resolves: this tool is behind, the description is not
    // wrong, so nothing is refused.
    assert!(
        catalogue.gears.contains_key(&GearId::new("demo").unwrap()),
        "a gap is a warning, not a rejection"
    );
    assert!(
        !catalogue.diagnostics.has_errors(),
        "{:#?}",
        catalogue.diagnostics
    );
}

#[test]
fn several_unmodelled_arguments_are_one_report_naming_all_of_them() {
    let catalogue = catalogue(
        r#"name = "demo", lifecycle(await_ready, stop_timeout_fn = "grace", ready_warn_after = "5s")"#,
    );
    let d = found(&catalogue).expect("GBX0608");
    assert!(
        d.message.contains("lifecycle.stop_timeout_fn")
            && d.message.contains("lifecycle.ready_warn_after"),
        "{}",
        d.message
    );
    assert_eq!(
        catalogue
            .diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::GapUnmodelledGearArgument)
            .count(),
        1,
        "one gear is one gap, however many arguments it is"
    );
}

/// `gts_publication(...)` used to be an unmodelled argument. The catalogue
/// carries it now -- the fact is on the gear, not dropped -- and what stays a
/// gap is the one thing it cannot do here: name the registry. The runtime wires
/// a publication as a consumption of the publisher's registry before `init`;
/// with no description locating `types_registry_sdk`, that edge has no contract
/// to stand on, and the resolver could neither place nor bind it.
#[test]
fn a_publication_whose_registry_is_unknown_is_reported_as_unplaced() {
    let catalogue = catalogue(
        r#"name = "demo", gts_publication(crates = [crate, demo_sdk], entities = Self::documents)"#,
    );
    let gear = catalogue
        .gear(&GearId::new("demo").unwrap())
        .expect("a gap is not a rejection");
    let publication = gear
        .gts_publication
        .as_ref()
        .expect("the publication is on the gear");
    assert_eq!(publication.crates, ["crate", "demo_sdk"]);
    assert_eq!(publication.entities.as_deref(), Some("Self::documents"));
    assert_eq!(publication.publisher, "::types_registry_sdk::publication");
    assert_eq!(publication.registry, None);
    assert!(gear.consumes.is_empty(), "no contract, no requirement");

    let d = found(&catalogue).expect("GBX0608");
    assert_eq!(d.severity, Severity::Warning);
    assert!(
        d.message.starts_with(
            "`demo` publishes GTS documents through `::types_registry_sdk::publication`, whose \
             registry contract no described SDK locates"
        ),
        "{}",
        d.message
    );
    assert!(d.evidence.is_some() && d.help.is_some(), "{d:?}");
    // The argument itself is modelled: one report, about the placement.
    assert_eq!(
        catalogue
            .diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::GapUnmodelledGearArgument)
            .count(),
        1
    );
}

#[test]
fn an_attribute_this_tool_models_entirely_is_silent() {
    // Every argument the macro takes and this parser reads, so the fallthrough
    // is empty and there is nothing to say. Without this the test above would
    // pass on a check that fired for any gear at all.
    let catalogue = catalogue(
        r#"name = "demo", capabilities = [system], deps = [], one_per_installation = false"#,
    );
    assert!(found(&catalogue).is_none(), "{:#?}", catalogue.diagnostics);
}

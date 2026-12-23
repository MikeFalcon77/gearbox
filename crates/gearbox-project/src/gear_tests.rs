//! `#[toolkit::gear(...)]` as the catalogue sees it.
//!
//! The grammar is the toolkit model's, so these do not re-test it. They pin
//! what Gearbox does with the model's record: a `bool` argument, an argument
//! the model does not know (an error at that argument, never a dropped key),
//! what the catalogue cannot carry (a GBX0608 gap) and what it does
//! (`gts_publication`), the model's defaults, the
//! rules that need the item (its generics, on a struct or an enum), and the owner of each
//! consumer's client.

use std::path::PathBuf;

use super::{ProjectedGear, project_gear};
use crate::attribute::gear_attribute_sites;
use crate::scan::RustFile;

/// Project `#[toolkit::gear(args)]` on a plain struct.
///
/// From source text rather than `parse_quote!`, so a model error carries a
/// real position and a test can assert where it points.
fn parse(args: &str) -> ProjectedGear {
    project(&[rust_file(
        "gear.rs",
        &format!("#[toolkit::gear({args})]\npub struct G;\n"),
    )])
}

fn rust_file(relative: &str, src: &str) -> RustFile {
    RustFile {
        path: PathBuf::from(relative),
        relative: PathBuf::from(relative),
        ast: syn::parse_file(src).expect("fixture parses"),
    }
}

/// Project the single gear a fixture tree declares.
fn project(files: &[RustFile]) -> ProjectedGear {
    let sites = gear_attribute_sites(files);
    assert_eq!(sites.len(), 1, "the fixture declares one gear");
    project_gear(&sites[0]).expect("the attribute parses")
}

#[test]
fn one_per_installation_is_read_rather_than_left_unmodelled() {
    let projected = parse(
        r#"name = "service-discovery", capabilities = [grpc, system, rest], one_per_installation = true"#,
    );
    assert!(projected.one_per_installation);
    assert!(
        projected.unmodelled.is_empty(),
        "modelled, so it must not also be recorded as a gap: {:?}",
        projected.unmodelled
    );
}

#[test]
fn a_gear_that_says_nothing_is_not_one_per_installation() {
    // Absence is the ordinary answer, and it must not be confused with a
    // declared `false`.
    let projected = parse(r#"name = "api-gateway", capabilities = [rest]"#);
    assert!(!projected.one_per_installation);

    let declared_false = parse(r#"name = "api-gateway", one_per_installation = false"#);
    assert!(!declared_false.one_per_installation);
}

/// An argument the model does not know is refused, as the macro refuses it,
/// at the argument -- not dropped so the rest can be read. The hand-written
/// parser recorded it as a gap; with the model there is no second grammar to
/// be behind, and guessing which part of a rejected declaration still holds
/// would be the plausible wrong answer.
#[test]
fn an_argument_the_model_does_not_know_is_an_error_at_that_argument() {
    let (line, column) =
        error_at(r#"#[toolkit::gear(name = "x", something_new = "value")] pub struct G;"#);
    assert_eq!((line, column), (1, 28), "at `something_new`");
}

/// The same inside `lifecycle(...)`: the nested key is blamed, not the list.
#[test]
fn a_lifecycle_key_the_model_does_not_know_is_an_error_at_that_key() {
    let (line, column) =
        error_at(r#"#[toolkit::gear(name = "x", lifecycle(entry = "run", drain))] pub struct G;"#);
    assert_eq!((line, column), (1, 53), "at `drain`");
}

#[test]
fn the_lifecycle_keys_this_parser_models_are_not_recorded_as_gaps() {
    let projected =
        parse(r#"name = "x", lifecycle(entry = "run", stop_timeout = "30s", await_ready)"#);
    assert!(
        projected.unmodelled.is_empty(),
        "modelled, so not also a gap: {:?}",
        projected.unmodelled
    );
    let lifecycle = projected.lifecycle.expect("a lifecycle clause");
    assert_eq!(lifecycle.stop_timeout.as_deref(), Some("30s"));
    assert!(lifecycle.await_ready);
}

// -- conditionality --------------------------------------------------------

#[test]
fn a_cfg_beside_the_gear_attribute_makes_it_conditional() {
    let files = [rust_file(
        "gear.rs",
        r#"
        #[cfg(feature = "experimental")]
        #[toolkit::gear(name = "experimental")]
        pub struct ExperimentalGear;
        "#,
    )];
    assert!(project(&files).conditional);
}

#[test]
fn a_gear_with_no_cfg_anywhere_is_unconditional() {
    let files = [
        rust_file("lib.rs", "pub mod gear;"),
        rust_file(
            "gear.rs",
            r#"
            #[toolkit::gear(name = "plain")]
            pub struct PlainGear;
            "#,
        ),
    ];
    assert!(!project(&files).conditional);
}

/// The half nothing could see. `scan_crate` discovers files by walking
/// directories and never reads the `mod` declarations, so a gear behind
/// `#[cfg(feature = "x")] mod gear;` carries no attribute of its own and
/// projected as unconditional -- exactly the claim `conditional` exists to
/// avoid making.
#[test]
fn a_cfg_on_the_mod_declaration_makes_the_gear_conditional() {
    let files = [
        rust_file(
            "lib.rs",
            r#"
            #[cfg(feature = "experimental")]
            pub mod gear;
            "#,
        ),
        rust_file(
            "gear.rs",
            r#"
            #[toolkit::gear(name = "experimental")]
            pub struct ExperimentalGear;
            "#,
        ),
    ];
    assert!(
        project(&files).conditional,
        "the gating is on the `mod`, and the gear item carries no cfg at all"
    );
}

#[test]
fn a_cfg_anywhere_on_the_module_path_counts() {
    let files = [
        rust_file("lib.rs", "pub mod domain;"),
        rust_file(
            "domain/mod.rs",
            r"
            #[cfg(test)]
            pub mod gear;
            ",
        ),
        rust_file(
            "domain/gear.rs",
            r#"
            #[toolkit::gear(name = "deep")]
            pub struct DeepGear;
            "#,
        ),
    ];
    assert!(
        project(&files).conditional,
        "the gate is two levels up, and the chain has to be walked to see it"
    );
}

/// `#[toolkit::consumes]` above `#[toolkit::gear]` keys its `consumer_wiring` by
/// the declared gear name; below it, by the kebab-case of the struct.
#[test]
fn consumes_above_the_gear_attribute_reads_the_gear_name() {
    let above = project(&[rust_file(
        "src/gear.rs",
        r#"
        #[toolkit::consumes(contract = authz_resolver_sdk::AuthZResolverApi, from = "authz-resolver")]
        #[toolkit::gear(name = "credstore", capabilities = [system])]
        pub struct CredStoreGear;
        "#,
    )]);
    assert_eq!(above.consumes[0].owner_gear, "credstore");

    let below = project(&[rust_file(
        "src/gear.rs",
        r#"
        #[toolkit::gear(name = "credstore", capabilities = [system])]
        #[toolkit::consumes(contract = authz_resolver_sdk::AuthZResolverApi, from = "authz-resolver")]
        pub struct CredStoreGear;
        "#,
    )]);
    assert_eq!(below.consumes[0].owner_gear, "cred-store-gear");
}

/// Consumes on both sides of the gear: each has its own owner, exactly as the
/// model computes it; GBX0206 reports the one that is not the gear's name.
#[test]
fn consumes_on_both_sides_each_keep_their_own_owner() {
    let mixed = project(&[rust_file(
        "src/gear.rs",
        r#"
        #[toolkit::consumes(contract = a_sdk::AApi, from = "a")]
        #[toolkit::gear(name = "credstore")]
        #[toolkit::consumes(contract = b_sdk::BApi, from = "b")]
        pub struct CredStoreGear;
        "#,
    )]);
    let owners: Vec<&str> = mixed
        .consumes
        .iter()
        .map(|c| c.owner_gear.as_str())
        .collect();
    assert_eq!(owners, ["credstore", "cred-store-gear"]);
}

// -- the model's naming and defaults ----------------------------------------

#[test]
fn legacy_deps_become_gear_names_by_the_models_rule() {
    let projected = parse(r#"name = "x", deps = [authn_resolver, types_registry]"#);
    assert_eq!(
        projected.colocated_deps,
        ["authn-resolver", "types-registry"]
    );
}

#[test]
fn capabilities_are_spelled_as_the_macro_spells_them_whichever_form_is_written() {
    let projected = parse(r#"name = "x", capabilities = ["rest", db, rest_host]"#);
    assert_eq!(projected.runtime_caps, ["rest", "db", "rest_host"]);
}

#[test]
fn the_client_trait_keeps_its_leading_colons() {
    let projected = parse(r#"name = "x", client = ::sdk::api::ThingClient"#);
    assert_eq!(
        projected.client_trait.as_deref(),
        Some("::sdk::api::ThingClient")
    );
}

/// The model fills in the runtime's defaults (`"serve"`, `"30s"`); the
/// catalogue does not record them as declared. A bare `lifecycle(await_ready)`
/// states neither an entry nor a timeout, and projecting one would invent a
/// fact (`gearbox-engine`'s `lifecycle_is_projected_including_its_absences`
/// pins the same on the corpus).
#[test]
fn an_omitted_lifecycle_entry_and_timeout_are_absent_not_defaulted() {
    let lifecycle = parse(r#"name = "x", lifecycle(await_ready)"#)
        .lifecycle
        .expect("a lifecycle clause");
    assert_eq!(lifecycle.entry, None);
    assert_eq!(lifecycle.stop_timeout, None);
    assert!(lifecycle.await_ready);

    // Written, they are the model's values -- including a written value that
    // happens to equal the default.
    let lifecycle = parse(r#"name = "x", lifecycle(entry = "serve", stop_timeout = "30s")"#)
        .lifecycle
        .expect("a lifecycle clause");
    assert_eq!(lifecycle.entry.as_deref(), Some("serve"));
    assert_eq!(lifecycle.stop_timeout.as_deref(), Some("30s"));
}

/// Which keys are written is read at key positions only: an identifier that
/// spells a lifecycle key inside some other value does not count as written.
#[test]
fn a_lifecycle_key_spelled_inside_another_value_is_not_taken_as_written() {
    let projected = parse(
        r#"name = "x", client = stop_timeout::entry::Api, lifecycle(await_ready), gts_publication(crates = [entry])"#,
    );
    let lifecycle = projected.lifecycle.expect("a lifecycle clause");
    assert_eq!(lifecycle.entry, None);
    assert_eq!(lifecycle.stop_timeout, None);
}

#[test]
fn a_stop_timeout_method_is_a_gap_not_a_made_up_value() {
    let projected = parse(r#"name = "x", lifecycle(stop_timeout_fn = "grace")"#);
    let lifecycle = projected.lifecycle.expect("a lifecycle clause");
    assert_eq!(lifecycle.stop_timeout, None);
    assert_eq!(projected.unmodelled, ["lifecycle.stop_timeout_fn"]);
}

#[test]
fn a_duration_keeps_its_unit() {
    let lifecycle = parse(r#"name = "x", lifecycle(stop_timeout = "500ms")"#)
        .lifecycle
        .expect("a lifecycle clause");
    assert_eq!(lifecycle.stop_timeout.as_deref(), Some("500ms"));
}

// -- what is still an error ------------------------------------------------

fn rejected(src: &str) -> syn::Error {
    let files = [rust_file("gear.rs", src)];
    let sites = gear_attribute_sites(&files);
    assert_eq!(sites.len(), 1, "the fixture declares one gear");
    project_gear(&sites[0]).expect_err("the model rejects this declaration")
}

fn error(src: &str) -> String {
    rejected(src).to_string()
}

/// Where the model put its error, as a 1-based line and 0-based column.
fn error_at(src: &str) -> (usize, usize) {
    let start = rejected(src).span().start();
    (start.line, start.column)
}

#[test]
fn a_duplicate_argument_is_an_error() {
    let message = error(r#"#[toolkit::gear(name = "x", name = "y")] pub struct G;"#);
    assert!(message.contains("duplicate"), "{message}");
}

#[test]
fn an_unknown_capability_is_an_error_the_macro_would_raise() {
    let message =
        error(r#"#[toolkit::gear(name = "x", capabilities = [rest_hsot])] pub struct G;"#);
    assert!(message.contains("rest_hsot"), "{message}");
}

#[test]
fn a_name_that_is_not_kebab_case_is_an_error() {
    let message = error(r#"#[toolkit::gear(name = "Bad_Name")] pub struct G;"#);
    assert!(message.contains("kebab-case"), "{message}");
}

// -- the item ---------------------------------------------------------------

/// The rule that needs the struct, and the reason `AttributeSite` carries the
/// item: the macro refuses `gts_publication(...)` on a generic gear.
#[test]
fn gts_publication_on_a_generic_gear_is_refused_as_the_macro_refuses_it() {
    let message = error(
        r#"#[toolkit::gear(name = "x", gts_publication(crates = [sdk]))] pub struct G<T>(T);"#,
    );
    assert!(message.contains("generic"), "{message}");
}

#[test]
fn a_generic_gear_without_gts_publication_projects() {
    let projected = project(&[rust_file(
        "gear.rs",
        r#"#[toolkit::gear(name = "x")] pub struct G<T: Send> where T: Sync { inner: T }"#,
    )]);
    assert_eq!(projected.name, "x");
    assert_eq!(projected.struct_ident, "G");
}

/// Read by the model and carried, not reported as a gap: the publication is a
/// product fact -- its expansion wires the publisher's registry client into the
/// hub. The model's default publisher is applied when none is written. Before
/// the model it was worse: the hand-written parser knew only one nested list,
/// and Event Broker's gear did not project at all.
#[test]
fn gts_publication_is_projected_with_the_models_default_publisher() {
    let projected = parse(r#"name = "x", gts_publication(crates = [crate, x_sdk])"#);
    assert!(
        projected.unmodelled.is_empty(),
        "{:?}",
        projected.unmodelled
    );
    let publication = projected.gts_publication.expect("a publication");
    assert_eq!(publication.crates, ["crate", "x_sdk"]);
    assert_eq!(publication.entities, None);
    assert_eq!(publication.publisher, "::types_registry_sdk::publication");
}

/// A written publisher and an entities function are kept as written.
#[test]
fn gts_publication_keeps_a_written_publisher_and_entities() {
    let publication = parse(
        r#"name = "x", gts_publication(entities = Self::documents, publisher = test_support::fake_publisher)"#,
    )
    .gts_publication
    .expect("a publication");
    assert!(publication.crates.is_empty());
    assert_eq!(publication.entities.as_deref(), Some("Self::documents"));
    assert_eq!(publication.publisher, "test_support::fake_publisher");
}

#[test]
fn a_gear_without_gts_publication_has_none() {
    assert_eq!(parse(r#"name = "x""#).gts_publication, None);
}

/// The registry a publisher wires is its `Registry` alias, read from the
/// publisher module -- `publication.rs` or `publication/mod.rs` -- and nowhere
/// else.
#[test]
fn the_publisher_registry_is_read_from_its_module() {
    let sdk = [
        rust_file("lib.rs", "pub mod publication; pub trait Unrelated {}"),
        rust_file(
            "publication.rs",
            "pub type Registry = dyn crate::PlatformTypesRegistryApi;\n\
             pub const PROVIDER: &str = \"types-registry\";",
        ),
    ];
    assert_eq!(
        crate::gear::project_publisher_registry(&sdk, &["publication"]).as_deref(),
        Some("PlatformTypesRegistryApi")
    );
    let nested = [rust_file(
        "publication/mod.rs",
        "pub type Registry = dyn Send + crate::RegistryApi;",
    )];
    assert_eq!(
        crate::gear::project_publisher_registry(&nested, &["publication"]).as_deref(),
        Some("RegistryApi")
    );
    // Another module's alias, a non-trait alias, or no module: nothing.
    assert_eq!(
        crate::gear::project_publisher_registry(&sdk, &["other"]),
        None
    );
    let not_dyn = [rust_file(
        "publication.rs",
        "pub type Registry = Arc<Client>;",
    )];
    assert_eq!(
        crate::gear::project_publisher_registry(&not_dyn, &["publication"]),
        None
    );
}

/// The gear macro takes an enum, so the model reads a plain enum gear with
/// the enum's generics. An earlier draft read structs only and refused this
/// gear, which the platform compiles, as an error.
#[test]
fn a_plain_gear_on_an_enum_projects() {
    let projected = project(&[rust_file(
        "gear.rs",
        r#"
        #[toolkit::gear(name = "switch", capabilities = [rest])]
        pub enum ModeSwitch { On, Off }
        "#,
    )]);
    assert_eq!(projected.name, "switch");
    assert_eq!(projected.struct_ident, "ModeSwitch");
    assert_eq!(projected.runtime_caps, ["rest"]);
    assert!(projected.provides.is_empty());
    assert!(projected.consumes.is_empty());
}

/// `#[toolkit::provides]` parses its item as a struct, so on an enum gear the
/// crate does not compile: refused at that attribute (line 3), not projected
/// as a provider that cannot exist.
#[test]
fn provides_on_an_enum_gear_is_refused_at_that_attribute() {
    let src = "#[toolkit::gear(name = \"switch\")]\n\
               #[derive(Clone)]\n\
               #[toolkit::provides(contract = sdk::ModeApi, transports = [rest])]\n\
               pub enum ModeSwitch { On, Off }\n";
    let error = rejected(src);
    assert_eq!(
        (error.span().start().line, error.span().start().column),
        (3, 0)
    );
    assert!(error.to_string().contains("toolkit::provides"), "{error}");
}

/// The same for `#[toolkit::consumes]`, above the gear attribute this time:
/// the refusal points at the consumes, not at the gear.
#[test]
fn consumes_on_an_enum_gear_is_refused_at_that_attribute() {
    let src = "#[toolkit::consumes(contract = authz_sdk::AuthZResolverApi, from = \"authz-resolver\")]\n\
               #[toolkit::gear(name = \"switch\")]\n\
               pub enum ModeSwitch { On, Off }\n";
    let error = rejected(src);
    assert_eq!(
        (error.span().start().line, error.span().start().column),
        (1, 0)
    );
    assert!(error.to_string().contains("toolkit::consumes"), "{error}");
}

/// The item rule follows the enum's generics, as it follows a struct's.
#[test]
fn gts_publication_on_a_generic_enum_gear_is_refused_as_the_macro_refuses_it() {
    let message = error(
        r#"#[toolkit::gear(name = "x", gts_publication(crates = [sdk]))] pub enum G<T> { A(T) }"#,
    );
    assert!(message.contains("generic"), "{message}");

    let projected = project(&[rust_file(
        "gear.rs",
        r#"#[toolkit::gear(name = "x")] pub enum G<T> { A(T) }"#,
    )]);
    assert_eq!(projected.name, "x");
}

/// Which spellings count is the model's rule. `gears_toolkit::gear` was a
/// Gearbox-only addition the macro never matched; `toolkit::gear` and `gear`
/// are the two the macro takes.
#[test]
fn the_gear_attribute_is_matched_by_the_models_spellings() {
    let files = [
        rust_file("a.rs", r#"#[gear(name = "bare")] pub struct A;"#),
        rust_file(
            "b.rs",
            r#"#[toolkit::gear(name = "qualified")] pub struct B;"#,
        ),
        rust_file(
            "c.rs",
            r#"#[gears_toolkit::gear(name = "other")] pub struct C;"#,
        ),
        rust_file("d.rs", r#"#[serde::gear(name = "foreign")] pub struct D;"#),
    ];
    let found: Vec<String> = gear_attribute_sites(&files)
        .iter()
        .map(|s| s.struct_ident.clone())
        .collect();
    assert_eq!(found, ["A", "B"]);
}

/// The shape Event Broker writes, as a fixture so ordinary CI covers it without
/// the sibling checkout: a second nested list (`gts_publication(...)`) beside
/// `lifecycle(...)`, and the list form of `#[toolkit::consumes]` written above
/// the gear. `event_broker_corpus_tests` reads the real one when it is there.
#[test]
fn the_event_broker_shape_projects() {
    let projected = project(&[rust_file(
        "module.rs",
        r#"
        #[toolkit::consumes(contract = [
            authz_resolver_sdk::AuthZResolverApi(from = "authz-resolver"),
            types_registry_sdk::PlatformTypesRegistryApi(from = "types-registry"),
        ])]
        #[toolkit::gear(
            name = "event-broker",
            deps = [],
            capabilities = [db, rest, stateful],
            lifecycle(entry = "serve", stop_timeout = "30s"),
            gts_publication(crates = [event_broker_sdk]),
        )]
        #[derive(Default)]
        pub struct EventBrokerModule;
        "#,
    )]);
    assert_eq!(projected.name, "event-broker");
    assert_eq!(projected.runtime_caps, ["db", "rest", "stateful"]);
    assert!(projected.colocated_deps.is_empty());
    let lifecycle = projected.lifecycle.as_ref().expect("a lifecycle clause");
    assert_eq!(lifecycle.entry.as_deref(), Some("serve"));
    assert_eq!(lifecycle.stop_timeout.as_deref(), Some("30s"));
    assert_eq!(
        projected
            .consumes
            .iter()
            .map(|c| (c.contract_ident.as_str(), c.from.as_str()))
            .collect::<Vec<_>>(),
        [
            ("AuthZResolverApi", "authz-resolver"),
            ("PlatformTypesRegistryApi", "types-registry"),
        ]
    );
    assert!(
        projected
            .consumes
            .iter()
            .all(|c| c.transport == gearbox_ir::Transport::Rest)
    );
    assert!(
        projected
            .consumes
            .iter()
            .all(|c| c.owner_gear == "event-broker"),
        "the consumes sit above the gear, so their clients are the gear's: {:?}",
        projected.consumes
    );
    assert!(
        projected.unmodelled.is_empty(),
        "{:?}",
        projected.unmodelled
    );
    assert_eq!(
        projected
            .gts_publication
            .as_ref()
            .map(|p| p.crates.as_slice()),
        Some(["event_broker_sdk".to_owned()].as_slice())
    );
}

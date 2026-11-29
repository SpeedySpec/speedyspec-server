//! WordPress's taxonomy registry rules (WordPress 7.2-RC2): the name check, `WP_Taxonomy::set_props()`' argument
//! resolution, the labels, the rewrite calls and the REST controller choice; `create_initial_taxonomies()`' calls;
//! the list filter and the object types; the reads over any registry source ([`TaxonomyReader`]); and the Rust
//! registry ([`TaxonomyRegistry`]).
//!
//! The rules are pure functions over plain values and fire no hook: the caller runs each filter between them, as
//! WordPress orders them (`register_taxonomy_args` and `register_{$taxonomy}_taxonomy_args` before
//! [`resolve_taxonomy`], `taxonomy_labels_{$taxonomy}` between [`taxonomy_labels`] and [`merge_filtered_labels`]).
//! What WordPress asks of other seams goes through the contracts' ports ([`Formatting`], [`Translator`]).
//!
//! Patterns: Registry ([`TaxonomyRegistry`]), Strategy (the registry source the reads run over), Facade
//! ([`TaxonomyReader`]), Composed Method (`set_props()` as named steps), Template Method (the labels' fill-ins), and
//! the ports as Adapters to code that is not ported.
//!
//! Approximation, not recorded: [`initial_calls`] translates every built-in label before anything registers, and
//! each registration computes the default labels afresh; WordPress translates each taxonomy's labels as it reaches
//! it and caches the default labels, so a `gettext` callback sees the same strings in another order and number.
//!
//! [`Formatting`]: speedyspec_wp_taxonomy_contracts::Formatting
//! [`Translator`]: speedyspec_wp_taxonomy_contracts::Translator

mod initial;
mod key;
mod labels;
mod list;
mod object_type;
mod reader;
mod registry;
mod resolve;
mod rewrite;

pub use initial::{InitialCall, InitialContext, initial_calls};
pub use key::{NAME_LENGTH_VERSION, check_name};
pub use labels::{
    LabelPair, LabelSteps, custom_object_labels, default_labels, merge_filtered_labels,
    taxonomy_labels,
};
pub use list::{FilterOperator, filter_operator, matching};
pub use object_type::{add_object_type, object_taxonomies, remove_object_type};
pub use reader::TaxonomyReader;
pub use registry::{RegistryPorts, TaxonomyRegistry};
pub use resolve::{
    ResolveContext, normalize_default_term, resolve_taxonomy, rest_controller_class,
};
pub use rewrite::{RewriteSteps, add_rewrite_steps, remove_rewrite_steps};

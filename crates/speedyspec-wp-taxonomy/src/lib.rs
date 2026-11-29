//! WordPress's taxonomy registry rules (WordPress 7.2-RC2): the name check, `WP_Taxonomy::set_props()`' argument
//! resolution, the labels, the rewrite calls and the REST controller choice.
//!
//! The rules are pure functions over plain values and fire no hook: the caller runs each filter between them, as
//! WordPress orders them (`register_taxonomy_args` and `register_{$taxonomy}_taxonomy_args` before
//! [`resolve_taxonomy`], `taxonomy_labels_{$taxonomy}` between [`taxonomy_labels`] and [`merge_filtered_labels`]).
//! What WordPress asks of other seams goes through the contracts' ports ([`Formatting`], [`Translator`]).
//!
//! Patterns: Composed Method (`set_props()` as named steps), Template Method (the labels' fill-ins), and the ports
//! as Adapters to code that is not ported.
//!
//! [`Formatting`]: speedyspec_wp_taxonomy_contracts::Formatting
//! [`Translator`]: speedyspec_wp_taxonomy_contracts::Translator

mod key;
mod labels;
mod resolve;
mod rewrite;

pub use key::{NAME_LENGTH_VERSION, check_name};
pub use labels::{
    LabelPair, LabelSteps, custom_object_labels, default_labels, merge_filtered_labels,
    taxonomy_labels,
};
pub use resolve::{
    ResolveContext, normalize_default_term, resolve_taxonomy, rest_controller_class,
};
pub use rewrite::{RewriteSteps, add_rewrite_steps, remove_rewrite_steps};

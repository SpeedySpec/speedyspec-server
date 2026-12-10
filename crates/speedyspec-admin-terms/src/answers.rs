//! The answers of the term writes: `wp_admin_term_answer()` (the builder per screen) and the two core builders,
//! `wp_admin_terms_list_answer()` (`edit-tags`) and `wp_admin_term_edit_answer()` (`term`).
//!
//! Patterns: Strategy (the builder per `screen`, behind `AnswerBuilders`: a core builder runs here in Rust, a
//! plugin's is a PHP callable); Transaction Script (each builder, over `Taxonomies`, `Terms` and `ListTables`).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::{list_table_text, rawurlencode};
use speedyspec_admin_content::{ContentPorts, TextRedirects};
use speedyspec_admin_contracts::{
    AdminError, AdminReply, AnswerFamily, BuiltAnswer, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};
use speedyspec_wp_taxonomy_contracts::TermLookup;

use crate::CORE_BUILDERS;
use crate::list::{terms_list_path, terms_list_query};
use crate::messages::term_message;
use crate::taxonomy::taxonomy_facts;

/// What was written, as `wp_admin_term_answer()` gives it to the screen's builder.
#[derive(Clone, Debug, PartialEq)]
pub struct AnswerArgs {
    /// The term written.
    pub id: u64,
    /// The term's taxonomy.
    pub taxonomy: String,
    /// The query of the list the answer is for (the request's `list`, an array, else `[]`).
    pub list: Value,
    /// `add`, `inline`, `delete` or `edit`.
    pub write: &'static str,
    /// Where the classic screen redirects after the write; empty when it does not.
    pub location: String,
}

impl AnswerArgs {
    /// The arguments as the builder is called with them, in `wp_admin_term_answer()`'s order: `id`, `taxonomy`,
    /// `list`, `write`, `location`.
    fn to_value(&self) -> Value {
        Value::map([
            ("id", Value::Int(i64::try_from(self.id).unwrap_or(i64::MAX))),
            ("taxonomy", Value::from(self.taxonomy.as_str())),
            ("list", self.list.clone()),
            ("write", Value::from(self.write)),
            ("location", Value::from(self.location.as_str())),
        ])
    }
}

/// `wp_admin_term_answer( $screen, $args )`: the screen's builder (after `wp_admin_term_answer_builders`), the list's
/// for a screen it does not list. A core builder runs in Rust; a plugin's answers what it gave. A plugin builder that
/// dies or throws answers as plugin code's failure (the `AnswerBuilders` adapter maps it).
pub fn answer(
    p: &ContentPorts,
    user: Option<u64>,
    screen: &str,
    args: AnswerArgs,
) -> Result<AdminReply, AdminError> {
    let built = p.answers.build(
        AnswerFamily::Term,
        &CORE_BUILDERS,
        screen,
        "wp_admin_terms_list_answer",
        &args.to_value(),
    )?;
    let body = match built {
        BuiltAnswer::Core("wp_admin_term_edit_answer") => term_edit_answer(p, &args)?,
        BuiltAnswer::Core(_) => terms_list_answer(p, user, &args)?,
        BuiltAnswer::Plugin(answer) => answer,
    };
    Ok(AdminReply::ok(body))
}

/// `wp_admin_terms_list_answer( $args )`: what the classic list changes after its Ajax answer, `{id, row, parentRow,
/// parentOptions, pagination, noItems, notice}`; only `{id, notice}` without the taxonomy or its `manage_terms`.
///
/// The parts come from one `ListTables` build in the `edit-{taxonomy}` screen. With the list tables unbound the parts
/// are `null`, nothing is read for them, and `list-tables` is named unavailable; a table that fails leaves them
/// `null` (the reference's `is_array( $built )`). A term read that fails reads as no term, its ancestors as none: an
/// answer after a write that succeeded does not fail the request.
pub fn terms_list_answer(
    p: &ContentPorts,
    user: Option<u64>,
    args: &AnswerArgs,
) -> Result<Value, AdminError> {
    let taxonomy = args.taxonomy.as_str();
    let tax = if taxonomy.is_empty() {
        None
    } else {
        taxonomy_facts(p, taxonomy)?
    };

    let mut notice = Value::Null;
    if args.write == "add" && tax.is_some() {
        let message = term_message(p, taxonomy, 1);
        if let Some(message) = message.filter(|m| !m.is_empty() && m != "0") {
            notice = Value::map([("markup", Value::from(p.helpers.kses_post(&message)))]);
        }
    }

    let id = Value::Int(i64::try_from(args.id).unwrap_or(i64::MAX));
    let Some(tax) = tax.filter(|tax| p.identity.can(user, &tax.caps.manage_terms, &[])) else {
        return Ok(Value::map([("id", id), ("notice", notice)]));
    };

    let mut answer = Value::map([
        ("id", id),
        ("row", Value::Null),
        ("parentRow", Value::Null),
        ("parentOptions", Value::Null),
        ("pagination", Value::Null),
        (
            "noItems",
            Value::from(list_table_text(p.helpers.as_ref(), &tax.not_found)),
        ),
        ("notice", notice),
    ]);

    let list = match &args.list {
        list @ (Value::List(_) | Value::Map(_)) => list.clone(),
        _ => Value::List(Vec::new()),
    };
    let query = terms_list_query(&list, taxonomy);

    // Unbound, the parts are not built: nothing more is read.
    let Some(tables) = &p.list_tables else {
        return Ok(with_unavailable(answer, &["list-tables"]));
    };

    let term = match &p.terms {
        Some(terms) if args.write != "delete" && args.id > 0 => {
            match terms.get(args.id, taxonomy) {
                Ok(TermLookup::Found(term)) => Some(term),
                _ => None,
            }
        }
        _ => None,
    };

    let mut parts = Vec::new();
    if p.identity.can(user, &tax.caps.edit_terms, &[]) {
        parts.push(ListPart::ParentOptions {
            context: "new".to_owned(),
        });
    }
    parts.push(ListPart::Pagination {
        path: terms_list_path(&query),
    });
    if let Some(term) = &term {
        // As wp_ajax_add_tag() and wp_ajax_inline_save_tax(): the row's level is its number of ancestors.
        let level = match &p.terms {
            Some(terms) if tax.hierarchical => terms
                .ancestors(term.term_id, &tax.name)
                .map_or(0, |ancestors| ancestors.len()),
            _ => 0,
        };
        parts.push(ListPart::Row {
            id: term.term_id,
            level: Some(u32::try_from(level).unwrap_or(u32::MAX)),
        });
        if args.write == "add" && tax.hierarchical {
            // R7B-6: the same term's row at level 0.
            parts.push(ListPart::Extra("parentRow".to_owned()));
        }
    }

    let built = tables.build(&ListRequest {
        table: ListTable::Terms,
        screen_id: format!("edit-{taxonomy}"),
        query: query.0,
        parts,
    });
    if let (Ok(built), Value::Map(map)) = (built, &mut answer) {
        // array_merge( $answer, $built ): each part in its place.
        for (key, value) in built.0 {
            map.insert(key, value);
        }
    }
    Ok(answer)
}

/// `wp_admin_term_edit_answer( $args )`: where the term edit screen goes, `wp_admin_redirect_target()` of the
/// location, or without one the term's edit screen (`get_edit_term_link()`), the taxonomy's list as the fallback.
/// An edit link the term reads cannot give (unbound, failed, no term) is none.
pub fn term_edit_answer(p: &ContentPorts, args: &AnswerArgs) -> Result<Value, AdminError> {
    let taxonomy = args.taxonomy.as_str();
    let fallback = p.helpers.admin_url(&if taxonomy.is_empty() {
        "edit-tags.php".to_owned()
    } else {
        format!("edit-tags.php?taxonomy={}", rawurlencode(taxonomy))
    });
    let mut location = args.location.clone();
    if location.is_empty() && args.id > 0 {
        location = p
            .terms
            .as_ref()
            .and_then(|terms| terms.edit_link(args.id, taxonomy).ok().flatten())
            .unwrap_or_default();
    }
    let url = if location.is_empty() {
        &fallback
    } else {
        &location
    };
    Ok(redirect_target(url, &fallback, &TextRedirects(p.helpers.as_ref())).to_value())
}

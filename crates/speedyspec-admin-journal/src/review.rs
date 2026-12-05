//! The review step: whether a merged entry is held, and how a resolve settles a held one.

use speedyspec_admin_journal_contracts::{FieldDiff, ReviewMode};
use speedyspec_operation_contracts::Value;

use crate::outcome::Outcome;
use crate::{Resolution, ResolveError, same_value};

/// How a run treats the merge: hold it for review, or settle a held entry with the user's resolution.
pub(crate) enum Review<'a> {
    /// A first replay: held when a field conflicts, or always.
    Apply(ReviewMode),
    /// A resolve: never held again, except when what is current changed since the diff was stored.
    Resolve {
        resolution: &'a Resolution,
        stored: &'a [FieldDiff],
    },
}

/// Whether the merge stops before the run. A first replay holds on any conflict, or always when asked. A resolve
/// holds again when a current value moved since the stored diff; otherwise it applies the user's resolution to the
/// diff and the body, or stops when conflicts are left.
pub(crate) fn review(
    review: &Review<'_>,
    diff: &mut [FieldDiff],
    body: &mut Value,
) -> Option<Outcome> {
    match review {
        Review::Apply(mode) => (*mode == ReviewMode::Always
            || diff.iter().any(|field| field.conflict))
        .then(|| Outcome::Hold(diff.to_vec())),
        Review::Resolve { resolution, stored } => {
            let stale = diff.iter().any(|field| {
                !stored
                    .iter()
                    .any(|old| old.name == field.name && same_value(&old.current, &field.current))
            });
            if stale {
                return Some(Outcome::Hold(diff.to_vec()));
            }
            let conflicting = diff.iter().filter(|field| field.conflict);
            match resolution {
                Resolution::AcceptMerge => conflicting
                    .clone()
                    .next()
                    .map(|_| Outcome::Stop(ResolveError::Conflict, diff.to_vec())),
                Resolution::Values(values) => {
                    let missing: Vec<String> = conflicting
                        .filter(|field| !values.contains_key(&field.name))
                        .map(|field| field.name.clone())
                        .collect();
                    if !missing.is_empty() {
                        return Some(Outcome::Stop(
                            ResolveError::Unresolved(missing),
                            diff.to_vec(),
                        ));
                    }
                    for field in diff.iter_mut() {
                        if let Some(value) = values.get(&field.name) {
                            field.merged = Some(value.clone());
                            field.conflict = false;
                            if let Value::Map(body) = body {
                                body.insert(field.name.clone(), value.clone());
                            }
                        }
                    }
                    None
                }
            }
        }
    }
}

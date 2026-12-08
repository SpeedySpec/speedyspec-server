//! The answer of Add, the bulk actions and Retry (`answer()`): the write's notices, `{ type, code, markup }`, the
//! markup cut to the inline subset (`_wp_admin_inline_markup()`), and the screen's list read for the query given.

use std::collections::BTreeMap;

use speedyspec_admin::text::inline_markup;
use speedyspec_admin_contracts::{AdminReply, with_unavailable};
use speedyspec_admin_shell::area::scalar_query;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::RequestType;

use crate::{PrivacyNotice, PrivacyPorts};

/// The area the answer's list belongs to, when it is not bound.
const LIST_AREA: &str = "privacy-list";

/// `answer( $type, $notices, $query )`: 200 with `notices` and `list`. The list is the [`PrivacyRequestList`]'s
/// (`null` when it cannot be read); unbound, it is `null` and the answer adds `unavailable: ["privacy-list"]`.
///
/// [`PrivacyRequestList`]: crate::PrivacyRequestList
pub(crate) fn answer(
    p: &PrivacyPorts,
    kind: RequestType,
    notices: &[PrivacyNotice],
    query: &Value,
) -> AdminReply {
    let notices = notices
        .iter()
        .map(|notice| {
            Value::map([
                ("type", Value::from(notice.kind.as_str())),
                ("code", Value::from(notice.code.as_str())),
                (
                    "markup",
                    Value::from(inline_markup(p.text.as_ref(), Some(&notice.message))),
                ),
            ])
        })
        .collect();
    let query: BTreeMap<String, String> = scalar_query(Some(query)).into_iter().collect();
    let list = p.list.as_ref().map(|list| list.list(kind, &query));
    let body = Value::map([
        ("notices", Value::List(notices)),
        ("list", list.clone().flatten().unwrap_or(Value::Null)),
    ]);
    AdminReply {
        status: 200,
        body: match list {
            Some(_) => body,
            None => with_unavailable(body, &[LIST_AREA]),
        },
        headers: Vec::new(),
    }
}

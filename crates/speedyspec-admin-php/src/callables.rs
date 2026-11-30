//! PHP callables behind the admin contracts' ports: a plugin page's `data_callback` and `capability_callback`.

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PageCapabilityFilter, PageDataSource,
};
use speedyspec_hooks::Value;
use speedyspec_php::Callable;

use crate::convert::{from_php, to_php};
use crate::php_array::key_of_str;
use crate::wp::text_of;

/// A `data_callback`: called with the call (route, method, path params, query, body) as an array; its array is the
/// page data.
pub(crate) struct PhpPageData(pub(crate) Callable);

impl PageDataSource for PhpPageData {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let params =
            |m: &std::collections::BTreeMap<String, speedyspec_operation_contracts::Value>| {
                Value::Array(m.iter().map(|(k, v)| (key_of_str(k), to_php(v))).collect())
            };
        let request = Value::Array(vec![
            (
                key_of_str("route"),
                Value::Str(call.route.as_str().to_owned()),
            ),
            (
                key_of_str("method"),
                Value::Str(format!("{:?}", call.method).to_uppercase()),
            ),
            (key_of_str("url_params"), params(&call.path_params)),
            (key_of_str("query_params"), params(&call.query)),
            (key_of_str("body"), to_php(&call.body)),
        ]);
        let result = self
            .0
            .call(&[request])
            .map_err(|failure| AdminError::Handler {
                code: "admin_page_data_failed".into(),
                message: failure.error.to_string(),
                status: 500,
            })?;
        Ok(AdminReply::ok(from_php(&result)))
    }
}

/// A `capability_callback`: given the page's capability, the one to check.
pub(crate) struct PhpCapabilityFilter(pub(crate) Callable);

impl PageCapabilityFilter for PhpCapabilityFilter {
    fn capability(&self, capability: &str) -> String {
        match self.0.call(&[Value::Str(capability.to_owned())]) {
            Ok(value) => text_of(&value),
            // A failing callback grants nothing: an empty capability is refused (fail closed).
            Err(_) => String::new(),
        }
    }
}

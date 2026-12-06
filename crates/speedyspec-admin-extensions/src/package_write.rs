//! `WP_REST_Admin_Package_Controller::package_write()` and `error()` (`EP/class-wp-rest-admin-package-controller.php:93,
//! 340`): a package update or delete run with the request's credentials, answered with the screen's part.
//!
//! Pattern: Template Method ([`PackageWrite::run`]: the screen's builder, the credentials, the write under the
//! [`crate::WriteRunner`], the error mapping, the merge of the part; the route gives the write).

use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;

use crate::builders::list_table_text;
use crate::routes::guarded::route_error;
use crate::routes::plugins::{param, string_param};
use crate::{
    BuilderFamily, ExtError, ExtensionPorts, Submitted, builder_for, checked, failed, scalar_query,
};

/// The shared write a route gives [`PackageWrite::run`]: called with the request's credentials, it answers the write's
/// result (`array_merge()`'s first array) or its error.
pub type PackageWriteFn<'a> = dyn Fn(&Submitted) -> Result<IndexMap<String, Value>, ExtError> + 'a;

/// A package write of one family (the Plugins or the Themes routes): its builders, its error codes' prefix, and the
/// level of the Connection Information heading its credentials form carries (1 on the Plugins pages, 2 on the
/// Themes ones, as the classic screens print it).
pub struct PackageWrite<'a> {
    pub family: BuilderFamily,
    pub prefix: &'static str,
    pub heading_level: u8,
    pub ports: &'a ExtensionPorts,
}

impl PackageWrite<'_> {
    /// `package_write( $request, $write, $item_arg )`: the builder of the request's `screen` (an unknown screen answers
    /// `{family}_screen_invalid`, 400, before anything runs); the request's `credentials` ([`Submitted`]); `write`
    /// under the write runner with redirects recorded; its error as [`PackageWrite::error`] gives it; else its
    /// answer with the screen's part for `item` and the request's `query` merged after it.
    ///
    /// A PHP throwable that escapes the builder ends the request as WordPress's fatal error handler answers it (500
    /// `internal_server_error`); its message is never shown. Every answer is a reply: the error is `Ok` too.
    pub fn run(
        &self,
        call: &AdminCall,
        item: &str,
        write: &PackageWriteFn<'_>,
    ) -> Result<AdminReply, AdminError> {
        let answer = checked(
            self.ports,
            self.answer(call, self.default_screen(), &|_| item.to_owned(), write),
        );
        Ok(answer.unwrap_or_else(ExtError::into_reply))
    }

    /// [`PackageWrite::run`] for a write whose item is in its answer (an install: `$result['plugin']`), the screen
    /// `default_screen` when the request names none: the part is built for `(string) $answer[ item_key ]`.
    pub fn run_for_answer(
        &self,
        call: &AdminCall,
        default_screen: &str,
        item_key: &str,
        write: &PackageWriteFn<'_>,
    ) -> Result<AdminReply, AdminError> {
        let item = |answer: &IndexMap<String, Value>| {
            answer
                .get(item_key)
                .and_then(crate::value::scalar_string)
                .unwrap_or_default()
        };
        let answer = checked(self.ports, self.answer(call, default_screen, &item, write));
        Ok(answer.unwrap_or_else(ExtError::into_reply))
    }

    fn answer(
        &self,
        call: &AdminCall,
        default_screen: &str,
        item: &dyn Fn(&IndexMap<String, Value>) -> String,
        write: &PackageWriteFn<'_>,
    ) -> Result<AdminReply, ExtError> {
        let p = self.ports;
        let screen = string_param(call, "screen", default_screen);
        let builder = builder_for(p, self.family, &screen)?;
        let submitted = Submitted::from_body(param(call, "credentials"));
        let written = p
            .writes
            .run(self.prefix, true, &mut || write(&submitted).map(Value::Map));
        let mut answer = match written {
            Ok(Value::Map(answer)) => answer,
            Ok(_) => IndexMap::new(),
            Err(error) => return Err(self.error(error)),
        };
        let query: BTreeMap<String, String> = scalar_query(param(call, "query"));
        match builder.build(&item(&answer), &query) {
            Ok(part) => answer.extend(part),
            Err(error) if error.is_thrown() => {
                return Err(failed(
                    p,
                    ShellFailure::Thrown {
                        detail: error.message,
                    },
                ));
            }
            Err(error) => return Err(self.error(error)),
        }
        Ok(AdminReply::ok(Value::Map(answer)))
    }

    /// The screen a write answers for when the request names none.
    fn default_screen(&self) -> &'static str {
        match self.family {
            BuilderFamily::Plugin => "plugins",
            BuilderFamily::Theme => "themes",
        }
    }

    /// `error( $error )`: `fs_credentials_required` keeps its form, its heading at this family's level, and its
    /// status (400 by default), its message made text; any other error as the routes answer it (the fatal errors'
    /// location kept, an unavailable area as it is, the rest text). The Ajax handlers' status keys are left out.
    pub fn error(&self, error: ExtError) -> ExtError {
        let h = self.ports.helpers.as_ref();
        if error.code == "fs_credentials_required"
            && let Some(Value::Map(form)) = error.data.get("form")
        {
            let mut form = form.clone();
            form.insert(
                "headingLevel".to_owned(),
                Value::Int(i64::from(self.heading_level)),
            );
            return ExtError::new(
                &error.code,
                list_table_text(h, &error.message),
                error.status.unwrap_or(400),
            )
            .with("form", Value::Map(form));
        }
        route_error(self.ports, error)
    }
}

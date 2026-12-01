//! The query rules' ports over PHP (Adapter), the container keys they are bound at, and the kept exception.
//!
//! Each port answers from the PHP function WordPress itself calls: [`PhpDateParser`] from `date_create()` and
//! `DateTimeZone`, [`PhpNotices`] from `_doing_it_wrong()`, [`PhpEscaper`] from `esc_html()`, and [`PhpMetaTables`]
//! from `$wpdb`'s table properties, which is how a plugin registers a meta table of its own. Each is bound in the
//! container as its port's default ([`Resolved`], resolved on every call), so another Rust implementation may
//! replace it. They have no PHP twins: each already is PHP, which plugins change through WordPress's own hooks.
//! [`PhpObjectStrings`] is `(string) $object`, for an object WordPress would interpolate into the SQL.
//!
//! A PHP exception a port meets is kept ([`park`]) for the native function to rethrow as the same object; once one is
//! kept no more PHP runs through the ports, as WordPress stops where the exception is thrown.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use speedyspec_container::Container;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{
    DateParser, Escaper, MetaTables, Notices, ObjectStrings, QueryError,
};

use crate::codec::{Thrown, from_php, helper, method, php, string, to_php};

/// The key the date parser port is bound at.
pub const DATE_PARSER: &str = "SpeedySpec\\WpQuery\\DateParser";
/// The key the notices port is bound at.
pub const NOTICES: &str = "SpeedySpec\\WpQuery\\Notices";
/// The key the HTML escaping port is bound at.
pub const ESCAPER: &str = "SpeedySpec\\WpQuery\\Escaper";
/// The key the meta tables port is bound at.
pub const META_TABLES: &str = "SpeedySpec\\WpQuery\\MetaTables";
/// The key the object string conversion port is bound at.
pub const OBJECT_STRINGS: &str = "SpeedySpec\\WpQuery\\ObjectStrings";

thread_local! {
    static PARKED: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// Keeps the first PHP exception met while a native function runs.
pub(crate) fn park(exception: Value) {
    PARKED.with(|p| {
        p.borrow_mut().get_or_insert(exception);
    });
}

/// Whether an exception is kept that the running native function has not rethrown yet.
pub(crate) fn is_parked() -> bool {
    PARKED.with(|p| p.borrow().is_some())
}

/// The kept exception, taken once.
pub(crate) fn take_parked() -> Option<Value> {
    PARKED.with(|p| p.borrow_mut().take())
}

/// An exception's class and message, as `get_class()` and `getMessage()` give them.
pub(crate) fn describe(exception: &Value) -> (String, String) {
    let text = |value: Result<Value, Thrown>| match value {
        Ok(Value::Str(s)) => s,
        Ok(Value::Bytes(b)) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    (
        text(php("get_class", std::slice::from_ref(exception))),
        text(method(exception, "getMessage", &[])),
    )
}

/// A PHP failure as the query contracts report it, its exception kept: the exception's class and message, or an
/// `Error` while PHP is unwinding.
pub(crate) fn thrown_error(thrown: Thrown) -> QueryError {
    let Some(exception) = thrown.0 else {
        return QueryError::Thrown {
            class: "Error".into(),
            message: "PHP is unwinding".into(),
        };
    };
    let (class, message) = describe(&exception);
    park(exception);
    QueryError::Thrown { class, message }
}

/// The refusal a port gives once an exception is kept.
pub(crate) fn stopped() -> QueryError {
    QueryError::Thrown {
        class: "Error".into(),
        message: "a query port failed: the work stops here".into(),
    }
}

thread_local! {
    /// The functions this request has seen declared: a function is never undeclared, so a yes holds until the
    /// request ends ([`forget_declared`]).
    static DECLARED: RefCell<std::collections::HashSet<String>> =
        RefCell::new(std::collections::HashSet::new());
}

/// `function_exists( $name )`, asked of PHP until it answers yes.
pub(crate) fn exists(name: &str) -> bool {
    if DECLARED.with(|d| d.borrow().contains(name)) {
        return true;
    }
    let declared = matches!(
        php("function_exists", &[Value::Str(name.into())]),
        Ok(Value::Bool(true))
    );
    if declared {
        DECLARED.with(|d| d.borrow_mut().insert(name.to_owned()));
    }
    declared
}

/// Forgets the functions seen declared: the request that declared them is over.
pub(crate) fn forget_declared() {
    DECLARED.with(|d| d.borrow_mut().clear());
}

/// Text PHP answered: a string's bytes, `None` for anything else (`false`).
pub(crate) fn bytes_of(value: &Value) -> Option<Vec<u8>> {
    match &*value.read() {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Bytes(b) => Some(b.clone()),
        _ => None,
    }
}

/// `date_create( $text, new DateTimeZone( $timezone ) )` formatted in that zone, PHP's own, so the dates follow
/// PHP's parser and clock (the compat recorder's frozen one included).
pub struct PhpDateParser;

impl DateParser for PhpDateParser {
    fn parse(&self, text: &[u8], timezone: &[u8]) -> Result<Option<String>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        // The zone goes to `new DateTimeZone()` as its bytes, so a bad one's exception names them as they are.
        let answer =
            helper("date_in_zone", &[string(text), string(timezone)]).map_err(thrown_error)?;
        // `format( 'Y-m-d H:i:s' )` is ASCII.
        Ok(bytes_of(&answer).and_then(|b| String::from_utf8(b).ok()))
    }
}

/// `_doing_it_wrong()`, when it is declared (functions.php); nothing otherwise.
pub struct PhpNotices;

impl Notices for PhpNotices {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        if is_parked() || !exists("_doing_it_wrong") {
            return;
        }
        let args = [
            string(function.as_bytes()),
            string(message),
            string(version.as_bytes()),
        ];
        if let Err(thrown) = php("_doing_it_wrong", &args) {
            thrown_error(thrown);
        }
    }

    fn query_deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &[u8],
    ) -> Result<(), QueryError> {
        deprecation("_deprecated_argument", function, version, message)
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &[u8],
    ) -> Result<(), QueryError> {
        deprecation("_deprecated_function", function, version, replacement)
    }
}

/// `$notice( $function, $version, $text )` (`_deprecated_argument()`, `_deprecated_function()`), when it is
/// declared (functions.php); nothing otherwise.
fn deprecation(notice: &str, function: &str, version: &str, text: &[u8]) -> Result<(), QueryError> {
    if is_parked() {
        return Err(stopped());
    }
    if !exists(notice) {
        return Ok(());
    }
    let args = [
        string(function.as_bytes()),
        string(version.as_bytes()),
        string(text),
    ];
    php(notice, &args).map(|_| ()).map_err(thrown_error)
}

/// `esc_html( $text )`, WordPress's own, given the value as WordPress gives it.
pub struct PhpEscaper;

impl Escaper for PhpEscaper {
    fn esc_html(&self, text: &PhpValue) -> Result<Vec<u8>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        let value = to_php(text).map_err(thrown_error)?;
        let answer = php("esc_html", &[value]).map_err(thrown_error)?;
        Ok(bytes_of(&answer).unwrap_or_default())
    }
}

/// `_get_meta_table( $type )`'s answer from `$wpdb->{$type}meta`, set and not empty, as meta.php reads it: wpdb
/// sets the core meta tables, and a plugin sets its own. The property's value is answered as it is (a string's
/// bytes, or any other value `empty()` does not reject).
pub struct PhpMetaTables;

impl MetaTables for PhpMetaTables {
    fn meta_table(&self, ty: &[u8]) -> Option<PhpValue> {
        if is_parked() {
            return None;
        }
        let answer = match helper("meta_table", &[string(ty)]) {
            Ok(answer) => answer,
            Err(thrown) => {
                thrown_error(thrown);
                return None;
            }
        };
        match from_php(&answer) {
            Ok(PhpValue::Bool(false)) => None,
            Ok(table) => Some(table),
            Err(thrown) => {
                thrown_error(thrown);
                None
            }
        }
    }
}

/// `(string) $object`, PHP's own, for a `Stringable` object (its `__toString()`); `None`, with nothing thrown, for
/// an object without one, so the caller raises the error PHP raises at its own call site.
pub struct PhpObjectStrings;

impl ObjectStrings for PhpObjectStrings {
    fn to_string(&self, object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        let value = to_php(object).map_err(thrown_error)?;
        let answer = helper("to_string", &[value]).map_err(thrown_error)?;
        Ok(bytes_of(&answer))
    }
}

/// `is_multisite()`, when it is declared (load.php); `false` otherwise.
pub(crate) fn is_multisite() -> bool {
    !is_parked()
        && exists("is_multisite")
        && matches!(php("is_multisite", &[]), Ok(Value::Bool(true)))
}

/// A port bound at `key` in the container, resolved on every call, with `fallback` while the container is gone.
pub struct Resolved<P: ?Sized + 'static> {
    container: Weak<Container>,
    key: &'static str,
    pub(crate) fallback: Rc<P>,
}

impl<P: ?Sized + 'static> Resolved<P> {
    /// The port bound at `key`, with `fallback` bound there as its default.
    pub fn bind(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        let default = fallback.clone();
        container.bind_port::<P>(key, move |_, _| Ok(default.clone()));
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    /// The port bound at `key`, with `fallback` where the container is gone; nothing is bound (the key's default
    /// is bound where the port is first made).
    pub(crate) fn at(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    pub(crate) fn port(&self) -> Result<Rc<P>, QueryError> {
        let Some(container) = self.container.upgrade() else {
            return Ok(self.fallback.clone());
        };
        container
            .make_port::<P>(self.key)
            .map_err(|e| QueryError::Thrown {
                class: "Error".into(),
                message: format!("the {} binding failed: {e}", self.key),
            })
    }
}

impl DateParser for Resolved<dyn DateParser> {
    fn parse(&self, text: &[u8], timezone: &[u8]) -> Result<Option<String>, QueryError> {
        self.port()?.parse(text, timezone)
    }
}

impl Notices for Resolved<dyn Notices> {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.doing_it_wrong(function, message, version);
    }

    fn query_deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &[u8],
    ) -> Result<(), QueryError> {
        self.port()?
            .query_deprecated_argument(function, version, message)
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &[u8],
    ) -> Result<(), QueryError> {
        self.port()?
            .query_deprecated_function(function, version, replacement)
    }
}

impl Escaper for Resolved<dyn Escaper> {
    fn esc_html(&self, text: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.port()?.esc_html(text)
    }
}

impl ObjectStrings for Resolved<dyn ObjectStrings> {
    fn to_string(&self, object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
        self.port()?.to_string(object)
    }
}

impl MetaTables for Resolved<dyn MetaTables> {
    fn meta_table(&self, ty: &[u8]) -> Option<PhpValue> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.meta_table(ty)
    }
}

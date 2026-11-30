//! The PHP twins of the ports to unported code (`TaxQuery`, `Terms`, `Users`, `Comments`), and [`PhpBoundQuery`], the
//! adapter that makes a PHP implementation of any of them the Rust port.
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object implementing one, bound in the
//! container at the port's key ([`TAX_QUERY`](speedyspec_wp_query_contracts::TAX_QUERY),
//! [`TERMS`](speedyspec_wp_query_contracts::TERMS), [`USERS`](speedyspec_wp_query_contracts::USERS),
//! [`COMMENTS`](speedyspec_wp_query_contracts::COMMENTS)), replaces the PHP adapter for the request. Values cross as
//! PHP holds them, each method answering what the WordPress function it stands for answers:
//!
//! - `query_var_taxonomies()` answers `get_taxonomies( array(), 'objects' )`'s array, `build()` a tax query object
//!   (its `queries`, `relation` and `queried_terms` are read from it) or `null`, and `get_sql()` its `get_sql()`;
//! - the term methods answer the term functions', `make_cat_compat()` the term after the call;
//! - the user methods answer the user functions'; `current_user_can()` takes the capability, then its arguments as
//!   a list;
//! - `feed_comments()` takes the comment feed's ids as `get_col()` answered them and answers
//!   `_prime_comment_caches( $ids ); array_map( 'get_comment', $ids )`'s array (anything but an array is no
//!   comments, the contract's neutral).
//!
//! An exception the object throws is kept for the native function to rethrow, as the PHP adapters keep it.
//!
//! Patterns: Adapter ([`PhpBoundQuery`], one adapter type that makes a PHP twin of any of these ports the Rust port it
//! implements; there is no Bridge, since nothing varies independently of the port it adapts).

use std::rc::Rc;

use speedyspec_php_ext::{PhpObject, PortError, Value, php_port};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int};
use speedyspec_wp_query_contracts::{
    Comments, ParsedTaxQuery, QueryError, QueryVarTaxonomy, TaxQuery, Terms, Users,
};

use crate::adapters::{is_parked, stopped};
use crate::boundary::Boundary;
use crate::codec::{helper, method, string};
use crate::query_adapters::{
    arg, is_object, list, no_tax_sql, parsed_tax_query, ran, taxonomy_rows,
};

/// The taxonomy API's twin.
#[php_port(name = "SpeedySpec\\WpQuery\\TaxQuery")]
pub trait TaxQueryTwin {
    fn query_var_taxonomies(&self) -> Result<Value, PortError>;
    fn build(&self, tax_query: Value) -> Result<Value, PortError>;
    fn get_sql(
        &self,
        tax_query: Value,
        primary_table: Value,
        primary_id_column: Value,
    ) -> Result<Value, PortError>;
}

/// The term functions' twin.
#[php_port(name = "SpeedySpec\\WpQuery\\Terms")]
pub trait TermsTwin {
    fn get_term(&self, term: Value, taxonomy: Value) -> Result<Value, PortError>;
    fn get_term_by(&self, field: Value, value: Value, taxonomy: Value) -> Result<Value, PortError>;
    fn sanitize_term_slug(&self, value: Value, taxonomy: Value) -> Result<Value, PortError>;
    fn make_cat_compat(&self, term: Value) -> Result<Value, PortError>;
    fn taxonomies_for_attachments(&self) -> Result<Value, PortError>;
    fn object_taxonomies(&self, object_type: Value) -> Result<Value, PortError>;
}

/// The user functions' twin.
#[php_port(name = "SpeedySpec\\WpQuery\\Users")]
pub trait UsersTwin {
    fn is_user_logged_in(&self) -> Result<Value, PortError>;
    fn get_current_user_id(&self) -> Result<Value, PortError>;
    fn current_user_can(&self, capability: Value, args: Value) -> Result<Value, PortError>;
    fn get_user_by(&self, field: Value, value: Value) -> Result<Value, PortError>;
    fn get_userdata(&self, user_id: Value) -> Result<Value, PortError>;
}

/// The comment functions' twin, as the comment feed reaches them.
#[php_port(name = "SpeedySpec\\WpQuery\\Comments")]
pub trait CommentsTwin {
    fn feed_comments(&self, ids: Value) -> Result<Value, PortError>;
}

/// A PHP object implementing one of the twins above, as the Rust port.
pub struct PhpBoundQuery(PhpObject);

impl PhpBoundQuery {
    pub fn new(object: PhpObject) -> PhpBoundQuery {
        PhpBoundQuery(object)
    }

    fn call(&self, name: &str, args: Vec<Value>) -> Result<PhpValue, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        ran(|| method(self.0.value(), name, &args))
    }

    fn yes(&self, name: &str, args: Vec<Value>) -> Result<bool, QueryError> {
        Ok(!is_empty(&self.call(name, args)?))
    }
}

/// [`TaxQuery`] bound to a PHP object.
pub(crate) fn tax_query(object: PhpObject) -> Rc<dyn TaxQuery> {
    Rc::new(Boundary::new(Rc::new(PhpBoundQuery::new(object))))
}

/// [`Terms`] bound to a PHP object.
pub(crate) fn terms(object: PhpObject) -> Rc<dyn Terms> {
    Rc::new(Boundary::new(Rc::new(PhpBoundQuery::new(object))))
}

/// [`Users`] bound to a PHP object.
pub(crate) fn users(object: PhpObject) -> Rc<dyn Users> {
    Rc::new(Boundary::new(Rc::new(PhpBoundQuery::new(object))))
}

/// [`Comments`] bound to a PHP object.
pub(crate) fn comments(object: PhpObject) -> Rc<dyn Comments> {
    Rc::new(Boundary::new(Rc::new(PhpBoundQuery::new(object))))
}

impl TaxQuery for PhpBoundQuery {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        let object = self.0.value().clone();
        let rows = ran(|| {
            let taxonomies = method(&object, "query_var_taxonomies", &[])?;
            helper("query_var_taxonomies", &[taxonomies])
        })?;
        Ok(taxonomy_rows(rows))
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        let object = self.0.value().clone();
        let given = arg(tax_query)?;
        let parts = ran(|| {
            let built = method(&object, "build", &[given])?;
            if speedyspec_php::object_id(&built.read()).is_none() {
                return Ok(Value::Null);
            }
            helper("query_tax_query_parts", &[built])
        })?;
        Ok(parsed_tax_query(parts))
    }

    fn get_sql(
        &self,
        tax_query: &PhpValue,
        primary_table: &[u8],
        primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        // As the PHP adapter: anything but an object (null, `false`) has no SQL, without asking PHP.
        if !is_object(tax_query) {
            return Ok(no_tax_sql());
        }
        self.call(
            "get_sql",
            vec![
                arg(tax_query)?,
                string(primary_table),
                string(primary_id_column),
            ],
        )
    }
}

impl Terms for PhpBoundQuery {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        self.call("get_term", vec![arg(term)?, string(taxonomy)])
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.call(
            "get_term_by",
            vec![arg(field)?, arg(value)?, string(taxonomy)],
        )
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.call("sanitize_term_slug", vec![arg(value)?, string(taxonomy)])
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        self.call("make_cat_compat", vec![arg(term)?])
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        self.call("taxonomies_for_attachments", Vec::new())
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.call("object_taxonomies", vec![arg(object_type)?])
    }
}

impl Users for PhpBoundQuery {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        self.yes("is_user_logged_in", Vec::new())
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        let id = self.call("get_current_user_id", Vec::new())?;
        Ok(u64::try_from(to_php_int(&id)).unwrap_or(0))
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        let args = args.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        self.yes("current_user_can", vec![arg(capability)?, list(args)])
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        self.call("get_user_by", vec![string(field), arg(value)?])
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        self.call("get_userdata", vec![arg(user_id)?])
    }
}

impl Comments for PhpBoundQuery {
    fn feed_comments(&self, ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        let given = ids.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        Ok(match self.call("feed_comments", vec![list(given)])? {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        })
    }
}

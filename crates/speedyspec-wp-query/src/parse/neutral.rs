//! The ports' neutral answers in Rust (Null Object): what the parser meets where the code a port reaches is not
//! there, and what the conformance suite runs over. Each answer is the one the port's contract documents as neutral.

use speedyspec_php_serialize::{PhpKey, PhpValue, serialize};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{
    Formatting, ObjectValues, ParsedTaxQuery, PostObjects, QueryError, QueryVarTaxonomy, Request,
    TaxQuery, Terms, Translator, Users,
};

/// No taxonomy API: no taxonomy has a query var, and `WP_Tax_Query` is not declared, so `$q->tax_query` stays null.
pub struct NoTaxonomies;

impl TaxQuery for NoTaxonomies {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        Ok(Vec::new())
    }

    fn build(&self, _tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        Ok(None)
    }

    fn get_sql(
        &self,
        _tax_query: &PhpValue,
        _primary_table: &[u8],
        _primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Array(vec![
            (PhpKey::Str(b"join".to_vec()), PhpValue::Str(Vec::new())),
            (PhpKey::Str(b"where".to_vec()), PhpValue::Str(Vec::new())),
        ]))
    }
}

/// No term functions: no term is found, a slug is kept as it is, and no taxonomy covers any object type.
pub struct NoTerms;

impl Terms for NoTerms {
    fn get_term(&self, _term: &PhpValue, _taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }

    fn get_term_by(
        &self,
        _field: &PhpValue,
        _value: &PhpValue,
        _taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Bool(false))
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        _taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        Ok(value.clone())
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(term.clone())
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Array(Vec::new()))
    }

    fn object_taxonomies(&self, _object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Array(Vec::new()))
    }
}

/// No user is logged in, none can do anything, and no user is found.
pub struct NobodyLoggedIn;

impl Users for NobodyLoggedIn {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        Ok(0)
    }

    fn current_user_can(
        &self,
        _capability: &PhpValue,
        _args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_user_by(&self, _field: &[u8], _value: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Bool(false))
    }

    fn get_userdata(&self, _user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Bool(false))
    }
}

/// No posts seam: no page, post or post type is found.
pub struct NoPostObjects;

impl PostObjects for NoPostObjects {
    fn page_by_path(&self, _path: &PhpValue, _post_type: &[u8]) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }

    fn get_post(&self, _post: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }

    fn post_type_object(&self, _post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }
}

/// A front-end request with nothing in `$_GET`, outside the admin and the REST API, and no main query.
pub struct NoRequest;

impl Request for NoRequest {
    fn is_admin(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        Ok(false)
    }

    fn get_param_is_empty(&self, _name: &[u8]) -> bool {
        true
    }

    fn is_main_query(&self, _query: &HookValue) -> bool {
        false
    }
}

/// The formatting helpers left out: each answers its argument unchanged, and the search lowercasing is ASCII only.
pub struct PlainFormatting;

impl Formatting for PlainFormatting {
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(args.clone())
    }

    fn sanitize_title_for_query(&self, title: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(title.clone())
    }

    fn basename(&self, path: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(path.clone())
    }

    fn search_lowercase(&self, term: &[u8]) -> Result<Vec<u8>, QueryError> {
        Ok(term.to_ascii_lowercase())
    }
}

/// No translations: `_x()` answers its text.
pub struct NoTranslations;

impl Translator for NoTranslations {
    fn translate_with_context(&self, text: &str, _context: &str) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(text.as_bytes().to_vec()))
    }
}

/// Objects as plain values: a [`PhpValue::Object`]'s properties are read as they are (no `__get()` or
/// `__isset()` to run), its class is matched by name alone (no parent class or interface is known), and values are
/// serialized with speedyspec-php-serialize. A live object (the PHP binding's marker) is walked by nothing: the
/// contract's provided `public_properties()` and `first_property()` answer no pairs and `false`.
pub struct PlainObjects;

impl ObjectValues for PlainObjects {
    fn property(&self, object: &PhpValue, name: &[u8]) -> Result<Option<PhpValue>, QueryError> {
        let PhpValue::Object { properties, .. } = object else {
            return Ok(None);
        };
        Ok(properties
            .iter()
            .find(|(k, _)| matches!(k, PhpKey::Str(s) if s.as_slice() == name))
            .map(|(_, v)| v)
            .filter(|v| !matches!(v, PhpValue::Null))
            .cloned())
    }

    fn instance_of(&self, value: &PhpValue, class: &str) -> bool {
        let wanted = class.trim_start_matches('\\');
        matches!(value, PhpValue::Object { class, .. } if class.trim_start_matches('\\').eq_ignore_ascii_case(wanted))
    }

    fn serialize(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        Ok(serialize(value))
    }
}

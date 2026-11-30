//! `get_posts()`'s order (class-wp-query.php L2508-L2595): `order` (`''` for a random order, else through
//! `$this->parse_order()`), the orders that ignore it, `ORDER BY` from `orderby` (an array of `orderby => order`
//! pairs or a space-separated list, each through `$this->parse_orderby()`), and a search's relevance order through
//! `$this->parse_search_order()` and the `posts_search_orderby` filter.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::parse::{QueryThis, VarsRef};
use crate::php::array::wp_slash;
use crate::php::strings::urldecode;
use crate::php::{identical, string, string_arg, truthy};

/// The orders that ignore `order` (L2516).
const FORCE_ASC: [&str; 3] = ["post__in", "post_name__in", "post_parent__in"];

/// `! $parsed` of `parse_orderby()`'s answer: `false`, `''` and `'0'`.
fn parsed(answer: Option<Vec<u8>>) -> Option<Vec<u8>> {
    answer.filter(|text| !(text.is_empty() || text.as_slice() == b"0"))
}

impl QueryRunnerApi {
    /// L2508-L2595, in order.
    pub(super) fn order(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let rand = self.qv_isset(state, "orderby")?
            && identical(&self.qv(state, "orderby")?, &string("rand"));
        let order = if !self.qv_isset(state, "order")? {
            string(if rand { "" } else { "DESC" })
        } else if rand {
            string("")
        } else {
            let given = self.qv(state, "order")?;
            this.parse_order(state, &given)?
        };
        self.set_qv(state, "order", order)?;
        if self.qv_isset(state, "orderby")? {
            let orderby = self.qv(state, "orderby")?;
            if FORCE_ASC.iter().any(|o| identical(&orderby, &string(o))) {
                self.set_qv(state, "order", string(""))?;
            }
        }
        build.orderby = PhpValue::Str(self.orderby(this, state)?);
        self.search_orderby(this, state, build)
    }

    /// L2521-L2573: the `ORDER BY` value.
    fn orderby(&self, this: &dyn QueryThis, state: &mut QueryState) -> Result<Vec<u8>, QueryError> {
        let date = |me: &Self, state: &mut QueryState| -> Result<Vec<u8>, QueryError> {
            Ok([
                me.posts_table().as_slice(),
                b".post_date ",
                &me.text(&me.qv(state, "order")?)?,
            ]
            .concat())
        };
        if self.qv_empty(state, "orderby")? {
            // Boolean false or an empty array blanks out ORDER BY; unset or otherwise empty gives the default.
            let blank = self.qv_isset(state, "orderby")? && {
                let orderby = self.qv(state, "orderby")?;
                matches!(orderby, PhpValue::Array(_)) || identical(&orderby, &PhpValue::Bool(false))
            };
            return if blank {
                Ok(Vec::new())
            } else {
                date(self, state)
            };
        }
        let orderby = self.qv(state, "orderby")?;
        if identical(&orderby, &string("none")) {
            return Ok(Vec::new());
        }
        let mut pieces: Vec<Vec<u8>> = Vec::new();
        if let PhpValue::Array(pairs) = orderby {
            for (field, order) in pairs {
                let field = match field {
                    PhpKey::Int(i) => i.to_string().into_bytes(),
                    PhpKey::Str(s) => s,
                };
                let field = wp_slash(&PhpValue::Str(urldecode(&field)));
                let Some(parsed) = parsed(this.parse_orderby(state, &field)?) else {
                    continue;
                };
                let order = this.parse_order(state, &order)?;
                pieces.push([parsed.as_slice(), b" ", &self.text(&order)?].concat());
            }
            return Ok(pieces.join(b", ".as_slice()));
        }
        let text = string_arg(self.strings(), "urldecode", 1, "string", &orderby)?;
        self.set_qv(state, "orderby", PhpValue::Str(urldecode(&text)))?;
        let decoded = self.qv(state, "orderby")?;
        self.set_qv(state, "orderby", wp_slash(&decoded))?;
        let list = string_arg(
            self.strings(),
            "explode",
            2,
            "string",
            &self.qv(state, "orderby")?,
        )?;
        for field in list.split(|b| *b == b' ') {
            if let Some(parsed) = parsed(this.parse_orderby(state, &PhpValue::Str(field.to_vec()))?)
            {
                pieces.push(parsed);
            }
        }
        let order = self.text(&self.qv(state, "order")?)?;
        let glue = [b" ".as_slice(), &order, b", "].concat();
        let mut orderby = pieces.join(glue.as_slice());
        if orderby.is_empty() || orderby == b"0" {
            orderby = date(self, state)?;
        } else if !self.qv_empty(state, "order")? {
            orderby.push(b' ');
            orderby.extend(self.text(&self.qv(state, "order")?)?);
        }
        Ok(orderby)
    }

    /// L2575-L2595: a search ordered by relevance (where its title order is set and no other order or a feed, or
    /// where `orderby` is `relevance`), through the `posts_search_orderby` filter, before the rest of the order.
    fn search_orderby(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if self.qv_empty(state, "s")? {
            return Ok(());
        }
        let mut search_orderby = string("");
        let by_title = !self.qv_empty(state, "search_orderby_title")?
            && self.qv_empty(state, "orderby")?
            && !on(&state.flags.is_feed);
        let by_relevance = by_title
            || (self.qv_isset(state, "orderby")?
                && identical(&self.qv(state, "orderby")?, &string("relevance")));
        if by_relevance {
            search_orderby = PhpValue::Str(this.parse_search_order(state, VarsRef::Property)?);
        }
        if !self.suppressed(state)? {
            search_orderby =
                self.filter_this(this, state, "posts_search_orderby", &search_orderby, &[])?;
        }
        if truthy(&search_orderby) {
            build.orderby = if truthy(&build.orderby) {
                let orderby = self.text(&build.orderby)?;
                PhpValue::Str([self.text(&search_orderby)?.as_slice(), b", ", &orderby].concat())
            } else {
                search_orderby
            };
        }
        Ok(())
    }
}

//! `PgExpressions`: MySQL's functions, truthiness, integer division, casts and text-versus-number comparisons as
//! PostgreSQL expressions.

use std::ops::ControlFlow;
use std::rc::Rc;

use speedyspec_data::{DbError, DbValue, Statement};
use speedyspec_data_query::{PassContext, Rewrite, RewritePass};
use speedyspec_data_translate::TypeFamily;
use sqlparser::ast::{
    BinaryOperator, CastKind, DataType, Expr, Ident, InTarget, JoinConstraint, JoinOperator,
    ObjectName, Select, Statement as Ast, UnaryOperator, Value, ValueWithSpan, VisitMut,
    VisitorMut,
};

use super::functions::{rewrite_call, template, unsupported};
use crate::schema::{SchemaCache, tables_in};

pub(crate) struct PgExpressions {
    schema: Rc<SchemaCache>,
}

impl PgExpressions {
    pub(crate) fn new(schema: Rc<SchemaCache>) -> PgExpressions {
        PgExpressions { schema }
    }
}

fn take(expr: &mut Expr) -> Expr {
    std::mem::replace(expr, Expr::value(Value::Null))
}

fn atomic(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Identifier(_)
            | Expr::CompoundIdentifier(_)
            | Expr::Value(_)
            | Expr::Function(_)
            | Expr::Nested(_)
    )
}

/// `x::type`, the operand parenthesised unless it is atomic.
pub(crate) fn cast(expr: Expr, data_type: DataType) -> Expr {
    let expr = if atomic(&expr) {
        expr
    } else {
        Expr::Nested(Box::new(expr))
    };
    Expr::Cast {
        kind: CastKind::DoubleColon,
        expr: Box::new(expr),
        data_type,
        format: None,
    }
}

fn is_boolean(expr: &Expr) -> bool {
    use BinaryOperator as B;
    match expr {
        Expr::BinaryOp { op, .. } => matches!(
            op,
            B::Eq
                | B::NotEq
                | B::Lt
                | B::LtEq
                | B::Gt
                | B::GtEq
                | B::And
                | B::Or
                | B::Xor
                | B::PGRegexMatch
                | B::PGRegexIMatch
                | B::PGRegexNotMatch
                | B::PGRegexNotIMatch
        ),
        Expr::UnaryOp {
            op: UnaryOperator::Not,
            ..
        } => true,
        Expr::Nested(inner) => is_boolean(inner),
        Expr::Value(v) => matches!(v.value, Value::Boolean(_)),
        Expr::IsNull(_)
        | Expr::IsNotNull(_)
        | Expr::IsTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsNotTrue(_)
        | Expr::IsNotFalse(_)
        | Expr::IsDistinctFrom(..)
        | Expr::IsNotDistinctFrom(..)
        | Expr::Like { .. }
        | Expr::ILike { .. }
        | Expr::RLike { .. }
        | Expr::SimilarTo { .. }
        | Expr::In { .. }
        | Expr::Between { .. }
        | Expr::Exists { .. } => true,
        _ => false,
    }
}

/// A MySQL condition as a PostgreSQL boolean: a number is true when it is not 0.
pub(crate) fn truthy(expr: Expr) -> Expr {
    match expr {
        Expr::BinaryOp {
            left,
            op: op @ (BinaryOperator::And | BinaryOperator::Or | BinaryOperator::Xor),
            right,
        } => Expr::BinaryOp {
            left: Box::new(truthy(*left)),
            op,
            right: Box::new(truthy(*right)),
        },
        Expr::UnaryOp {
            op: UnaryOperator::Not,
            expr,
        } => Expr::UnaryOp {
            op: UnaryOperator::Not,
            expr: Box::new(truthy(*expr)),
        },
        Expr::Nested(inner) if !is_boolean(&inner) => Expr::Nested(Box::new(truthy(*inner))),
        e if is_boolean(&e) => e,
        Expr::Value(v) if matches!(&v.value, Value::Number(..)) => {
            let zero =
                matches!(&v.value, Value::Number(n, _) if n.parse::<f64>().is_ok_and(|n| n == 0.0));
            Expr::value(Value::Boolean(!zero))
        }
        e => Expr::BinaryOp {
            left: Box::new(cast(
                e,
                DataType::Numeric(sqlparser::ast::ExactNumberInfo::None),
            )),
            op: BinaryOperator::NotEq,
            right: Box::new(Expr::value(Value::Number("0".into(), false))),
        },
    }
}

fn call(name: &str, arg: Expr) -> Expr {
    template(&format!("{name}(__a0)"), vec![arg])
}

struct Exprs<'a> {
    schema: &'a SchemaCache,
    tables: Vec<(String, String)>,
    params: &'a [DbValue],
    error: Option<DbError>,
}

impl Exprs<'_> {
    /// A text column, or an expression PostgreSQL types as text (MySQL compares it with a number as a number).
    fn is_text_column(&self, expr: &Expr) -> bool {
        const TEXT_FUNCTIONS: &[&str] = &[
            "to_char",
            "lower",
            "upper",
            "concat",
            "concat_ws",
            "substring",
            "substr",
            "split_part",
            "replace",
            "btrim",
            "trim",
            "left",
            "right",
            "md5",
            "string_agg",
            "lpad",
            "rpad",
            "reverse",
        ];
        match expr {
            Expr::Function(f)
                if speedyspec_data_translate::object_name(&f.name)
                    .eq_ignore_ascii_case("any_value") =>
            {
                super::functions::args(f)
                    .first()
                    .is_some_and(|a| self.is_text_column(a))
            }
            Expr::Function(f) => TEXT_FUNCTIONS.contains(
                &speedyspec_data_translate::object_name(&f.name)
                    .to_ascii_lowercase()
                    .as_str(),
            ),
            Expr::BinaryOp {
                op: BinaryOperator::StringConcat,
                ..
            } => true,
            Expr::Nested(inner) => self.is_text_column(inner),
            // A zero-date guard around a text function (`CASE WHEN d = '-infinity' THEN '00' ELSE to_char(..) END`).
            Expr::Case {
                conditions,
                else_result,
                ..
            } => {
                conditions.iter().any(|w| self.is_text_column(&w.result))
                    || else_result
                        .as_deref()
                        .is_some_and(|e| self.is_text_column(e))
            }
            _ => self
                .schema
                .type_of(&self.tables, expr)
                .is_some_and(|t| matches!(t.family(), TypeFamily::Text | TypeFamily::Enum)),
        }
    }

    fn is_number_column(&self, expr: &Expr) -> bool {
        self.schema.type_of(&self.tables, expr).is_some_and(|t| {
            matches!(
                t.family(),
                TypeFamily::Integer | TypeFamily::Decimal { .. } | TypeFamily::Float
            )
        })
    }

    /// A string MySQL would read as a number and PostgreSQL refuses for a number column (`'abc'`, `'1x'`).
    fn is_loose_string(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Value(v) => match &v.value {
                Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => {
                    s.trim().parse::<f64>().is_err()
                }
                Value::Placeholder(p) => p
                    .strip_prefix('?')
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| self.params.get(n.wrapping_sub(1)))
                    .is_some_and(
                        |v| matches!(v, DbValue::Text(s) if s.trim().parse::<f64>().is_err()),
                    ),
                _ => false,
            },
            _ => false,
        }
    }

    fn is_number(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Value(v) => match &v.value {
                Value::Number(..) => true,
                Value::Placeholder(p) => p
                    .strip_prefix('?')
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| self.params.get(n.wrapping_sub(1)))
                    .is_some_and(|v| {
                        matches!(v, DbValue::Int(_) | DbValue::UInt(_) | DbValue::Float(_))
                    }),
                _ => false,
            },
            Expr::UnaryOp {
                op: UnaryOperator::Minus,
                expr,
            } => self.is_number(expr),
            _ => false,
        }
    }

    fn double(&self, expr: &mut Expr) {
        let inner = take(expr);
        *expr = call("speedyspec_double", inner);
    }
}

fn is_binary_cast(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Cast {
            data_type: DataType::Binary(None),
            ..
        }
    )
}

/// `X'..'`.
fn is_hex_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Value(ValueWithSpan {
            value: Value::HexStringLiteral(_),
            ..
        })
    )
}

/// `X'..'` as `decode('..', 'hex')`, the bytes it spells; any other expression is left alone.
fn hex_bytea(expr: &mut Expr) {
    if let Expr::Value(ValueWithSpan {
        value: Value::HexStringLiteral(hex),
        ..
    }) = expr
    {
        let digits = Expr::value(Value::SingleQuotedString(std::mem::take(hex)));
        *expr = template("decode(__a0, 'hex')", vec![digits]);
    }
}

/// `BINARY x` (or `CAST(x AS BINARY)`) compared or matched: a byte-order comparison of the text.
fn binary_operand(expr: &mut Expr) {
    if is_binary_cast(expr)
        && let Expr::Cast { expr: inner, .. } = take(expr)
    {
        *expr = Expr::Collate {
            expr: inner,
            collation: ObjectName::from(vec![Ident::new("C")]),
        };
    }
}

impl VisitorMut for Exprs<'_> {
    type Break = ();

    fn pre_visit_select(&mut self, select: &mut Select) -> ControlFlow<()> {
        if let Some(w) = select.selection.take() {
            select.selection = Some(truthy(w));
        }
        if let Some(h) = select.having.take() {
            select.having = Some(truthy(h));
        }
        for from in &mut select.from {
            for join in &mut from.joins {
                if let JoinOperator::Join(JoinConstraint::On(on))
                | JoinOperator::Inner(JoinConstraint::On(on))
                | JoinOperator::Left(JoinConstraint::On(on))
                | JoinOperator::LeftOuter(JoinConstraint::On(on))
                | JoinOperator::Right(JoinConstraint::On(on))
                | JoinOperator::RightOuter(JoinConstraint::On(on)) = &mut join.join_operator
                {
                    *on = truthy(take(on));
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
        use BinaryOperator as B;
        match expr {
            // `CAST(x AS BINARY) = X'..'`: PostgreSQL reads `X'..'` as a bit string, so the literal becomes the bytea
            // it spells and the cast stays a cast (`convert_to(x::text, 'UTF8')`, below): bytea against bytea.
            Expr::BinaryOp {
                left,
                op: B::Eq | B::NotEq | B::Lt | B::LtEq | B::Gt | B::GtEq,
                right,
            } if (is_binary_cast(left) && is_hex_literal(right))
                || (is_hex_literal(left) && is_binary_cast(right)) =>
            {
                hex_bytea(left);
                hex_bytea(right);
            }
            Expr::BinaryOp {
                left,
                op: B::Eq | B::NotEq | B::Lt | B::LtEq | B::Gt | B::GtEq,
                right,
            } => {
                binary_operand(left);
                binary_operand(right);
            }
            Expr::Like { expr, pattern, .. } | Expr::RLike { expr, pattern, .. } => {
                binary_operand(expr);
                binary_operand(pattern);
            }
            Expr::MatchAgainst { .. } => {
                self.error = Some(unsupported("MATCH ... AGAINST"));
                return ControlFlow::Break(());
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn post_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<()> {
        use BinaryOperator as B;
        match expr {
            Expr::Function(f) => match rewrite_call(f, &truthy, &|e| {
                self.schema
                    .type_of(&self.tables, e)
                    .is_some_and(|t| crate::types::is_temporal(&t))
            }) {
                Ok(Some(e)) => *expr = e,
                Ok(None) => {}
                Err(e) => {
                    self.error = Some(e);
                    return ControlFlow::Break(());
                }
            },
            Expr::BinaryOp {
                left,
                op: B::MyIntegerDivide,
                right,
            } => {
                // MySQL's DIV by zero is NULL.
                *expr = template(
                    "trunc(__a0 / NULLIF(__a1, 0))::bigint",
                    vec![take(left), take(right)],
                );
            }
            // A simple CASE compares its operand with each WHEN; only a searched CASE has conditions.
            Expr::Case {
                operand: None,
                conditions,
                ..
            } => {
                for when in conditions.iter_mut() {
                    when.condition = truthy(take(&mut when.condition));
                }
            }
            Expr::Cast {
                data_type,
                expr: inner,
                ..
            } => {
                let text = |e: Expr| cast(e, DataType::Text);
                let replacement = match data_type.clone() {
                    DataType::BigInt(_)
                    | DataType::Signed
                    | DataType::Unsigned
                    | DataType::SignedInteger
                    | DataType::UnsignedInteger => {
                        Some(call("speedyspec_signed", text(take(inner))))
                    }
                    DataType::Decimal(info) => Some(cast(
                        call("speedyspec_decimal", text(take(inner))),
                        DataType::Numeric(info),
                    )),
                    // A date column as MySQL writes it, its zero date included.
                    DataType::Text | DataType::Char(_) | DataType::Varchar(_)
                        if self
                            .schema
                            .type_of(&self.tables, inner)
                            .is_some_and(|t| crate::types::is_temporal(&t)) =>
                    {
                        Some(call("speedyspec_text", take(inner)))
                    }
                    DataType::Text | DataType::Char(_) | DataType::Varchar(_) => {
                        Some(text(take(inner)))
                    }
                    DataType::Date => Some(call("speedyspec_date", text(take(inner)))),
                    DataType::Datetime(_) | DataType::Timestamp(..) => {
                        Some(call("speedyspec_datetime", text(take(inner))))
                    }
                    DataType::Binary(None) => Some(template(
                        "convert_to(__a0, 'UTF8')",
                        vec![text(take(inner))],
                    )),
                    _ => None,
                };
                if let Some(r) = replacement {
                    *expr = r;
                }
            }
            Expr::BinaryOp {
                left,
                op: B::Eq | B::NotEq | B::Lt | B::LtEq | B::Gt | B::GtEq,
                right,
            } => {
                // A text side compared with a number, or a loose string compared with a number column, is read
                // as MySQL reads a string as a number.
                let text_left = self.is_text_column(left) && self.is_number(right);
                let text_right = self.is_text_column(right) && self.is_number(left);
                let loose_right = self.is_number_column(left) && self.is_loose_string(right);
                let loose_left = self.is_number_column(right) && self.is_loose_string(left);
                if text_left || loose_left {
                    self.double(left);
                } else if text_right || loose_right {
                    self.double(right);
                }
            }
            // MySQL does arithmetic on a string as on its leading number.
            Expr::BinaryOp {
                left,
                op: op @ (B::Plus | B::Minus | B::Multiply | B::Divide | B::Modulo),
                right,
            } => {
                if self.is_text_column(left) {
                    self.double(left);
                }
                if self.is_text_column(right) {
                    self.double(right);
                }
                match op {
                    // MySQL's `/` is exact (the dividend's scale plus 4) and NULL for a zero divisor.
                    B::Divide => {
                        let numeric = |e: Expr| {
                            cast(e, DataType::Numeric(sqlparser::ast::ExactNumberInfo::None))
                        };
                        *expr = template(
                            "speedyspec_div(__a0, __a1)",
                            vec![numeric(take(left)), numeric(take(right))],
                        );
                    }
                    B::Modulo => {
                        let divisor = take(right);
                        **right = template("NULLIF(__a0, 0)", vec![divisor]);
                    }
                    _ => {}
                }
            }
            Expr::Convert {
                charset: Some(charset),
                data_type: None,
                expr: inner,
                ..
            } => {
                let name = speedyspec_data_translate::object_name(charset).to_ascii_lowercase();
                let inner = take(inner);
                *expr = match name.as_str() {
                    "utf8mb4" | "utf8" | "utf8mb3" | "utf16" | "utf16le" | "utf32" | "ucs2" => {
                        inner
                    }
                    "binary" => template(
                        "convert_to(__a0, 'UTF8')",
                        vec![cast(inner, DataType::Text)],
                    ),
                    _ => {
                        self.error = Some(unsupported("CONVERT ... USING a non-Unicode charset"));
                        return ControlFlow::Break(());
                    }
                };
            }
            Expr::Between {
                expr: e, low, high, ..
            } => {
                if (self.is_number(low) || self.is_number(high)) && self.is_text_column(e) {
                    self.double(e);
                }
            }
            Expr::In {
                expr: e,
                target: InTarget::List(list),
                ..
            } if list.iter().any(|x| self.is_number(x)) && self.is_text_column(e) => self.double(e),
            Expr::In {
                expr: e,
                target: InTarget::List(list),
                ..
            } if self.is_number_column(e) => {
                for item in list.iter_mut() {
                    if self.is_loose_string(item) {
                        self.double(item);
                    }
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

impl RewritePass for PgExpressions {
    fn name(&self) -> &'static str {
        "pg_expressions"
    }

    fn rewrite(&self, stmt: &mut Statement, _cx: &PassContext) -> Result<Rewrite, DbError> {
        // The adapter's own statements (moving a sequence) are PostgreSQL already.
        if crate::plan::count_of(stmt.tree()) == crate::plan::RowCount::Hidden {
            return Ok(Rewrite::Continue);
        }
        let tables = tables_in(stmt.tree());
        let params = stmt.params().to_vec();
        let mut exprs = Exprs {
            schema: &self.schema,
            tables,
            params: &params,
            error: None,
        };
        if matches!(stmt.tree(), Ast::Call(_)) {
            return Err(unsupported("CALL of a stored procedure"));
        }
        if matches!(
            stmt.tree(),
            Ast::ShowCreate {
                obj_type: sqlparser::ast::ShowCreateObject::Procedure,
                ..
            }
        ) {
            return Err(unsupported("SHOW CREATE PROCEDURE"));
        }
        let tree = stmt.tree_mut();
        match tree {
            Ast::Update(u) => u.selection = u.selection.take().map(truthy),
            Ast::Delete(d) => d.selection = d.selection.take().map(truthy),
            _ => {}
        }
        let _ = tree.visit(&mut exprs);
        match exprs.error {
            Some(e) => Err(e),
            None => Ok(Rewrite::Continue),
        }
    }
}

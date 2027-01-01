//! `DocumentVisitor`: a query of a Mongoid document as the call that runs
//! it, on the ruby family.
//!
//! What it writes is what Mongoid 9.1.1 sends, as `tests/mongoid_oracle/
//! queries.expected` records: a filter, a sort, a skip and a limit, under
//! the stored names. The documents come from the methods
//! `lower::mongoid_codec` gives each model, and everything else from
//! `runtime/ruby/mongoid/query.rb`.
//!
//! A value is cast to its field's type: here where the source has one of
//! that type, and by `MongoidQuery` at run time otherwise. A Hash the source
//! writes out is the only one that can be an operator or a document. One in
//! a variable is refused where its type is known, and is never read as
//! operators where it is not, since a request can send one.

use indexmap::IndexMap;

use super::build::column_name_arg;
use super::document::{Chain, Document, Documents, entries, operators};
use super::ir::{ColRef, ColumnSpec, CompareOp, Direction, DocumentQuery, LimitSpec, Order, Predicate, Value};
use crate::dialect::FieldType;
use crate::expr::{Expr, ExprNode, GENERATED_CONST_REF, Literal};
use crate::ident::{ClassId, Symbol};
use crate::ingest::mongoid_criteria::canonical;
use crate::lower::mongoid_codec::{QUERY, QUERY_BY, QUERY_FIND, QUERY_FIRST};
use crate::span::Span;
use crate::ty::Ty;

/// The module of query.rb.
pub(crate) const RUNTIME: &str = "MongoidQuery";

pub(crate) struct DocumentVisitor<'a> {
    pub(crate) documents: &'a Documents,
    /// The class whose body the query is in.
    pub(crate) owner: Option<&'a ClassId>,
}

/// The call that runs a query.
pub(crate) struct Call {
    pub(crate) expr: Expr,
    /// It answers an Array where the source has a criteria, which answers more than one.
    pub(crate) criteria: bool,
    /// Mongoid counts every document of this one, and the Array has fewer.
    pub(crate) paged: bool,
}

impl DocumentVisitor<'_> {
    /// None for what is no query, for one not known in full, and for `all`, `find` and `count` on the class itself, which
    /// `runtime/ruby/mongoid/document.rb` answers.
    pub(crate) fn visit(&self, expr: &Expr) -> Option<Call> {
        let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*expr.node else { return None };
        if matches!(&*recv.node, ExprNode::Const { .. }) && matches!(method.as_str(), "all" | "find" | "count") {
            return None;
        }
        let at = expr.span;
        // These three are given the value as it is: what they do with it is for the run to decide, or what they say.
        if let Ok(Some(call)) = canonical(method.as_str(), args) {
            let one = || Chain::of(expr, self.documents, self.owner).and(Chain::of(recv, self.documents, self.owner)).filter(|chain| chain.open);
            match (call.method, call.args.as_slice()) {
                ("find", [id]) => {
                    let chain = one()?;
                    let args = vec![filter(at, &chain)?, sort(at, &chain), skip(at, &chain.query), limit(at, &chain.query), id.clone()];
                    return Some(answer(of_class(expr, QUERY_FIND, args)));
                }
                ("find_by!", [asked]) => return find_by(expr, one()?, asked),
                ("exists?", [id]) if !matches!(&*id.node, ExprNode::Hash { .. } | ExprNode::Lit { .. }) => {
                    let chain = one()?;
                    let args = vec![collection(at, &chain), filter(at, &chain)?, sort(at, &chain), skip(at, &chain.query), id.clone()];
                    return Some(answer(runtime(at, "id_exists?", args)));
                }
                _ => {}
            }
        }
        let chain = Chain::of(expr, self.documents, self.owner)?;
        let query = &chain.query;
        let (name, conditions) = (collection(at, &chain), filter(at, &chain)?);
        let page = || [sort(at, &chain), skip(at, query), limit(at, query)];
        Some(match &query.select.columns {
            ColumnSpec::All if query.select.single_record => {
                answer(of_class(expr, QUERY_FIRST, vec![conditions, sort(at, &chain), skip(at, query)]))
            }
            ColumnSpec::All => {
                let args = [conditions].into_iter().chain(page()).collect();
                let found = of_class(expr, QUERY, args);
                let expr = if query.reversed { send(at, Some(found), "reverse", Vec::new()) } else { found };
                Call { expr, criteria: chain.open, paged: query.skip.is_some() || query.select.limit.is_some() }
            }
            ColumnSpec::Count => answer(runtime(at, "count", vec![name, conditions])),
            ColumnSpec::Exists => answer(runtime(at, "exists?", vec![name, conditions, sort(at, &chain), skip(at, query)])),
            ColumnSpec::Pluck(field) => {
                let args = [name, stored(at, &chain, field), reader(at, &chain, field), conditions];
                answer(runtime(at, "pluck", args.into_iter().chain(page()).collect()))
            }
            ColumnSpec::Named(fields) => {
                let names = fields.iter().map(|field| stored(at, &chain, field)).collect();
                let readers = fields.iter().map(|field| reader(at, &chain, field)).collect();
                answer(runtime(at, "pluck_rows", [name, array(at, names), array(at, readers), conditions].into_iter().chain(page()).collect()))
            }
            ColumnSpec::Distinct(field) => {
                answer(runtime(at, "distinct", vec![name, stored(at, &chain, field), reader(at, &chain, field), conditions]))
            }
            _ => return None,
        })
    }
}

fn find_by(expr: &Expr, mut chain: Chain<'_>, given: &Expr) -> Option<Call> {
    let at = expr.span;
    let equalities = asked(&mut chain, given)?;
    let args = vec![filter(at, &chain)?, sort(at, &chain), skip(at, &chain.query), limit(at, &chain.query), equalities];
    Some(answer(of_class(expr, QUERY_BY, args)))
}

/// The equalities of a `find_by`, and its other conditions added to `chain`. They go as the source has them, which the
/// error names, and are cast as the query is sent.
pub(crate) fn asked(chain: &mut Chain<'_>, asked: &Expr) -> Option<Expr> {
    let at = asked.span;
    let mut equalities = Vec::new();
    for entry in entries(asked)? {
        let (name, value) = entry;
        if operators(value).is_some() || matches!(&*value.node, ExprNode::Hash { .. }) {
            chain.conditions(std::slice::from_ref(entry))?;
            continue;
        }
        let field = chain.field(&column_name_arg(name)?)?;
        // Refused here, where it is known to be.
        cast(value, chain.document.field_type(chain.document.column(&field)))?;
        let label = match &*name.node {
            ExprNode::Lit { value: Literal::Str { value } } => format!("{value:?} => "),
            _ => format!("{}: ", column_name_arg(name)?),
        };
        let ty = caster(chain.document.field_type(chain.document.column(&field)));
        equalities.push(array(at, vec![text(at, &label), stored(at, chain, &field), text(at, ty), value.clone()]));
    }
    Some(array(at, equalities))
}

/// On the constant the chain starts with, which names the class where the source is.
fn of_class(expr: &Expr, method: &str, args: Vec<Expr>) -> Expr {
    let mut class = expr;
    while let ExprNode::Send { recv: Some(recv), .. } = &*class.node {
        class = recv;
    }
    send(expr.span, Some(class.clone()), method, args)
}

fn answer(expr: Expr) -> Call {
    Call { expr, criteria: false, paged: false }
}

fn collection(at: Span, chain: &Chain<'_>) -> Expr {
    text(at, chain.document.table.name.as_str())
}

pub(crate) fn stored(at: Span, chain: &Chain<'_>, field: &ColRef) -> Expr {
    text(at, chain.document.column(field).name_in_database().as_str())
}

fn count(at: Span, given: Option<&LimitSpec>) -> Expr {
    Expr::new(at, ExprNode::Lit { value: Literal::Int { value: given.map_or(0, |n| n.0 as i64) } })
}

fn skip(at: Span, query: &DocumentQuery) -> Expr {
    count(at, query.skip.as_ref())
}

fn limit(at: Span, query: &DocumentQuery) -> Expr {
    count(at, query.select.limit.as_ref())
}

pub(crate) fn sort(at: Span, chain: &Chain<'_>) -> Expr {
    let entry = |Order { column, direction }: &Order| {
        let way = if *direction == Direction::Asc { 1 } else { -1 };
        (stored(at, chain, column), Expr::new(at, ExprNode::Lit { value: Literal::Int { value: way } }))
    };
    hash(at, chain.query.select.orders.iter().map(entry).collect())
}

/// What a filter asks of one field.
enum Condition {
    Equals(Expr),
    Operators(IndexMap<&'static str, Expr>),
}

/// The conditions as Mongoid puts them together: operators on one field go in one document, and any other second
/// condition on a field goes in `$and`.
pub(crate) fn filter(at: Span, chain: &Chain<'_>) -> Option<Expr> {
    let document = chain.document;
    let mut fields: IndexMap<String, Condition> = IndexMap::new();
    let mut and: Vec<(String, Condition)> = Vec::new();
    let mut place = 0;
    for predicate in chain.query.select.conditions.iter().flat_map(conjuncts) {
        let (field, condition) = match predicate {
            Predicate::Eq(field, Value::Field { expr }) => (field, Condition::Equals(cast(expr, typed(document, field))?)),
            Predicate::Compare { op, col, value: Value::Field { expr } } => {
                let operator = match op {
                    CompareOp::Gt => "$gt",
                    CompareOp::Gte => "$gte",
                    CompareOp::Lt => "$lt",
                    CompareOp::Lte => "$lte",
                    CompareOp::Ne => "$ne",
                };
                (col, Condition::Operators(IndexMap::from([(operator, cast(expr, typed(document, col))?)])))
            }
            Predicate::In(field, Value::Field { expr }) => (field, Condition::Operators(IndexMap::from([("$in", list(expr, typed(document, field))?)]))),
            Predicate::NotIn(field, Value::Field { expr }) => (field, Condition::Operators(IndexMap::from([("$nin", list(expr, typed(document, field))?)]))),
            _ => return None,
        };
        let name = document.column(field).name_in_database().to_string();
        match (fields.get_mut(&name), condition) {
            (None, condition) => {
                fields.insert(name, condition);
            }
            (Some(Condition::Operators(had)), Condition::Operators(more)) if more.keys().all(|operator| !had.contains_key(operator)) => had.extend(more),
            (Some(_), condition) => {
                if and.is_empty() {
                    place = fields.len();
                }
                and.push((name, condition));
            }
        }
    }
    let rendered = |condition: Condition| match condition {
        Condition::Equals(value) => value,
        Condition::Operators(operators) => hash(at, operators.into_iter().map(|(operator, value)| (text(at, operator), value)).collect()),
    };
    let mut entries: Vec<(Expr, Expr)> = fields.into_iter().map(|(name, condition)| (text(at, &name), rendered(condition))).collect();
    if !and.is_empty() {
        let more = and.into_iter().map(|(name, condition)| hash(at, vec![(text(at, &name), rendered(condition))]));
        entries.insert(place, (text(at, "$and"), array(at, more.collect())));
    }
    Some(hash(at, entries))
}

fn conjuncts(predicate: &Predicate) -> Vec<&Predicate> {
    match predicate {
        Predicate::And(left, right) => [conjuncts(left), conjuncts(right)].concat(),
        one => vec![one],
    }
}

fn typed(document: &Document, field: &ColRef) -> FieldType {
    document.field_type(document.column(field))
}

/// The cast of query.rb for a field of this type.
pub(crate) fn caster(ty: FieldType) -> &'static str {
    match ty {
        FieldType::String => "string",
        FieldType::Integer | FieldType::Float => "number",
        FieldType::BigDecimal => "decimal",
        FieldType::Boolean => "boolean",
        FieldType::Time | FieldType::DateTime => "time",
        FieldType::Date => "date",
        FieldType::ObjectId => "id",
        FieldType::Array | FieldType::Hash => "plain",
    }
}

/// How `MongoidQuery.read` reads a stored value of the field.
pub(crate) fn reader(at: Span, chain: &Chain<'_>, field: &ColRef) -> Expr {
    let ty = match typed(chain.document, field) {
        FieldType::String => "string",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::BigDecimal => "decimal",
        FieldType::Boolean => "boolean",
        FieldType::Time => "time",
        FieldType::DateTime => "datetime",
        FieldType::Date => "date",
        FieldType::ObjectId | FieldType::Array | FieldType::Hash => "plain",
    };
    text(at, ty)
}

/// What a field of type `ty` is compared with for `value`. None for what Mongoid reads otherwise than as one value.
fn cast(value: &Expr, ty: FieldType) -> Option<Expr> {
    use FieldType as T;
    let at = value.span;
    let as_text = |text: &str| Expr::new(at, ExprNode::Lit { value: Literal::Str { value: text.to_string() } });
    let own = match &*value.node {
        ExprNode::Lit { value: literal } => match (literal, ty) {
            (Literal::Nil, _) | (Literal::Str { .. }, T::String | T::Array | T::Hash) | (Literal::Int { .. }, T::Integer | T::Float | T::Array | T::Hash) => true,
            (Literal::Bool { .. }, T::Boolean | T::Array | T::Hash) | (Literal::Float { .. }, T::Array | T::Hash) => true,
            (Literal::Sym { value }, T::String) => return Some(as_text(value.as_str())),
            (Literal::Sym { value }, T::Integer | T::Float | T::BigDecimal | T::Boolean) => return Some(runtime(at, caster(ty), vec![as_text(value.as_str())])),
            (Literal::Str { .. } | Literal::Int { .. } | Literal::Bool { .. } | Literal::Float { .. }, _) => false,
            _ => return None,
        },
        ExprNode::Array { elements, style } => {
            let elements = elements.iter().map(|element| cast(element, ty)).collect::<Option<_>>()?;
            return Some(Expr::new(at, ExprNode::Array { elements, style: *style }));
        }
        ExprNode::Hash { entries, .. } if ty == T::Hash => return document(at, entries),
        ExprNode::Hash { .. } | ExprNode::Range { .. } | ExprNode::Splat { .. } | ExprNode::Lambda { .. } => return None,
        _ if value.ty.as_ref().is_some_and(is_no_value) => return None,
        _ => false,
    };
    Some(if own { value.clone() } else { runtime(at, caster(ty), vec![value.clone()]) })
}

/// A document the source writes out, as what a field holds.
fn document(at: Span, entries: &[(Expr, Expr)]) -> Option<Expr> {
    let entries = entries.iter().map(|(name, value)| {
        let name = column_name_arg(name).filter(|name| !name.as_str().starts_with('$'))?;
        Some((text(at, name.as_str()), cast(value, FieldType::Hash)?))
    });
    Some(hash(at, entries.collect::<Option<_>>()?))
}

/// The list `$in` or `$nin` compares with.
fn list(value: &Expr, ty: FieldType) -> Option<Expr> {
    let at = value.span;
    let given = match &*value.node {
        ExprNode::Array { .. } => return cast(value, ty),
        // `[value].flatten(1)`: what the method form, `in(name: value)`, is given.
        ExprNode::Send { recv: Some(recv), method, block: None, .. } if method.as_str() == "flatten" && one_element(recv).is_some() => {
            let value = one_element(recv)?;
            if value.ty.as_ref().is_some_and(is_no_value) {
                return None;
            }
            runtime(at, "listed", vec![value.clone()])
        }
        ExprNode::Lit { .. } | ExprNode::Hash { .. } | ExprNode::Range { .. } => return None,
        _ if value.ty.as_ref().is_some_and(is_no_value) => return None,
        _ => runtime(at, "list", vec![value.clone()]),
    };
    Some(runtime(at, caster(ty), vec![given]))
}

fn one_element(list: &Expr) -> Option<&Expr> {
    match &*list.node {
        ExprNode::Array { elements, .. } if elements.len() == 1 => elements.first(),
        _ => None,
    }
}

/// Mongoid makes operators of a Hash and a Range, a pattern of a Regexp, and something else of a criteria.
fn is_no_value(ty: &Ty) -> bool {
    match ty {
        Ty::Hash { .. } | Ty::Relation { .. } | Ty::Record { .. } | Ty::Fn(_) => true,
        Ty::Class { id, .. } => matches!(id.0.as_str(), "Range" | "Regexp" | "Proc" | "Set") || id.0.as_str().ends_with("HashWithIndifferentAccess"),
        _ => false,
    }
}

/// One the source does not have at `at`.
pub(crate) fn constant(at: Span, path: Vec<Symbol>) -> Expr {
    let mut constant = Expr::new(at, ExprNode::Const { path });
    constant.decisions |= GENERATED_CONST_REF;
    constant
}

fn runtime(at: Span, method: &str, args: Vec<Expr>) -> Expr {
    send(at, Some(constant(at, vec![Symbol::from(RUNTIME)])), method, args)
}

pub(crate) fn send(at: Span, recv: Option<Expr>, method: &str, args: Vec<Expr>) -> Expr {
    let parenthesized = !args.is_empty();
    Expr::new(at, ExprNode::Send { recv, method: Symbol::from(method), args, block: None, parenthesized })
}

fn text(at: Span, text: &str) -> Expr {
    Expr::new(at, ExprNode::Lit { value: Literal::Str { value: text.to_string() } })
}

fn array(at: Span, elements: Vec<Expr>) -> Expr {
    Expr::new(at, ExprNode::Array { elements, style: Default::default() })
}

fn hash(at: Span, entries: Vec<(Expr, Expr)>) -> Expr {
    Expr::new(at, ExprNode::Hash { entries, kwargs: false })
}

//! `try_build_document_query` — the query a chain on a Mongoid document
//! asks for, as [`super::build`] builds a table's.
//!
//! It reads the spellings `ingest::mongoid_criteria` leaves, and answers
//! what Mongoid 9.1.1 sends for them, as `tests/mongoid_criteria_ingest.rs`
//! compares with a recording. `None` for a chain not known in full here:
//! one on a variable, a scope, a page size from a param.

use crate::analyze::ClassInfo;
use crate::det::HashMap;
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::{ClassId, Symbol, TableRef};
use crate::ingest::mongoid_criteria::{Canonical, canonical};
use crate::schema::{Schema, Table};

use super::build::{column_name_arg, const_to_class_id};
use super::ir::{ColRef, ColumnSpec, CompareOp, Direction, DocumentQuery, LimitSpec, Order, Predicate, Select, Value};

/// The query `expr` makes, and the document it is of.
pub fn try_build_document_query(
    expr: &Expr,
    schema: &Schema,
    registry: &HashMap<ClassId, ClassInfo>,
) -> Option<(DocumentQuery, ClassId)> {
    let chain = Chain::of(expr, schema, registry)?;
    // The class by itself is no query.
    matches!(&*expr.node, ExprNode::Send { .. }).then_some((chain.query, chain.owner))
}

struct Chain<'a> {
    query: DocumentQuery,
    owner: ClassId,
    table: &'a Table,
    /// Still a criteria, so another link can follow.
    open: bool,
}

impl<'a> Chain<'a> {
    fn of(expr: &Expr, schema: &'a Schema, registry: &HashMap<ClassId, ClassInfo>) -> Option<Self> {
        let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*expr.node else {
            return Self::root(expr, schema, registry);
        };
        let Canonical { mut distinct, method, args } = canonical(method.as_str(), args).ok()??;
        // `distinct.pluck(:name)` is one call of Mongoid's.
        let recv = match &*recv.node {
            ExprNode::Send { recv: Some(inner), method: link, args, block: None, .. }
                if method == "pluck" && link.as_str() == "distinct" && args.is_empty() =>
            {
                distinct = true;
                inner
            }
            _ => recv,
        };
        if let Some(owner) = const_to_class_id(recv, registry)
            && ClassInfo::source_class_method(registry, &owner, &Symbol::from(method))
        {
            return None;
        }
        let mut chain = Self::of(recv, schema, registry)?;
        if !chain.open {
            return None;
        }
        chain.link(distinct, method, &args)?;
        Some(chain)
    }

    fn root(expr: &Expr, schema: &'a Schema, registry: &HashMap<ClassId, ClassInfo>) -> Option<Self> {
        let owner = const_to_class_id(expr, registry)?;
        let info = registry.get(&owner)?;
        if info.default_scoped {
            return None;
        }
        let name = info.table.as_ref()?.clone();
        let table = schema.tables.get(&name.0).filter(|table| table.is_collection())?;
        let select = Select {
            table: name,
            columns: ColumnSpec::All,
            conditions: None,
            orders: Vec::new(),
            limit: None,
            joins: Vec::new(),
            single_record: false,
            preloads: Vec::new(),
        };
        Some(Self { query: DocumentQuery { select, skip: None, raises: false }, owner, table, open: true })
    }

    fn link(&mut self, distinct: bool, method: &str, args: &[Expr]) -> Option<()> {
        self.open = matches!(method, "all" | "where" | "order" | "limit" | "offset");
        match (method, args) {
            ("all", []) => {}
            ("where", [filter]) => self.filter(filter)?,
            ("order", [fields]) => self.sort(fields)?,
            ("limit", [count]) => self.query.select.limit = Some(literal_count(count)?),
            ("offset", [count]) => self.query.skip = Some(literal_count(count)?),
            ("find", [id]) => {
                let key = self.key()?;
                self.and(Predicate::Eq(key, Value::Field { expr: id.clone() }));
                self.found();
            }
            // The first one the server has, in the order asked for if any was.
            ("find_by!", [filter]) => {
                self.filter(filter)?;
                self.found();
            }
            ("first", []) => {
                self.sorted()?;
                self.one();
            }
            ("first", [count]) => {
                self.sorted()?;
                self.query.select.limit = Some(literal_count(count)?);
            }
            ("last", []) => {
                self.sorted()?;
                for order in &mut self.query.select.orders {
                    order.direction = match order.direction {
                        Direction::Asc => Direction::Desc,
                        Direction::Desc => Direction::Asc,
                    };
                }
                self.one();
            }
            // It is read backward and then turned around, which no query says.
            ("last", _) => return None,
            // Of every document the filter matches: Mongoid counts past a limit and a skip.
            ("count", []) => {
                self.unpaged();
                self.query.select.columns = ColumnSpec::Count;
            }
            ("exists?", _) => {
                if let [asked] = args {
                    if matches!(&*asked.node, ExprNode::Hash { .. }) {
                        self.filter(asked)?;
                    } else {
                        let key = self.key()?;
                        self.and(Predicate::Eq(key, Value::Field { expr: asked.clone() }));
                    }
                }
                self.query.select.columns = ColumnSpec::Exists;
                self.query.select.limit = Some(LimitSpec(1));
            }
            // The server's `distinct` takes a filter and nothing else.
            ("pluck", [field]) if distinct => {
                self.query.select.columns = ColumnSpec::Distinct(self.field(&column_name_arg(field)?)?);
                self.unpaged();
            }
            ("pluck", [field]) => self.query.select.columns = ColumnSpec::Pluck(self.field(&column_name_arg(field)?)?),
            ("pluck", fields) => {
                let fields = fields.iter().map(|field| self.field(&column_name_arg(field)?));
                self.query.select.columns = ColumnSpec::Named(fields.collect::<Option<_>>()?);
            }
            _ => return None,
        }
        Some(())
    }

    fn one(&mut self) {
        self.query.select.limit = Some(LimitSpec(1));
        self.query.select.single_record = true;
    }

    /// The first one the server has, or an error. Mongoid sends no limit with it, and keeps the one asked for.
    fn found(&mut self) {
        self.query.select.single_record = true;
        self.query.raises = true;
    }

    fn unpaged(&mut self) {
        self.query.select.orders.clear();
        self.query.select.limit = None;
        self.query.skip = None;
    }

    /// `first` and `last` sort by the key when nothing else was asked for.
    fn sorted(&mut self) -> Option<()> {
        if self.query.select.orders.is_empty() {
            let column = self.key()?;
            self.query.select.orders.push(Order { column, direction: Direction::Asc });
        }
        Some(())
    }

    fn sort(&mut self, fields: &Expr) -> Option<()> {
        for (name, direction) in entries(fields)? {
            let direction = match column_name_arg(direction)?.as_str() {
                "asc" => Direction::Asc,
                "desc" => Direction::Desc,
                _ => return None,
            };
            let column = self.field(&column_name_arg(name)?)?;
            // A field sorted by already keeps its place and takes the later direction, where ActiveRecord sorts by it twice.
            match self.query.select.orders.iter_mut().find(|order| order.column.column == column.column) {
                Some(order) => order.direction = direction,
                None => self.query.select.orders.push(Order { column, direction }),
            }
        }
        Some(())
    }

    fn filter(&mut self, filter: &Expr) -> Option<()> {
        for (name, value) in entries(filter)? {
            let field = self.field(&column_name_arg(name)?)?;
            let operators = entries(value).filter(|operators| operators.iter().any(|(op, _)| operator(op).is_some()));
            let Some(operators) = operators else {
                self.and(Predicate::Eq(field, Value::Field { expr: value.clone() }));
                continue;
            };
            for (op, value) in operators {
                let (col, value) = (field.clone(), Value::Field { expr: value.clone() });
                self.and(match operator(op)? {
                    Operator::Compare(op) => Predicate::Compare { op, col, value },
                    Operator::In => Predicate::In(col, value),
                    Operator::NotIn => Predicate::NotIn(col, value),
                });
            }
        }
        Some(())
    }

    fn and(&mut self, condition: Predicate) {
        let conditions = &mut self.query.select.conditions;
        *conditions = Some(match conditions.take() {
            Some(earlier) => Predicate::And(Box::new(earlier), Box::new(condition)),
            None => condition,
        });
    }

    fn key(&self) -> Option<ColRef> {
        let key = self.table.columns.iter().find(|c| c.primary_key)?;
        Some(self.reference(key.name.clone()))
    }

    /// A field by its own name or the one it is stored under, either of which Mongoid takes.
    fn field(&self, name: &Symbol) -> Option<ColRef> {
        let column = self.table.columns.iter().find(|c| &c.name == name || c.name_in_database() == name)?;
        Some(self.reference(column.name.clone()))
    }

    fn reference(&self, column: Symbol) -> ColRef {
        ColRef { table: TableRef(self.table.name.clone()), column }
    }
}

enum Operator {
    Compare(CompareOp),
    In,
    NotIn,
}

fn operator(name: &Expr) -> Option<Operator> {
    Some(match column_name_arg(name)?.as_str() {
        "$gt" => Operator::Compare(CompareOp::Gt),
        "$gte" => Operator::Compare(CompareOp::Gte),
        "$lt" => Operator::Compare(CompareOp::Lt),
        "$lte" => Operator::Compare(CompareOp::Lte),
        "$ne" => Operator::Compare(CompareOp::Ne),
        "$in" => Operator::In,
        "$nin" => Operator::NotIn,
        _ => return None,
    })
}

/// The pairs of a Hash. Not only of keyword arguments: analysis clears that mark where a signature takes a Hash.
fn entries(expr: &Expr) -> Option<&[(Expr, Expr)]> {
    match &*expr.node {
        ExprNode::Hash { entries, .. } => Some(entries),
        _ => None,
    }
}

/// Not 0, which a limit reads as none, nor a negative one, which reads one batch.
fn literal_count(expr: &Expr) -> Option<LimitSpec> {
    match &*expr.node {
        ExprNode::Lit { value: Literal::Int { value } } if *value > 0 => Some(LimitSpec(*value as u64)),
        _ => None,
    }
}

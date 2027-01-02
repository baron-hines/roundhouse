//! `try_build_document_query` — the query a chain on a Mongoid document
//! asks for, as [`super::build`] builds a table's.
//!
//! It reads the spellings `ingest::mongoid_criteria` leaves, and answers
//! what Mongoid 9.1.1 sends for them, as `tests/mongoid_criteria_ingest.rs`
//! compares with a recording. `None` for a chain not known in full here:
//! one on a variable, a scope, a page size from a param.

use crate::app::{App, IncludeGraph};
use crate::det::HashSet;
use crate::dialect::{FieldType, MethodReceiver, Model, ModelBodyItem};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::{ClassId, Symbol, TableRef};
use crate::ingest::mongoid_criteria::{Canonical, canonical, enclosing};
use crate::lower::document_accessors::field_type;
use crate::schema::{Column, Table};

use super::build::column_name_arg;
use super::ir::{ColRef, ColumnSpec, CompareOp, Direction, DocumentQuery, LimitSpec, Order, Predicate, Select, Value};

/// What a query needs to know of the app's documents. Its own copy, so that the app can be rewritten beside it.
pub struct Documents(Vec<Document>);

pub(crate) struct Document {
    pub(crate) name: ClassId,
    pub(crate) table: Table,
    /// Each column's, in their order.
    types: Vec<FieldType>,
    /// What the class answers to itself, by a method or a scope of its own or a module's.
    pub(crate) declared: HashSet<Symbol>,
    /// Of those, its own scopes, without the ones a `default_scope` became.
    pub(crate) scopes: HashSet<Symbol>,
    /// And its own class methods.
    pub(crate) methods: HashSet<Symbol>,
    pub(crate) default_scoped: bool,
    /// Each belongs_to's name, and its key under the name it is stored by.
    pub(crate) owners: Vec<(Symbol, Symbol)>,
}

impl Documents {
    pub fn of(app: &App) -> Self {
        let includes = IncludeGraph::new(&app.library_classes);
        let documents = app.models.iter().filter(|m| !m.storage.is_relational()).filter_map(|model| {
            let table = app.schema.tables.get(&model.table.0).filter(|table| table.is_collection())?.clone();
            Some(Document {
                types: table.columns.iter().map(|col| field_type(model, col)).collect(),
                declared: declared(app, &includes, model),
                scopes: model.scopes().map(|scope| scope.name.clone()).filter(|name| !crate::lower::default_scope::names(model).contains(name)).collect(),
                methods: model.methods().filter(|m| m.receiver == MethodReceiver::Class).map(|m| m.name.clone()).collect(),
                owners: crate::lower::document_relations::owners(model, &table),
                default_scoped: crate::lower::default_scope::default_scope(model).is_some(),
                name: model.name.clone(),
                table,
            })
        });
        Self(documents.collect())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Document> {
        self.0.iter()
    }

    /// The document a constant names in a body of `owner`'s.
    fn named(&self, expr: &Expr, owner: Option<&ClassId>) -> Option<&Document> {
        let ExprNode::Const { path } = &*expr.node else { return None };
        enclosing(path, owner, |name| self.0.iter().find(|document| document.name.0.as_str() == name))
    }
}

impl Document {
    pub(crate) fn field_type(&self, col: &Column) -> FieldType {
        self.types[self.table.columns.iter().position(|c| c.name == col.name).expect("a column of the document's")]
    }

    pub(crate) fn column(&self, field: &ColRef) -> &Column {
        self.table.columns.iter().find(|c| c.name == field.column).expect("a field of the document's")
    }
}

/// The names `model`'s class has by its own body and by the modules it includes or extends.
fn declared(app: &App, includes: &IncludeGraph<'_>, model: &Model) -> HashSet<Symbol> {
    let mut names: HashSet<Symbol> = model.scopes().map(|scope| scope.name.clone()).collect();
    names.extend(model.methods().filter(|m| m.receiver == MethodReceiver::Class).map(|m| m.name.clone()));
    let included = includes.model_ancestors(model);
    let extended = |name: &str| {
        model.body.iter().any(|item| {
            let ModelBodyItem::Unknown { expr, .. } = item else { return false };
            let ExprNode::Send { recv: None, method, args, .. } = &*expr.node else { return false };
            let last = |arg: &Expr| matches!(&*arg.node, ExprNode::Const { path } if path.last().is_some_and(|s| Some(s.as_str()) == name.rsplit("::").next()));
            method.as_str() == "extend" && args.iter().any(last)
        })
    };
    for module in app.library_classes.iter().filter(|c| c.is_module) {
        let name = module.name.0.as_str();
        let concern = included.contains(&module.name);
        let whole = extended(name) || name.strip_suffix("::ClassMethods").is_some_and(|of| included.iter().any(|id| id.0.as_str() == of));
        names.extend(module.methods().filter(|m| whole || concern && m.receiver == MethodReceiver::Class).map(|m| m.name.clone()));
    }
    names
}

/// The query `expr` makes in a body of `owner`'s, and the document it is of.
pub fn try_build_document_query(expr: &Expr, documents: &Documents, owner: Option<&ClassId>) -> Option<(DocumentQuery, ClassId)> {
    let chain = Chain::of(expr, documents, owner)?;
    // The class by itself is no query.
    matches!(&*expr.node, ExprNode::Send { .. }).then(|| (chain.query, chain.document.name.clone()))
}

/// A query being built. Of the class by itself, it is one of every document.
pub(crate) struct Chain<'a> {
    pub(super) query: DocumentQuery,
    pub(super) document: &'a Document,
    /// Still a criteria, so another link can follow.
    pub(super) open: bool,
}

impl<'a> Chain<'a> {
    pub(super) fn of(expr: &Expr, documents: &'a Documents, owner: Option<&ClassId>) -> Option<Self> {
        let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*expr.node else {
            return Self::root(expr, documents, owner);
        };
        // Mongoid's `size` and `length` count what the filter matches, and not what the limit leaves.
        let counted = matches!(method.as_str(), "size" | "length") && args.is_empty() && matches!(&*recv.node, ExprNode::Send { .. });
        let Canonical { mut distinct, method, args } = canonical(if counted { "count" } else { method.as_str() }, args).ok()??;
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
        if documents.named(recv, owner).is_some_and(|document| document.declared.contains(&Symbol::from(method))) {
            return None;
        }
        let mut chain = Self::of(recv, documents, owner)?;
        if !chain.open {
            return None;
        }
        chain.link(distinct, method, &args)?;
        Some(chain)
    }

    fn root(expr: &Expr, documents: &'a Documents, owner: Option<&ClassId>) -> Option<Self> {
        documents.named(expr, owner).filter(|document| !document.default_scoped).map(Self::blank)
    }

    /// The query of every document, which is also what one link adds its own to.
    pub(crate) fn blank(document: &'a Document) -> Self {
        let select = Select {
            table: TableRef(document.table.name.clone()),
            columns: ColumnSpec::All,
            conditions: None,
            orders: Vec::new(),
            limit: None,
            joins: Vec::new(),
            single_record: false,
            preloads: Vec::new(),
        };
        Self { query: DocumentQuery { select, skip: None, raises: false, reversed: false }, document, open: true }
    }

    /// Whether nothing is asked of the documents.
    pub(crate) fn is_blank(&self) -> bool {
        self.query.select.conditions.is_none()
    }

    pub(crate) fn link(&mut self, distinct: bool, method: &str, args: &[Expr]) -> Option<()> {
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
                self.backward()?;
                self.one();
            }
            ("last", [count]) => {
                self.backward()?;
                self.query.select.limit = Some(literal_count(count)?);
                self.query.reversed = true;
            }
            ("count", []) => self.query.select.columns = ColumnSpec::Count,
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
            ("pluck", [field]) if distinct => {
                self.query.select.columns = ColumnSpec::Distinct(self.field(&column_name_arg(field)?)?);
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

    fn backward(&mut self) -> Option<()> {
        self.sorted()?;
        for order in &mut self.query.select.orders {
            order.direction = match order.direction {
                Direction::Asc => Direction::Desc,
                Direction::Desc => Direction::Asc,
            };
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
        self.conditions(entries(filter)?)
    }

    pub(super) fn conditions(&mut self, entries_of: &[(Expr, Expr)]) -> Option<()> {
        for (name, value) in entries_of {
            let field = self.field(&column_name_arg(name)?)?;
            let Some(operators) = operators(value) else {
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
        let key = self.document.table.columns.iter().find(|c| c.primary_key)?;
        Some(self.reference(key.name.clone()))
    }

    /// A field by its own name or the one it is stored under, either of which Mongoid takes, as it does a belongs_to's for
    /// its key.
    pub(crate) fn field(&self, name: &Symbol) -> Option<ColRef> {
        let name = self.document.owners.iter().find(|(owner, _)| owner == name).map_or(name, |(_, key)| key);
        let column = self.document.table.columns.iter().find(|c| &c.name == name || c.name_in_database() == name)?;
        Some(self.reference(column.name.clone()))
    }

    fn reference(&self, column: Symbol) -> ColRef {
        ColRef { table: TableRef(self.document.table.name.clone()), column }
    }
}

/// The operators a field's condition is made of; none where the field is to equal `value`.
pub(super) fn operators(value: &Expr) -> Option<&[(Expr, Expr)]> {
    entries(value).filter(|operators| operators.iter().any(|(op, _)| operator(op).is_some()))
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
pub(super) fn entries(expr: &Expr) -> Option<&[(Expr, Expr)]> {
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

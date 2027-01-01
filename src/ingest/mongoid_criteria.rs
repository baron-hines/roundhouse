//! Mongoid's Criteria spellings, rewritten into the one query dialect
//! everything after ingest reads, as `sequel_model::normalize_sequel_expr`
//! does for a dataset's.
//!
//! What means the same in ActiveRecord takes ActiveRecord's spelling:
//!
//! - `order_by(name: 1)`, `order("name asc")` → `order(name: :asc)`
//! - `skip(2)` → `offset(2)`
//! - `find_by(name: "x")` → `find_by!(name: "x")`, which is the one that
//!   raises, as Mongoid's does unless `raise_not_found_error` is off (and
//!   `ingest::mongoid_yml` refuses an app that turns it off)
//! - `distinct(:name)` → `distinct.pluck(:name)`
//!
//! An operator ActiveRecord has no spelling for keeps Mongoid's Hash form,
//! which every other form of it becomes:
//!
//! - `where(:age.gt => 18)`, `gt(age: 18)` → `where(age: { "$gt" => 18 })`
//! - `in(name: list)`, `any_in(name: list)` → `where(name: { "$in" => list })`
//!
//! `where(name: list)` is not one of those: Mongoid asks for a field that
//! holds that very list, where ActiveRecord asks for any value in it.
//!
//! `lower::arel::document` builds the query from these. What [`canonical`]
//! can't read stays as it was written, and `lower::document_queries` reports
//! it.

use indexmap::IndexMap;

use crate::App;
use crate::det::{HashMap, HashSet};
use crate::dialect::{MethodReceiver, ModelBodyItem};
use crate::expr::{Expr, ExprNode, LValue, Literal};
use crate::ident::{ClassId, Symbol};
use crate::span::Span;

use super::sequel_model::{hash_kwargs, sym_lit};

/// The operators with a predicate of their own, as methods of a Symbol or a criteria. Each is `$` and its name in a filter.
const OPERATORS: &[&str] = &["gt", "gte", "lt", "lte", "ne", "in", "nin"];

/// The calls that give a criteria back, so the next link is Mongoid's too.
const LINKS: &[&str] =
    &["all", "where", "order", "order_by", "limit", "skip", "offset", "gt", "gte", "lt", "lte", "ne", "in", "any_in", "nin"];

/// Rewrites every query of a document in `app`.
pub(super) fn normalize(app: &mut App) {
    let mut documents: HashMap<ClassId, Declared> = HashMap::default();
    for model in app.models.iter().filter(|m| !m.storage.is_relational()) {
        // A document can be opened in more than one file.
        let declared = documents.entry(model.name.clone()).or_default();
        for item in &model.body {
            match item {
                ModelBodyItem::Scope { scope, .. } => {
                    declared.scopes.insert(scope.name.clone());
                }
                ModelBodyItem::Method { method, .. } if method.receiver == MethodReceiver::Class => {
                    declared.methods.insert(method.name.clone());
                }
                _ => {}
            }
        }
    }
    if documents.is_empty() {
        return;
    }
    crate::lower::for_each_sided_hook_body(app, &mut |owner, side, body| {
        // `self` in a record's method is not its class; in a scope's body, which has no side, it is.
        let class_side = side != Some(MethodReceiver::Instance);
        let own = owner.filter(|id| class_side && documents.contains_key(*id));
        Body { documents: &documents, owner, own, locals: HashMap::default() }.rewrite(body);
    });
    crate::lower::for_each_view_and_test_body(app, &mut |body| {
        Body { documents: &documents, owner: None, own: None, locals: HashMap::default() }.rewrite(body);
    });
}

/// What a document names on its class.
#[derive(Default)]
struct Declared {
    scopes: HashSet<Symbol>,
    methods: HashSet<Symbol>,
}

struct Body<'a> {
    documents: &'a HashMap<ClassId, Declared>,
    owner: Option<&'a ClassId>,
    /// The document whose class `self` is.
    own: Option<&'a ClassId>,
    /// The variables that hold a criteria, with its document. An instance variable's name has its `@`.
    locals: HashMap<String, &'a ClassId>,
}

impl<'a> Body<'a> {
    fn rewrite(&mut self, expr: &mut Expr) {
        // The receiver and the arguments first, so a chain is read from its root.
        expr.node.for_each_child_mut(&mut |child: &mut Expr| self.rewrite(child));
        match &*expr.node {
            ExprNode::Assign { target, value } => {
                let name = match target {
                    LValue::Var { name, .. } => name.to_string(),
                    LValue::Ivar { name } => format!("@{name}"),
                    _ => return,
                };
                match self.criteria(value) {
                    Some(document) => self.locals.insert(name, document),
                    None => self.locals.remove(&name),
                };
            }
            ExprNode::Send { recv, method, args, block: None, .. } => {
                let known = match recv {
                    Some(recv) => self.criteria(recv),
                    None => self.own,
                };
                let ours = match known {
                    Some(document) => !self.documents[document].methods.contains(method),
                    None => is_unmistakable(recv.is_some(), method.as_str(), args),
                };
                if !ours {
                    return;
                }
                let Ok(Some(call)) = canonical(method.as_str(), args) else { return };
                let recv = if call.distinct { Some(send(expr.span, recv.clone(), "distinct", Vec::new())) } else { recv.clone() };
                *expr.node = *send(expr.span, recv, call.method, call.args).node;
            }
            _ => {}
        }
    }

    /// The document `expr` is a criteria of, or the class of.
    fn criteria(&self, expr: &Expr) -> Option<&'a ClassId> {
        match &*expr.node {
            ExprNode::Const { path } => self.document(path),
            ExprNode::SelfRef => self.own,
            ExprNode::Var { name, .. } => self.locals.get(name.as_str()).copied(),
            ExprNode::Ivar { name } => self.locals.get(&format!("@{name}")).copied(),
            ExprNode::Send { recv, method, block: None, .. } => {
                let document = match recv {
                    Some(recv) => self.criteria(recv)?,
                    None => self.own?,
                };
                let declared = &self.documents[document];
                let link = LINKS.contains(&method.as_str()) && !declared.methods.contains(method);
                (link || declared.scopes.contains(method)).then_some(document)
            }
            _ => None,
        }
    }

    /// The document a constant names, looked up from the class the body is in outward, as Ruby does.
    fn document(&self, path: &[Symbol]) -> Option<&'a ClassId> {
        enclosing(path, self.owner, |name| self.documents.get_key_value(&ClassId(Symbol::from(name))).map(|(id, _)| id))
    }
}

/// What `named` has for a constant's path, looked up from the class `owner` outward.
pub(crate) fn enclosing<T>(path: &[Symbol], owner: Option<&ClassId>, named: impl Fn(&str) -> Option<T>) -> Option<T> {
    let anchored = path.first().is_some_and(|s| s.as_str().is_empty());
    let name = path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::");
    let mut scope = owner.filter(|_| !anchored).map(|id| id.0.as_str()).unwrap_or_default();
    while !scope.is_empty() {
        if let Some(found) = named(&format!("{scope}::{name}")) {
            return Some(found);
        }
        scope = scope.rsplit_once("::").map_or("", |(outer, _)| outer);
    }
    named(&name)
}

/// Whether a call on something not known to be a criteria (a parameter, a method's answer) is one anyway, by a spelling
/// nothing but Mongoid gives a meaning to.
fn is_unmistakable(has_receiver: bool, method: &str, args: &[Expr]) -> bool {
    let [only] = args else { return method == "order_by" && !args.is_empty() };
    let ExprNode::Hash { entries, .. } = &*only.node else { return method == "order_by" };
    match method {
        "order_by" => true,
        "where" => entries.iter().any(|(key, value)| {
            let hash = |value: &Expr| matches!(&*value.node, ExprNode::Hash { entries, .. } if entries.iter().any(|(k, _)| name_of(k).is_some_and(|k| k.starts_with('$'))));
            symbol_operator(key).is_some() || hash(value)
        }),
        _ => has_receiver && method_operator(method).is_some(),
    }
}

/// A query call in the one spelling later passes read.
pub(crate) struct Canonical {
    /// The call is made on `distinct` of the receiver.
    pub(crate) distinct: bool,
    pub(crate) method: &'static str,
    pub(crate) args: Vec<Expr>,
}

fn call(method: &'static str, args: Vec<Expr>) -> Result<Option<Canonical>, String> {
    Ok(Some(Canonical { distinct: false, method, args }))
}

/// The one spelling of a query call on a criteria, or why it can't be read. `None` for a method that is not one of the
/// queries modeled. Its own answer is spelled the same again.
pub(crate) fn canonical(method: &str, args: &[Expr]) -> Result<Option<Canonical>, String> {
    if let Some(operator) = method_operator(method) {
        return call("where", vec![operated(operator, args)?]);
    }
    match (method, args) {
        ("where", [filter]) => call("where", vec![conditions(filter)?]),
        ("find_by" | "find_by!", [filter]) => call("find_by!", vec![conditions(filter)?]),
        ("exists?", []) => call("exists?", Vec::new()),
        ("exists?", [filter]) => match &*filter.node {
            ExprNode::Hash { .. } => call("exists?", vec![conditions(filter)?]),
            ExprNode::Lit { value: Literal::Nil | Literal::Bool { .. } } => Err("it asks for no document".to_string()),
            _ => call("exists?", vec![filter.clone()]),
        },
        ("order" | "order_by", [_, ..]) => call("order", vec![sort(args)?]),
        ("skip" | "offset", [count]) => call("offset", vec![count.clone()]),
        ("limit", [count]) => call("limit", vec![count.clone()]),
        ("distinct", [field]) => Ok(Some(Canonical { distinct: true, method: "pluck", args: vec![field_name(field)?] })),
        ("pluck", [_, ..]) => call("pluck", args.iter().map(field_name).collect::<Result<_, _>>()?),
        ("find", [id]) if !matches!(&*id.node, ExprNode::Array { .. } | ExprNode::Splat { .. } | ExprNode::Hash { .. }) => {
            call("find", vec![id.clone()])
        }
        ("first", [] | [_]) => call("first", args.to_vec()),
        ("last", [] | [_]) => call("last", args.to_vec()),
        ("all", []) => call("all", Vec::new()),
        ("count", []) => call("count", Vec::new()),
        ("find", _) => Err("only one id is modeled".to_string()),
        // `distinct` alone is what `distinct(:field)` is written on.
        ("distinct", []) => Ok(None),
        ("where" | "find_by" | "find_by!" | "exists?" | "order" | "order_by" | "skip" | "offset" | "limit" | "distinct" | "pluck" | "first" | "last" | "all" | "count", _) => {
            Err("its arguments are not modeled".to_string())
        }
        _ => Ok(None),
    }
}

/// The conditions on one field: a value it equals, or operators.
#[derive(Default)]
struct OnField {
    /// As the source has it, a String or a Symbol.
    name: Option<Expr>,
    equals: Option<Expr>,
    operators: Vec<(&'static str, Expr)>,
}

/// `{ :age.gt => 18, name: "x" }` as `age: { "$gt" => 18 }, name: "x"`.
fn conditions(filter: &Expr) -> Result<Expr, String> {
    let ExprNode::Hash { entries, .. } = &*filter.node else {
        return Err("its conditions are not written out".to_string());
    };
    if entries.is_empty() {
        return Err("it has no conditions".to_string());
    }
    let mut fields: IndexMap<String, OnField> = IndexMap::new();
    for (key, value) in entries {
        let (name, operators) = match symbol_operator(key) {
            Some((name, operator)) => {
                let operator = known_operator(operator).ok_or_else(|| format!("the operator `{operator}` is not modeled"))?;
                (name.to_string(), vec![(operator, operand(operator, value)?)])
            }
            None => (name_of(key).ok_or("the name of a field is not a literal")?.to_string(), hash_operators(value)?),
        };
        check_field(&name)?;
        let field = fields.entry(name.clone()).or_default();
        field.name.get_or_insert_with(|| match name_of(key) {
            Some(_) => key.clone(),
            None => Expr::new(key.span, sym(&name)),
        });
        // Mongoid raises for the same operator twice, and an equality beside an operator becomes an `$eq`.
        let again = || format!("`{name}` has two conditions in one call");
        if operators.is_empty() {
            if field.equals.is_some() || !field.operators.is_empty() {
                return Err(again());
            }
            if matches!(&*value.node, ExprNode::Range { .. } | ExprNode::Lit { value: Literal::Regex { .. } }) {
                return Err(format!("a Range or a Regexp for `{name}` is not modeled"));
            }
            field.equals = Some(value.clone());
        }
        for (operator, value) in operators {
            if field.equals.is_some() || field.operators.iter().any(|(op, _)| *op == operator) {
                return Err(again());
            }
            field.operators.push((operator, value));
        }
    }
    let entries = fields.into_iter().map(|(_, field)| {
        let value = field.equals.unwrap_or_else(|| {
            let operators = field.operators.into_iter().map(|(op, value)| (str_lit(value.span, &format!("${op}")), value));
            Expr::new(filter.span, ExprNode::Hash { entries: operators.collect(), kwargs: false })
        });
        (field.name.expect("set where the field was first named"), value)
    });
    Ok(Expr::new(filter.span, ExprNode::Hash { entries: entries.collect(), kwargs: true }))
}

/// The operators of `{ "$gt" => 4, "$lte" => 130 }`; none for a value that is no Hash of them, which a field equals.
fn hash_operators(value: &Expr) -> Result<Vec<(&'static str, Expr)>, String> {
    let ExprNode::Hash { entries, .. } = &*value.node else { return Ok(Vec::new()) };
    let names: Vec<Option<&str>> = entries.iter().map(|(key, _)| name_of(key)).collect();
    if !names.iter().any(|name| name.is_some_and(|n| n.starts_with('$'))) {
        return Ok(Vec::new());
    }
    let read = names.iter().zip(entries).map(|(name, (_, value))| {
        let name = name.ok_or("an operator's name is not a literal")?;
        let operator = name.strip_prefix('$').and_then(known_operator).ok_or_else(|| format!("the operator `{name}` is not modeled"))?;
        Ok((operator, operand(operator, value)?))
    });
    read.collect()
}

/// `gt(age: 18, rate: 1.5)` as the `where` of the same.
fn operated(operator: &'static str, args: &[Expr]) -> Result<Expr, String> {
    let [filter] = args else { return Err("its arguments are not modeled".to_string()) };
    let ExprNode::Hash { entries, .. } = &*filter.node else { return Err("its conditions are not written out".to_string()) };
    let entries = entries.iter().map(|(key, value)| {
        if name_of(key).is_none() {
            return Err("the name of a field is not a literal".to_string());
        }
        // The method makes a list of one value, where the Symbol's operator sends it as it is.
        let listed = || Expr::new(value.span, ExprNode::Array { elements: vec![value.clone()], style: Default::default() });
        let value = match &*value.node {
            _ if !matches!(operator, "in" | "nin") => operand(operator, value)?,
            ExprNode::Lit { value: Literal::Regex { .. } } | ExprNode::Range { .. } | ExprNode::Hash { .. } | ExprNode::Array { .. } => operand(operator, value)?,
            ExprNode::Lit { .. } => listed(),
            // `[value].flatten(1)`, which is a list as it is.
            _ => send(value.span, Some(listed()), "flatten", vec![Expr::new(value.span, ExprNode::Lit { value: Literal::Int { value: 1 } })]),
        };
        Ok((key.clone(), Expr::new(value.span, ExprNode::Hash { entries: vec![(str_lit(value.span, &format!("${operator}")), value)], kwargs: false })))
    });
    let entries = entries.collect::<Result<_, String>>()?;
    conditions(&Expr::new(filter.span, ExprNode::Hash { entries, kwargs: true }))
}

fn operand(operator: &str, value: &Expr) -> Result<Expr, String> {
    let list = matches!(operator, "in" | "nin");
    match &*value.node {
        ExprNode::Range { .. } | ExprNode::Lit { value: Literal::Regex { .. } } | ExprNode::Hash { .. } => {
            Err(format!("what `${operator}` compares with is not modeled"))
        }
        // The server refuses it.
        ExprNode::Lit { .. } if list => Err(format!("`${operator}` compares with an Array")),
        _ => Ok(value.clone()),
    }
}

/// `order(name: :desc, age: 1)`, `order("name desc, age asc")`, `order([:name, :desc])` and `order([[:name, 1], [:age, -1]])`,
/// each as `name: :desc, age: :asc`. A field named again keeps its place and takes the later direction.
fn sort(args: &[Expr]) -> Result<Expr, String> {
    let mut fields: IndexMap<String, &'static str> = IndexMap::new();
    let mut add = |name: &str, direction: &'static str| {
        check_field(name)?;
        fields.insert(name.to_string(), direction);
        Ok::<(), String>(())
    };
    let pair = |field: &Expr, direction: &Expr| {
        Ok::<_, String>((name_of(field).ok_or("the name of a field is not a literal")?.to_string(), direction_of(direction)?))
    };
    for arg in args {
        match &*arg.node {
            ExprNode::Hash { entries, .. } => {
                for (key, value) in entries {
                    let (name, direction) = pair(key, value)?;
                    add(&name, direction)?;
                }
            }
            ExprNode::Lit { value: Literal::Str { value } } => {
                for term in value.split(',') {
                    let [name, direction] = term.split_whitespace().collect::<Vec<_>>()[..] else {
                        return Err(format!("`{}` is not a field and a direction", term.trim()));
                    };
                    add(name, named_direction(direction))?;
                }
            }
            ExprNode::Array { elements, .. } => {
                let nested = elements.iter().all(|e| matches!(&*e.node, ExprNode::Array { .. }));
                let one = std::slice::from_ref(arg);
                for pair_of in if nested { elements.as_slice() } else { one } {
                    let ExprNode::Array { elements, .. } = &*pair_of.node else { unreachable!("matched above") };
                    let [field, direction] = elements.as_slice() else { return Err("a sort's Array is a field and a direction".to_string()) };
                    let (name, direction) = pair(field, direction)?;
                    add(&name, direction)?;
                }
            }
            // `order(:name)` is ActiveRecord's: a Symbol raises in Mongoid.
            _ => return Err("its fields and directions are not written out".to_string()),
        }
    }
    if fields.is_empty() {
        return Err("it names no field".to_string());
    }
    let span = args[0].span;
    let mut hash = hash_kwargs(fields.iter().map(|(name, direction)| (sym_lit(name), sym_lit(direction))).collect());
    hash.inherit_span(span);
    Ok(hash)
}

fn direction_of(value: &Expr) -> Result<&'static str, String> {
    match &*value.node {
        ExprNode::Lit { value: Literal::Int { value: 1 } } => Ok("asc"),
        ExprNode::Lit { value: Literal::Int { value: -1 } } => Ok("desc"),
        _ => name_of(value).map(named_direction).ok_or_else(|| "a direction is not a literal".to_string()),
    }
}

/// Mongoid's own reading: descending when the word has `desc` in it, whatever else it says.
fn named_direction(word: &str) -> &'static str {
    if word.to_ascii_lowercase().contains("desc") { "desc" } else { "asc" }
}

/// `:age.gt`, by field and operator. Any method of a literal Symbol in a key's place is one.
fn symbol_operator(key: &Expr) -> Option<(&str, &str)> {
    let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*key.node else { return None };
    let ExprNode::Lit { value: Literal::Sym { value } } = &*recv.node else { return None };
    args.is_empty().then_some((value.as_str(), method.as_str()))
}

/// The operator a criteria's own method is of. A Symbol has no `any_in`.
fn method_operator(method: &str) -> Option<&'static str> {
    known_operator(if method == "any_in" { "in" } else { method })
}

fn known_operator(name: &str) -> Option<&'static str> {
    OPERATORS.iter().find(|op| **op == name).copied()
}

fn name_of(expr: &Expr) -> Option<&str> {
    match &*expr.node {
        ExprNode::Lit { value: Literal::Sym { value } } => Some(value.as_str()),
        ExprNode::Lit { value: Literal::Str { value } } => Some(value),
        _ => None,
    }
}

fn field_name(expr: &Expr) -> Result<Expr, String> {
    let name = name_of(expr).ok_or("the name of a field is not a literal")?;
    check_field(name)?;
    Ok(Expr::new(expr.span, sym(name)))
}

fn check_field(name: &str) -> Result<(), String> {
    if super::is_ident(name) {
        return Ok(());
    }
    Err(format!("`{name}` is not the name of a field: a path into a value and a top-level operator are not modeled"))
}

fn sym(name: &str) -> ExprNode {
    ExprNode::Lit { value: Literal::Sym { value: Symbol::from(name) } }
}

fn str_lit(span: Span, text: &str) -> Expr {
    Expr::new(span, ExprNode::Lit { value: Literal::Str { value: text.to_string() } })
}

fn send(span: Span, recv: Option<Expr>, method: &str, args: Vec<Expr>) -> Expr {
    let parenthesized = !args.is_empty();
    Expr::new(span, ExprNode::Send { recv, method: Symbol::from(method), args, block: None, parenthesized })
}

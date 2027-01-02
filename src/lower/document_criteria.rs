//! A Mongoid criteria the program builds as it runs: one a scope answers,
//! one kept in a variable, one whose limit or conditions are not written out.
//!
//! Each document so queried gets a class of its own, `<Model>Criteria`, with
//! a filter, a sort, a skip and a limit (`runtime/ruby/mongoid/criteria.rb`
//! has what does not depend on the model). It is an ordinary class of the
//! app's by the time the app is typed again, so what it answers is typed by
//! the model on either target. As Mongoid's, it is never changed by a link,
//! which makes another, and asks the server each time it is used.
//!
//! What holds a criteria is decided by what is done with it. A variable, an
//! argument or a method's answer is one if the app queries it further or
//! asks it something only a criteria answers, and is the Array of its
//! documents otherwise, as `lower::document_queries` has it. Deciding so for
//! one can decide it for another that gave it its value, so the app is read
//! until nothing new is found, and only then rewritten.
//!
//! A scope becomes a class method that takes the criteria it is called on
//! first, and so does a class method the app calls on a criteria.

use std::fmt::Write;

use crate::analyze::ClassInfo;
use crate::app::App;
use crate::det::{HashMap, HashSet};
use crate::diagnostic::Diagnostic;
use crate::dialect::{LibraryClass, MethodDef, MethodReceiver, Model, ModelBodyItem, Param, Scope};
use crate::expr::{Arm, BoolOpKind, Expr, ExprNode, LValue, Literal, Pattern};
use crate::ident::{ClassId, Symbol, VarId};
use crate::ingest::mongoid_criteria::{Canonical, canonical, enclosing};
use crate::lower::mongoid_codec::{ENCODE, QUERY, QUERY_BY, QUERY_FIND, QUERY_FIRST};
use crate::lower::model_to_library::fn_sig;
use crate::span::Span;
use crate::ty::Ty;

use super::arel::document::{Chain, Document, Documents};
use super::arel::document_visitor::{DocumentVisitor, asked, constant, filter, reader, send, sort, stored};
use super::document_queries::{at, receiver_kept};
use super::document_relations::{self, Included, Relations};

/// The criteria a scope or a class method is called on.
const CURRENT: &str = "__criteria";

/// The links ActiveRecord has no method for.
pub(crate) const LINKS: &[&str] = &["order_by", "skip", "gt", "gte", "lt", "lte", "ne", "in", "any_in", "nin"];

/// What can hold a criteria, or the Array of its documents.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Holder {
    /// A variable or a parameter of one body.
    Local(usize, Symbol),
    Ivar(Symbol),
    /// What the methods of this name answer.
    Answer(Symbol),
}

/// What a body is the body of.
#[derive(Clone, Default)]
struct Role {
    method: Option<Symbol>,
    params: Vec<Symbol>,
    /// The document whose class `self` is.
    class: Option<ClassId>,
    scope: bool,
    /// It is a `default_scope`.
    default: bool,
}

#[derive(Default)]
struct Plan {
    roles: Vec<Role>,
    /// The bodies of each method, by its name.
    bodies: HashMap<Symbol, Vec<usize>>,
    /// The ones that hold a criteria.
    criteria: HashSet<Holder>,
    /// The ones that were given a has_many, and hold an Array of its documents.
    lists: HashSet<Holder>,
    /// The class methods called on a criteria, which take it first.
    under: HashSet<(ClassId, Symbol)>,
    /// The documents that need the class.
    used: HashSet<ClassId>,
    /// What `includes` loads.
    included: Included,
}

impl Plan {
    /// A call is known by its method's name alone, so what one method of a name takes the others do.
    fn share(&mut self) {
        let mut also = Vec::new();
        for holder in &self.criteria {
            let Holder::Local(body, name) = holder else { continue };
            let role = &self.roles[*body];
            let (Some(method), Some(place)) = (&role.method, role.params.iter().position(|param| param == name)) else { continue };
            also.extend(self.bodies[method].iter().filter_map(|body| Some(Holder::Local(*body, self.roles[*body].params.get(place)?.clone()))));
        }
        self.criteria.extend(also);
    }

    fn takes(&self, method: &Symbol, place: usize) -> bool {
        self.bodies.get(method).is_some_and(|bodies| {
            bodies.iter().any(|body| {
                let name = self.roles[*body].params.get(place);
                name.is_some_and(|name| self.criteria.contains(&Holder::Local(*body, name.clone())))
            })
        })
    }
}

/// The class of a document's criteria.
pub(crate) fn class_name(document: &ClassId) -> ClassId {
    ClassId(Symbol::from(format!("{}Criteria", document.0)))
}

/// Put the app's queries in the form that runs them, and say whether there is one. Where one holds something else than a
/// query, that is what is answered, and the app is left as it is unless the rest is to be rewritten `regardless`.
pub(super) fn run(app: &mut App, documents: &Documents, regardless: bool) -> Result<bool, Vec<Diagnostic>> {
    super::default_scope::name_document_scopes(app);
    let scoped: HashMap<ClassId, Vec<Symbol>> = app.models.iter().map(|model| (model.name.clone(), super::default_scope::names(model))).collect();
    let relations = Relations::of(app);
    let mut plan = survey(app);
    plan.used.extend(relations.targets());
    // A scope is a method of the document's, whether the app calls it or not.
    plan.used.extend(documents.iter().filter(|d| !d.scopes.is_empty() || !scoped[&d.name].is_empty()).map(|d| d.name.clone()));
    let refused = loop {
        let (mut found, mut refused) = (Found::default(), Vec::new());
        each_body(app, &mut |i, owner, body| {
            let mut pass = Pass { documents, relations: &relations, plan: &plan, body: i, owner, known: assigned(body, &plan.roles[i]), found: &mut found, refused: &mut refused, changed: false, answers: false };
            pass.body(&mut body.clone());
        });
        let before = (plan.criteria.len(), plan.lists.len(), plan.under.len(), plan.used.len(), plan.included.len());
        plan.criteria.extend(found.criteria);
        plan.lists.extend(found.lists);
        plan.under.extend(found.under);
        plan.used.extend(found.used);
        plan.included.extend(found.included);
        plan.share();
        if before != (plan.criteria.len(), plan.lists.len(), plan.under.len(), plan.used.len(), plan.included.len()) {
            continue;
        }
        break refused;
    };
    if !refused.is_empty() && !regardless {
        return Err(refused);
    }
    let (mut changed, mut i) = (false, 0);
    let mut rewrite = |owner: Option<&ClassId>, body: &mut Expr| {
        let known = assigned(body, &plan.roles[i]);
        let (mut found, mut refused) = (Found::default(), Vec::new());
        let mut pass = Pass { documents, relations: &relations, plan: &plan, body: i, owner, known, found: &mut found, refused: &mut refused, changed: false, answers: false };
        pass.body(body);
        changed |= pass.changed;
        i += 1;
    };
    super::for_each_sided_hook_body(app, &mut |owner, _, body| rewrite(owner, body));
    super::for_each_view_and_test_body(app, &mut |body| rewrite(None, body));
    changed |= declare(app, documents, &relations, &plan, &scoped);
    changed |= relations.declare(app, &plan.included);
    if changed {
        retype(app, documents, &plan);
    }
    if refused.is_empty() { Ok(changed) } else { Err(refused) }
}

fn each_body(app: &App, f: &mut impl FnMut(usize, Option<&ClassId>, &Expr)) {
    let mut i = 0;
    super::for_each_sided_hook_body_ref(app, &mut |owner, _, body| {
        f(i, owner, body);
        i += 1;
    });
    super::for_each_view_and_test_body_ref(app, &mut |body| {
        f(i, None, body);
        i += 1;
    });
}

/// The bodies in the order both walks have them.
fn survey(app: &App) -> Plan {
    let mut named: HashMap<*const Expr, Role> = HashMap::default();
    let of = |method: &MethodDef, class: Option<ClassId>| Role {
        method: Some(method.name.clone()),
        params: method.params.iter().map(|p| p.name.clone()).collect(),
        class,
        scope: false,
        default: false,
    };
    for model in &app.models {
        let document = (!model.storage.is_relational()).then(|| model.name.clone());
        for item in &model.body {
            match item {
                ModelBodyItem::Method { method, .. } => {
                    let class = document.clone().filter(|_| method.receiver == MethodReceiver::Class);
                    named.insert(&method.body, of(method, class));
                }
                ModelBodyItem::Scope { scope, .. } => {
                    let params = scope.params.iter().map(|p| p.name.clone()).collect();
                    named.insert(&scope.body, Role { method: None, params, class: document.clone(), scope: document.is_some(), default: super::default_scope::names(model).contains(&scope.name) });
                }
                _ => {}
            }
        }
    }
    for method in app.library_classes.iter().flat_map(|class| class.methods()) {
        named.insert(&method.body, of(method, None));
    }
    for item in app.controllers.iter().flat_map(|controller| &controller.body) {
        use crate::dialect::ControllerBodyItem as Item;
        match item {
            Item::Action { action, .. } => {
                let params = action.params.fields.keys().cloned().chain(action.opt_params.iter().map(|(name, _)| name.clone())).collect();
                named.insert(&action.body, Role { method: Some(action.name.clone()), params, class: None, scope: false, default: false });
            }
            Item::ClassMethod { method, .. } => {
                named.insert(&method.body, of(method, None));
            }
            _ => {}
        }
    }
    for helper in app.test_modules.iter().flat_map(|module| &module.helpers) {
        named.insert(&helper.body, of(helper, None));
    }
    let mut plan = Plan::default();
    each_body(app, &mut |i, owner, body| {
        let own = || owner.filter(|id| app.models.iter().any(|m| &m.name == *id && !m.storage.is_relational())).cloned();
        // A default of a class method's parameter, or a statement of the class's body.
        let role = named.get(&(body as *const Expr)).cloned().unwrap_or_else(|| Role { class: own(), ..Role::default() });
        if let Some(method) = &role.method {
            plan.bodies.entry(method.clone()).or_default().push(i);
        }
        plan.roles.push(role);
    });
    plan
}

/// The variables a body gives a value, and its parameters. Any other, as a block's own, is not one to follow.
fn assigned(body: &Expr, role: &Role) -> HashSet<Symbol> {
    fn walk(expr: &Expr, names: &mut HashSet<Symbol>) {
        if let ExprNode::Assign { target: LValue::Var { name, .. }, .. } | ExprNode::OpAssign { target: LValue::Var { name, .. }, .. } = &*expr.node {
            names.insert(name.clone());
        }
        expr.node.for_each_child(&mut |child| walk(child, names));
    }
    let mut names = role.params.iter().cloned().collect();
    walk(body, &mut names);
    names
}

#[derive(Default)]
struct Found {
    criteria: HashSet<Holder>,
    lists: HashSet<Holder>,
    under: HashSet<(ClassId, Symbol)>,
    used: HashSet<ClassId>,
    included: Included,
}

struct Pass<'a> {
    documents: &'a Documents,
    relations: &'a Relations,
    plan: &'a Plan,
    body: usize,
    owner: Option<&'a ClassId>,
    known: HashSet<Symbol>,
    found: &'a mut Found,
    refused: &'a mut Vec<Diagnostic>,
    changed: bool,
    /// Whether what the body answers is a criteria.
    answers: bool,
}

/// What a call on a criteria is.
enum Link {
    /// Of the criteria itself, and its arguments in the one spelling.
    Query(Canonical),
    /// A scope's or a class method's.
    Declared,
    /// `includes`, and the relations it names.
    Included(Included),
}

impl<'a> Pass<'a> {
    fn role(&self) -> &'a Role {
        &self.plan.roles[self.body]
    }

    fn body(&mut self, body: &mut Expr) {
        let held = self.always_criteria(body);
        self.found.criteria.extend(held);
        self.note_lists(body);
        let role = self.role();
        if let Some(name) = &role.method
            && self.gives_list(body)
        {
            self.found.lists.insert(Holder::Answer(name.clone()));
        }
        let answers = role.method.as_ref().is_some_and(|name| self.plan.criteria.contains(&Holder::Answer(name.clone())));
        // Another method of the same name may answer something else.
        self.answers = role.scope || answers && self.may_give_query(body);
        if self.answers {
            self.tail(body);
        } else {
            self.rewrite(body, true);
        }
    }

    /// The variables that are given a query each time. One asks the server when it is used, and each time it is.
    fn always_criteria(&self, body: &Expr) -> Vec<Holder> {
        fn walk(pass: &Pass<'_>, expr: &Expr, given: &mut HashMap<Symbol, bool>) {
            let mut other = |target: &LValue| {
                if let LValue::Var { name, .. } = target {
                    given.insert(name.clone(), false);
                }
            };
            match &*expr.node {
                ExprNode::Assign { target: LValue::Var { name, .. }, value } => {
                    let query = pass.is_query(value);
                    given.entry(name.clone()).and_modify(|all| *all &= query).or_insert(query);
                }
                ExprNode::OpAssign { target, .. } => other(target),
                ExprNode::MultiAssign { targets, .. } => targets.iter().for_each(other),
                _ => {}
            }
            expr.node.for_each_child(&mut |child| walk(pass, child, given));
        }
        let mut given = HashMap::default();
        walk(self, body, &mut given);
        let role = self.role();
        given.into_iter().filter(|(name, all)| *all && !role.params.contains(name)).map(|(name, _)| Holder::Local(self.body, name)).collect()
    }

    /// What is given a has_many: a variable, a parameter, or the answer of this method.
    fn note_lists(&mut self, expr: &Expr) {
        match &*expr.node {
            ExprNode::Assign { target, value } | ExprNode::OpAssign { target, value, .. } if self.gives_list(value) => {
                let holder = self.assigned_to(target);
                self.found.lists.extend(holder);
            }
            ExprNode::Return { value } if self.gives_list(value) => {
                let answer = self.role().method.clone().map(Holder::Answer);
                self.found.lists.extend(answer);
            }
            ExprNode::Send { method, args, .. } => {
                let places: Vec<usize> = (0..args.len()).filter(|i| self.gives_list(&args[*i])).collect();
                for i in places {
                    let taken = self.plan.bodies.get(method).into_iter().flatten();
                    let taken = taken.filter_map(|body| Some(Holder::Local(*body, self.plan.roles[*body].params.get(i)?.clone())));
                    self.found.lists.extend(taken);
                }
            }
            _ => {}
        }
        expr.node.for_each_child(&mut |child| self.note_lists(child));
    }

    fn gives_list(&self, expr: &Expr) -> bool {
        if self.documents_of(expr).is_some() {
            return true;
        }
        let held = |holder: Holder| self.plan.lists.contains(&holder);
        match &*expr.node {
            ExprNode::Seq { exprs } => exprs.last().is_some_and(|last| self.gives_list(last)),
            ExprNode::If { then_branch, else_branch, .. } => self.gives_list(then_branch) || self.gives_list(else_branch),
            ExprNode::Case { arms, .. } => arms.iter().any(|arm| self.gives_list(&arm.body)),
            ExprNode::BoolOp { left, right, .. } => self.gives_list(left) || self.gives_list(right),
            ExprNode::Assign { value, .. } | ExprNode::OpAssign { value, .. } => self.gives_list(value),
            ExprNode::Var { name, .. } => held(Holder::Local(self.body, name.clone())),
            ExprNode::Ivar { name } => held(Holder::Ivar(name.clone())),
            ExprNode::Send { method, block: None, .. } => held(Holder::Answer(method.clone())),
            _ => false,
        }
    }

    fn may_give_query(&self, expr: &Expr) -> bool {
        match &*expr.node {
            ExprNode::Seq { exprs } => exprs.last().is_some_and(|last| self.may_give_query(last)),
            ExprNode::If { then_branch, else_branch, .. } => self.may_give_query(then_branch) || self.may_give_query(else_branch),
            ExprNode::Case { arms, .. } => arms.iter().any(|arm| self.may_give_query(&arm.body)),
            ExprNode::Return { value } => self.may_give_query(value),
            // By its type too: one that is not read here is refused, not left.
            _ => self.source(expr).is_some() || expr.ty.as_ref().is_some_and(|ty| relation_of(ty, self.documents).is_some()),
        }
    }

    fn is_query(&self, expr: &Expr) -> bool {
        match &*expr.node {
            ExprNode::If { then_branch, else_branch, .. } => self.is_query(then_branch) && self.is_query(else_branch),
            ExprNode::Case { arms, .. } => has_else(arms) && arms.iter().all(|arm| self.is_query(&arm.body)),
            _ => self.is_link(expr),
        }
    }

    /// The value of a body that answers a criteria.
    fn tail(&mut self, expr: &mut Expr) {
        let scope = self.role().scope;
        match &mut *expr.node {
            ExprNode::Seq { exprs } if !exprs.is_empty() => {
                let last = exprs.len() - 1;
                for (i, expr) in exprs.iter_mut().enumerate() {
                    if i == last { self.tail(expr) } else { self.rewrite(expr, true) }
                }
            }
            ExprNode::If { cond, then_branch, else_branch } => {
                self.rewrite(cond, true);
                self.tail(then_branch);
                self.tail(else_branch);
            }
            ExprNode::Case { scrutinee, arms } => {
                self.choice(scrutinee, arms);
                arms.iter_mut().for_each(|arm| self.tail(&mut arm.body));
                if scope && !has_else(arms) {
                    arms.push(Arm { pattern: Pattern::Wildcard, guard: None, body: current(expr.span) });
                }
            }
            ExprNode::Return { value } => self.tail(value),
            // `name.present? && where(name: name)`: a scope that answers no criteria answers the one it is called on.
            ExprNode::BoolOp { op: BoolOpKind::And, left, right, .. } if scope => {
                let (mut cond, mut then_branch) = (left.clone(), right.clone());
                self.rewrite(&mut cond, true);
                self.tail(&mut then_branch);
                let else_branch = current(expr.span);
                *expr.node = ExprNode::If { cond, then_branch, else_branch };
            }
            ExprNode::BoolOp { op: BoolOpKind::Or, left, .. } if scope && self.source(left).is_some() => {
                let mut left = left.clone();
                self.tail(&mut left);
                *expr = left;
            }
            ExprNode::Lit { value: Literal::Nil } if scope => *expr = current(expr.span),
            ExprNode::Lit { value: Literal::Nil } | ExprNode::Raise { .. } => {}
            _ => self.hold(expr, if scope { "a scope" } else { "a method whose answer is queried" }),
        }
    }

    /// What a `case` asks before it takes one of its values.
    fn choice(&mut self, scrutinee: &mut Expr, arms: &mut [Arm]) {
        self.rewrite(scrutinee, true);
        for arm in arms {
            if let Pattern::Expr { expr } = &mut arm.pattern {
                self.rewrite(expr, true);
            }
            if let Some(guard) = &mut arm.guard {
                self.rewrite(guard, true);
            }
        }
    }

    /// `expr` as the value of what holds a criteria.
    fn hold(&mut self, expr: &mut Expr, what: &str) {
        match &mut *expr.node {
            ExprNode::If { cond, then_branch, else_branch } => {
                self.rewrite(cond, true);
                self.hold(then_branch, what);
                self.hold(else_branch, what);
                return;
            }
            ExprNode::Case { scrutinee, arms } => {
                self.choice(scrutinee, arms);
                arms.iter_mut().for_each(|arm| self.hold(&mut arm.body, what));
                return;
            }
            ExprNode::Seq { exprs } if !exprs.is_empty() => {
                let last = exprs.len() - 1;
                for (i, expr) in exprs.iter_mut().enumerate() {
                    if i == last { self.hold(expr, what) } else { self.rewrite(expr, true) }
                }
                return;
            }
            ExprNode::BeginRescue { body, rescues, else_branch, ensure, .. } => {
                match else_branch {
                    Some(value) => {
                        self.rewrite(body, true);
                        self.hold(value, what);
                    }
                    None => self.hold(body, what),
                }
                rescues.iter_mut().for_each(|rescue| self.hold(&mut rescue.body, what));
                if let Some(ensure) = ensure {
                    self.rewrite(ensure, true);
                }
                return;
            }
            ExprNode::Lit { value: Literal::Nil } | ExprNode::Raise { .. } => return,
            // `@found ||= Barge.heavy` is its value, and so a criteria too.
            ExprNode::Assign { target, value } | ExprNode::OpAssign { target, value, .. } => {
                if let Some(holder) = self.assigned_to(target) {
                    self.found.criteria.insert(holder);
                    self.hold(value, "a variable");
                    return;
                }
            }
            _ => {}
        }
        match self.criteria(expr) {
            Some(criteria) => self.put(expr, criteria),
            None if self.source(expr).is_some() => self.rewrite(expr, false),
            None => {
                let detail = format!("{what} is a criteria in one place and something else here, which is not supported");
                self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid query", detail));
                self.rewrite(expr, true);
            }
        }
    }

    fn assigned_to(&self, target: &LValue) -> Option<Holder> {
        match target {
            LValue::Var { name, .. } => Some(Holder::Local(self.body, name.clone())),
            LValue::Ivar { name } => Some(Holder::Ivar(name.clone())),
            _ => None,
        }
    }

    fn put(&mut self, expr: &mut Expr, with: Expr) {
        *expr = with;
        self.changed = true;
    }

    /// `kept` says that what is done with an answer is known to take an Array.
    fn rewrite(&mut self, expr: &mut Expr, kept: bool) {
        if let Some((_, Err(why))) = self.included(expr) {
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid query", format!("`includes` {why}")));
        }
        if let Some(why) = self.beyond_reading(expr) {
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why));
        }
        if let Some(call) = self.removed(expr) {
            self.put(expr, call);
            return;
        }
        if self.related(expr, kept) {
            return;
        }
        let visitor = DocumentVisitor { documents: self.documents, owner: self.owner };
        // It reads a chain from the class, which is not where one starts here.
        let under_way = self.own().is_some_and(|document| self.under_way(document));
        if !under_way && let Some(call) = at(&visitor, expr, kept) {
            self.put(expr, call.expr);
            self.children(expr);
            return;
        }
        if self.answers && let ExprNode::Return { value } = &mut *expr.node {
            self.tail(value);
            return;
        }
        if let ExprNode::Assign { target, value } | ExprNode::OpAssign { target, value, .. } = &mut *expr.node {
            if self.assigned_to(target).is_some_and(|holder| self.plan.criteria.contains(&holder)) {
                self.hold(value, "a variable");
                return;
            }
        }
        if let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*expr.node
            && let Some(asks) = self.sized(recv, method.as_str())
            && args.is_empty()
            && (self.is_link(recv) || self.holder(recv).is_some_and(|(holder, _)| self.plan.criteria.contains(&holder)))
            && let Some(criteria) = self.criteria(recv)
        {
            let answer = send(expr.span, Some(criteria), asks, Vec::new());
            self.put(expr, answer);
            return;
        }
        if let Some(answer) = self.finished(expr) {
            self.put(expr, answer);
            return;
        }
        // A link, or what holds a criteria, where its documents will do.
        if kept
            && (self.is_link(expr) || self.holder(expr).is_some_and(|(holder, _)| self.plan.criteria.contains(&holder)))
            && let Some(criteria) = self.criteria(expr)
        {
            let list = send(expr.span, Some(criteria), "to_a", Vec::new());
            self.put(expr, list);
            return;
        }
        if let Some(why) = self.beyond_a_relation(expr) {
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why));
        }
        self.children(expr);
    }

    /// Why what is asked of a query of a relation, `train.cars.where(tons: 1).update_all(tons: 2)`, can't be answered. One of
    /// the class itself is refused by `document_queries`, by its type, which this has lost by then.
    fn beyond_a_relation(&self, expr: &Expr) -> Option<String> {
        let ExprNode::Send { recv: Some(recv), method, args, block, .. } = &*expr.node else { return None };
        let mut root = recv;
        while self.documents_of(root).is_none() {
            let ExprNode::Send { recv: Some(under), .. } = &*root.node else { return None };
            root = under;
        }
        let document = self.source(recv).filter(|_| self.documents_of(recv).is_none())?;
        if document.scopes.contains(method) || document.methods.contains(method) || document.declared.contains(method) || self.included(expr).is_some() {
            return None;
        }
        let why = match canonical(method.as_str(), args) {
            Err(why) => why,
            _ if super::document_queries::unmodeled(method.as_str(), block.is_some()) => "it is not modeled".to_string(),
            _ => return None,
        };
        Some(format!("`{method}` of {}: {why}", document.name.0))
    }

    /// What a criteria is asked itself, which is not one of the queries: how many it has, and what removes them.
    fn sized(&self, criteria: &Expr, method: &str) -> Option<&'static str> {
        match method {
            "empty?" => return Some("empty?"),
            "size" | "length" | "delete_all" | "destroy_all" | "delete" | "destroy" => {}
            _ => return None,
        }
        let inside = self.source(criteria).is_some_and(|document| self.relations.is_inside(&document.name));
        inside.then_some(match method {
            "size" | "length" => "size",
            "delete_all" | "delete" => "delete_all",
            _ => "destroy_all",
        })
    }

    /// `delete_all` and `destroy_all` with conditions, of an embedded list.
    fn removed(&mut self, expr: &Expr) -> Option<Expr> {
        let ExprNode::Send { recv: Some(recv), method, args, block: None, .. } = &*expr.node else { return None };
        let destroys = match method.as_str() {
            "delete_all" => false,
            "destroy_all" => true,
            _ => return None,
        };
        let document = self.documents_of(recv).filter(|_| self.embeds(recv))?;
        let [given] = args.as_slice() else { return None };
        let at = expr.span;
        let conditions = match canonical("where", args) {
            _ if is_given(given) => send(at, Some(class_of(at, &class_name(&document.name))), "conditions", self.values(vec![given.clone()])),
            Ok(Some(call)) => {
                let args = self.values(call.args);
                let mut chain = Chain::blank(document);
                match chain.link(false, "where", &args).and_then(|()| filter(at, &chain)) {
                    Some(filter) => filter,
                    None => return self.unread(expr, "its conditions are not modeled"),
                }
            }
            Ok(None) => return None,
            Err(why) => return self.unread(expr, &why),
        };
        let mut list = recv.clone();
        self.list(&mut list);
        let destroys = Expr::new(at, ExprNode::Lit { value: Literal::Bool { value: destroys } });
        Some(send(at, Some(list), "remove_matching", vec![conditions, destroys]))
    }

    fn unread(&mut self, expr: &Expr, why: &str) -> Option<Expr> {
        let ExprNode::Send { method, .. } = &*expr.node else { return None };
        self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", format!("`{method}` of embedded documents: {why}")));
        None
    }

    /// The documents of a has_many, `train.cars`, and what its own class does with them (`document_relations`). Anything
    /// else is asked of their Array, or is a query.
    fn related(&mut self, expr: &mut Expr, kept: bool) -> bool {
        if let ExprNode::Send { recv, method, args, .. } = &*expr.node
            && !args.is_empty()
            && self.asked(recv.as_ref(), method).is_some_and(|owner| self.relations.reads(owner, method))
        {
            let why = format!("`{method}` is read with an argument, which is not modeled");
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why));
        }
        if let ExprNode::Send { recv: Some(recv), .. } = &*expr.node
            && let Some(target) = self.documents_of(recv)
        {
            let target = target.name.clone();
            match if self.embeds(recv) { super::document_embedded::on_list(expr, &target) } else { document_relations::on_list(expr, &target) } {
                Ok(Some(mut call)) => {
                    let ExprNode::Send { recv: Some(recv), args, .. } = &mut *call.node else { unreachable!("made there") };
                    self.list(recv);
                    args.iter_mut().for_each(|arg| self.rewrite(arg, true));
                    self.put(expr, call);
                    return true;
                }
                Ok(None) => {}
                Err(why) => self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why)),
            }
        }
        // Of one kept elsewhere, which is an Array by now and stores nothing.
        if let ExprNode::Send { recv: Some(recv), method, .. } = &*expr.node
            && document_relations::CHANGES.contains(&method.as_str())
            && self.documents_of(recv).is_none()
            && self.gives_list(recv)
        {
            let why = format!("`{method}` is modeled on the relation itself, as in `train.cars.{method}`, and not on what was read from it");
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why));
        }
        if let ExprNode::Send { recv: Some(recv), method, args, .. } = &*expr.node
            && matches!(canonical(method.as_str(), args), Ok(Some(call)) if is_open(&call))
            && matches!(&*recv.node, ExprNode::Var { .. } | ExprNode::Ivar { .. })
            && matches!(&recv.ty, Some(Ty::Array { .. }))
            && self.gives_list(recv)
        {
            let why = format!("`{method}` is modeled on the relation itself, as in `train.cars.{method}`, and not on what was read from it");
            self.refused.push(Diagnostic::unsupported(expr.span, None, "Mongoid relation", why));
        }
        if self.documents_of(expr).is_none() || !kept {
            return false;
        }
        let at = expr.span;
        let mut list = expr.clone();
        self.list(&mut list);
        self.put(expr, send(at, Some(list), "to_a", Vec::new()));
        true
    }

    /// `train.cars` itself, which is no Array now.
    fn list(&mut self, expr: &mut Expr) {
        expr.ty = None;
        if let ExprNode::Send { recv: Some(recv), .. } = &mut *expr.node {
            self.rewrite(recv, true);
        }
    }

    /// The class of the document that `method` is called on, which may be `self`.
    fn asked<'e>(&'e self, recv: Option<&'e Expr>, method: &Symbol) -> Option<&'e ClassId> {
        match recv {
            Some(recv) if !matches!(&*recv.node, ExprNode::SelfRef) => one_of(recv.ty.as_ref()?),
            _ if self.role().class.is_some() && self.own().is_some_and(|own| own.declared.contains(method)) => None,
            _ => self.owner,
        }
    }

    /// The document `expr` has a list of, where it reads a has_many.
    fn documents_of(&self, expr: &Expr) -> Option<&'a Document> {
        let ExprNode::Send { recv, method, args, block: None, .. } = &*expr.node else { return None };
        if !args.is_empty() {
            return None;
        }
        let target = self.relations.list(self.asked(recv.as_ref(), method)?, method)?;
        self.documents.iter().find(|document| &document.name == target)
    }

    /// Why `expr` can't be had, where it would store a document inside another, or look for one in a collection.
    fn beyond_reading(&self, expr: &Expr) -> Option<String> {
        let (recv, method, writes) = match &*expr.node {
            ExprNode::Send { recv, method, .. } => (recv.as_ref(), method, false),
            ExprNode::Assign { target: LValue::Attr { recv, name }, .. } | ExprNode::OpAssign { target: LValue::Attr { recv, name }, .. } => (Some(recv), name, true),
            _ => return None,
        };
        // The class itself, by name or as `self` in a method of it.
        if let Some(class) = self.class(recv) {
            let asks = class.scopes.contains(method) || self.plan.under.contains(&(class.name.clone(), method.clone()));
            let asks = asks || !class.declared.contains(method) && super::document_embedded::needs_a_collection(method.as_str());
            let refused = asks && self.relations.is_inside(&class.name) && !self.under_way(class);
            return refused.then(|| format!("`{method}` of {}, which is embedded in another document and has no collection", class.name.0));
        }
        let owner = self.asked(recv, method)?;
        let name = method.as_str();
        if self.relations.is_inside(owner) && super::document_embedded::UNSTORED.contains(&name) {
            return Some(format!("`{name}` of {}, which is embedded in another document, is not modeled yet", owner.0));
        }
        if writes { self.relations.unwritten(owner, &format!("{name}=")) } else { self.relations.unwritten(owner, name) }
    }

    /// Whether the list `expr` reads is part of its owner's document, which the server isn't asked for.
    fn embeds(&self, expr: &Expr) -> bool {
        let ExprNode::Send { recv, method, .. } = &*expr.node else { return false };
        self.asked(recv.as_ref(), method).is_some_and(|owner| self.relations.embeds(owner, method))
    }

    fn children(&mut self, expr: &mut Expr) {
        // What the class of a list has not (`train.cars[1]`) is asked of an Array of its documents.
        let of_a_list = matches!(&*expr.node, ExprNode::Send { recv: Some(recv), .. } if self.documents_of(recv).is_some());
        let receiver = receiver_kept(expr) || of_a_list;
        if let ExprNode::Send { recv, method, args, block, .. } = &mut *expr.node {
            if let Some(recv) = recv {
                self.rewrite(recv, receiver);
            }
            for (i, arg) in args.iter_mut().enumerate() {
                // Of a list only: what else an argument is, the method may take in another call.
                if self.plan.takes(method, i) && self.source(arg).is_some() {
                    self.hold(arg, "an argument");
                } else {
                    self.rewrite(arg, true);
                }
            }
            if let Some(block) = block {
                self.rewrite(block, true);
            }
            return;
        }
        expr.node.for_each_child_mut(&mut |child: &mut Expr| self.rewrite(child, true));
    }

    /// What `expr` reads that may hold a criteria, by its type, and of which document.
    fn holder(&self, expr: &Expr) -> Option<(Holder, &'a Document)> {
        if self.documents_of(expr).is_some() {
            return None;
        }
        let document = relation_of(expr.ty.as_ref()?, self.documents)?;
        let holder = match &*expr.node {
            ExprNode::Var { name, .. } if self.known.contains(name) => Holder::Local(self.body, name.clone()),
            ExprNode::Ivar { name } => Holder::Ivar(name.clone()),
            ExprNode::Send { method, block: None, .. } if self.plan.bodies.contains_key(method) => Holder::Answer(method.clone()),
            _ => return None,
        };
        Some((holder, document))
    }

    /// The document of the class `self` is, where a query can be called on it.
    fn own(&self) -> Option<&'a Document> {
        let class = self.role().class.as_ref()?;
        self.documents.iter().find(|document| &document.name == class)
    }

    /// The document whose class a constant, `self` or nothing at all names as a receiver.
    fn class(&self, recv: Option<&Expr>) -> Option<&'a Document> {
        match recv.map(|recv| &*recv.node) {
            None | Some(ExprNode::SelfRef) => self.own(),
            Some(ExprNode::Const { path }) => {
                enclosing(path, self.owner, |name| self.documents.iter().find(|document| document.name.0.as_str() == name))
            }
            _ => None,
        }
    }

    /// The document `expr` is a criteria of, or the class of.
    fn source(&self, expr: &Expr) -> Option<&'a Document> {
        if let Some(target) = self.documents_of(expr) {
            return Some(target);
        }
        if let Some(document) = matches!(&*expr.node, ExprNode::Const { .. } | ExprNode::SelfRef).then(|| self.class(Some(expr))).flatten() {
            return Some(document);
        }
        match self.link(expr) {
            Some((document, Link::Query(call))) if is_open(&call) => Some(document),
            Some((document, Link::Declared)) if self.answers_a_criteria(expr, document) => Some(document),
            Some((document, Link::Included(_))) => Some(document),
            Some(_) => None,
            None => self.holder(expr).map(|(_, document)| document),
        }
    }

    /// A scope always does, and a class method by its type.
    fn answers_a_criteria(&self, expr: &Expr, document: &Document) -> bool {
        let ExprNode::Send { method, .. } = &*expr.node else { return false };
        document.scopes.contains(method) || self.holder(expr).is_some()
    }

    fn is_link(&self, expr: &Expr) -> bool {
        match self.link(expr) {
            Some((document, Link::Query(call))) => {
                let ExprNode::Send { recv, .. } = &*expr.node else { return false };
                // `all` of the class is every document, which document.rb answers.
                is_open(&call) && (call.method != "all" || document.default_scoped || self.class(recv.as_ref()).is_none() || self.under_way(document))
            }
            Some((document, Link::Declared)) => {
                let ExprNode::Send { method, .. } = &*expr.node else { return false };
                document.scopes.contains(method)
            }
            Some((_, Link::Included(_))) => true,
            None => false,
        }
    }

    /// Whether the queries of `document`'s class are of the criteria the body is called on.
    fn under_way(&self, document: &Document) -> bool {
        let role = self.role();
        role.class.as_ref() == Some(&document.name) && role.scope || role.class.as_ref().zip(role.method.as_ref()).is_some_and(|(class, method)| class == &document.name && self.plan.under.contains(&(class.clone(), method.clone())))
    }

    /// What an `includes` names, or why that isn't known.
    fn included(&self, expr: &Expr) -> Option<(&'a Document, Result<Included, String>)> {
        let ExprNode::Send { recv, method, args, block: None, .. } = &*expr.node else { return None };
        if method.as_str() != "includes" || args.is_empty() {
            return None;
        }
        let document = match self.class(recv.as_ref()) {
            Some(document) => document,
            None => self.source(recv.as_ref()?)?,
        };
        if document.declared.contains(method) {
            return None;
        }
        if self.relations.is_inside(&document.name) {
            return Some((document, Err("of documents inside another is not modeled".to_string())));
        }
        if self.role().default {
            return Some((document, Err("of a `default_scope` is not modeled".to_string())));
        }
        Some((document, self.relations.included(&document.name, args)))
    }

    /// The call `expr` makes on a criteria or on a document's class.
    fn link(&self, expr: &Expr) -> Option<(&'a Document, Link)> {
        let ExprNode::Send { recv, method, args, block: None, .. } = &*expr.node else { return None };
        // `distinct.pluck(:name)` is one call of Mongoid's.
        let (recv, distinct) = match recv.as_ref().map(|recv| &*recv.node) {
            Some(ExprNode::Send { recv, method: link, args, block: None, .. })
                if method.as_str() == "pluck" && link.as_str() == "distinct" && args.is_empty() =>
            {
                (recv.as_ref(), true)
            }
            _ => (recv.as_ref(), false),
        };
        let document = match self.class(recv) {
            Some(document) => document,
            None => self.source(recv?)?,
        };
        if document.scopes.contains(method) || document.methods.contains(method) {
            return Some((document, Link::Declared));
        }
        if document.declared.contains(method) {
            return None;
        }
        if let Some((document, Ok(included))) = self.included(expr) {
            return Some((document, Link::Included(included)));
        }
        // Neither counts what the limit leaves. `count` does of documents inside another ([`Self::sized`]).
        let sized = matches!(method.as_str(), "size" | "length") && args.is_empty() && self.class(recv).is_none();
        if sized && self.relations.is_inside(&document.name) {
            return None;
        }
        let name = if sized { "count" } else { method.as_str() };
        let call = match (name, args.as_slice()) {
            ("where", [given]) if is_given(given) => Canonical { distinct: false, method: "where", args: vec![given.clone()] },
            _ => canonical(name, args).ok()??,
        };
        Some((document, Link::Query(Canonical { distinct: call.distinct || distinct, ..call })))
    }

    /// `expr` as a criteria, with what gave it its value as one too.
    fn criteria(&mut self, expr: &Expr) -> Option<Expr> {
        let at = expr.span;
        if self.documents_of(expr).is_some() {
            let mut list = expr.clone();
            self.list(&mut list);
            return Some(send(at, Some(list), document_relations::CRITERIA, Vec::new()));
        }
        if matches!(&*expr.node, ExprNode::Const { .. } | ExprNode::SelfRef) {
            let document = self.class(Some(expr))?;
            return Some(self.start(at, document));
        }
        let Some((document, link)) = self.link(expr) else {
            let (holder, document) = self.holder(expr)?;
            self.found.used.insert(document.name.clone());
            self.found.criteria.insert(holder);
            let mut held = expr.clone();
            // It is no relation now.
            held.ty = None;
            self.children(&mut held);
            return Some(held);
        };
        let ExprNode::Send { recv, method, args, parenthesized, .. } = &*expr.node else { return None };
        let call = match link {
            Link::Query(call) if is_open(&call) => call,
            Link::Query(_) => return None,
            Link::Included(included) => {
                let on = self.receiver(at, recv.as_ref(), document)?;
                let paths = included.paths.iter().map(|path| Expr::new(at, ExprNode::Lit { value: Literal::Str { value: path.clone() } }));
                let paths = Expr::new(at, ExprNode::Array { elements: paths.collect(), style: Default::default() });
                self.found.used.insert(document.name.clone());
                self.found.included.extend(included);
                return Some(send(at, Some(on), "including", vec![paths]));
            }
            Link::Declared => {
                let on_class = self.class(recv.as_ref()).is_some();
                let takes = document.scopes.contains(method) || !on_class || self.under_way(document);
                let takes = takes || self.plan.under.contains(&(document.name.clone(), method.clone()));
                let mut given = Vec::new();
                if takes {
                    given.push(self.receiver(at, recv.as_ref(), document)?);
                }
                if !document.scopes.contains(method) {
                    let (holder, _) = self.holder(expr)?;
                    self.found.criteria.insert(holder);
                    if takes {
                        self.found.under.insert((document.name.clone(), method.clone()));
                    }
                }
                let mut inner = Expr::new(at, ExprNode::Send { recv: None, method: method.clone(), args: args.clone(), block: None, parenthesized: *parenthesized });
                self.children(&mut inner);
                let ExprNode::Send { args, .. } = *inner.node else { unreachable!("made above") };
                given.extend(args);
                self.found.used.insert(document.name.clone());
                return Some(send(at, Some(class_of(at, &document.name)), method.as_str(), given));
            }
        };
        let on = self.receiver(at, recv.as_ref(), document)?;
        let args = self.values(call.args);
        self.linked(at, on, document, call.method, &args)
    }

    /// The arguments with the queries in them run.
    fn values(&mut self, mut args: Vec<Expr>) -> Vec<Expr> {
        args.iter_mut().for_each(|arg| self.rewrite(arg, true));
        args
    }

    fn receiver(&mut self, at: Span, recv: Option<&Expr>, document: &'a Document) -> Option<Expr> {
        match recv {
            None => Some(self.start(at, document)),
            Some(recv) => self.criteria(recv),
        }
    }

    /// Every document, as the default scope has them, or those of the criteria the body is called on: Mongoid starts from
    /// that one wherever the body names the class.
    fn start(&mut self, at: Span, document: &Document) -> Expr {
        self.found.used.insert(document.name.clone());
        if self.under_way(document) {
            return current(at);
        }
        send(at, Some(class_of(at, &class_name(&document.name))), "all", Vec::new())
    }

    fn linked(&self, at: Span, on: Expr, document: &'a Document, method: &str, args: &[Expr]) -> Option<Expr> {
        let mut chain = Chain::blank(document);
        Some(match (method, args) {
            ("all", []) => on,
            ("where", [given]) if is_given(given) => send(at, Some(on), "matching", vec![given.clone()]),
            ("where", [_]) => {
                chain.link(false, "where", args)?;
                send(at, Some(on), "narrow", vec![filter(at, &chain)?])
            }
            ("order", [_]) => {
                chain.link(false, "order", args)?;
                send(at, Some(on), "sorted", vec![sort(at, &chain)])
            }
            ("limit", [count]) => send(at, Some(on), "at_most", vec![count.clone()]),
            ("offset", [count]) => send(at, Some(on), "skip", vec![count.clone()]),
            ("first", [count]) => send(at, Some(on), "first_of", vec![count.clone()]),
            ("last", [count]) => send(at, Some(on), "last_of", vec![count.clone()]),
            _ => return None,
        })
    }

    /// A call that asks the server, on a criteria.
    fn finished(&mut self, expr: &Expr) -> Option<Expr> {
        let (document, Link::Query(call)) = self.link(expr)? else { return self.declared(expr) };
        if is_open(&call) {
            return None;
        }
        let ExprNode::Send { recv, method, .. } = &*expr.node else { return None };
        let recv = match recv.as_ref().map(|recv| &*recv.node) {
            Some(ExprNode::Send { recv, method: link, args, block: None, .. })
                if method.as_str() == "pluck" && link.as_str() == "distinct" && args.is_empty() =>
            {
                recv.as_ref()
            }
            _ => recv.as_ref(),
        };
        // document.rb has these of the class itself.
        let on_class = self.class(recv).is_some();
        if on_class && !document.default_scoped && !self.under_way(document) && matches!(call.method, "find" | "count") {
            return None;
        }
        let at = expr.span;
        let on = self.receiver(at, recv, document)?;
        let args = self.values(call.args);
        let mut chain = Chain::blank(document);
        let names = |chain: &Chain<'_>, fields: &[Expr]| {
            fields.iter().map(|field| chain.field(&super::arel::build::column_name_arg(field)?)).collect::<Option<Vec<_>>>()
        };
        Some(match (call.method, args.as_slice()) {
            ("count", []) => send(at, Some(on), "count", Vec::new()),
            ("first" | "last", []) => send(at, Some(on), call.method, Vec::new()),
            ("first" | "last", [_]) => self.linked(at, on, document, call.method, &args)?,
            ("find", [id]) => send(at, Some(on), "find", vec![id.clone()]),
            ("find_by!", [equal]) => {
                let equalities = asked(&mut chain, equal)?;
                let on = if chain.is_blank() { on } else { send(at, Some(on), "narrow", vec![filter(at, &chain)?]) };
                send(at, Some(on), "find_by", vec![equalities])
            }
            ("exists?", []) => send(at, Some(on), "exists?", Vec::new()),
            ("exists?", [given]) if matches!(&*given.node, ExprNode::Hash { .. }) => {
                chain.link(false, "where", &args)?;
                let on = send(at, Some(on), "narrow", vec![filter(at, &chain)?]);
                send(at, Some(on), "exists?", Vec::new())
            }
            ("exists?", [id]) => send(at, Some(on), "id?", vec![id.clone()]),
            ("pluck", [_]) => {
                let fields = names(&chain, &args)?;
                let method = if call.distinct { "distinct_values" } else { "values" };
                send(at, Some(on), method, vec![stored(at, &chain, &fields[0]), reader(at, &chain, &fields[0])])
            }
            ("pluck", _) if !call.distinct => {
                let fields = names(&chain, &args)?;
                let list = |elements| Expr::new(at, ExprNode::Array { elements, style: Default::default() });
                let stored = list(fields.iter().map(|field| stored(at, &chain, field)).collect());
                let readers = list(fields.iter().map(|field| reader(at, &chain, field)).collect());
                send(at, Some(on), "pluck_rows", vec![stored, readers])
            }
            _ => return None,
        })
    }

    /// A class method the app calls on a criteria too, or whose queries are of the one the body is called on.
    fn declared(&mut self, expr: &Expr) -> Option<Expr> {
        let ExprNode::Send { recv, method, args, parenthesized, .. } = &*expr.node else { return None };
        let (document, Link::Declared) = self.link(expr)? else { return None };
        if document.scopes.contains(method) {
            return None;
        }
        let key = (document.name.clone(), method.clone());
        let takes = self.class(recv.as_ref()).is_none() || self.under_way(document) || self.plan.under.contains(&key);
        // One whose answer is a criteria is a link.
        if !takes || self.holder(expr).is_some_and(|(holder, _)| self.plan.criteria.contains(&holder)) {
            return None;
        }
        let at = expr.span;
        let on = self.receiver(at, recv.as_ref(), document)?;
        self.found.under.insert(key);
        let mut call = Expr::new(at, ExprNode::Send { recv: None, method: method.clone(), args: args.clone(), block: None, parenthesized: *parenthesized });
        self.children(&mut call);
        let ExprNode::Send { args, .. } = *call.node else { unreachable!("made above") };
        let args = std::iter::once(on).chain(args).collect();
        Some(send(at, Some(class_of(at, &document.name)), method.as_str(), args))
    }
}

/// The document a value of this type is a criteria of, if it is one.
fn relation_of<'a>(ty: &Ty, documents: &'a Documents) -> Option<&'a Document> {
    match ty {
        Ty::Relation { of } => documents.iter().find(|document| &document.name == of),
        Ty::Union { variants } => variants.iter().find_map(|ty| relation_of(ty, documents)),
        _ => None,
    }
}

/// The class a value of this type is an instance of, nil apart. None where it may be of more than one.
fn one_of(ty: &Ty) -> Option<&ClassId> {
    match ty {
        Ty::Class { id, .. } => Some(id),
        Ty::Union { variants } => {
            let mut others = variants.iter().filter(|variant| !matches!(variant, Ty::Nil));
            others.next().filter(|_| others.next().is_none()).and_then(one_of)
        }
        _ => None,
    }
}

fn has_else(arms: &[Arm]) -> bool {
    arms.iter().any(|arm| arm.pattern == Pattern::Wildcard && arm.guard.is_none())
}

/// Still a criteria, so another link can follow.
fn is_open(call: &Canonical) -> bool {
    !call.distinct && matches!(call.method, "all" | "where" | "order" | "limit" | "offset")
}

/// Conditions that are not written out, and are no text or number.
pub(super) fn is_given(conditions: &Expr) -> bool {
    !matches!(&*conditions.node, ExprNode::Hash { .. } | ExprNode::Lit { .. } | ExprNode::StringInterp { .. } | ExprNode::Array { .. } | ExprNode::Splat { .. })
        && !matches!(&conditions.ty, Some(Ty::Str | Ty::Sym | Ty::Int | Ty::Array { .. }))
}

fn current(at: Span) -> Expr {
    Expr::new(at, ExprNode::Var { id: VarId(0), name: Symbol::from(CURRENT) })
}

fn class_of(at: Span, class: &ClassId) -> Expr {
    constant(at, class.0.as_str().split("::").map(Symbol::from).collect())
}

/// The methods the scopes become, the parameter the class methods get, and the classes of the criteria.
fn declare(app: &mut App, documents: &Documents, relations: &Relations, plan: &Plan, scoped: &HashMap<ClassId, Vec<Symbol>>) -> bool {
    let mut changed = false;
    for model in app.models.iter_mut().filter(|m| documents.iter().any(|document| document.name == m.name)) {
        let class = model.name.clone();
        let used = plan.used.contains(&class);
        for item in &mut model.body {
            match item {
                ModelBodyItem::Scope { scope, leading_comments, leading_blank_line } if used => {
                    *item = ModelBodyItem::Method { method: method_of(scope, &class), leading_comments: std::mem::take(leading_comments), leading_blank_line: *leading_blank_line };
                    changed = true;
                }
                ModelBodyItem::Method { method, .. }
                    if method.receiver == MethodReceiver::Class && plan.under.contains(&(class.clone(), method.name.clone())) =>
                {
                    method.params.insert(0, Param::positional(Symbol::from(CURRENT)));
                    method.signature = None;
                    changed = true;
                }
                _ => {}
            }
        }
        // One that got no name stays, and is refused.
        if scoped.get(&class).is_some_and(|names| !names.is_empty()) {
            super::default_scope::remove_declarations(model);
        }
    }
    for document in documents.iter().filter(|document| plan.used.contains(&document.name)) {
        let default_scopes = scoped.get(&document.name).map(Vec::as_slice).unwrap_or_default();
        app.library_classes.extend(match relations.is_inside(&document.name) {
            true => class_of_inside(document),
            false => class(document, default_scopes, plan.included.of.contains(&document.name)),
        });
        changed = true;
    }
    changed
}

/// The first analysis wrote what it found in the signatures, where a criteria was a relation.
fn retype(app: &mut App, documents: &Documents, plan: &Plan) {
    fn held(ty: &Ty, documents: &Documents, criteria: bool) -> Ty {
        match ty {
            Ty::Relation { of } if documents.iter().any(|document| &document.name == of) => match criteria {
                true => Ty::Class { id: class_name(of), args: vec![].into() },
                false => Ty::Array { elem: Ty::Class { id: of.clone(), args: vec![].into() }.into() },
            },
            Ty::Union { variants } => {
                let mut kept: Vec<Ty> = Vec::new();
                for variant in variants.iter().map(|ty| held(ty, documents, criteria)) {
                    if !kept.contains(&variant) {
                        kept.push(variant);
                    }
                }
                if kept.len() == 1 { kept.remove(0) } else { Ty::Union { variants: kept.into() } }
            }
            _ => ty.clone(),
        }
    }
    let retyped = |method: &mut MethodDef| {
        let Some(Ty::Fn(signature)) = &mut method.signature else { return };
        let params = signature.params.iter().enumerate().map(|(i, param)| {
            crate::ty::Param { ty: held(&param.ty, documents, plan.takes(&method.name, i)).into(), ..param.clone() }
        });
        signature.params = params.collect::<Vec<_>>().into();
        signature.ret = held(&signature.ret, documents, plan.criteria.contains(&Holder::Answer(method.name.clone()))).into();
    };
    app.library_classes.iter_mut().flat_map(|class| class.methods_mut()).for_each(retyped);
    app.test_modules.iter_mut().flat_map(|module| &mut module.helpers).for_each(retyped);
}

fn method_of(scope: &Scope, class: &ClassId) -> MethodDef {
    let mut params = vec![Param::positional(Symbol::from(CURRENT))];
    params.extend(scope.params.iter().cloned());
    let criteria = || Ty::Class { id: class_name(class), args: vec![].into() };
    let mut signature = crate::ty::FnTy { params: Vec::new().into(), block: None, ret: criteria().into(), effects: Default::default() };
    let typed = params.iter().enumerate().map(|(i, param)| {
        let ty = if i == 0 { criteria() } else { Ty::Untyped };
        crate::ty::Param { name: param.name.clone(), ty: ty.into(), kind: param.ty_kind() }
    });
    signature.params = typed.collect::<Vec<_>>().into();
    MethodDef {
        name: scope.name.clone(),
        receiver: MethodReceiver::Class,
        visibility: crate::dialect::MethodVisibility::Public,
        params,
        unsupported_formals: None,
        has_anonymous_block: false,
        block_param: None,
        name_span: scope.body.span,
        body: scope.body.clone(),
        signature: Some(Ty::Fn(Box::new(signature))),
        effects: Default::default(),
        enclosing_class: Some(class.0.clone()),
        kind: crate::dialect::AccessorKind::Method,
        is_async: false,
        mutates_self: false,
    }
}

/// The class of one document's criteria. None of its methods has the name of an ActiveRecord link, which the passes for
/// relations know by the name alone.
fn class(document: &Document, default_scopes: &[Symbol], includes: bool) -> Option<LibraryClass> {
    let model = document.name.0.as_str();
    let name = class_name(&document.name);
    let class = name.0.as_str();
    let collection = document.table.name.as_str();
    let mut src = String::new();
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
    // What `includes` names goes along, where the app calls it on one of these.
    let (given, kept, none) = if includes { (", included", ", @included", ", []") } else { ("", "", "") };
    line!("class {class}");
    line!("def initialize(filter, order, skipped, limited, defaults{given})\n@filter = filter\n@order = order\n@skipped = skipped\n@limited = limited\n@defaults = defaults");
    line!("{}end", if includes { "@included = included\n" } else { "" });
    let all = default_scopes.iter().fold(format!("{class}.new({{}}, {{}}, 0, 0, []{none})"), |on, scope| format!("{model}.{scope}({on})"));
    line!("def self.all\n{all}{}\nend", if default_scopes.is_empty() { "" } else { ".as_default" });
    // For the relations (`lower::document_relations`): one the server has, in no order, and those that are not of `ids`.
    line!("def one\n{model}.{QUERY_FIRST}(@filter, @order, @skipped)\nend");
    line!("def except(ids)\n{class}.new(MongoidCriteria.except(@filter, ids), @order, @skipped, @limited, @defaults{kept})\nend");
    line!("def as_default\n{class}.new(@filter, @order, @skipped, @limited, @filter.keys{kept})\nend");
    line!("def narrow(conditions)\n{class}.new(MongoidCriteria.narrowed(@filter, conditions, @defaults), @order, @skipped, @limited, MongoidCriteria.left(@defaults, conditions){kept})\nend");
    line!("def matching(conditions)\nnarrow(MongoidCriteria.conditions(conditions, {class}.fields))\nend");
    src.push_str(&fields(document));
    line!("def sorted(more)\n{class}.new(@filter, MongoidCriteria.sorted(@order, more), @skipped, @limited, @defaults{kept})\nend");
    line!("def at_most(count)\n{class}.new(@filter, @order, @skipped, MongoidCriteria.number(count, @limited), @defaults{kept})\nend");
    line!("def skip(count)\n{class}.new(@filter, @order, MongoidCriteria.number(count, @skipped), @limited, @defaults{kept})\nend");
    let all = |found: String| if includes { format!("loaded({found})") } else { found };
    let one = |found: String, missing: &str| match includes {
        true => format!("found = {found}\n{model}.__include_all([found], @included){missing}\nfound"),
        false => found,
    };
    let none_found = " unless found.nil?";
    if includes {
        line!("def including(paths)\n{class}.new(@filter, @order, @skipped, @limited, @defaults, MongoidCriteria.joined(@included, paths))\nend");
        line!("def loaded(documents)\n{model}.__include_all(documents, @included)\ndocuments\nend");
    }
    line!("def to_a\n{}\nend", all(format!("{model}.{QUERY}(@filter, @order, @skipped, @limited)")));
    line!("def first\n{}\nend", one(format!("{model}.{QUERY_FIRST}(@filter, MongoidCriteria.keyed(@order), @skipped)"), none_found));
    line!("def last\n{}\nend", one(format!("{model}.{QUERY_FIRST}(@filter, MongoidCriteria.backward(@order), @skipped)"), none_found));
    line!("def first_of(count)\n{}\nend", all(format!("{model}.{QUERY}(@filter, MongoidCriteria.keyed(@order), @skipped, MongoidCriteria.number(count, 0))")));
    line!("def last_of(count)\n{}\nend", all(format!("{model}.{QUERY}(@filter, MongoidCriteria.backward(@order), @skipped, MongoidCriteria.number(count, 0)).reverse")));
    // `find` and `find_by` add to the filter they are given.
    line!("def find(id)\n{}\nend", one(format!("{model}.{QUERY_FIND}(MongoidCriteria.copied(@filter), @order, @skipped, @limited, id)"), ""));
    line!("def find_by(asked)\n{}\nend", one(format!("{model}.{QUERY_BY}(MongoidCriteria.without(@filter, @defaults, asked), @order, @skipped, @limited, asked)"), ""));
    line!("def count\nMongoidQuery.count({collection:?}, @filter)\nend");
    line!("def exists?\nMongoidQuery.exists?({collection:?}, @filter, @order, @skipped)\nend");
    line!("def empty?\n!exists?\nend");
    line!("def id?(id)\nMongoidQuery.id_exists?({collection:?}, MongoidCriteria.copied(@filter), @order, @skipped, id)\nend");
    line!("def values(field, type)\nMongoidQuery.pluck({collection:?}, field, type, @filter, @order, @skipped, @limited)\nend");
    line!("def pluck_rows(fields, types)\nMongoidQuery.pluck_rows({collection:?}, fields, types, @filter, @order, @skipped, @limited)\nend");
    line!("def distinct_values(field, type)\nMongoidQuery.distinct({collection:?}, field, type, @filter)\nend\nend");

    made(document, &src)
}

/// What `where` of a Hash given at run time knows of the fields.
fn fields(document: &Document) -> String {
    let mut src = String::new();
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
    line!("def self.fields\n{{");
    for column in &document.table.columns {
        let stored = column.name_in_database().as_str();
        let cast = super::arel::document_visitor::caster(document.field_type(column));
        line!("{stored:?} => [{stored:?}, {cast:?}],");
        if column.name.as_str() != stored {
            line!("{:?} => [{stored:?}, {cast:?}],", column.name.as_str());
        }
    }
    for (owner, key) in &document.owners {
        line!("{:?} => [{:?}, \"id\"],", owner.as_str(), key.as_str());
    }
    line!("}}\nend");
    src
}

/// The criteria of a document that is inside others: it searches the Array it was made of, as Mongoid does, when it is first
/// used, and keeps what it found. `tests/mongoid_oracle/embedded_query.expected` records which of its answers the skip and the
/// limit are for. A limit below 0 is none.
fn class_of_inside(document: &Document) -> Option<LibraryClass> {
    let model = document.name.0.as_str();
    let name = class_name(&document.name);
    let class = name.0.as_str();
    let mut src = String::new();
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
    line!("class {class}\ndef initialize(documents, filter, order, skipped, limited, defaults)\n@documents = documents\n@filter = filter\n@order = order");
    line!("@skipped = skipped\n@limited = limited\n@defaults = defaults\n@matched = []\n@asked = false\nend");
    // Nothing is asked of the class itself, which is refused.
    line!("def self.all\n{class}.new([], {{}}, {{}}, 0, -1, [])\nend");
    src.push_str(&fields(document));
    line!("def self.conditions(conditions)\nMongoidCriteria.conditions(conditions, {class}.fields)\nend");
    line!("def as_default\n{class}.new(@documents, @filter, @order, @skipped, @limited, @filter.keys)\nend");
    line!("def narrow(conditions)\n{class}.new(@documents, MongoidCriteria.narrowed(@filter, conditions, @defaults), @order, @skipped, @limited, MongoidCriteria.left(@defaults, conditions))\nend");
    line!("def matching(conditions)\nnarrow({class}.conditions(conditions))\nend");
    line!("def sorted(more)\n{class}.new(@documents, @filter, MongoidCriteria.sorted(@order, more), @skipped, @limited, @defaults)\nend");
    line!("def at_most(count)\n{class}.new(@documents, @filter, @order, @skipped, MongoidCriteria.number(count, @limited), @defaults)\nend");
    line!("def skip(count)\n{class}.new(@documents, @filter, @order, MongoidCriteria.number(count, @skipped), @limited, @defaults)\nend");
    line!("def matched\nunless @asked\nfound = @documents.select {{ |document| MongoidSearch.match?(document.{ENCODE}, @filter) }}\n@matched = @order.empty? ? found : in_order(found)\n@asked = true\nend\n@matched\nend");
    line!("def in_order(documents)\nplaces = MongoidSearch.places(documents.map {{ |document| document.{ENCODE} }}, @order)\nplaces.map {{ |place| documents.fetch(place) }}\nend");
    line!("def to_a\nfound = matched.drop(@skipped)\n@limited < 0 ? found : found.first(@limited)\nend");
    line!("def count\nto_a.length\nend\ndef exists?\n!to_a.empty?\nend\ndef empty?\nto_a.empty?\nend");
    line!("def size\nmatched.length\nend\ndef first\nmatched.first\nend\ndef last\nmatched.last\nend");
    line!("def first_of(count)\nmatched.first(MongoidCriteria.number(count, 0))\nend\ndef last_of(count)\nmatched.last(MongoidCriteria.number(count, 0))\nend");
    line!("def id?(id)\nreturn false if id.nil? || id == false\nto_a.any? {{ |document| MongoidCodec.same?(document.id, MongoidQuery.id(id)) }}\nend");
    line!("def find(id)\nraise Mongoid::Errors::InvalidFind.new if id.nil?\nMongoidDocument.refuse(\"find with several ids\") if id.is_a?(Array)\nMongoidDocument.refuse(\"find with a Hash\") if id.is_a?(Hash)");
    line!("matched.each {{ |document| return document if document.id.to_s == id.to_s }}\nraise Mongoid::Errors::DocumentNotFound.new({model:?}, id.to_s)\nend");
    line!("def find_by(asked)\nfilter = MongoidSearch.asked(MongoidCriteria.without(@filter, @defaults, asked), asked)");
    line!("{class}.new(@documents, filter, @order, @skipped, @limited, []).matched.each {{ |document| return document }}\nraise MongoidQuery.none_found({model:?}, asked)\nend");
    line!("def values(field, type)\nmatched.map {{ |document| MongoidQuery.read(type, document.{ENCODE}[field]) }}\nend");
    line!("def distinct_values(field, type)\nvalues(field, type).uniq\nend");
    line!("def pluck_rows(fields, types)\nmatched.map do |document|\nheld = document.{ENCODE}\nrow = []\nfields.each_with_index {{ |field, i| row.push(MongoidQuery.read(types[i].to_s, held[field])) }}\nrow\nend\nend");
    line!("def delete_all\ngone = to_a\ngone.first(1).each {{ |document| document.__pull_all(gone.map {{ |one| one.{ENCODE} }}) }}");
    line!("gone.each do |document|\ndocument.__leave_owner\ndocument.__unseat\ndocument.__note_gone\nend\ngone.length\nend");
    line!("def destroy_all\ngone = to_a\ngone.each {{ |document| document.destroy }}\ngone.length\nend\nend");
    made(document, &src)
}

fn made(document: &Document, src: &str) -> Option<LibraryClass> {
    let model = document.name.0.as_str();
    let name = class_name(&document.name);
    let class = name.0.as_str();
    let file = format!("app/models/{}.rb", class.split("::").map(crate::naming::underscore).collect::<Vec<_>>().join("/"));
    let (parsed, diags) = crate::ingest::prism::scope(|| crate::ingest::ingest_library_classes(src.as_bytes(), &file));
    let mut made = match parsed {
        Ok(classes) if diags.is_empty() => classes.into_iter().next()?,
        Ok(_) => {
            crate::ingest::survey::record_synthesis_failure(&file, &format!("the criteria of `{model}`"), &diags);
            return None;
        }
        Err(err) => {
            crate::ingest::survey::record(&err);
            return None;
        }
    };
    for method in made.methods_mut() {
        method.signature = Some(signature(document, method.name.as_str(), &method.params));
        method.name_span = Span::synthetic();
        generated(&mut method.body);
    }
    made.name = name;
    Some(made)
}

/// The source has none of it: not its constants, and nothing at its places.
pub(super) fn generated(expr: &mut Expr) {
    expr.span = Span::synthetic();
    if matches!(&*expr.node, ExprNode::Const { .. }) {
        expr.decisions |= crate::expr::GENERATED_CONST_REF;
    }
    expr.node.for_each_child_mut(&mut generated);
}

/// What `MongoidCriteria` answers, for the analyzer.
pub(crate) fn runtime() -> ClassInfo {
    let hash = || Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() };
    let mut info = ClassInfo::default();
    for (method, answer) in [
        ("copied", hash()),
        ("narrowed", hash()),
        ("conditions", hash()),
        ("without", hash()),
        ("sorted", hash()),
        ("keyed", hash()),
        ("backward", hash()),
        ("except", hash()),
        ("left", Ty::Array { elem: Ty::Str.into() }),
        ("joined", Ty::Array { elem: Ty::Str.into() }),
        ("heads", Ty::Array { elem: Ty::Str.into() }),
        ("under", Ty::Array { elem: Ty::Str.into() }),
        ("keys", Ty::Array { elem: Ty::Untyped.into() }),
        ("number", Ty::Int),
    ] {
        info.class_methods.insert(Symbol::from(method), answer);
    }
    info
}

/// What `MongoidSearch` answers, for the analyzer.
pub(crate) fn search() -> (ClassId, ClassInfo) {
    let mut info = ClassInfo::default();
    for (method, answer) in [
        ("match?", Ty::Bool),
        ("places", Ty::Array { elem: Ty::Int.into() }),
        ("asked", Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() }),
    ] {
        info.class_methods.insert(Symbol::from(method), answer);
    }
    (ClassId(Symbol::from("MongoidSearch")), info)
}

fn signature(document: &Document, method: &str, params: &[Param]) -> Ty {
    let class = |id: ClassId| Ty::Class { id, args: vec![].into() };
    let list = |elem: Ty| Ty::Array { elem: elem.into() };
    let hash = |value: Ty| Ty::Hash { key: Ty::Str.into(), value: value.into() };
    let one = || class(document.name.clone());
    let typed = |param: &Param| {
        let ty = match param.name.as_str() {
            "filter" | "order" | "more" => hash(Ty::Untyped),
            "conditions" if method == "narrow" => hash(Ty::Untyped),
            "skipped" | "limited" => Ty::Int,
            "defaults" | "fields" | "types" | "included" | "paths" => list(Ty::Str),
            "documents" => list(one()),
            "ids" => list(Ty::Untyped),
            "asked" => list(list(Ty::Untyped)),
            "field" | "type" => Ty::Str,
            _ => Ty::Untyped,
        };
        (param.name.clone(), ty)
    };
    let answer = match method {
        "initialize" => Ty::Nil,
        "fields" => hash(list(Ty::Str)),
        "to_a" | "first_of" | "last_of" | "loaded" | "matched" | "in_order" => list(one()),
        "first" | "last" | "one" => Ty::Union { variants: vec![one(), Ty::Nil].into() },
        "find" | "find_by" => one(),
        "count" | "size" | "delete_all" | "destroy_all" => Ty::Int,
        "conditions" => hash(Ty::Untyped),
        "exists?" | "empty?" | "id?" => Ty::Bool,
        "values" | "distinct_values" => list(Ty::Untyped),
        "pluck_rows" => list(list(Ty::Untyped)),
        _ => class(class_name(&document.name)),
    };
    fn_sig(params.iter().map(typed).collect(), answer)
}

/// A document whose criteria would have the name of a class of the app's.
pub(super) fn taken(app: &App, documents: &[&Model], out: &mut Vec<Diagnostic>) {
    for model in documents {
        let name = class_name(&model.name);
        let own = app.models.iter().any(|m| m.name == name)
            || app.library_classes.iter().any(|class| class.name == name && !class.methods().any(|m| m.name.as_str() == "as_default"));
        if own {
            let detail = format!("`{}`: the queries of {} have a class of that name", name.0, model.name.0);
            out.push(Diagnostic::unsupported(model.span, None, "Mongoid", detail));
        }
    }
}

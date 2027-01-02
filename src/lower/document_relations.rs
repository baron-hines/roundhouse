//! A document's relations, on the targets that run its queries: each
//! `belongs_to`, `has_one` and `has_many` becomes ordinary methods of its
//! model, before the app is typed again, and no ActiveRecord lowering sees
//! the association.
//!
//! Each loads by a query of its own, never a join, and only when it is
//! asked for. What is loaded is kept until `reload`, and a `belongs_to`'s
//! until its key changes. What each sends, and when, is Mongoid 9.1.1's, as
//! `tests/mongoid_oracle/referenced.expected` records.
//!
//! A `has_many` answers a class made for it, `TrainCars` for the `cars` of a
//! `Train`, with the documents it has loaded and those added since. A call
//! of [`on_list`] is that class's. `lower::document_criteria` asks the
//! server for a query on it, and anything else of the Array of its documents.

use std::fmt::Write;

use crate::analyze::ClassInfo;
use crate::app::App;
use crate::dialect::{Association, Dependent, Embedding, LibraryClass, MethodDef, Model, ModelBodyItem, Param, Validation, ValidationRule};
use crate::det::HashSet;
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::{ClassId, Symbol};
use crate::lower::model_to_library::fn_sig;
use crate::schema::{Column, Table};
use crate::span::Span;
use crate::ty::{FnTy, ParamKind, Ty};

use super::arel::build::column_name_arg;
use super::arel::document_visitor::{constant, send};
use super::document_accessors::{ivar, parse};
use super::document_criteria::{class_name, generated};
use super::document_embedded::{self, Embedded};

/// What the relations' methods ask of the document runtime, for the analyzer.
pub(crate) fn runtime() -> Vec<(ClassId, ClassInfo)> {
    let module = |name: &str, methods: Vec<(&str, Ty)>| {
        let mut info = ClassInfo::default();
        info.class_methods.extend(methods.into_iter().map(|(method, answer)| (Symbol::from(method), answer)));
        (ClassId(Symbol::from(name)), info)
    };
    vec![module("MongoidCodec", vec![("same?", Ty::Bool), ("plain", Ty::Untyped)]), module("MongoidDocument", vec![("refuse", Ty::Nil)])]
}

/// The criteria of a has_many's documents.
pub(super) const CRITERIA: &str = "of_owner";

/// What changes the documents of a has_many, and would change an Array of them alone.
pub(super) const CHANGES: &[&str] = &["<<", "append", "build", "clear", "concat", "create", "create!", "delete", "delete_if", "new", "push"];

enum Kind {
    BelongsTo { required: bool },
    HasOne,
    HasMany,
}

struct Related {
    owner: ClassId,
    name: Symbol,
    kind: Kind,
    target: ClassId,
    /// The field that holds the key, of the owner's for a belongs_to and of the target's otherwise.
    key: Column,
    /// Where the target's documents are.
    collection: String,
    /// The other side, where the target declares it.
    inverse: Option<(Symbol, bool)>,
    /// What the owner's `destroy` does to the target, and what leaving the relation does.
    dependent: Dependent,
    /// Whether the target has dependents of its own, which a `delete_all` then deletes it for by itself.
    target_has_dependents: bool,
}

fn dependent(assoc: &Association) -> Dependent {
    match assoc {
        Association::HasMany { dependent, .. } | Association::HasOne { dependent, .. } => dependent.clone(),
        _ => Dependent::None,
    }
}

/// The relations the app's documents have, without those that are refused.
pub(super) struct Relations {
    all: Vec<Related>,
    embedded: Vec<Embedded>,
}

fn key_of(assoc: &Association) -> Option<(&ClassId, &Symbol)> {
    match assoc {
        Association::BelongsTo { target, foreign_key, .. }
        | Association::HasMany { target, foreign_key, .. }
        | Association::HasOne { target, foreign_key, .. } => Some((target, foreign_key)),
        Association::HasAndBelongsToMany { .. } | Association::Embedded { .. } => None,
    }
}

/// The relations the app's `includes` name.
#[derive(Clone, Debug, Default)]
pub(super) struct Included {
    /// `trains` and `trains.cars`, each after what it is of.
    pub(super) paths: Vec<String>,
    /// The documents it is called on.
    pub(super) of: HashSet<ClassId>,
    /// Each relation, by its owner and its name.
    relations: HashSet<(ClassId, Symbol)>,
}

impl Included {
    pub(super) fn extend(&mut self, more: Self) {
        self.of.extend(more.of);
        self.relations.extend(more.relations);
    }

    pub(super) fn len(&self) -> usize {
        self.of.len() + self.relations.len()
    }

    fn has(&self, related: &Related) -> bool {
        self.relations.contains(&(related.owner.clone(), related.name.clone()))
    }
}

impl Relations {
    pub(super) fn of(app: &App) -> Self {
        let documents = || app.models.iter().filter(|m| !m.storage.is_relational());
        let table = |id: &ClassId| documents().find(|m| &m.name == id).and_then(|m| app.schema.tables.get(&m.table.0));
        let supported = |model: &Model, assoc: &Association| super::documents::relation_gap(app, model, assoc).is_none();
        let mut all = Vec::new();
        for model in documents() {
            for assoc in model.associations().filter(|assoc| supported(model, assoc)) {
                let Some((target, foreign_key)) = key_of(assoc) else { continue };
                let (kind, holder) = match assoc {
                    Association::BelongsTo { optional, .. } => (Kind::BelongsTo { required: !optional }, &model.name),
                    Association::HasOne { .. } => (Kind::HasOne, target),
                    _ => (Kind::HasMany, target),
                };
                let (Some(other), Some(holder)) = (table(target), table(holder)) else { continue };
                let Some(key) = holder.columns.iter().find(|c| &c.name == foreign_key).cloned() else { continue };
                let Some(target_model) = documents().find(|m| &m.name == target) else { continue };
                let belongs = matches!(assoc, Association::BelongsTo { .. });
                let inverse = target_model.associations().find(|a| {
                    matches!(a, Association::BelongsTo { .. }) != belongs
                        && key_of(a) == Some((&model.name, foreign_key))
                        && supported(target_model, a)
                });
                all.push(Related {
                    owner: model.name.clone(),
                    name: assoc.name().clone(),
                    kind,
                    target: target.clone(),
                    key,
                    collection: other.name.to_string(),
                    inverse: inverse.map(|a| (a.name().clone(), matches!(a, Association::HasMany { .. }))),
                    dependent: dependent(assoc),
                    target_has_dependents: target_model.associations().any(|a| dependent(a) != Dependent::None),
                });
            }
        }
        Self { all, embedded: document_embedded::of(app) }
    }

    /// The documents that are looked for.
    pub(super) fn targets(&self) -> impl Iterator<Item = ClassId> + '_ {
        let inside = self.embedded.iter().filter(|e| e.is_list()).map(|e| e.target.clone());
        self.all.iter().map(|related| related.target.clone()).chain(inside)
    }

    /// What the has_many `name` of `owner` has documents of.
    pub(super) fn list(&self, owner: &ClassId, name: &Symbol) -> Option<&ClassId> {
        self.all.iter().find(|r| matches!(r.kind, Kind::HasMany) && &r.owner == owner && &r.name == name).map(|r| &r.target)
            .or_else(|| self.embedded.iter().find(|e| e.is_list() && &e.owner == owner && &e.name == name).map(|e| &e.target))
    }

    /// Whether `name` of `owner` reads what is embedded in it, or what it is embedded in.
    pub(super) fn embeds(&self, owner: &ClassId, name: &Symbol) -> bool {
        self.embedded.iter().any(|e| &e.owner == owner && &e.name == name)
    }

    /// Why `name`, a writer or a maker of what is embedded in `owner` or has it inside, can't be called.
    pub(super) fn unwritten(&self, owner: &ClassId, name: &str) -> Option<String> {
        self.embedded.iter().filter(|e| &e.owner == owner).find_map(|e| e.unwritten(name))
    }

    /// Whether `class` is kept inside another document.
    pub(super) fn is_inside(&self, class: &ClassId) -> bool {
        self.embedded.iter().any(|e| e.is_inside() && &e.owner == class)
    }

    /// Whether `name` of `owner` reads a relation.
    pub(super) fn reads(&self, owner: &ClassId, name: &Symbol) -> bool {
        self.all.iter().any(|r| &r.owner == owner && &r.name == name) || self.embeds(owner, name)
    }

    /// What the arguments of an `includes` of `owner`'s documents name, or why that isn't known.
    pub(super) fn included(&self, owner: &ClassId, args: &[Expr]) -> Result<Included, String> {
        let mut found = Included::default();
        found.of.insert(owner.clone());
        args.iter().try_for_each(|arg| self.include(owner, "", arg, &mut found))?;
        Ok(found)
    }

    fn include(&self, owner: &ClassId, under: &str, named: &Expr, found: &mut Included) -> Result<(), String> {
        let name = match &*named.node {
            ExprNode::Lit { value: Literal::Sym { value } } => value.clone(),
            ExprNode::Lit { value: Literal::Str { value } } => Symbol::from(value.as_str()),
            ExprNode::Array { elements, .. } => return elements.iter().try_for_each(|one| self.include(owner, under, one, found)),
            ExprNode::Hash { entries, .. } => {
                return entries.iter().try_for_each(|(name, nested)| {
                    self.include(owner, under, name, found)?;
                    let related = column_name_arg(name).and_then(|name| self.all.iter().find(|r| &r.owner == owner && r.name == name));
                    let Some(related) = related else { return Err("names relations that are not written out".to_string()) };
                    self.include(&related.target, &format!("{under}{}.", related.name), nested, found)
                });
            }
            _ => return Err("names relations that are not written out".to_string()),
        };
        if !self.reads(owner, &name) || self.embeds(owner, &name) {
            return Err(format!("names `{name}`, which is no relation of {} that is modeled", owner.0));
        }
        found.relations.insert((owner.clone(), name.clone()));
        let path = format!("{under}{name}");
        if !found.paths.contains(&path) {
            found.paths.push(path);
        }
        Ok(())
    }

    /// The class methods that load what an `includes` names of documents of `owner`'s.
    fn includers(&self, owner: &ClassId, included: &Included) -> Vec<ModelBodyItem> {
        let own: Vec<&Related> = self.all.iter().filter(|r| &r.owner == owner && included.has(r)).collect();
        if own.is_empty() {
            return Vec::new();
        }
        let mut src = String::from("class Document\n");
        own.iter().for_each(|related| related.includer(&mut src));
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        // One query for each, and then those of what they found.
        line!("def self.__include_all(documents, paths)\nnames = MongoidCriteria.heads(paths)\nnames.each do |name|");
        for related in &own {
            line!("__include_{0}(documents) if name == {1:?}", related.name, related.name.as_str());
        }
        line!("end");
        for related in own.iter().filter(|r| self.all.iter().any(|next| next.owner == r.target && included.has(next))) {
            let (name, target) = (related.name.as_str(), &related.target.0);
            line!("within = MongoidCriteria.under(paths, {name:?})\nunless within.empty?");
            match related.kind {
                Kind::HasMany => line!("{target}.__include_all(documents.flat_map {{ |document| document.{name}.to_a }}, within)"),
                _ => line!("{target}.__include_all(documents.map {{ |document| document.{name} }}.compact, within)"),
            }
            line!("end");
        }
        line!("nil\nend\nend");
        let mut made = methods(&src, owner, &|_, _, _| Ty::Nil);
        for item in &mut made {
            if let ModelBodyItem::Method { method, .. } = item {
                let typed = |param: &str| Ty::Array { elem: if param == "paths" { Ty::Str } else { class(owner) }.into() };
                method.signature = Some(signed(&method.params, typed, Ty::Nil));
            }
        }
        made
    }

    /// Puts the methods in the place of the associations, and says whether there is one.
    pub(super) fn declare(&self, app: &mut App, included: &Included) -> bool {
        for model in app.models.iter_mut().filter(|m| !m.storage.is_relational()) {
            let own: Vec<&Related> = self.all.iter().filter(|r| r.owner == model.name).collect();
            if own.is_empty() {
                continue;
            }
            let mut body = Vec::with_capacity(model.body.len());
            for item in std::mem::take(&mut model.body) {
                let related = match &item {
                    ModelBodyItem::Association { assoc, .. } => own.iter().find(|r| &r.name == assoc.name()),
                    _ => None,
                };
                match related {
                    Some(related) => {
                        let items = related.items();
                        // What the app happens to pass says nothing of what one takes: `train.engine = nil` may be all it does.
                        let declared = app.rbs_signatures.entry(model.name.clone()).or_default();
                        declared.extend(items.iter().filter_map(|item| match item {
                            ModelBodyItem::Method { method, .. } => Some((method.name.clone(), method.signature.clone()?)),
                            _ => None,
                        }));
                        body.extend(items);
                    }
                    None => body.push(item),
                }
            }
            body.extend(methods(&shared(&own), &model.name, &|_, name, _| match name {
                "__save_given" | "__forget_relations" => Ty::Nil,
                "__release_dependents" => Ty::Bool,
                _ => Ty::Untyped,
            }));
            body.extend(self.includers(&model.name, included));
            model.body = body;
        }
        app.library_classes.extend(self.all.iter().filter(|r| matches!(r.kind, Kind::HasMany)).filter_map(|r| r.list_class(included.has(r))));
        document_embedded::declare(&self.embedded, app);
        !self.all.is_empty() || !self.embedded.is_empty()
    }
}

/// Each belongs_to of a model's by its name, and the name its key is stored by.
pub(crate) fn owners(model: &Model, table: &Table) -> Vec<(Symbol, Symbol)> {
    let key = |assoc: &Association| match assoc {
        Association::BelongsTo { name, foreign_key, .. } => {
            let column = table.columns.iter().find(|c| &c.name == foreign_key)?;
            Some((name.clone(), column.name_in_database().clone()))
        }
        _ => None,
    };
    model.associations().filter_map(key).collect()
}

/// The names a relation gives its model methods by.
fn names(assoc: &Association) -> Vec<String> {
    let name = assoc.name().as_str();
    let mut names = vec![name.to_string(), format!("{name}="), format!("{name}?"), format!("has_{name}?")];
    match assoc {
        Association::HasMany { .. } | Association::HasAndBelongsToMany { .. } => {
            let ids = ids_name(name);
            names.extend([format!("{ids}="), ids]);
        }
        _ => names.extend([format!("build_{name}"), format!("create_{name}")]),
    }
    names
}

fn ids_name(name: &str) -> String {
    format!("{}_ids", crate::naming::singularize(name))
}

/// What of the app's has the name of something the relation makes.
pub(super) fn taken(app: &App, model: &Model, assoc: &Association) -> Option<String> {
    let names = names(assoc);
    let own = model.body.iter().find_map(|item| match item {
        ModelBodyItem::Method { method, .. } if names.iter().any(|name| name == method.name.as_str()) => Some(&method.name),
        _ => None,
    });
    if let Some(own) = own {
        return Some(format!("the class has a method `{own}` of its own"));
    }
    if matches!(assoc, Association::HasMany { .. } | Association::Embedded { how: Embedding::Many, .. }) {
        let list = list_name(&model.name, assoc.name());
        if app.models.iter().any(|m| m.name == list)
            || app.library_classes.iter().any(|class| class.name == list && !class.methods().any(|m| matches!(m.name.as_str(), CRITERIA | document_embedded::HOLD)))
        {
            return Some(format!("its documents have a class named {}, which is the app's", list.0));
        }
    }
    None
}

/// The class of a has_many's documents.
pub(super) fn list_name(owner: &ClassId, name: &Symbol) -> ClassId {
    ClassId(Symbol::from(format!("{}{}", owner.0, crate::naming::camelize(name.as_str()))))
}

/// What the class of a has_many does itself, `expr` being a call on one of `target`'s. None for what is asked of the Array
/// or of the server, and an error for what is not modeled.
pub(super) fn on_list(expr: &Expr, target: &ClassId) -> Result<Option<Expr>, String> {
    let ExprNode::Send { recv: Some(recv), method, args, block, .. } = &*expr.node else { return Ok(None) };
    let (at, name) = (expr.span, method.as_str());
    let call = |method: &str, args: Vec<Expr>| Ok(Some(send(at, Some(recv.clone()), method, args)));
    let built = |method: &str| {
        if block.is_some() {
            return Err(format!("the block of `{name}` is not modeled"));
        }
        match args.as_slice() {
            [] => {}
            [given] if !matches!(&*given.node, ExprNode::Array { .. }) && !matches!(given.ty, Some(Ty::Array { .. })) => {}
            _ => return Err(format!("`{name}` is modeled for the attributes of one document")),
        }
        let class = constant(at, target.0.as_str().split("::").map(Symbol::from).collect());
        call(method, vec![send(at, Some(class), "new", args.clone())])
    };
    match (name, args.as_slice(), block) {
        ("build" | "new", ..) => built("add_built"),
        ("create", ..) => built("save_built"),
        ("create!", ..) => built("save_built!"),
        ("size" | "length", [], None) => call("size", Vec::new()),
        ("count" | "exists?" | "first" | "last", [], None) => call(name, Vec::new()),
        ("empty?" | "blank?" | "none?", [], None) => call("empty?", Vec::new()),
        ("any?" | "present?", [], None) => call("any?", Vec::new()),
        ("find", [id], None) if !matches!(&*id.node, ExprNode::Hash { .. } | ExprNode::Array { .. }) => call("find", vec![id.clone()]),
        ("<<" | "push" | "concat" | "append", [given], None) => match &given.ty {
            _ if matches!(&*given.node, ExprNode::Array { .. }) => call("add_all", vec![given.clone()]),
            Some(Ty::Array { .. } | Ty::Relation { .. }) => call("add_all", vec![given.clone()]),
            Some(Ty::Class { .. } | Ty::Union { .. }) => call("<<", vec![given.clone()]),
            _ => Err(format!("what `{name}` adds is not known to be a document or a list of them")),
        },
        ("push" | "append", [_, _, ..], None) => {
            let list = Expr::new(at, ExprNode::Array { elements: args.clone(), style: Default::default() });
            call("add_all", vec![list])
        }
        ("include?" | "member?", [document], None) => call("include?", vec![document.clone()]),
        ("delete", [document], None) => call("remove", vec![document.clone()]),
        ("delete_all", [], None) => call("remove_all", Vec::new()),
        ("destroy_all", [], None) => call("destroy_each", Vec::new()),
        ("clear", [], None) => call("remove_keys", Vec::new()),
        ("+" | "-" | "&" | "|" | "delete_if", ..) => Err(format!("`{name}` of its documents is not modeled")),
        // A query (`document_criteria`), which says what it can't load.
        ("includes", [_, ..], None) => Ok(None),
        _ if super::document_queries::unmodeled(name, block.is_some()) => Err(format!("`{name}` of its documents is not modeled")),
        _ => Ok(None),
    }
}

/// The model's own of those the runtime calls.
fn shared(own: &[&Related]) -> String {
    let mut src = String::from("class Document\ndef __save_given\n");
    for related in own.iter().filter(|r| matches!(r.kind, Kind::HasMany)) {
        writeln!(src, "{0} = {1}\n{0}.save_added unless {0}.nil?", related.name, related.held()).expect("write to a String");
    }
    src.push_str("nil\nend\ndef __forget_relations\n");
    for related in own {
        let held = related.held();
        writeln!(src, "{held} = nil").expect("write to a String");
        if !matches!(related.kind, Kind::HasMany) {
            writeln!(src, "{held}_read = false").expect("write to a String");
        }
    }
    src.push_str("nil\nend\n");
    // In the order they are declared in; one that refuses leaves what went before it.
    if own.iter().any(|r| r.dependent != Dependent::None) {
        src.push_str("def __release_dependents\n");
        own.iter().for_each(|related| related.release(&mut src));
        src.push_str("true\nend\n");
    }
    src.push_str("end\n");
    src
}

/// The methods `src` declares, for `owner`. `answers` has what each answers, by its name and its parameters.
pub(super) fn methods(src: &str, owner: &ClassId, answers: &dyn Fn(&MethodDef, &str, &[Param]) -> Ty) -> Vec<ModelBodyItem> {
    let made = parse(src, "<document_relations>", &format!("the relations of `{}`", owner.0));
    let item = |mut method: MethodDef| {
        let name = method.name.as_str().to_string();
        let answer = answers(&method, &name, &method.params);
        method.signature = Some(fn_sig(Vec::new(), answer));
        finish(&mut method, owner);
        ModelBodyItem::Method { method, leading_comments: Vec::new(), leading_blank_line: false }
    };
    made.into_iter().map(item).collect()
}

pub(super) fn finish(method: &mut MethodDef, owner: &ClassId) {
    method.enclosing_class = Some(owner.0.clone());
    method.name_span = Span::synthetic();
    generated(&mut method.body);
}

pub(super) fn class(id: &ClassId) -> Ty {
    Ty::Class { id: id.clone(), args: vec![].into() }
}

pub(super) fn or_nil(ty: Ty) -> Ty {
    Ty::Union { variants: vec![ty, Ty::Nil].into() }
}

pub(super) fn signed(params: &[Param], typed: impl Fn(&str) -> Ty, answer: Ty) -> Ty {
    let params = params.iter().map(|param| crate::ty::Param {
        name: param.name.clone(),
        ty: typed(param.name.as_str()).into(),
        kind: if param.default.is_some() { ParamKind::Optional } else { ParamKind::Required },
    });
    Ty::Fn(Box::new(FnTy { params: params.collect::<Vec<_>>().into(), block: None, ret: answer.into(), effects: Default::default() }))
}

pub(super) fn validation(attribute: &str, rule: ValidationRule) -> ModelBodyItem {
    ModelBodyItem::Validation {
        validation: Validation {
            prepend: false,
            attribute: Symbol::from(attribute),
            rules: vec![rule],
            if_cond: None,
            unless_cond: None,
            message: None,
            message_key: None,
            message_translation: None,
        },
        leading_comments: Vec::new(),
        leading_blank_line: false,
        span: Span::synthetic(),
    }
}

impl Related {
    /// The variable that keeps what was loaded.
    fn held(&self) -> String {
        format!("@__relation_{}", self.name)
    }

    fn criteria(&self, conditions: &str) -> String {
        format!("{}.all.narrow({{ {conditions} }})", class_name(&self.target).0)
    }

    /// What is in the model's body in the place of the association: its checks, in their order among the others, and its
    /// methods.
    fn items(&self) -> Vec<ModelBodyItem> {
        let name = self.name.as_str();
        let check = format!("__check_{name}");
        let mut items = Vec::new();
        if matches!(self.kind, Kind::BelongsTo { required: true }) {
            items.push(validation(name, ValidationRule::Presence));
        }
        items.push(validation(&check, ValidationRule::Custom { method: Symbol::from(check.as_str()), if_method: None, unless_method: None }));
        let src = match self.kind {
            Kind::BelongsTo { .. } => self.belongs_to(),
            Kind::HasOne => self.has_one(),
            Kind::HasMany => self.has_many(),
        };
        let made = methods(&src, &self.owner, &|_, _, _| Ty::Untyped);
        items.extend(made.into_iter().map(|mut item| {
            if let ModelBodyItem::Method { method, .. } = &mut item {
                method.signature = Some(self.signature(method));
            }
            item
        }));
        items
    }

    fn signature(&self, method: &MethodDef) -> Ty {
        let (name, called) = (self.name.as_str(), method.name.as_str());
        let many = matches!(self.kind, Kind::HasMany);
        let list = || Ty::Array { elem: class(&self.target).into() };
        let answer = if called == name {
            if many { class(&list_name(&self.owner, &self.name)) } else { or_nil(class(&self.target)) }
        } else if called == format!("build_{name}") || called == format!("create_{name}") {
            class(&self.target)
        } else if called.ends_with('?') {
            Ty::Bool
        } else if called.ends_with("_ids") {
            Ty::Array { elem: Ty::Untyped.into() }
        } else {
            Ty::Nil
        };
        let typed = |param: &str| match param {
            "attributes" => Ty::Hash { key: Ty::Sym.into(), value: Ty::Untyped.into() },
            "documents" => or_nil(list()),
            "ids" => Ty::Array { elem: Ty::Untyped.into() },
            // Noted in a has_many.
            "document" if many => class(&self.target),
            _ => or_nil(class(&self.target)),
        };
        signed(&method.params, typed, answer)
    }

    /// The statements that give `document` no owner.
    fn unbind(&self, document: &str) -> String {
        let mut src = format!("{document}.{} = nil\n", self.key.name);
        if let Some((inverse, _)) = &self.inverse {
            writeln!(src, "{document}.__seat_{inverse}(nil)").expect("write to a String");
        }
        src
    }

    fn singular(&self, src: &mut String) {
        let (name, held, target) = (self.name.as_str(), self.held(), &self.target.0);
        write!(
            src,
            "def {name}?\n!self.{name}.nil?\nend\ndef has_{name}?\n!self.{name}.nil?\nend\n\
             def __check_{name}\nheld = {held}\nerrors.add(:{name}, :invalid) unless held.nil? || __allows?(held)\nnil\nend\n\
             def __refuse_{name}(given)\nMongoidDocument.refuse(\"`{name}=` with what is no {target}\") unless given.nil? || given.is_a?({target})\nnil\nend\n"
        )
        .expect("write to a String");
    }

    fn belongs_to(&self) -> String {
        let (name, held, target, field) = (self.name.as_str(), self.held(), &self.target.0, ivar(&self.key));
        let key = self.key.name.as_str();
        let mut src = String::from("class Document\n");
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        self.singular(&mut src);
        line!("def {name}\nkey = {field}\nreturn {held} if {held}_read == true && MongoidCodec.same?({held}_key, key)");
        line!("found = key.nil? ? nil : {}.one\n__seat_{name}(found)", self.criteria("\"_id\" => key"));
        // Into its has_many too, as Mongoid does.
        if let Some((inverse, _)) = &self.inverse {
            line!("found.__note_{inverse}(self) unless found.nil?");
        }
        line!("found\nend");
        line!("def __seat_{name}(owner)\n{held} = owner\n{held}_key = {field}\n{held}_read = true\nnil\nend");
        line!("def {name}=(owner)\n__refuse_{name}(owner)");
        // The one it has is looked for first, unless it is given again.
        line!("before = !owner.nil? && MongoidCodec.same?({field}, owner.id) ? nil : self.{name}");
        line!("if owner.nil?\nself.{key} = nil");
        if let Some((inverse, false)) = &self.inverse {
            line!("before.__seat_{inverse}(nil) unless before.nil?");
        }
        line!("__seat_{name}(nil)\nelse\nself.{key} = owner.id\n__seat_{name}(owner)");
        if let Some((inverse, _)) = &self.inverse {
            line!("owner.__note_{inverse}(self)");
        }
        line!("end\nnil\nend");
        line!("def build_{name}(attributes = {{}})\nowner = {target}.new(attributes)\nself.{name} = owner\nowner\nend");
        line!("def create_{name}(attributes = {{}})\nowner = build_{name}(attributes)\nowner.save\nsave if new_record?\nowner\nend\nend");
        src
    }

    fn has_one(&self) -> String {
        let (name, held, target) = (self.name.as_str(), self.held(), &self.target.0);
        let (key, stored) = (self.key.name.as_str(), self.key.name_in_database().as_str());
        let mut src = String::from("class Document\n");
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        self.singular(&mut src);
        line!("def {name}\nreturn {held} if {held}_read == true");
        line!("found = new_record? ? nil : {}.one\n__seat_{name}(found)", self.criteria(&format!("{stored:?} => @id")));
        if let Some((inverse, _)) = &self.inverse {
            line!("found.__seat_{inverse}(self) unless found.nil?");
        }
        line!("found\nend");
        line!("def __seat_{name}(document)\n{held} = document\n{held}_read = true\nnil\nend");
        // For a document whose belongs_to was given this one. The one it had keeps its key.
        line!("def __note_{name}(document)\n__seat_{name}(document)\nnil\nend");
        // The one it had is stored without its key.
        line!("def __take_{name}(document)\n__refuse_{name}(document)\nbefore = self.{name}\nreturn nil if !before.nil? && before.equal?(document)");
        let leaves = match self.dependent {
            // Mongoid calls a method the document has not got.
            Dependent::DeleteAll => format!("raise NoMethodError.new(\"undefined method 'delete_all' for an instance of {target}\")"),
            _ => self.cascade("before"),
        };
        line!("unless before.nil?\n{}if persisted?\n{leaves}\nend\nend\n__seat_{name}(nil)\nunless document.nil?", self.unbind("before"));
        match &self.inverse {
            Some((inverse, _)) => line!("document.{inverse} = self"),
            None => line!("document.{key} = @id"),
        }
        line!("__seat_{name}(document)\nend\nnil\nend");
        line!("def {name}=(document)\nbefore = self.{name}\nreturn nil if !before.nil? && before.equal?(document)\n__take_{name}(document)\ndocument.save unless document.nil? || !persisted?\nnil\nend");
        line!("def build_{name}(attributes = {{}})\ndocument = {target}.new(attributes)\n__take_{name}(document)\ndocument\nend");
        line!("def create_{name}(attributes = {{}})\ndocument = build_{name}(attributes)\ndocument.save\ndocument\nend\nend");
        src
    }

    fn has_many(&self) -> String {
        let (name, held, target) = (self.name.as_str(), self.held(), &self.target.0);
        let (list, ids) = (list_name(&self.owner, &self.name), ids_name(self.name.as_str()));
        let mut src = String::from("class Document\n");
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        line!("def {name}\nlist = {held}\nif list.nil?\nlist = {}.new(self)\n{held} = list\nend\nlist\nend", list.0);
        line!("def {name}=(documents)\nself.{name}.replace(documents)\nnil\nend");
        line!("def {name}?\nself.{name}.any?\nend\ndef has_{name}?\nself.{name}.any?\nend");
        line!("def {ids}\nself.{name}.{CRITERIA}.values(\"_id\", \"id\")\nend");
        line!("def {ids}=(ids)\ngiven = ids.reject {{ |id| ActiveSupport.blank?(id) }}\nself.{name}.replace(given.map {{ |id| {target}.find(id) }})\nnil\nend");
        line!("def __note_{name}(document)\nself.{name}.note(document)\nnil\nend");
        line!("def __check_{name}\nheld = {held}\nerrors.add(:{name}, :invalid) unless held.nil? || held.allowed?\nnil\nend\nend");
        src
    }

    fn is_destructive(&self) -> bool {
        matches!(self.dependent, Dependent::DeleteAll | Dependent::Destroy)
    }

    /// Loads it for all of `documents` by one query.
    fn includer(&self, src: &mut String) {
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        let (name, key) = (self.name.as_str(), self.key.name.as_str());
        let (own, other, stored) = match self.kind {
            Kind::BelongsTo { .. } => (key, "id", "_id"),
            _ => ("id", key, self.key.name_in_database().as_str()),
        };
        line!("def self.__include_{name}(documents)\nkeys = MongoidCriteria.keys(documents.map {{ |document| document.{own} }})");
        // Nothing is asked where none has a key.
        if matches!(self.kind, Kind::BelongsTo { .. }) {
            line!("documents.each {{ |document| document.__seat_{name}(nil) }}");
        }
        line!("return nil if keys.empty?\nfound = {}.to_a", self.criteria(&format!("{stored:?} => {{ \"$in\" => keys }}")));
        line!("held = {{}}");
        if matches!(self.kind, Kind::HasMany) {
            line!("found.each do |one|\nkey = one.{other}.to_s\nif held.key?(key)\nheld[key].push(one)\nelse\nheld[key] = [one]\nend\nend");
            line!("documents.each {{ |document| document.{name}.hold(held.fetch(document.{own}.to_s, [])) }}");
        } else {
            // The last of several.
            line!("found.each {{ |one| held[one.{other}.to_s] = one }}\ndocuments.each {{ |document| document.__seat_{name}(held[document.{own}.to_s]) }}");
        }
        line!("nil\nend");
    }

    /// Before the owner is deleted by its `destroy`.
    fn release(&self, src: &mut String) {
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        let name = self.name.as_str();
        let many = matches!(self.kind, Kind::HasMany);
        let (held, is_none) = if many { (format!("self.{name}"), format!("self.{name}.empty?")) } else { (format!("dependent_{name}"), format!("dependent_{name}.nil?")) };
        if !many && self.dependent != Dependent::None {
            line!("{held} = self.{name}");
        }
        let each = |does: &str| {
            if many { format!("{held}.to_a.each {{ |document| document.{does} }}") } else { format!("{held}.{does} unless {is_none}") }
        };
        match self.dependent {
            Dependent::Destroy => line!("{}", each("destroy")),
            Dependent::DeleteAll if many && !self.target_has_dependents => line!("{held}.remove_keys"),
            Dependent::DeleteAll => line!("{}", each("delete")),
            Dependent::Nullify if many => line!("{held}.remove_keys"),
            Dependent::Nullify => line!("unless {is_none}\n{}{held}.save\nend", self.unbind(&held)),
            Dependent::RestrictWithError => line!(
                "unless {is_none}\nerrors.add(:{name}, :destroy_restrict_with_error_dependencies_exist, message: \"is not empty and prevents the document from being destroyed\")\nreturn false\nend"
            ),
            Dependent::RestrictWithException => {
                // The class its message names is the list's.
                let class = if many { "Mongoid::Association::Referenced::HasMany::Enumerable" } else { self.target.0.as_str() };
                line!("raise Mongoid::Errors::DeleteRestriction.new({class:?}, {name:?}) unless {is_none}");
            }
            Dependent::None | Dependent::Delete | Dependent::DestroyAsync => {}
        }
    }

    /// What is done to a stored document that leaves the relation, whose key is gone.
    fn cascade(&self, document: &str) -> String {
        match self.dependent {
            Dependent::Destroy => format!("{document}.destroy"),
            Dependent::DeleteAll => format!("{document}.delete"),
            _ => format!("{document}.save"),
        }
    }

    /// The class of a has_many's documents. Its methods have no name that a pass for ActiveRecord's knows, but for those
    /// a criteria has too.
    fn list_class(&self, included: bool) -> Option<LibraryClass> {
        let name = list_name(&self.owner, &self.name);
        let (class_name, owner, target, collection) = (name.0.as_str(), &self.owner.0, &self.target.0, &self.collection);
        let (key, stored) = (self.key.name.as_str(), self.key.name_in_database().as_str());
        let seat = |document: &str, owner: &str| match &self.inverse {
            Some((inverse, _)) => format!("{document}.__seat_{inverse}({owner})\n"),
            None => String::new(),
        };
        let mut src = String::new();
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        line!("class {class_name}\ndef initialize(owner)\n@owner = owner\n@loaded = false\n@held = []\n@added = []\n{}end", if included { "@given = false\n" } else { "" });
        // One that `includes` loaded asks the server no more.
        let given = |answer: &str| if included { format!("return {answer} if @given\n") } else { String::new() };
        if included {
            line!("def hold(documents)\n@held = documents.map {{ |document| known(document) }}\n@loaded = true\n@given = true\nnil\nend");
        }
        line!("def {CRITERIA}\n{}\nend", self.criteria(&format!("{stored:?} => @owner.id")));
        // The one added since, where it is the same.
        line!("def known(document)\n@added.each {{ |had| return had if MongoidCodec.same?(had.id, document.id) }}\n{}document\nend", seat("document", "@owner"));
        line!("def among?(documents, id)\ndocuments.any? {{ |had| MongoidCodec.same?(had.id, id) }}\nend");
        line!("def to_a\nunless @loaded\nfound = {CRITERIA}.to_a.map {{ |document| known(document) }}\n@held = found\n@added = @added.reject {{ |document| among?(found, document.id) }}\n@loaded = true\nend\n@held + @added\nend");
        // What is looked for is found before the list is, so this is no `to_a.include?` at the call.
        line!("def include?(document)\nto_a.include?(document)\nend");
        // The server is asked each time, as Mongoid does.
        line!("def size\n{}return {CRITERIA}.count if @added.empty?\n{CRITERIA}.except(@added.map {{ |document| document.id }}).count + @added.size\nend", given("@held.size + @added.size"));
        line!("def count\n{CRITERIA}.count\nend\ndef exists?\n{CRITERIA}.exists?\nend");
        line!("def empty?\nreturn @held.empty? && @added.empty? if @loaded\n@added.empty? && !{CRITERIA}.exists?\nend\ndef any?\n!empty?\nend");
        line!("def first\nreturn @held.first unless @held.empty?\n{}found = {CRITERIA}.first\nfound.nil? ? @added.first : known(found)\nend", given("@added.first"));
        line!("def last\nreturn @added.last unless @added.empty?\nreturn @held.last unless @held.empty?\n{}found = {CRITERIA}.last\nfound.nil? ? nil : known(found)\nend", given("nil"));
        line!("def find(id)\nfound = known({CRITERIA}.find(id))\nnote(found)\nfound\nend");
        line!("def note(document)\n@added.push(document) unless among?(@held, document.id) || among?(@added, document.id)\nnil\nend");
        line!("def add_built(document)\ndocument.{key} = @owner.id\n{}note(document)\ndocument\nend", seat("document", "@owner"));
        line!("def refuse_unsaved\nraise Mongoid::Errors::UnsavedDocument.new({:?}, {:?}) unless @owner.persisted?\nnil\nend", owner.as_str(), target.as_str());
        line!("def save_built(document)\nadd_built(document)\nrefuse_unsaved\ndocument.save\ndocument\nend");
        line!("def save_built!(document)\nadd_built(document)\nrefuse_unsaved\ndocument.save!\ndocument\nend");
        line!("def <<(document)\nadd_built(document)\ndocument.save if @owner.persisted?\nself\nend");
        line!("def add_all(documents)\ndocuments.each {{ |document| add_built(document) }}\ndocuments.each {{ |document| document.save }} if @owner.persisted?\nself\nend");
        line!("def save_added\n@added.each {{ |document| document.save if document.new_record? }}\nnil\nend");
        line!("def drop(document)\n@held = @held.reject {{ |had| MongoidCodec.same?(had.id, document.id) }}\n@added = @added.reject {{ |had| MongoidCodec.same?(had.id, document.id) }}\nnil\nend");
        line!("def unbind(document)\n{}nil\nend", self.unbind("document"));
        line!("def remove(document)\nreturn nil unless among?(@held, document.id) || among?(@added, document.id) || {CRITERIA}.id?(document.id)");
        line!("drop(document)\nunbind(document)\n{} if @owner.persisted?\ndocument\nend", self.cascade("document"));
        // Every document the server has for `filter` leaves.
        line!("def release_all(filter)");
        if self.is_destructive() {
            line!("Mongoid::Store.delete_all({collection:?}, filter)\nnil\nend\ndef released(document)\nunbind(document)\ndocument.__note_gone\nnil\nend");
        } else {
            line!("Mongoid::Store.update_all({collection:?}, filter, {{ {stored:?} => nil }})\nnil\nend\ndef released(document)\nunbind(document)\nend");
        }
        line!("def replace(documents)\ngiven = documents.nil? ? [] : documents\nkept = given.map {{ |document| document.id }}");
        line!("release_all({{ {stored:?} => @owner.id, \"_id\" => {{ \"$nin\" => kept }} }})");
        line!("(@held + @added).each do |document|\nnext if among?(given, document.id)\ndrop(document)\nreleased(document)\nend");
        line!("add_all(given.reject {{ |document| MongoidCodec.same?(document.{key}, @owner.id) }})\nnil\nend");
        // Mongoid takes the key it empties for saved, so the document is saved again where it is put back.
        let settled = if self.is_destructive() { String::new() } else { format!("document.clear_attribute_change({stored:?})\n") };
        line!("def remove_keys\nrelease_all({{ {stored:?} => @owner.id }})\n(@held + @added).each do |document|\nreleased(document)\n{settled}end\nforget\nself\nend");
        line!("def forget\n@loaded = {}\n@held = []\n@added = []\nnil\nend", if included { "@given" } else { "false" });
        line!("def remove_all\ngone = Mongoid::Store.delete_all({collection:?}, {{ {stored:?} => @owner.id }})\nforget\nto_a\ngone\nend");
        line!("def destroy_each\nfound = {CRITERIA}.to_a\nfound.each {{ |document| document.destroy }}\nforget\nto_a\nfound.size\nend");
        line!("def allowed?\n(@held + @added).all? {{ |document| @owner.__allows?(document) }}\nend\nend");

        let file = format!("app/models/{}.rb", class_name.split("::").map(crate::naming::underscore).collect::<Vec<_>>().join("/"));
        let (parsed, diags) = crate::ingest::prism::scope(|| crate::ingest::ingest_library_classes(src.as_bytes(), &file));
        let mut made = match parsed {
            Ok(classes) if diags.is_empty() => classes.into_iter().next()?,
            Ok(_) => {
                crate::ingest::survey::record_synthesis_failure(&file, &format!("the `{}` of `{owner}`", self.name), &diags);
                return None;
            }
            Err(err) => {
                crate::ingest::survey::record(&err);
                return None;
            }
        };
        for method in made.methods_mut() {
            method.signature = Some(self.list_signature(method, &name));
            finish(method, &name);
        }
        made.name = name;
        Some(made)
    }

    fn list_signature(&self, method: &MethodDef, list: &ClassId) -> Ty {
        let one = || class(&self.target);
        let many = || Ty::Array { elem: one().into() };
        let typed = |param: &str| match param {
            "owner" => class(&self.owner),
            "document" => one(),
            "documents" if method.name.as_str() == "replace" => or_nil(many()),
            "documents" => many(),
            "filter" => Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() },
            _ => Ty::Untyped,
        };
        let answer = match method.name.as_str() {
            CRITERIA => class(&class_name(&self.target)),
            "to_a" => many(),
            "size" | "count" | "remove_all" | "destroy_each" => Ty::Int,
            "first" | "last" | "remove" => or_nil(one()),
            "known" | "find" | "add_built" | "save_built" | "save_built!" => one(),
            "<<" | "add_all" | "remove_keys" => class(list),
            name if name.ends_with('?') => Ty::Bool,
            _ => Ty::Nil,
        };
        signed(&method.params, typed, answer)
    }
}

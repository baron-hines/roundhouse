//! A document's `embeds_many`, `embeds_one` and `embedded_in`: documents that are kept inside another's, and have no
//! collection of their own.
//!
//! A document that embeds others gets methods in the associations' place. `inspections` answers an object of a class of its
//! own, `ParcelInspections`, which has what the document held when it was read; `label` answers the one document or nil.
//! Each of those has its `embedded_in` seated, `inspection.parcel`, which is the very document it was read with. Nothing
//! here asks the server.
//!
//! The codec (`lower::mongoid_codec`) and the accessors (`lower::document_accessors`) know a document that embeds others by
//! [`HOOKS`]: `__embed(name, value)` takes what is stored under a name, and says whether it is one of these;
//! `__embedded(name)` has it as it is sent; `__changed_within?` keeps what was changed in it from being lost by a save; `__embedded_json(name)` as JSON shows it; and `__unembed` lets go of it all.
//! `__written` has the stored name where the document has it, so it keeps its place among the fields.
//!
//! [`on_list`] says what the class of a list does itself. What it does not is asked of an Array of the documents, or refused
//! where it would change or query them.

use std::fmt::Write;

use crate::analyze::ClassInfo;
use crate::app::App;
use crate::dialect::{Association, Embedding, LibraryClass, MethodDef, Model, ModelBodyItem, ValidationRule};
use crate::expr::{Expr, ExprNode};
use crate::ident::{ClassId, Symbol};
use crate::ty::Ty;

use super::arel::document_visitor::send;
use super::document_relations::{class, finish, list_name, methods, or_nil, signed, validation};
use super::mongoid_codec::{DECODE, ENCODE};

/// What a document that embeds others has for the codec.
pub(crate) const HOOKS: [&str; 6] = ["__embed", "__embedded", "__embedded_json", "__embeds", "__unembed", "__changed_within?"];

/// Gives a list its documents. No class of the app's has it, so it tells a list's.
pub(super) const HOLD: &str = "__hold";

/// The validation of a document that embeds others.
const CHECK: &str = "__check_embedded";

/// One relation of a document's.
pub(super) struct Embedded {
    pub(super) owner: ClassId,
    pub(super) name: Symbol,
    pub(super) target: ClassId,
    how: Embedding,
    /// The name it is stored under.
    stored: Symbol,
    /// The other side's `embedded_in`.
    inverse: Option<Symbol>,
    /// Whether the target embeds others itself.
    nests: bool,
}

/// What stores a document, which one inside another does by way of its owner.
pub(super) const STORES: &[&str] = &[
    "save", "save!", "update", "update!", "update_attributes", "update_attributes!", "update_attribute", "update_attribute!", "update_column", "update_columns",
    "destroy", "destroy!", "delete", "reload", "touch", "increment!", "decrement!", "toggle!",
];

/// Whether a class asks its collection when `method` is called on it.
pub(super) fn needs_a_collection(method: &str) -> bool {
    const OTHERS: &[&str] = &[
        "all", "first", "last", "count", "find", "find_by", "find_by!", "where", "create", "create!", "exists?", "empty?", "any?", "none?", "pluck", "pick", "distinct",
        "order", "limit", "offset", "ids", "each", "map", "to_a", "size", "length", "includes", "destroy_all", "delete_all", "update_all", "find_each",
        "find_or_create_by", "find_or_create_by!", "find_or_initialize_by", "collection",
    ];
    // One can be made on its own.
    method != "new" && (OTHERS.contains(&method) || QUERIES.contains(&method) || super::document_criteria::LINKS.contains(&method) || super::document_queries::unmodeled(method, false))
}

/// Whether `model` is kept inside another document.
pub(crate) fn is_embedded(model: &Model) -> bool {
    model.associations().any(|a| matches!(a, Association::Embedded { how: Embedding::In, .. }))
}

/// Whether `model` has what [`declare`] gives a document that embeds others.
pub(crate) fn embeds(model: &Model) -> bool {
    model.methods().any(|m| m.name.as_str() == HOOKS[0])
}

/// The methods of `model`'s codec that the document it is in calls. They are made after the app is typed.
pub(crate) fn codec(model: &ClassId) -> ClassInfo {
    let fields = || Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() };
    let mut info = ClassInfo::default();
    info.class_methods.insert(Symbol::from(DECODE), class(model));
    info.instance_methods.insert(Symbol::from(ENCODE), fields());
    info.instance_methods.insert(Symbol::from(crate::ingest::own_serializable_hash::COLUMNS), fields());
    info
}

fn documents(app: &App) -> impl Iterator<Item = &Model> {
    app.models.iter().filter(|m| !m.storage.is_relational())
}

/// The names of the `embedded_in` of `target` that `owner`'s `name` can be the other side of.
fn owners<'a>(target: &'a Model, owner: &ClassId, name: &Symbol, inverse_of: Option<&Symbol>) -> Vec<&'a Symbol> {
    let found = target.associations().filter_map(|a| match a {
        Association::Embedded { name: own, target, how: Embedding::In, inverse_of: other, .. }
            if target == owner && inverse_of.is_none_or(|inverse| inverse == own) && other.as_ref().is_none_or(|other| other == name) =>
        {
            Some(own)
        }
        _ => None,
    });
    found.collect()
}

/// Why a relation can't be had.
pub(super) fn gap(app: &App, model: &Model, assoc: &Association) -> Option<String> {
    let Association::Embedded { name, target, how, store_as, inverse_of } = assoc else { return None };
    let Some(other) = documents(app).find(|m| &m.name == target) else {
        return Some(format!("{} is no document of this app", target.0));
    };
    if let Some(stored) = store_as
        && app.schema.tables.get(&model.table.0).is_some_and(|t| t.columns.iter().any(|c| &c.name == stored || c.name_in_database() == stored))
    {
        return Some(format!("a field is stored as `{stored}` too"));
    }
    if *how == Embedding::In {
        let embeds = other.associations().any(|a| matches!(a, Association::Embedded { target, how: Embedding::Many | Embedding::One, .. } if target == &model.name));
        return (!embeds).then(|| format!("{} embeds no {}", target.0, model.name.0)).or_else(|| super::document_relations::taken(app, model, assoc));
    }
    match owners(other, &model.name, name, inverse_of.as_ref()).len() {
        1 => super::document_relations::taken(app, model, assoc),
        0 => Some(format!("{} has no `embedded_in` of {}", target.0, model.name.0)),
        _ => Some(format!("{} has more than one `embedded_in` of {}, and no `inverse_of:` says which", target.0, model.name.0)),
    }
}

/// The relations the app's documents have, without those that are refused.
pub(super) fn of(app: &App) -> Vec<Embedded> {
    let mut all = Vec::new();
    for model in documents(app) {
        for assoc in model.associations().filter(|assoc| super::documents::relation_gap(app, model, assoc).is_none()) {
            let Association::Embedded { name, target, how, store_as, inverse_of } = assoc else { continue };
            let other = documents(app).find(|m| &m.name == target);
            all.push(Embedded {
                owner: model.name.clone(),
                name: name.clone(),
                target: target.clone(),
                how: *how,
                stored: store_as.as_ref().unwrap_or(name).clone(),
                nests: other.is_some_and(|other| other.associations().any(|a| matches!(a, Association::Embedded { how: Embedding::Many | Embedding::One, .. }))),
                inverse: other.and_then(|other| owners(other, &model.name, name, inverse_of.as_ref()).first().map(|name| (*name).clone())),
            });
        }
    }
    all
}

/// Puts the methods in the place of the associations.
pub(super) fn declare(all: &[Embedded], app: &mut App) {
    for model in app.models.iter_mut().filter(|m| !m.storage.is_relational()) {
        let own: Vec<&Embedded> = all.iter().filter(|e| e.owner == model.name).collect();
        if own.is_empty() {
            continue;
        }
        let mut body = Vec::with_capacity(model.body.len());
        for item in std::mem::take(&mut model.body) {
            let found = match &item {
                ModelBodyItem::Association { assoc: assoc @ Association::Embedded { .. }, .. } => own.iter().find(|e| &e.name == assoc.name()),
                _ => None,
            };
            match found {
                Some(found) => body.extend(found.items()),
                None => body.push(item),
            }
        }
        let within: Vec<&Embedded> = own.into_iter().filter(|e| e.how != Embedding::In).collect();
        if !within.is_empty() {
            body.extend(hooks(&within, &model.name));
            body.push(validation(CHECK, ValidationRule::Custom { method: Symbol::from(CHECK), if_method: None, unless_method: None }));
        }
        // What the app happens to pass says nothing of what one takes.
        let declared = app.rbs_signatures.entry(model.name.clone()).or_default();
        declared.extend(body.iter().filter_map(|item| match item {
            ModelBodyItem::Method { method, .. } if within.iter().any(|e| e.makes(method)) || HOOKS.contains(&method.name.as_str()) => {
                Some((method.name.clone(), method.signature.clone()?))
            }
            _ => None,
        }));
        model.body = body;
    }
    app.library_classes.extend(all.iter().filter(|e| e.is_list()).filter_map(Embedded::list_class));
}

/// Gives each of the methods `src` has for `owner` its signature.
fn typed(src: &str, owner: &ClassId, signature: impl Fn(&MethodDef) -> Ty) -> Vec<ModelBodyItem> {
    let mut made = methods(src, owner, &|_, _, _| Ty::Untyped);
    for item in &mut made {
        if let ModelBodyItem::Method { method, .. } = item {
            method.signature = Some(signature(method));
        }
    }
    made
}

/// The methods of [`HOOKS`].
fn hooks(own: &[&Embedded], owner: &ClassId) -> Vec<ModelBodyItem> {
    let mut src = String::from("class Document\n");
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
    let names: Vec<String> = own.iter().map(|e| format!("{:?}", e.stored.as_str())).collect();
    line!("def __embeds\n[{}]\nend", names.join(", "));
    line!("def __embed(name, value)\ncase name");
    for e in own {
        line!("when {:?}", e.stored.as_str());
        // One that is null is none, and is not written again.
        line!("unless value.nil?");
        match e.how {
            Embedding::Many => {
                line!("raise TypeError, \"{}#{} is stored as a #{{value.class}}, not an Array\" unless value.is_a?(Array)", owner.0, e.name);
                line!("found = []\nvalue.each {{ |one| found.push(__embed_{}(one)) }}\nself.{}.{HOLD}(found)", e.name, e.name);
            }
            _ => line!("{} = __embed_{}(value)", e.held(), e.name),
        }
        line!("@__written.push(name)\nend\ntrue");
    }
    line!("else false\nend\nend");
    for e in own {
        line!("def __embed_{}(value)\nraise TypeError, \"{}#{} has a #{{value.class}}, not a document\" unless value.is_a?(Hash)", e.name, owner.0, e.name);
        line!("document = {}.{DECODE}(value)", e.target.0);
        if let Some(inverse) = &e.inverse {
            line!("document.__seat_{inverse}(self)");
        }
        line!("document\nend");
    }
    line!("def __embedded(name)\ncase name");
    for e in own {
        line!("when {:?}", e.stored.as_str());
        match e.how {
            Embedding::Many => line!("self.{}.to_a.map {{ |document| document.__to_bson_document }}", e.name),
            _ => line!("document = {}\ndocument.nil? ? nil : document.__to_bson_document", e.held()),
        }
    }
    line!("else nil\nend\nend\ndef __embedded_json(name)\ncase name");
    for e in own {
        line!("when {:?}", e.stored.as_str());
        match e.how {
            // Mongoid finds no relation by the name of a `store_as:`, and shows what is stored.
            _ if e.stored != e.name => line!("MongoidCodec.plain(__embedded(name))"),
            Embedding::Many => line!("self.{}.to_a.map {{ |document| document.{} }}", e.name, crate::ingest::own_serializable_hash::COLUMNS),
            _ => line!("document = {}\ndocument.nil? ? nil : document.{}", e.held(), crate::ingest::own_serializable_hash::COLUMNS),
        }
    }
    line!("else nil\nend\nend\ndef __changed_within?");
    for e in own {
        let within = if e.nests { " || document.__changed_within?" } else { "" };
        match e.how {
            Embedding::Many => line!("return true if self.{}.to_a.any? {{ |document| document.changed?{within} }}", e.name),
            _ => line!("document = {}\nreturn true if !document.nil? && (document.changed?{within})", e.held()),
        }
    }
    // Nothing stores them yet, and a save that said it had would lose them.
    line!("false\nend\ndef __check_embedded\nMongoidDocument.refuse(\"saving what was changed in an embedded document\") if __changed_within?\nnil\nend\ndef __unembed");
    for e in own {
        line!("{} = nil", e.held());
    }
    line!("nil\nend\nend");
    typed(&src, owner, |method| {
        let name = method.name.as_str();
        let answer = match name {
            "__embeds" => Ty::Array { elem: Ty::Str.into() },
            "__embed" | "__changed_within?" => Ty::Bool,
            "__embedded" | "__embedded_json" => Ty::Untyped,
            "__unembed" | CHECK => Ty::Nil,
            _ => own.iter().find(|e| name == format!("__embed_{}", e.name)).map_or(Ty::Untyped, |e| class(&e.target)),
        };
        signed(&method.params, |param| if param == "name" { Ty::Str } else { Ty::Untyped }, answer)
    })
}

/// What the class of an `embeds_many` does itself. None for what is asked of an Array of its documents, and an error for
/// what is not modeled.
pub(super) fn on_list(expr: &Expr) -> Result<Option<Expr>, String> {
    let ExprNode::Send { recv: Some(recv), method, args, block, .. } = &*expr.node else { return Ok(None) };
    let (at, name) = (expr.span, method.as_str());
    let call = |method: &str, args: Vec<Expr>| Ok(Some(send(at, Some(recv.clone()), method, args)));
    match (name, args.as_slice(), block) {
        ("size" | "length", [], None) => call("size", Vec::new()),
        ("count" | "exists?" | "first" | "last", [], None) => call(name, Vec::new()),
        ("empty?" | "blank?" | "none?", [], None) => call("empty?", Vec::new()),
        ("any?" | "present?", [], None) => call("any?", Vec::new()),
        ("find", [id], None) if !matches!(&*id.node, ExprNode::Hash { .. } | ExprNode::Array { .. }) => call("find", vec![id.clone()]),
        ("find", [_, ..], _) => Err("`find` of embedded documents is modeled for one id".to_string()),
        _ if CHANGES.contains(&name) => Err(format!("`{name}` of embedded documents is not modeled yet")),
        _ if QUERIES.contains(&name) => Err(format!("`{name}` of embedded documents is not modeled: `select` or `sort_by` asks the same of their list")),
        _ => Ok(None),
    }
}

/// What changes the list, or makes a document in it.
const CHANGES: &[&str] = &[
    "<<", "push", "append", "concat", "build", "new", "create", "create!", "delete", "delete_one", "delete_all", "delete_if", "destroy_all", "clear",
    "pop", "shift", "unshift", "prepend", "insert", "replace", "reject!", "select!", "keep_if", "map!", "sort!", "sort_by!", "find_or_create_by",
    "find_or_create_by!", "find_or_initialize_by", "update_all",
];

/// What Mongoid answers with a criteria over the list, or by one.
const QUERIES: &[&str] = &[
    "where", "not", "or", "and", "nor", "in", "not_in", "nin", "gt", "gte", "lt", "lte", "ne", "elem_match", "between", "order", "order_by", "asc", "desc", "limit",
    "skip", "offset", "only", "without", "includes", "eager_load", "pluck", "pick", "distinct", "find_by", "find_by!", "first!", "last!", "all", "scoped",
    "unscoped", "criteria", "ids", "find_each", "in_batches", "find_in_batches", "exists?", "first_or_create", "first_or_initialize", "aggregates", "avg",
    "max_by_field", "tally_by",
];

impl Embedded {
    /// Whether the document that has it is the one inside.
    pub(super) fn is_inside(&self) -> bool {
        self.how == Embedding::In
    }

    pub(super) fn is_list(&self) -> bool {
        self.how == Embedding::Many
    }

    /// The variable that keeps it.
    fn held(&self) -> String {
        format!("@__embedded_{}", self.name)
    }

    /// Whether `method` is one of those in this relation's place.
    fn makes(&self, method: &MethodDef) -> bool {
        let (name, made) = (self.name.as_str(), method.name.as_str());
        made == name || made.strip_suffix('?').is_some_and(|made| made == name || made.strip_prefix("has_") == Some(name))
    }

    fn items(&self) -> Vec<ModelBodyItem> {
        let (name, held) = (self.name.as_str(), self.held());
        let mut src = String::from("class Document\n");
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        let list = list_name(&self.owner, &self.name);
        match self.how {
            Embedding::Many => {
                line!("def {name}\nlist = {held}\nif list.nil?\nlist = {}.new\n{held} = list\nend\nlist\nend", list.0);
                line!("def {name}?\nself.{name}.any?\nend\ndef has_{name}?\nself.{name}.any?\nend\nend");
            }
            _ => {
                line!("def {name}\n{held}\nend\ndef {name}?\n!{held}.nil?\nend\ndef has_{name}?\n!{held}.nil?\nend");
                if self.how == Embedding::In {
                    line!("def __seat_{name}(owner)\n{held} = owner\nnil\nend");
                }
                line!("end");
            }
        }
        typed(&src, &self.owner, |method| {
            let answer = match method.name.as_str() {
                called if called == name && self.is_list() => class(&list),
                called if called == name => or_nil(class(&self.target)),
                called if called.ends_with('?') => Ty::Bool,
                _ => Ty::Nil,
            };
            signed(&method.params, |_| or_nil(class(&self.target)), answer)
        })
    }

    /// The class of an `embeds_many`'s documents.
    fn list_class(&self) -> Option<LibraryClass> {
        let name = list_name(&self.owner, &self.name);
        let (class_name, target) = (name.0.as_str(), self.target.0.as_str());
        let mut src = String::new();
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        line!("class {class_name}\ndef initialize\n@held = []\nend\ndef {HOLD}(documents)\n@held = documents\nnil\nend");
        // A copy: what a program does to an Array of them changes no document.
        line!("def to_a\n@held.dup\nend\ndef size\n@held.length\nend\ndef empty?\n@held.empty?\nend\ndef any?\n!@held.empty?\nend");
        // Only those that are stored.
        line!("def count\n@held.count {{ |document| document.persisted? }}\nend\ndef exists?\n@held.any? {{ |document| document.persisted? }}\nend");
        line!("def first\n@held.first\nend\ndef last\n@held.last\nend");
        line!("def find(id)\nraise Mongoid::Errors::InvalidFind.new if id.nil?\n@held.each {{ |document| return document if document.id.to_s == id.to_s }}");
        line!("raise Mongoid::Errors::DocumentNotFound.new({target:?}, id.to_s)\nend\nend");

        let file = format!("app/models/{}.rb", class_name.split("::").map(crate::naming::underscore).collect::<Vec<_>>().join("/"));
        let (parsed, diags) = crate::ingest::prism::scope(|| crate::ingest::ingest_library_classes(src.as_bytes(), &file));
        let mut made = match parsed {
            Ok(classes) if diags.is_empty() => classes.into_iter().next()?,
            other => panic!("the list class of {class_name} doesn't parse: {diags:?} {}", other.err().map(|e| e.to_string()).unwrap_or_default()),
        };
        for method in made.methods_mut() {
            let many = || Ty::Array { elem: class(&self.target).into() };
            let answer = match method.name.as_str() {
                "to_a" => many(),
                "size" | "count" => Ty::Int,
                "first" | "last" => or_nil(class(&self.target)),
                "find" => class(&self.target),
                called if called.ends_with('?') => Ty::Bool,
                _ => Ty::Nil,
            };
            method.signature = Some(signed(&method.params, |param| if param == "documents" { many() } else { Ty::Untyped }, answer));
            finish(method, &name);
        }
        Some(made)
    }
}

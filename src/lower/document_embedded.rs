//! A document's `embeds_many`, `embeds_one` and `embedded_in`: documents that are kept inside another's, and have no
//! collection of their own.
//!
//! A document that embeds others gets methods in the associations' place. `inspections` answers an object of a class of its
//! own, `ParcelInspections`, which has what the document held when it was read and what was added since; `label` answers the
//! one document or nil. Each of those has its `embedded_in` seated, `inspection.parcel`, which is the very document it is in.
//!
//! The codec (`lower::mongoid_codec`) and the accessors (`lower::document_accessors`) know a document that embeds others by
//! [`HOOKS`]: `__embed(name, value)` takes what is stored under a name, and says whether it is one of these;
//! `__embedded(name)` has it as it is sent; `__embedded_json(name)` as JSON shows it; and `__unembed` lets go of it all.
//! `__written` has the stored name where the document has it, so it keeps its place among the fields.
//!
//! How one is saved is the runtime's (`runtime/ruby/mongoid/embedded.rb`), which asks a document for what it has inside by
//! `__inside`, takes one out by `__let_go`, and has each know its place. What is done to a list sends its update at once, as
//! Mongoid's does, where the document it is in is stored.
//!
//! [`on_list`] says what the class of a list does itself. What it does not is asked of an Array of the documents, or refused
//! where it would change or query them.

use std::fmt::Write;

use crate::analyze::ClassInfo;
use crate::app::App;
use crate::dialect::{Association, Embedding, LibraryClass, MethodDef, Model, ModelBodyItem, ValidationRule};
use crate::expr::{Expr, ExprNode};
use crate::ident::{ClassId, Symbol};
use crate::ingest::mongoid_criteria::canonical;
use crate::ty::Ty;

use super::arel::document_visitor::send;
use super::document_criteria::class_name as criteria_name;
use super::document_relations::{CRITERIA, class, finish, list_name, methods, or_nil, signed, validation};
use super::mongoid_codec::{DECODE, ENCODE};

/// What a document that embeds others has for the codec.
pub(crate) const HOOKS: [&str; 9] =
    ["__embed", "__embedded", "__embedded_json", "__embeds", "__unembed", "__inside", "__let_go", "__unseat", "__inside_only?"];

/// Gives a list its documents. No class of the app's has it, so it tells a list's.
pub(super) const HOLD: &str = "__hold";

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
    /// Whether the target's callbacks run when the owner is saved.
    cascades: bool,
    /// Whether the target's own saves move the owner's `updated_at`.
    touches: bool,
    /// Of an `embedded_in`, whether the one relation it is the other side of is a list. None where there are several.
    within: Option<(Symbol, bool)>,
}

/// What of a document is not modeled for one that is inside another.
pub(super) const UNSTORED: &[&str] = &["update_column", "update_columns", "reload", "touch", "increment!", "decrement!", "toggle!"];

/// Whether a class asks its collection when `method` is called on it.
pub(super) fn needs_a_collection(method: &str) -> bool {
    const OTHERS: &[&str] = &[
        "all", "first", "last", "count", "find", "find_by", "find_by!", "where", "create", "create!", "exists?", "empty?", "any?", "none?", "pluck", "pick", "distinct",
        "order", "limit", "offset", "ids", "each", "map", "to_a", "size", "length", "includes", "destroy_all", "delete_all", "update_all", "find_each",
        "find_or_create_by", "find_or_create_by!", "find_or_initialize_by", "collection", "create_indexes", "remove_indexes",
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
    // The runtime's (runtime/ruby/mongoid/embedded.rb).
    for name in ["__destroy_as", "_destroy", "flagged_for_destroy?", "marked_for_destruction?"] {
        info.instance_methods.insert(Symbol::from(name), Ty::Bool);
    }
    for name in ["__seat_in", "__assigning", "__flag_out", "__pull_all"] {
        info.instance_methods.insert(Symbol::from(name), Ty::Nil);
    }
    info
}

/// What a generated `<relation>_attributes=` calls (`src/ingest/nested_attributes.rs`) in runtime/ruby/mongoid/embedded.rb.
pub(crate) fn nested() -> (ClassId, ClassInfo) {
    let entry = || Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() };
    let mut info = ClassInfo::default();
    for (method, answer) in [
        ("entries", Ty::Array { elem: entry().into() }),
        ("entry", entry()),
        ("id_of", Ty::Untyped),
        ("own?", Ty::Bool),
        ("destroys?", Ty::Bool),
        ("blank?", Ty::Bool),
    ] {
        info.class_methods.insert(Symbol::from(method), answer);
    }
    (ClassId(Symbol::from("MongoidNested")), info)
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
    let Association::Embedded { name, target, how, store_as, inverse_of, .. } = assoc else { return None };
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
            let Association::Embedded { name, target, how, store_as, inverse_of, cascades, .. } = assoc else { continue };
            let other = documents(app).find(|m| &m.name == target);
            all.push(Embedded {
                owner: model.name.clone(),
                name: name.clone(),
                target: target.clone(),
                how: *how,
                stored: store_as.as_ref().unwrap_or(name).clone(),
                cascades: *cascades,
                touches: false,
                inverse: other.and_then(|other| owners(other, &model.name, name, inverse_of.as_ref()).first().map(|name| (*name).clone())),
                within: None,
            });
        }
    }
    for i in 0..all.len() {
        let e = &all[i];
        if e.is_inside() {
            let sides: Vec<_> = all.iter().filter(|o| !o.is_inside() && o.owner == e.target && o.target == e.owner && o.inverse.as_ref() == Some(&e.name)).collect();
            let within = if let [side] = sides.as_slice() { Some((side.name.clone(), side.is_list())) } else { None };
            all[i].within = within;
        } else {
            let other = documents(app).find(|m| m.name == e.target);
            let touches = other.is_some_and(|other| {
                other.associations().any(|a| matches!(a, Association::Embedded { name, how: Embedding::In, untouched: false, .. } if Some(name) == e.inverse.as_ref()))
            });
            all[i].touches = touches;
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
        let (inside, within): (Vec<&Embedded>, Vec<&Embedded>) = own.iter().partition(|e| e.is_inside());
        if !within.is_empty() {
            body.extend(hooks(&within, &model.name));
        }
        if !inside.is_empty() {
            body.extend(seats(&inside, &model.name));
        }
        // What the app happens to pass says nothing of what one takes.
        let declared = app.rbs_signatures.entry(model.name.clone()).or_default();
        declared.extend(body.iter().filter_map(|item| match item {
            ModelBodyItem::Method { method, .. } if own.iter().any(|e| e.makes(method)) || HOOKS.contains(&method.name.as_str()) => {
                Some((method.name.clone(), method.signature.clone()?))
            }
            _ => None,
        }));
        model.body = body;
    }
    app.embedded_documents.extend(all.iter().filter(|e| !e.is_inside()).map(|e| ((e.owner.clone(), e.name.clone()), (e.target.clone(), e.is_list()))));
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
                line!("found = []\nvalue.each {{ |one| found.push(__embed_{}(one)) }}\nself.{}.{HOLD}(found)\n@__written.push(name)", e.name, e.name);
            }
            _ => line!("__put_{0}(__embed_{0}(value))", e.name),
        }
        line!("end\ntrue");
    }
    line!("else false\nend\nend");
    for e in own {
        line!("def __embed_{}(value)\nraise TypeError, \"{}#{} has a #{{value.class}}, not a document\" unless value.is_a?(Hash)", e.name, owner.0, e.name);
        line!("{}.{DECODE}(value)\nend", e.target.0);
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
    line!("else nil\nend\nend\ndef __inside\nfound = __no_documents");
    for e in own {
        match e.how {
            Embedding::Many => line!("self.{}.to_a.each {{ |document| found.push(document) }}", e.name),
            _ => line!("document = {0}\nfound.push(document) unless document.nil?", e.held()),
        }
    }
    line!("found\nend\ndef __let_go(name, document)\ncase name");
    for e in own {
        line!("when {:?}", e.stored.as_str());
        match e.how {
            Embedding::Many => line!("self.{}.let_go(document)", e.name),
            _ => line!("held = {0}\nif !held.nil? && held.equal?(document)\n{0} = nil\n@__written.delete(name)\nend", e.held()),
        }
    }
    line!("end\nnil\nend\ndef __unembed");
    for e in own {
        line!("{} = nil", e.held());
    }
    line!("__forget_whole\nnil\nend\nend");
    typed(&src, owner, |method| {
        let name = method.name.as_str();
        let answer = match name {
            "__embeds" => Ty::Array { elem: Ty::Str.into() },
            "__inside" => Ty::Array { elem: Ty::Untyped.into() },
            "__embed" => Ty::Bool,
            "__embedded" | "__embedded_json" => Ty::Untyped,
            "__unembed" | "__let_go" => Ty::Nil,
            _ => own.iter().find(|e| name == format!("__embed_{}", e.name)).map_or(Ty::Untyped, |e| class(&e.target)),
        };
        signed(&method.params, |param| if param == "name" { Ty::Str } else { Ty::Untyped }, answer)
    })
}

/// What a document that is kept inside others has for the runtime.
fn seats(own: &[&Embedded], owner: &ClassId) -> Vec<ModelBodyItem> {
    let mut src = String::from("class Document\ndef __inside_only?\ntrue\nend\ndef __unseat\n");
    for e in own {
        writeln!(src, "{} = nil", e.held()).expect("write to a String");
    }
    src.push_str("__put(nil)\nnil\nend\nend\n");
    typed(&src, owner, |method| signed(&method.params, |_| Ty::Untyped, if method.name.as_str() == "__unseat" { Ty::Nil } else { Ty::Bool }))
}

/// What the class of an `embeds_many` does itself. None for what is asked of an Array of its documents, and an error for
/// what is not modeled.
pub(super) fn on_list(expr: &Expr, target: &ClassId) -> Result<Option<Expr>, String> {
    let ExprNode::Send { recv: Some(recv), method, args, block, .. } = &*expr.node else { return Ok(None) };
    let (at, name) = (expr.span, method.as_str());
    let call = |method: &str, args: Vec<Expr>| Ok(Some(send(at, Some(recv.clone()), method, args)));
    // What it has in common with a has_many's.
    const SHARED: &[&str] = &["build", "new", "create", "create!", "<<", "push", "append", "concat", "delete", "delete_all", "destroy_all", "clear"];
    if SHARED.contains(&name)
        && !(matches!(name, "delete_all" | "destroy_all") && !args.is_empty())
        && let Some(mut made) = super::document_relations::on_list(expr, target)?
    {
        // `push` of one in an Array sends what `push` of it alone does, and `concat` does not.
        if let ExprNode::Send { method, .. } = &mut *made.node
            && method.as_str() == "add_all"
            && name != "concat"
        {
            *method = Symbol::from("add_each");
        }
        return Ok(Some(made));
    }
    match (name, args.as_slice(), block) {
        ("size" | "length", [], None) => call("size", Vec::new()),
        ("count" | "exists?" | "first" | "last", [], None) => call(name, Vec::new()),
        ("empty?" | "blank?" | "none?", [], None) => call("empty?", Vec::new()),
        ("any?" | "present?", [], None) => call("any?", Vec::new()),
        ("find", [id], None) if !matches!(&*id.node, ExprNode::Hash { .. } | ExprNode::Array { .. }) => call("find", vec![id.clone()]),
        ("find", [_, ..], _) => Err("`find` of embedded documents is modeled for one id".to_string()),
        ("delete_one", [document], None) => call("remove", vec![document.clone()]),
        ("pop", [], None) => call("take_last", Vec::new()),
        ("shift", [], None) => call("take_first", Vec::new()),
        _ if CHANGES.contains(&name) => Err(format!("`{name}` of embedded documents is not modeled yet")),
        ("first" | "last", [_], None) => Ok(None),
        ("delete_all" | "destroy_all", [_], None) => Ok(None),
        ("where", [given], None) if super::document_criteria::is_given(given) => Ok(None),
        _ if QUERIES.contains(&name) && block.is_none() => match canonical(name, args) {
            Ok(Some(_)) => Ok(None),
            Ok(None) => Err(format!("`{name}` of embedded documents is not modeled: `select` or `sort_by` asks the same of their list")),
            Err(why) => Err(format!("`{name}` of embedded documents: {why}")),
        },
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
        let made = made.trim_end_matches(['?', '=']);
        made == name || ["has_", "build_", "create_", "__put_", "__seat_"].iter().any(|prefix| made.strip_prefix(prefix) == Some(name))
    }

    /// Why `called` can't be had, where it would write this relation or make a document in it.
    pub(super) fn unwritten(&self, called: &str) -> Option<String> {
        let name = self.name.as_str();
        let makes = called.strip_prefix("build_").or_else(|| called.strip_prefix("create_")) == Some(name);
        if self.is_inside() {
            if makes {
                return Some(format!("`{called}` is not modeled: a document is made before those inside it"));
            }
            return (called.strip_suffix('=') == Some(name) && self.within.is_none())
                .then(|| format!("`{called}` is not modeled: {} has several relations of {}", self.target.0, self.owner.0));
        }
        None
    }

    /// The call that tells `document` where it is.
    fn seat(&self, document: &str, owner: &str) -> String {
        let inverse = self.inverse.as_ref().expect("a relation with no other side is refused");
        format!(
            "{document}.__seat_in({owner}, {:?}, {}, {}, {})\n{document}.__seat_{inverse}({owner})",
            self.stored.as_str(),
            self.is_list(),
            self.cascades,
            self.touches
        )
    }

    fn items(&self) -> Vec<ModelBodyItem> {
        let (name, held, target) = (self.name.as_str(), self.held(), self.target.0.as_str());
        let mut src = String::from("class Document\n");
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        let list = list_name(&self.owner, &self.name);
        let check = format!("__check_{name}");
        match self.how {
            Embedding::Many => {
                line!("def {name}\nlist = {held}\nif list.nil?\nlist = {}.new(self)\n{held} = list\nend\nlist\nend", list.0);
                line!("def {name}=(documents)\nself.{name}.replace(documents)\nnil\nend");
                line!("def {name}?\nself.{name}.any?\nend\ndef has_{name}?\nself.{name}.any?\nend");
                line!("def {check}\nheld = {held}\nerrors.add(:{name}, :invalid) unless held.nil? || held.allowed?\nnil\nend\nend");
            }
            Embedding::One => {
                line!("def {name}\n{held}\nend\ndef {name}?\n!{held}.nil?\nend\ndef has_{name}?\n!{held}.nil?\nend");
                line!("def {check}\nheld = {held}\nerrors.add(:{name}, :invalid) unless held.nil? || __allows?(held)\nnil\nend");
                // The one it had is destroyed, by an update of its own where nothing is written over it.
                line!("def {name}=(document)\nMongoidDocument.refuse(\"`{name}=` with what is no {target}\") unless document.nil? || document.is_a?({target})");
                line!("before = {held}\nreturn nil if document.nil? && before.nil?\nreturn nil if !document.nil? && !before.nil? && before.equal?(document)");
                let refused = if self.cascades { format!("__refuse_cascading_out({name:?}) if document.nil?\n") } else { String::new() };
                line!("if __assigning?\n{refused}__put_{name}(document)\n__send_none({0:?}) if document.nil?\n__removed.delete({0:?}) unless document.nil?\nreturn nil\nend", self.stored.as_str());
                line!("stored = persisted?\nbefore.__destroy_as(document.nil?) if stored && !before.nil?");
                line!("__put_{name}(document)\ndocument.save if stored && !document.nil?\nnil\nend");
                line!("def __put_{name}(document)\nbefore = {held}\nbefore.__unseat unless before.nil?\n{held} = document");
                line!("unless document.nil?\n{}\nend", self.seat("document", "self"));
                line!("__note_within({:?}, !document.nil?, !before.nil?)\nnil\nend", self.stored.as_str());
                line!("def build_{name}(attributes = {{}})\ndocument = {target}.new(attributes)\n__put_{name}(document)\ndocument\nend");
                line!("def create_{name}(attributes = {{}})\ndocument = build_{name}(attributes)\ndocument.save\ndocument\nend\nend");
            }
            Embedding::In => {
                line!("def {name}\n{held}\nend\ndef {name}?\n!{held}.nil?\nend\ndef has_{name}?\n!{held}.nil?\nend");
                line!("def __seat_{name}(owner)\n{held} = owner\nnil\nend");
                // It is put there, and stored when either of them is saved.
                if let Some((within, many)) = &self.within {
                    line!("def {name}=(owner)\nbefore = {held}\nif owner.nil?");
                    line!("MongoidDocument.refuse(\"`{name} = nil`, which Mongoid does not store,\") unless before.nil?\nreturn nil\nend");
                    line!("return nil if !before.nil? && before.equal?(owner)");
                    if *many {
                        line!("owner.{within}.add(self)\nnil\nend");
                    } else {
                        line!("owner.__put_{within}(self)\nnil\nend");
                    }
                }
                line!("end");
            }
        }
        let made = typed(&src, &self.owner, |method| {
            let many = || Ty::Array { elem: class(&self.target).into() };
            let answer = match method.name.as_str() {
                called if called == name && self.is_list() => class(&list),
                called if called == name => or_nil(class(&self.target)),
                called if called.ends_with('?') => Ty::Bool,
                called if called.starts_with("build_") || called.starts_with("create_") => class(&self.target),
                _ => Ty::Nil,
            };
            let typed = |param: &str| match param {
                "attributes" => Ty::Hash { key: Ty::Sym.into(), value: Ty::Untyped.into() },
                "documents" => or_nil(many()),
                _ => or_nil(class(&self.target)),
            };
            signed(&method.params, typed, answer)
        });
        if self.is_inside() {
            return made;
        }
        // Mongoid validates what is embedded with the document it is in.
        let rule = ValidationRule::Custom { method: Symbol::from(check.as_str()), if_method: None, unless_method: None };
        std::iter::once(validation(&check, rule)).chain(made).collect()
    }

    /// The class of an `embeds_many`'s documents.
    fn list_class(&self) -> Option<LibraryClass> {
        let name = list_name(&self.owner, &self.name);
        let (class_name, owner, target, stored) = (name.0.as_str(), self.owner.0.as_str(), self.target.0.as_str(), self.stored.as_str());
        let mut src = String::new();
        macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }
        line!("class {class_name}\ndef initialize(owner)\n@owner = owner\n@held = []\nend");
        line!("def {HOLD}(documents)\n@held = documents\ndocuments.each {{ |document| seat(document) }}\nnumber\nnil\nend");
        line!("def seat(document)\n{}\nnil\nend", self.seat("document", "@owner"));
        line!("def number\n@held.each_with_index {{ |document, i| document.__move_to(i) }}\nnil\nend");
        // A copy: what a program does to an Array of them changes no document.
        line!("def to_a\n@held.dup\nend\ndef size\n@held.length\nend\ndef empty?\n@held.empty?\nend\ndef any?\n!@held.empty?\nend");
        // Only those that are stored.
        line!("def count\n@held.count {{ |document| document.persisted? }}\nend\ndef exists?\n@held.any? {{ |document| document.persisted? }}\nend");
        line!("def first\n@held.first\nend\ndef last\n@held.last\nend");
        line!("def find(id)\nraise Mongoid::Errors::InvalidFind.new if id.nil?\n@held.each {{ |document| return document if document.id.to_s == id.to_s }}");
        line!("raise Mongoid::Errors::DocumentNotFound.new({target:?}, id.to_s)\nend");
        line!("def allowed?\nall = true\n@held.each {{ |document| all = false unless @owner.__allows?(document) }}\nall\nend");
        // Nothing is sent by these.
        line!("def among?(id)\n@held.any? {{ |had| MongoidCodec.same?(had.id, id) }}\nend");
        line!("def add(document)\nbefore = !@held.empty?\nseat(document)\n@held.push(document) unless among?(document.id)\nnumber");
        line!("@owner.__note_within({stored:?}, true, before)\nnil\nend");
        // In place, as a criteria made before has the same Array until it is used.
        line!("def let_go(document)\nbefore = !@held.empty?\nplace = @held.index {{ |had| MongoidCodec.same?(had.id, document.id) }}\n@held.delete_at(place) unless place.nil?\nnumber");
        line!("@owner.__note_within({stored:?}, !@held.empty?, before)\nnil\nend");
        line!("def add_built(document)\nadd(document)\ndocument\nend");
        line!("def refuse_unsaved\nraise Mongoid::Errors::UnsavedDocument.new({owner:?}, {target:?}) unless @owner.persisted?\nnil\nend");
        line!("def save_built(document)\nadd(document)\nrefuse_unsaved\ndocument.save\ndocument\nend");
        line!("def save_built!(document)\nadd(document)\nrefuse_unsaved\ndocument.save!\ndocument\nend");
        line!("def <<(document)\nadd(document)\ndocument.save if @owner.persisted? && !@owner.__assigning?\nself\nend");
        line!("def add_each(documents)\nif documents.length == 1\ndocuments.each {{ |document| self << document }}\nelse\nadd_all(documents)\nend\nself\nend");
        line!("def add_all(documents)\nadd_at_once(documents, false) unless documents.empty?\nself\nend");
        // Where one is not valid none is stored, and those before it have run their callbacks.
        line!("def add_at_once(documents, replaces)\nstored = @owner.persisted?\nvalid = true\ngiven = []\nadded = []\ndocuments.each do |document|");
        line!("next if among?(document.id)\nadd(document)\nadded.push(document)\nif stored\nif document.valid?(:create)\ndocument.__before_batch\nelse\nvalid = false\nend\nend");
        line!("given.push(document.__to_bson_document) if stored\nend");
        line!("if stored && valid\nif replaces\n@owner.__change_within(\"$set\", {stored:?}, given)\nelsif !given.empty?\n@owner.__change_within(\"$push\", {stored:?}, {{ \"$each\" => given }})\nend");
        line!("added.each {{ |document| document.__after_batch }}\nend\nnil\nend");
        line!("def same_order?(documents)\nreturn false unless documents.length == @held.length\nsame = true");
        line!("documents.each_with_index {{ |document, i| same = false unless MongoidCodec.same?(@held[i].id, document.id) }}\nsame\nend");
        line!("def forget_all\ngone = @held.dup\ngone.each do |document|\nlet_go(document)\ndocument.__unseat\ndocument.__note_gone\nend\nnil\nend");
        let refused = if self.cascades { format!("@owner.__refuse_cascading_out({:?})\n", self.name.as_str()) } else { String::new() };
        line!("def replace(documents)\ngiven = documents.nil? ? [] : documents\nif given.empty?\nif @owner.__assigning? && !@held.empty?\n{refused}forget_all\n@owner.__send_none({stored:?})\nelse\nremove_at_once(false)\nend\nreturn nil\nend");
        line!("return nil if same_order?(given)");
        // Among other attributes they are stored with those.
        line!("@held = []\nif @owner.__assigning?\ngiven.each {{ |document| add(document) }}\n@owner.__send_whole({stored:?})\nelse\nadd_at_once(given, true)\nend\nnil\nend");
        line!("def remove(document)\n@held.each do |had|\nnext unless MongoidCodec.same?(had.id, document.id)\nhad.delete\nhad.__unseat\nreturn had\nend\nnil\nend");
        line!("def take_first\nfound = @held.first\nfound.nil? ? nil : remove(found)\nend\ndef take_last\nfound = @held.last\nfound.nil? ? nil : remove(found)\nend");
        line!("def remove_all\nremove_at_once(false)\nend\ndef destroy_each\nremove_at_once(true)\nend");
        // None of them has an owner by the time of its `after_destroy`, so none touches it.
        line!("def remove_at_once(destroys)\nremove_those(@held.dup, destroys)\nend");
        // Where none matches, Mongoid stores an empty list, as it does for a list with none.
        line!("def remove_matching(filter, destroys)\nremove_those({CRITERIA}.narrow(filter).matched.dup, destroys)\nend\ndef {CRITERIA}\n{}.new(@held, {{}}, {{}}, 0, -1, [])\nend", criteria_name(&self.target).0);
        line!("def remove_those(gone, destroys)\ngone.each do |document|\ndocument.__before_destroy if destroys\nlet_go(document)\ndocument.__unseat\nend");
        line!("if @owner.persisted?\nif gone.empty?\n@owner.__change_within(\"$set\", {stored:?}, [])\nelse");
        line!("@owner.__change_within(\"$pull\", {stored:?}, {{ \"_id\" => {{ \"$in\" => gone.map {{ |document| document.id }} }} }})\nend\nend");
        line!("gone.each do |document|\ndocument.after_destroy if destroys\ndocument.__note_gone\nend\ngone.length\nend");
        line!("def remove_keys\ngone = @held.dup\nreturn self if gone.empty?\ngone.each do |document|\nlet_go(document)\ndocument.__unseat\nend");
        line!("@owner.__change_within(\"$unset\", {stored:?}, true) if @owner.persisted?");
        line!("gone.each do |document|\ndocument.__forget_stored\ndocument.__note_gone\nend\nself\nend\nend");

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
                CRITERIA => class(&criteria_name(&self.target)),
                "size" | "count" | "remove_all" | "destroy_each" | "remove_at_once" | "remove_matching" | "remove_those" => Ty::Int,
                "first" | "last" | "remove" | "take_first" | "take_last" => or_nil(class(&self.target)),
                "find" | "add_built" | "save_built" | "save_built!" => class(&self.target),
                "<<" | "add_each" | "add_all" | "remove_keys" => class(&name),
                called if called.ends_with('?') => Ty::Bool,
                _ => Ty::Nil,
            };
            let called = method.name.as_str();
            let typed = |param: &str| match param {
                "owner" => class(&self.owner),
                "documents" if called == "replace" => or_nil(many()),
                "documents" | "gone" => many(),
                "filter" => Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() },
                // The runtime's, which knows no class of the app's.
                "document" if called == "let_go" => Ty::Untyped,
                "document" => class(&self.target),
                "destroys" | "replaces" => Ty::Bool,
                _ => Ty::Untyped,
            };
            method.signature = Some(signed(&method.params, typed, answer));
            finish(method, &name);
        }
        Some(made)
    }
}

//! A document model's codec, on the ruby family: `__to_bson_document`, the
//! document an insert sends, and `self.__from_bson_document(doc)`, the record
//! a stored one is. Nothing else reads or writes a model's `BSON::Document`.
//!
//! The fields go out under their stored names in the order `@__written` has
//! them (`document_accessors`), which leaves out those never assigned and
//! has null for those assigned nil. The driver picks int32 or int64 by value
//! and cuts a time to its millisecond, as the gem does for Mongoid.
//!
//! Coming in, each value goes to its field's ivar without the field's writer,
//! as in Mongoid, then the fields the document lacks get their defaults.
//! Two kinds of value no ivar can hold as stored: one under a name no field
//! has, and one that is not of the class its field's ivar holds, which the
//! field reads as Mongoid's reader does (`runtime/ruby/mongoid/codec.rb`). On
//! CRuby that is every decimal in a `BigDecimal` field, since the gem reads a
//! BigDecimal and the ivar holds a Decimal128. `@__kept` holds both kinds, and
//! they are written as they came until the field is assigned.
//!
//! A record and a document share no Array or Hash, either way.
//!
//! What a record holds once its fields are read is what it is compared with when it is saved, so the defaults it then
//! gets are changes, and its next update sends them.
//!
//! With them come the three reads of `Mongoid::Store` the runtime can't make without knowing the model:
//! `self._adapter_all`, `self._adapter_find_by_id(id)` and `self._adapter_count`. `runtime/ruby/mongoid/document.rb` calls
//! them where a row's model has those that send SQL.
//!
//! And the four that answer a query with documents, which `lower::arel::document_visitor` calls: `self.__query`,
//! `self.__query_first`, `self.__query_by` and `self.__query_find`.
//!
//! And `self.collection`, the driver's own, unless the model says what that is.

use std::fmt::Write;

use crate::dialect::{DocumentIndex, FieldType, IndexKey, IndexOption, MethodDef, MethodReceiver, Model, Storage};
use crate::ident::{ClassId, Symbol};
use crate::lower::document_accessors::{
    field_type, ivar, parse, APPLY_FIXED_DEFAULTS, APPLY_LATE_DEFAULTS, CHANGED, HELD, KEEP, REMOVED, SETTLE, STORED, WRITTEN,
};
use crate::lower::document_embedded;
use crate::lower::model_to_library::fn_sig;
use crate::lower::model_to_library::schema::model_declares_after_initialize;
use crate::schema::{Column, Table};
use crate::ty::Ty;

pub(super) const ENCODE: &str = "__to_bson_document";
pub(super) const DECODE: &str = "__from_bson_document";
const LOAD: &str = "__load_bson_document";
const RELOAD: &str = "__reload_bson_document";
const ALL: &str = "_adapter_all";
const FIND: &str = "_adapter_find_by_id";
const COUNT: &str = "_adapter_count";
const COLLECTION: &str = "collection";
/// What builds the indexes a document declares, and what drops those its collection has.
pub(crate) const CREATE_INDEXES: &str = "create_indexes";
const REMOVE_INDEXES: &str = "remove_indexes";

/// The documents a filter matches.
pub(crate) const QUERY: &str = "__query";
/// The first of them, or nil.
pub(crate) const QUERY_FIRST: &str = "__query_first";
/// The first with the values of a `find_by`, or an error.
pub(crate) const QUERY_BY: &str = "__query_by";
/// The one with an id, or an error.
pub(crate) const QUERY_FIND: &str = "__query_find";

/// What a query called on a document's class answers, and nothing for another name.
pub(crate) fn query_answer(model: &ClassId, name: &str) -> Option<Ty> {
    let one = Ty::Class { id: model.clone(), args: vec![].into() };
    match name {
        QUERY => Some(Ty::Array { elem: one.into() }),
        QUERY_FIRST => Some(Ty::Union { variants: vec![one, Ty::Nil].into() }),
        QUERY_BY | QUERY_FIND => Some(one),
        _ => None,
    }
}

/// What is called on a document that no source of the app defines: its queries, and its codec.
pub(crate) fn register(model: &ClassId, info: &mut crate::analyze::ClassInfo) {
    for name in QUERIES {
        info.class_methods.insert(Symbol::from(name), query_answer(model, name).expect("a query's answer"));
    }
    for name in [CREATE_INDEXES, REMOVE_INDEXES] {
        info.class_methods.entry(Symbol::from(name)).or_insert(Ty::Bool);
    }
    let codec = super::document_embedded::codec(model);
    info.class_methods.extend(codec.class_methods);
    info.instance_methods.extend(codec.instance_methods);
}

/// The methods [`query_answer`] knows.
pub(crate) const QUERIES: [&str; 4] = [QUERY, QUERY_FIRST, QUERY_BY, QUERY_FIND];

/// Whether a document has a generated method or instance variable of this name, which the app then can't give it.
pub(crate) fn is_generated(name: &str) -> bool {
    matches!(name, ENCODE | DECODE | LOAD | RELOAD | APPLY_FIXED_DEFAULTS | APPLY_LATE_DEFAULTS | STORED | WRITTEN | KEEP | "__kept" | "__given")
        || document_embedded::HOOKS.contains(&name)
        || matches!(name, CHANGED | REMOVED | HELD | SETTLE)
        || QUERIES.contains(&name)
        || name.starts_with("__default_")
}

/// The statements that put the stored `value` in the field `col`.
fn load(model: &Model, col: &Column) -> String {
    let (reader, own) = match field_type(model, col) {
        FieldType::String => ("string", "value.is_a?(String)"),
        FieldType::Integer => ("held_integer", "value.is_a?(Integer)"),
        FieldType::Float => ("float", "value.is_a?(Float)"),
        // Kept as it came by either driver, so that a decimal read is told from one assigned (`HELD`).
        FieldType::BigDecimal => ("held_decimal", "false"),
        FieldType::Boolean => ("boolean", "value == true || value == false"),
        FieldType::Time | FieldType::DateTime => ("time", "value.is_a?(Time)"),
        FieldType::Date => ("date", "value.is_a?(Time)"),
        // An id's field holds whatever is there, and a list's or a document's nothing else.
        FieldType::ObjectId => return format!("{} = MongoidCodec.plain(value)\n@__kept[name] = value if value.is_a?(BSON::Decimal128)\n", ivar(col)),
        FieldType::Array => return format!("{} = MongoidCodec.list(value, \"{}#{}\")\n", ivar(col), model.name.0, col.name),
        FieldType::Hash => return format!("{} = MongoidCodec.document(value, \"{}#{}\")\n", ivar(col), model.name.0, col.name),
    };
    format!("{} = MongoidCodec.{reader}(value)\n@__kept[name] = MongoidCodec.kept(value) unless value.nil? || {own}\n", ivar(col))
}

fn source(model: &Model, table: &Table) -> String {
    let mut src = String::from("class Document\n");
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }

    line!("def {ENCODE}\ndoc = BSON::Document.new\n@__written.each {{ |name| doc[name] = MongoidCodec.sent({STORED}(name)) }}\ndoc\nend");
    // `HYDRATE_ATTRS`, as a row's: `new` then leaves the fields, their defaults and `after_initialize` alone.
    line!("def self.{DECODE}(doc)\nrecord = new(ActiveRecord::Base::HYDRATE_ATTRS)\nrecord.{LOAD}(doc)\nrecord\nend");

    line!("def {LOAD}(doc)\ndoc.each do |name, value|\ncase name");
    for col in &table.columns {
        line!("when {:?}\n{}", col.name_in_database().as_str(), load(model, col));
    }
    // What is embedded is no field's value, and its hook notes the name where there is any.
    let embeds = document_embedded::embeds(model);
    line!("else\n{}@__kept[name] = MongoidCodec.kept(value)\nend\n@__written.push(name)\nend", if embeds { "next if __embed(name, value)\n" } else { "" });
    line!("mark_persisted!\n_note_hydrated\n{APPLY_FIXED_DEFAULTS}\n{APPLY_LATE_DEFAULTS}");
    if model_declares_after_initialize(model) {
        line!("after_initialize");
    }
    line!("nil\nend");
    line!("def {RELOAD}(doc)");
    for col in &table.columns {
        line!("{} = nil", ivar(col));
    }
    line!("@__written.clear\n@__kept.clear\n{}{LOAD}(doc)\nend", if embeds { "__unembed\n" } else { "" });
    // Mongoid's commands: neither a sort nor a limit is sent.
    let collection = table.name.as_str();
    line!("def self.{ALL}\nfound = []\nMongoid::Store.each({collection:?}, {{}}, {{}}, 0, 0) {{ |doc| found.push({DECODE}(doc)) }}\nfound\nend");
    line!("def self.{FIND}(id)\ndoc = Mongoid::Store.find_one({collection:?}, {{ \"_id\" => id }})\ndoc.nil? ? nil : {DECODE}(doc)\nend");
    line!("def self.{COUNT}\nMongoid::Store.count({collection:?}, {{}})\nend");
    line!("def self.{QUERY}(filter, sort, skip, limit)\nfound = []\nMongoid::Store.each({collection:?}, filter, sort, skip, limit) {{ |doc| found.push({DECODE}(doc)) }}\nfound\nend");
    line!("def self.{QUERY_FIRST}(filter, sort, skip)\ndoc = Mongoid::Store.first({collection:?}, filter, sort, skip, 1)\ndoc.nil? ? nil : {DECODE}(doc)\nend");
    let class = model.name.0.as_str();
    line!("def self.{QUERY_BY}(filter, sort, skip, limit, asked)\n{DECODE}(MongoidQuery.find_by({class:?}, {collection:?}, filter, sort, skip, limit, asked))\nend");
    line!("def self.{QUERY_FIND}(filter, sort, skip, limit, id)\n{DECODE}(MongoidQuery.find({class:?}, {collection:?}, filter, sort, skip, limit, id))\nend");
    let own = |name: &str| {
        model.methods().any(|m| m.name.as_str() == name && m.receiver == MethodReceiver::Class) || model.scopes().any(|s| s.name.as_str() == name)
    };
    if !own(COLLECTION) {
        line!("def self.{COLLECTION}\nMongoid::Store.collection({collection:?})\nend");
    }
    let declared = indexes(model);
    if !own(CREATE_INDEXES) {
        line!("def self.{CREATE_INDEXES}");
        for index in declared {
            line!("Mongoid::Store.create_index({collection:?}, {}, {})", keys(index), options(index));
        }
        line!("true\nend");
    }
    if !own(REMOVE_INDEXES) {
        // Mongoid looks where the declared ones are kept, so with none it drops none.
        let drop = if declared.is_empty() { String::new() } else { format!("Mongoid::Store.remove_indexes({collection:?})\n") };
        line!("def self.{REMOVE_INDEXES}\n{drop}true\nend");
    }
    line!("end");
    src
}

/// The indexes `model` declares.
pub(crate) fn indexes(model: &Model) -> &[DocumentIndex] {
    match &model.storage {
        Storage::Document { indexes, .. } => indexes,
        Storage::Relational => &[],
    }
}

fn keys(index: &DocumentIndex) -> String {
    let key = |key: &IndexKey| match key {
        IndexKey::Ascending => "1".to_string(),
        IndexKey::Descending => "-1".to_string(),
        IndexKey::Kind(kind) => format!("{kind:?}"),
    };
    let keys: Vec<_> = index.keys.iter().map(|(path, kind)| format!("{path:?} => {}", key(kind))).collect();
    format!("{{ {} }}", keys.join(", "))
}

fn options(index: &DocumentIndex) -> String {
    let option = |option: &IndexOption| match option {
        IndexOption::Flag(flag) => flag.to_string(),
        IndexOption::Number(number) => number.to_string(),
        IndexOption::Text(text) => format!("{text:?}"),
    };
    let options: Vec<_> = index.options.iter().map(|(name, value)| format!("{name}: {}", option(value))).collect();
    format!("{{ {} }}", options.join(", "))
}

fn signature(model: &Model, name: &str) -> Ty {
    let class = |id: ClassId| Ty::Class { id, args: vec![].into() };
    let document = || class(ClassId(Symbol::from("BSON::Document")));
    if let Some(answer) = query_answer(&model.name, name) {
        let hash = || Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() };
        let mut params = vec![(Symbol::from("filter"), hash()), (Symbol::from("sort"), hash()), (Symbol::from("skip"), Ty::Int)];
        if name != QUERY_FIRST {
            params.push((Symbol::from("limit"), Ty::Int));
        }
        match name {
            QUERY_BY => params.push((Symbol::from("asked"), Ty::Array { elem: Ty::Array { elem: Ty::Untyped.into() }.into() })),
            QUERY_FIND => params.push((Symbol::from("id"), Ty::Untyped)),
            _ => {}
        }
        return fn_sig(params, answer);
    }
    match name {
        ENCODE => fn_sig(vec![], document()),
        DECODE => fn_sig(vec![(Symbol::from("doc"), document())], class(model.name.clone())),
        ALL => fn_sig(vec![], Ty::Array { elem: class(model.name.clone()).into() }),
        FIND => fn_sig(vec![(Symbol::from("id"), Ty::Untyped)], Ty::Union { variants: vec![class(model.name.clone()), Ty::Nil].into() }),
        COUNT => fn_sig(vec![], Ty::Int),
        CREATE_INDEXES | REMOVE_INDEXES => fn_sig(vec![], Ty::Bool),
        COLLECTION => fn_sig(vec![], class(ClassId(Symbol::from("Mongo::Collection")))),
        _ => fn_sig(vec![(Symbol::from("doc"), document())], Ty::Nil),
    }
}

/// Add the codec's methods to those of a document model.
pub(crate) fn push(methods: &mut Vec<MethodDef>, model: &Model, table: &Table) {
    let mut written = parse(&source(model, table), "<mongoid_codec>", &format!("the codec of `{}`", model.name.0));
    for method in &mut written {
        method.signature = Some(signature(model, method.name.as_str()));
        method.enclosing_class = Some(model.name.0.clone());
        method.name_span = crate::span::Span::synthetic();
    }
    methods.extend(written);
}

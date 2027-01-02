//! A document model's constructor and accessors, on the ruby family: the
//! casts are Mongoid's (`runtime/ruby/mongoid/cast.rb`), not ActiveModel's.
//!
//! Each field has an ivar that holds what the document stores, `@__field_code`
//! for `code`: Mongoid has none for a field, so the app and the runtime may
//! have an `@code` of their own. `@__written` lists the stored names in the
//! order they were first written, which is the order an insert writes them
//! in, and tells a field assigned nil from one never assigned. `@__kept` has
//! the stored values no ivar holds as they are (`lower::mongoid_codec`), each
//! until its field is assigned. `attributes` and `__stored` read the three.
//! `@__given` has what each field was assigned, before its cast, under the
//! name it was assigned by.
//!
//! `@__changed` is Mongoid's `changed_attributes`: what each field held before
//! its first change since the document was loaded or saved, by its stored name
//! and in the order they changed. A list or a Hash is in it, as a copy, from
//! the first time it is read, as the program may change it in place.
//! `changes_to_save` has those that differ now. `@__removed` names the fields
//! `remove_attribute` took out of a stored document, which the next update
//! unsets.
//!
//! `new` follows Mongoid: the id and the fixed defaults first, then what it
//! was given, in that order, then the defaults that are lambdas or `false`
//! for the fields still not written.
//!
//! Written as Ruby and parsed, as `ingest::active_model_attributes` does, in
//! place of the methods `push_schema_methods` made from the columns.

use std::collections::BTreeSet;
use std::fmt::Write;

use crate::analyze::indifferent;
use crate::dialect::{AccessorKind, FieldType, MethodDef, MethodReceiver, Model, Storage, ValidationRule};
use crate::ident::{ClassId, Symbol};
use crate::lower::model_to_library::fn_sig;
use crate::lower::model_to_library::schema::model_declares_after_initialize;
use crate::schema::{Column, ColumnType, Table};
use crate::ty::{FnTy, Param, ParamKind, Ty};

/// The column methods that read a row's text or write SQL's, which no document has. The runtime's
/// `Base` answers for the ones it calls.
const ROW_METHODS: &[&str] = &["fill_timestamps", "_clear_for_dup", "_clear_key_for_dup", "_settle_held_columns", "attributes_before_type_cast"];

pub(super) const APPLY_FIXED_DEFAULTS: &str = "__apply_fixed_defaults";
pub(super) const APPLY_LATE_DEFAULTS: &str = "__apply_late_defaults";
pub(super) const STORED: &str = "__stored";
pub(super) const WRITTEN: &str = "__written";
/// What each changed field held before.
pub(super) const CHANGED: &str = "__changed";
/// The fields taken out of a stored document since it was loaded or saved.
pub(super) const REMOVED: &str = "__removed";
/// What a field holds, for `CHANGED`: as `STORED`, but a decimal that was read is a BigDecimal until one is assigned.
/// Mongoid's is, and equals no Decimal128, so one changed and changed back is sent.
pub(super) const HELD: &str = "__held";
/// Makes what the record holds the stored document.
pub(super) const SETTLE: &str = "__settle";
/// Moves `updated_at`, for a document inside this one that is saved.
pub(crate) const STAMP: &str = "__stamp";
/// What `inspect` answers, which a model or a module it includes may define itself.
const INSPECTED: &str = "__inspected";
const DATABASE_NAME: &str = "__database_name";
const SERIALIZED: &str = crate::ingest::own_serializable_hash::COLUMNS;
/// Takes a stored value that no field has.
pub(super) const KEEP: &str = "__keep";

/// The variable that holds the field. The key's is the runtime's own `@id`.
pub(super) fn ivar(col: &Column) -> String {
    if col.primary_key { format!("@{}", col.name) } else { format!("@__field_{}", col.name) }
}

/// Whether a field has `<field>_raw`, its text for a view's JSON.
pub(super) fn has_text_reader(ty: FieldType) -> bool {
    matches!(ty, FieldType::Time | FieldType::DateTime | FieldType::Date)
}

pub(super) fn field_type(model: &Model, col: &Column) -> FieldType {
    if let Storage::Document { types, .. } = &model.storage
        && let Some(declared) = types.get(&col.name)
    {
        return *declared;
    }
    // The key and the timestamps, which no `field` declares.
    if col.col_type == ColumnType::ObjectId { FieldType::ObjectId } else { FieldType::Time }
}

fn cast(ty: FieldType) -> &'static str {
    match ty {
        FieldType::String => "string",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::BigDecimal => "decimal",
        FieldType::Boolean => "boolean",
        FieldType::Date => "date",
        FieldType::Time | FieldType::DateTime => "time",
        FieldType::ObjectId => "object_id_of",
        FieldType::Array => "list",
        FieldType::Hash => "document",
    }
}

/// What the reader answers for the field.
fn read(model: &Model, col: &Column) -> String {
    let value = ivar(col);
    // What the record holds as it came is read again: a NaN raises here, not when it is loaded.
    let or_kept = |reader: &str, held: String| {
        let stored = col.name_in_database();
        format!("{value}.nil? && @__kept.key?({0:?}) ? MongoidCodec.{reader}(@__kept[{0:?}]) : {held}", stored.as_str())
    };
    match field_type(model, col) {
        FieldType::Integer => or_kept("integer", value.clone()),
        FieldType::BigDecimal => or_kept("decimal_read", format!("MongoidCast.decimal_value({value})")),
        FieldType::Date => format!("MongoidCast.date_value({value})"),
        FieldType::Time => format!("MongoidCast.time_value({value})"),
        FieldType::DateTime => format!("MongoidCast.datetime_value({value})"),
        // An id's field may hold a list of them.
        FieldType::Array | FieldType::Hash | FieldType::ObjectId if !col.primary_key => {
            format!("_note_read({:?}, {value})\n{value}", col.name_in_database().as_str())
        }
        _ => value,
    }
}

/// The type the reader answers with, nil apart. Not `BSON::ObjectId` for an id: text that is no id is kept.
fn reader_ty(ty: FieldType) -> Ty {
    let class = |name: &str| Ty::Class { id: ClassId(Symbol::from(name)), args: vec![].into() };
    let value = match ty {
        FieldType::String => Ty::Str,
        FieldType::Integer => Ty::Int,
        FieldType::Float => Ty::Float,
        FieldType::BigDecimal => class("BigDecimal"),
        FieldType::Boolean => Ty::Bool,
        FieldType::Date => Ty::Date,
        FieldType::Time => Ty::Time,
        FieldType::DateTime => class("DateTime"),
        FieldType::Array => Ty::Array { elem: Ty::Untyped.into() },
        FieldType::Hash => indifferent::of(Ty::Untyped),
        FieldType::ObjectId => return Ty::Untyped,
    };
    nilable(value)
}

fn nilable(ty: Ty) -> Ty {
    Ty::Union { variants: vec![ty, Ty::Nil].into() }
}

/// The method that holds a lambda default's body, which runs on the document.
fn default_method(col: &Column) -> String {
    format!("__default_{}", col.name)
}

/// The statements that store `value` in `col`. The cast comes first: a value it refuses leaves the field unwritten.
/// `name` is Ruby for the name it is given by.
fn write(model: &Model, col: &Column, name: &str) -> String {
    format!(
        "cast_{0} = MongoidCast.{1}(value)\n_note_written({2:?}, cast_{0})\n{3} = cast_{0}\n@__given[{name}] = value\n{4}\n",
        col.name,
        cast(field_type(model, col)),
        col.name_in_database().as_str(),
        ivar(col),
        written(col)
    )
}

/// Those that store a default, which leaves the field unwritten where its cast is nil.
fn write_default(model: &Model, col: &Column, value: &str) -> String {
    format!(
        "default_{0} = MongoidCast.{1}({value})\nunless default_{0}.nil?\nattribute_will_change!({4:?})\n{3} = default_{0}\n{2}\nend\n",
        col.name,
        cast(field_type(model, col)),
        written(col),
        ivar(col),
        col.name_in_database().as_str()
    )
}

fn written(col: &Column) -> String {
    let stored = col.name_in_database();
    format!("@__kept.delete({0:?})\n@__written.push({0:?}) unless @__written.include?({0:?})", stored.as_str())
}

/// Whether the model checks the field's value as it was given (`numericality:`), which is kept for that.
fn checked_as_given(model: &Model, col: &Column) -> bool {
    model.validations().any(|v| {
        given_names(col).iter().any(|name| *name == v.attribute.as_str())
            && v.rules.iter().any(|rule| matches!(rule, ValidationRule::Numericality { .. }))
    })
}

/// The field's own name and the one it is stored under.
fn given_names(col: &Column) -> BTreeSet<&str> {
    BTreeSet::from([col.name.as_str(), col.name_in_database().as_str()])
}

/// Mongoid's `attribute_names`: the stored names, the timestamps before the declared fields.
fn attribute_names(table: &Table) -> Vec<String> {
    let rank = |col: &Column| match col.name.as_str() {
        _ if col.primary_key => 0,
        "created_at" => 1,
        "updated_at" => 2,
        _ => 3,
    };
    let mut columns: Vec<&Column> = table.columns.iter().collect();
    columns.sort_by_key(|col| rank(col));
    columns.iter().map(|col| format!("{:?}", col.name_in_database().as_str())).collect()
}

/// `Column::default`, as Ruby.
fn literal(ty: FieldType, text: &str) -> String {
    match ty {
        FieldType::String => ruby_string(text),
        FieldType::Array | FieldType::Hash => serde_json::from_str(text).map_or_else(|_| "nil".to_string(), |value| json(&value)),
        _ => text.to_string(),
    }
}

/// Single quotes, in which only two characters need an escape.
fn ruby_string(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn json(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => "nil".to_string(),
        Value::String(text) => ruby_string(text),
        Value::Array(items) => format!("[{}]", items.iter().map(json).collect::<Vec<_>>().join(", ")),
        Value::Object(pairs) => {
            format!("{{{}}}", pairs.iter().map(|(k, v)| format!("{} => {}", ruby_string(k), json(v))).collect::<Vec<_>>().join(", "))
        }
        scalar => scalar.to_string(),
    }
}

/// Each name a program may call the field by: the key is `id` and `_id`. A field with `as:` has its stored name's
/// methods from `ingest::alias_attribute`.
fn names(col: &Column) -> Vec<String> {
    let mut names = vec![col.name.to_string()];
    if col.primary_key {
        names.push(col.name_in_database().to_string());
    }
    names
}

/// `when "rate", "rt"`
fn arm(col: &Column) -> String {
    let (name, stored) = (col.name.as_str(), col.name_in_database());
    if name == stored.as_str() { format!("when {name:?}\n") } else { format!("when {name:?}, {:?}\n", stored.as_str()) }
}

fn source(model: &Model, table: &Table, virtuals: &BTreeSet<Symbol>) -> String {
    let columns = || table.columns.iter();
    let class = &model.name.0;
    let mut src = String::from("class Document\n");
    macro_rules! line { ($($arg:tt)*) => { writeln!(src, $($arg)*).expect("write to a String") } }

    // Not `false`: Mongoid asks whether the default is true to tell a fixed one.
    let (late, fixed): (Vec<_>, Vec<_>) = columns()
        .filter(|c| c.default.is_some() || model.attribute_defaults.contains_key(&c.name))
        .partition(|c| c.default.as_deref().is_none_or(|text| field_type(model, c) == FieldType::Boolean && text == "false"));

    line!("def initialize(attrs = ActiveRecord::Base::EMPTY_ATTRS)\nsuper(attrs)");
    for col in columns() {
        line!("{} = nil", ivar(col));
    }
    line!("@__written = []\n@__kept = {{}}\n@__given = {{}}\n@__changed = {{}}\n@__removed = []");
    // Not for a stored document, which `mongoid_codec` reads into the record.
    line!("unless attrs.equal?(ActiveRecord::Base::HYDRATE_ATTRS)\n{APPLY_FIXED_DEFAULTS}");
    line!("attrs.each {{ |name, value| _assign_mass_attribute(name.to_s, value) }} unless attrs.nil?");
    line!("{APPLY_LATE_DEFAULTS}");
    if model_declares_after_initialize(model) {
        line!("after_initialize");
    }
    line!("end\nend");

    line!("def {APPLY_FIXED_DEFAULTS}\nunless @__written.include?(\"_id\")\nattribute_will_change!(\"_id\")\n@id = BSON::ObjectId.new\n@__written.push(\"_id\")\nend");
    for col in fixed {
        let text = col.default.as_deref().unwrap_or_default();
        line!("unless @__written.include?({:?})", col.name_in_database().as_str());
        line!("{}end", write_default(model, col, &literal(field_type(model, col), text)));
    }
    line!("nil\nend");
    line!("def {APPLY_LATE_DEFAULTS}");
    for col in &late {
        let stored = col.name_in_database();
        line!("unless @__written.include?({:?})", stored.as_str());
        let default = col.default.clone().unwrap_or_else(|| default_method(col));
        line!("{}end", write_default(model, col, &default));
    }
    line!("nil\nend");
    for col in late.iter().filter(|c| c.default.is_none()) {
        line!("def {}\nnil\nend", default_method(col));
    }

    for col in columns() {
        let ty = field_type(model, col);
        let ivar = ivar(col);
        for name in names(col) {
            line!("def {name}\n{}\nend", read(model, col));
            line!("def {name}=(value)\n{}end", write(model, col, &format!("{:?}", col.name_in_database().as_str())));
            // Of the value as stored: text in an Integer field is there, though the reader answers nil.
            line!("def {name}?\n!ActiveSupport.blank?({STORED}({:?}))\nend", col.name_in_database().as_str());
        }
        if checked_as_given(model, col) {
            for name in given_names(col) {
                line!("def {name}_before_type_cast\nread_attribute_before_type_cast({:?})\nend", col.name_in_database().as_str());
            }
        }
        // The text a view's JSON is written from.
        match ty {
            _ if !has_text_reader(ty) => {}
            FieldType::Date => line!("def {}_raw\nMongoidCast.date_text({ivar})\nend", col.name),
            _ => line!("def {}_raw\nMongoidCast.time_text({ivar})\nend", col.name),
        }
    }

    line!("def [](name)\ncase name.to_s");
    for col in columns() {
        line!("{}{}", arm(col), read(model, col));
    }
    // Not a copy of a list or a document, which the program may change in place.
    line!("else\nreturn MongoidCast.nested(attributes, name.to_s) if name.to_s.include?(\".\")\nkept = @__kept[name.to_s]\n_note_read(name.to_s, kept)\nkept.is_a?(BSON::Decimal128) ? kept.to_big_decimal : kept\nend\nend");

    line!("def []=(name, value)\ncase name.to_s");
    for col in columns() {
        line!("{}{}", arm(col), write(model, col, "name.to_s"));
    }
    line!("else _unknown_mass_attribute(name.to_s)\nend\nvalue\nend");

    line!("def {STORED}(name)\nreturn @__kept[name] if @__kept.key?(name)\ncase name");
    for col in columns() {
        line!("when {:?} then {}", col.name_in_database().as_str(), ivar(col));
    }
    let embeds = super::document_embedded::embeds(model);
    line!("else {}\nend\nend", if embeds { "__embedded(name)" } else { "nil" });
    line!("def {WRITTEN}\n@__written\nend");
    line!("def {KEEP}(name, value)\n@__kept[name] = value\n@__written.push(name)\nnil\nend");
    line!("def {CHANGED}\n@__changed\nend\ndef {REMOVED}\n@__removed\nend");
    line!("def {HELD}(name)\nvalue = {STORED}(name)\nvalue.is_a?(BSON::Decimal128) && @__kept.key?(name) ? value.to_big_decimal : value\nend");
    line!("def {SETTLE}\n@__changed.clear\n@__removed.clear\n@__given.clear\nnil\nend");
    line!("def changes_to_save\nchanges = {{}}\n@__changed.each do |name, before|\nheld = {HELD}(name)\nchanges[name] = [before, held] unless MongoidCodec.same?(before, held)\nend\nchanges\nend");
    // Answers what the document held, as Mongoid's does.
    line!("def remove_attribute(name)\nstored = name.to_s\ncase stored");
    for col in columns().filter(|c| c.name != *c.name_in_database()) {
        line!("when {:?} then stored = {:?}", col.name.as_str(), col.name_in_database().as_str());
    }
    line!("end\n_note_removed(stored)\nremoved = {STORED}(stored)\ncase stored");
    for col in columns() {
        line!("when {:?} then {} = nil", col.name_in_database().as_str(), ivar(col));
    }
    line!("end\n@__kept.delete(stored)\n@__written.delete(stored)\nremoved\nend");
    line!("def {DATABASE_NAME}(name)\ncase name.to_s");
    for col in columns().filter(|c| c.name != *c.name_in_database()) {
        line!("when {:?} then {:?}", col.name.as_str(), col.name_in_database().as_str());
    }
    line!("else name.to_s\nend\nend");
    // The columns' own look among the saved changes for the field's name, which is not the stored one.
    for col in columns().filter(|c| c.name != *c.name_in_database() && !c.primary_key) {
        let (name, stored) = (&col.name, col.name_in_database().as_str());
        line!("def {name}_previously_changed?\n!self.saved_changes[{stored:?}].nil?\nend");
        line!("def saved_change_to_{name}?\n!self.saved_changes[{stored:?}].nil?\nend");
    }
    line!("def attributes\nfound = {{}}\n@__written.each {{ |name| found[name] = __stored(name) }}\nfound\nend");
    // The runtime's own looks for the variable `@name`, which here is the app's.
    line!("def read_attribute_before_type_cast(name)\nreturn @__given[name.to_s] if @__given.key?(name.to_s)\ncase name.to_s");
    for col in columns() {
        line!("{}{STORED}({:?})", arm(col), col.name_in_database().as_str());
    }
    line!("else {STORED}(name.to_s)\nend\nend");
    // A new document's defaults are among its changes.
    line!("def self._new_record_defaults_snapshot\n{{}}\nend");
    line!("def has_attribute?(name)\n@__written.include?(name.to_s)\nend");
    // The fields alone, as they are stored. Ruby's own would print every variable, a password's plain text among them.
    // A loaded decimal shows as the Decimal128 it is stored as, where Mongoid has the BigDecimal the gem reads it as.
    line!("def {INSPECTED}\nfields = []");
    // Those of `Mongoid::Timestamps` come first, as it is included before the class has fields.
    let (mut shown, declared): (Vec<&Column>, Vec<&Column>) = columns().filter(|c| !c.primary_key).partition(|c| stamped(model, table, c.name.as_str()));
    shown.sort_by_key(|c| c.name.as_str().to_string());
    shown.extend(declared);
    for col in shown {
        let stored = col.name_in_database().as_str();
        let label = if col.name.as_str() == stored { format!("{stored}: ") } else { format!("{stored}({}): ", col.name) };
        line!("fields.push({label:?} + MongoidCodec.sent({STORED}({stored:?})).inspect)");
    }
    line!("{:?} + {STORED}(\"_id\").to_s + \", \" + fields.join(\", \") + \">\"\nend", format!("#<{} _id: ", model.name.0));
    let mut serialized: Vec<&Column> = columns().collect();
    serialized.sort_by_key(|c| c.name_in_database().as_str().to_string());
    let pairs: Vec<String> = serialized.iter().map(|c| format!("{:?} => self.{}", c.name_in_database().as_str(), c.name)).collect();
    // What no field has is there too, and not the name of its class.
    line!("def {SERIALIZED}\nfields = {{ {} }}", pairs.join(", "));
    line!("others = @__kept.keys.reject {{ |name| fields.key?(name) || name == \"_type\" }}");
    if embeds {
        line!("within = __embeds.select {{ |name| @__written.include?(name) }}\nreturn fields if others.empty? && within.empty?");
        line!("within.each {{ |name| fields[name] = __embedded_json(name) }}");
    } else {
        line!("return fields if others.empty?");
    }
    line!("others.each {{ |name| fields[name] = {HELD}(name) }}\nMongoidDocument.by_name(fields)\nend");
    for name in ["attribute_names", "self.attribute_names"] {
        line!("def {name}\n[{}]\nend", attribute_names(table).join(", "));
    }
    // Built by `new`, as Mongoid's is: the model's own writers run again, and the defaults of the fields it has not. What no
    // field has comes after.
    let stored = |keep: &dyn Fn(&Column) -> bool| {
        columns().filter(|c| keep(c)).map(|c| format!("{:?}", c.name_in_database().as_str())).collect::<Vec<_>>().join(", ")
    };
    let declared = stored(&|_| true);
    // The other fields are given a decimal as the gem reads it, which their casts know.
    let decimals = stored(&|c| c.primary_key || matches!(field_type(model, c), FieldType::BigDecimal | FieldType::ObjectId));
    for name in ["dup", "clone"] {
        line!("def {name}\ngiven = {{}}\nrest = {{}}\n@__written.each do |name|\nnext if name == \"_id\"\nvalue = MongoidCast.copy({STORED}(name))\nvalue = value.to_big_decimal if value.is_a?(BSON::Decimal128) && [{declared}].include?(name) && ![{decimals}].include?(name)");
        line!("[{declared}].include?(name) ? given[name] = value : rest[name] = value\nend\ncopy = {class}.new(given)");
        if embeds {
            // What is embedded keeps its ids, and is stored with the copy.
            line!("rest.each {{ |name, value| copy.{KEEP}(name, value) unless copy.__embed(name, __embedded(name)) }}");
            line!("copy.__all_inside.each {{ |document| document.__forget_stored }}\ncopy\nend");
        } else {
            line!("rest.each {{ |name, value| copy.{KEEP}(name, value) }}\ncopy\nend");
        }
    }

    // By its writer, which may be the model's own.
    line!("def _assign_mass_attribute(name, value)\ncase name");
    for col in columns() {
        // The stored name of an `as:` field has a writer of its own among the virtual ones.
        let quoted = names(col).iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ");
        line!("when {quoted} then self.{} = value", col.name);
    }
    for name in virtuals.iter().filter(|v| v.as_str() != "_id") {
        line!("when {:?} then self.{name} = value", name.as_str());
    }
    line!("else _assign_undeclared_attribute(name, value)\nend\nnil\nend");
    line!(
        "def _unknown_mass_attribute(name)\nraise Mongoid::Errors::UnknownAttribute.new(\"unknown attribute '#{{name}}' for {class}\")\nend"
    );
    // In the order given: the runtime's own puts a Hash value last, as Rails does.
    let each = "attributes.each { |name, value| _assign_mass_attribute(name.to_s, value) } unless attributes.nil?";
    if embeds {
        line!("def _assign_attributes_hash(attributes)\n__assigning(true)\nbegin\n{each}\nensure\n__assigning(false)\nend\nnil\nend");
    } else {
        line!("def _assign_attributes_hash(attributes)\n{each}\nnil\nend");
    }
    // Mongoid's callbacks: those not given are the time of the insert, `updated_at` first. An update moves `updated_at`
    // where something has changed by then and it is not among that.
    let stamps = ["updated_at", "created_at"].map(|name| (name, stamped(model, table, name)));
    if stamps.iter().any(|(_, stamped)| *stamped) {
        line!("def fill_timestamps(creating)\nnow = ActiveSupport.now\nif creating");
        for (name, _) in stamps.iter().filter(|(_, stamped)| *stamped) {
            line!("self.{name} = now if {STORED}({name:?}).nil?");
        }
        line!("elsif !destroyed?");
        if stamps[0].1 {
            line!("self.updated_at = now unless !changed? || changes_to_save.key?(\"updated_at\")");
        }
        line!("end\nnil\nend");
        if stamps[0].1 {
            line!("def {STAMP}(now)\nself.updated_at = now\nnil\nend");
        }
    }
    line!("def update(attrs = {{}})\n_assign_attributes_hash(attrs)\nsave\nend");
    line!("def update!(attrs = {{}})\n_assign_attributes_hash(attrs)\n_save_updated!\nend");
    src.push_str("end\n");
    src
}

/// Whether Mongoid sets the field when it inserts the document: `ingest::mongoid_model` adds the timestamps a
/// `Mongoid::Timestamps` brings, which no `field` declares.
fn stamped(model: &Model, table: &Table, name: &str) -> bool {
    let declared = matches!(&model.storage, Storage::Document { types, .. } if types.contains_key(&Symbol::from(name)));
    !declared && table.columns.iter().any(|c| c.name.as_str() == name)
}

/// The signature of a method `source` wrote, by its name.
fn signature(model: &Model, table: &Table, name: &str) -> Ty {
    let sym = Symbol::from;
    let attrs = || Ty::Hash { key: Ty::Sym.into(), value: Ty::Untyped.into() };
    let column = |name: &str| table.columns.iter().find(|c| names(c).iter().any(|n| n == name)).map(|c| field_type(model, c));
    if let Some(ty) = column(name) {
        return fn_sig(vec![], reader_ty(ty));
    }
    if let Some(ty) = name.strip_suffix('=').and_then(column) {
        let _ = ty;
        return fn_sig(vec![(sym("value"), Ty::Untyped)], Ty::Untyped);
    }
    if name.strip_suffix('?').and_then(column).is_some() {
        return fn_sig(vec![], Ty::Bool);
    }
    if name.ends_with("_previously_changed?") || name.starts_with("saved_change_to_") {
        return fn_sig(vec![], Ty::Bool);
    }
    let name_or_symbol = || Ty::Union { variants: vec![Ty::Sym, Ty::Str].into() };
    match name {
        "initialize" => Ty::Fn(Box::new(FnTy {
            params: vec![Param { name: sym("attrs"), ty: attrs().into(), kind: ParamKind::Optional }].into(),
            block: None,
            ret: Ty::Nil.into(),
            effects: Default::default(),
        })),
        "[]" => fn_sig(vec![(sym("name"), name_or_symbol())], Ty::Untyped),
        "[]=" => fn_sig(vec![(sym("name"), name_or_symbol()), (sym("value"), Ty::Untyped)], Ty::Untyped),
        STORED => fn_sig(vec![(sym("name"), Ty::Str)], Ty::Untyped),
        WRITTEN => fn_sig(vec![], Ty::Array { elem: Ty::Str.into() }),
        "attributes" => fn_sig(vec![], Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() }),
        "fill_timestamps" => fn_sig(vec![(sym("creating"), Ty::Bool)], Ty::Nil),
        APPLY_FIXED_DEFAULTS | APPLY_LATE_DEFAULTS | SETTLE => fn_sig(vec![], Ty::Nil),
        STAMP => fn_sig(vec![(sym("now"), Ty::Time)], Ty::Nil),
        CHANGED | "changes_to_save" => fn_sig(vec![], Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() }),
        REMOVED => fn_sig(vec![], Ty::Array { elem: Ty::Str.into() }),
        HELD => fn_sig(vec![(sym("name"), Ty::Str)], Ty::Untyped),
        "remove_attribute" => fn_sig(vec![(sym("name"), name_or_symbol())], Ty::Untyped),
        KEEP => fn_sig(vec![(sym("name"), Ty::Str), (sym("value"), Ty::Untyped)], Ty::Nil),
        "read_attribute_before_type_cast" => fn_sig(vec![(sym("name"), name_or_symbol())], Ty::Untyped),
        "_new_record_defaults_snapshot" => fn_sig(vec![], Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() }),
        INSPECTED => fn_sig(vec![], Ty::Str),
        DATABASE_NAME => fn_sig(vec![(sym("name"), name_or_symbol())], Ty::Str),
        SERIALIZED => fn_sig(vec![], Ty::Hash { key: Ty::Str.into(), value: Ty::Untyped.into() }),
        "has_attribute?" => fn_sig(vec![(sym("name"), name_or_symbol())], Ty::Bool),
        "attribute_names" => fn_sig(vec![], Ty::Array { elem: Ty::Str.into() }),
        "dup" | "clone" => fn_sig(vec![], Ty::Class { id: model.name.clone(), args: vec![].into() }),
        "_assign_mass_attribute" => fn_sig(vec![(sym("name"), Ty::Str), (sym("value"), Ty::Untyped)], Ty::Nil),
        "_unknown_mass_attribute" => fn_sig(vec![(sym("name"), Ty::Str)], Ty::Nil),
        "_assign_attributes_hash" => fn_sig(vec![(sym("attributes"), Ty::Untyped)], Ty::Nil),
        "update" | "update!" => Ty::Fn(Box::new(FnTy {
            params: vec![Param { name: sym("attrs"), ty: attrs().into(), kind: ParamKind::Optional }].into(),
            block: None,
            ret: Ty::Bool.into(),
            effects: Default::default(),
        })),
        _ if name.ends_with("_raw") => fn_sig(vec![], nilable(Ty::Str)),
        // A lambda default's.
        _ => fn_sig(vec![], Ty::Untyped),
    }
}

/// The methods of the one class `src` declares, which is `what`; none, once reported, where it doesn't parse.
pub(super) fn parse(src: &str, file: &str, what: &str) -> Vec<MethodDef> {
    let (parsed, diags) = crate::ingest::prism::scope(|| crate::ingest::ingest_library_classes(src.as_bytes(), file));
    match parsed {
        Ok(classes) if diags.is_empty() => classes.into_iter().flat_map(|c| c.into_methods()).collect(),
        Ok(_) => {
            crate::ingest::survey::record_synthesis_failure(file, what, &diags);
            Vec::new()
        }
        Err(err) => {
            crate::ingest::survey::record(&err);
            Vec::new()
        }
    }
}

/// Put the document's methods in place of those the columns were given.
pub(crate) fn replace(methods: &mut Vec<MethodDef>, model: &Model, table: &Table, virtuals: &BTreeSet<Symbol>) {
    let mut written = parse(&source(model, table, virtuals), "<document_accessors>", &format!("the accessors of `{}`", model.name.0));
    if written.is_empty() {
        return;
    }
    for method in &mut written {
        let name = method.name.as_str().to_string();
        method.signature = Some(signature(model, table, &name));
        method.enclosing_class = Some(model.name.0.clone());
        method.name_span = crate::span::Span::synthetic();
        // As the columns' own are, so that a `def` of the model's replaces one and reaches it by `super`.
        if table.columns.iter().any(|c| c.name.as_str() == name.trim_end_matches('=')) {
            method.kind = if name.ends_with('=') { AccessorKind::AttributeWriter } else { AccessorKind::AttributeReader };
        }
    }
    for (name, body) in &model.attribute_defaults {
        let default = format!("__default_{name}");
        if let Some(method) = written.iter_mut().find(|m| m.name.as_str() == default) {
            method.body = body.clone();
        }
    }
    // `<col>_raw=`, `_write_<col>_raw` and a JSON column's `_write_<col>_json_raw`, which take a row's text.
    let raw_writer = |name: &str| {
        let written = name.strip_prefix("_write_").and_then(|n| n.strip_suffix("_raw"));
        let column = name.strip_suffix("_raw=").or(written.map(|n| n.strip_suffix("_json").unwrap_or(n)));
        column.is_some_and(|c| table.columns.iter().any(|col| col.name.as_str() == c))
    };
    methods.retain(|m| {
        let name = m.name.as_str();
        let row = m.receiver == MethodReceiver::Instance && (ROW_METHODS.contains(&name) || raw_writer(name));
        !row && !written.iter().any(|w| w.name == m.name && w.receiver == m.receiver)
    });
    methods.extend(written);
}

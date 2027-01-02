//! Mongoid model ingestion: a class that includes `Mongoid::Document`,
//! in an app that keeps its data in MongoDB, becomes the same [`Model`]
//! the Rails front end makes, with `storage: Document`.
//!
//! Its fields are its schema. `field`, `store_in collection:` and
//! `Mongoid::Timestamps` fold into a [`Table`] named for the collection
//! ([`fold_tables`]), before any model is read; the class body then goes
//! through the Rails walk (`ingest::model`), which asks [`declaration`]
//! about the statements the table already holds. So validations,
//! callbacks and methods are read once, by the code that reads
//! ActiveRecord's.
//!
//! `belongs_to` adds the key it declares to the table. The Rails walk reads
//! the relation itself, once [`relation`] finds nothing in it that means
//! something else to Mongoid, and [`resolve_relation_keys`] gives a
//! `has_many` or `has_one` the key Mongoid would.
//!
//! A `field` or relation this can't read stays in the body, with the error that says
//! why; it is never a column of a guessed type.
//!
//! [`Model`]: crate::dialect::Model

use std::path::Path;

use indexmap::IndexMap;
use ruby_prism::{CallNode, ClassNode, Node};

use crate::diagnostic::DiagnosticKind;
use crate::dialect::{Association, DocumentIndex, Embedding, FieldType, IndexKey, IndexOption, Model, ModelBodyItem, Storage};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::ClassId;
use crate::schema::{Column, ColumnType, Schema, Table};
use crate::vfs::Vfs;
use crate::{App, Symbol};

use super::expr::ingest_expr;
use super::util::{
    bool_value, class_name_path, constant_id_str, constant_path_of, find_all_classes_with_nesting, flatten_statements,
    integer_value, primary_class_with_nesting, string_value, symbol_or_string_value, symbol_value,
};
use super::IngestResult;

/// The mixins whose fields [`fold_tables`] writes.
const FOLDED_MIXINS: &[&str] =
    &["Mongoid::Document", "Mongoid::Timestamps", "Mongoid::Timestamps::Created", "Mongoid::Timestamps::Updated"];

/// Whether the app keeps its data in MongoDB: the `mongoid` gem, and the `config/mongoid.yml` it connects by.
pub(super) fn is_document_app<V: Vfs + ?Sized>(vfs: &V, dir: &Path) -> bool {
    if !vfs.exists(&dir.join("config/mongoid.yml")) {
        return false;
    }
    if let Ok(lock) = vfs.read_to_string(&dir.join("Gemfile.lock")) {
        return crate::gems::Lockfile::parse(&lock).has("mongoid");
    }
    vfs.read_to_string(&dir.join("Gemfile")).is_ok_and(|gemfile| crate::gems::gemfile_groups(&gemfile).contains_key("mongoid"))
}

/// Whether the class a file declares is a document.
pub(super) fn claims(source: &[u8]) -> bool {
    document(&super::prism::parse_silent(source).node()).is_some()
}

/// The document a file declares, by name: its first class, as every model is. Not one with a superclass: a Mongoid
/// subclass shares its parent's collection, which nothing here models.
fn document<'pr>(root: &Node<'pr>) -> Option<(String, ClassNode<'pr>)> {
    let (scope, _, class) = primary_class_with_nesting(root)?;
    if !is_document(&class) {
        return None;
    }
    let name = scope.into_iter().chain(class_name_path(&class)?).collect::<Vec<_>>().join("::");
    Some((name, class))
}

fn is_document(class: &ClassNode<'_>) -> bool {
    class.superclass().is_none()
        && statements(class).iter().any(|stmt| mixins(stmt).is_some_and(|names| names.iter().any(|n| n == "Mongoid::Document")))
}

fn statements<'pr>(class: &ClassNode<'pr>) -> Vec<Node<'pr>> {
    class.body().map(flatten_statements).unwrap_or_default()
}

/// The table of the document `source` declares, by its collection's name. A second document in one collection leaves
/// the first's table as it is, and `lower::documents` refuses it.
pub(super) fn fold_tables(source: &[u8], schema: &mut Schema) {
    let result = super::prism::parse_silent(source);
    let Some((name, class)) = document(&result.node()) else { return };
    let table = table_of(&class, Symbol::from(collection_name(&class, &name)));
    if !schema.tables.get(&table.name).is_some_and(Table::is_collection) {
        schema.tables.insert(table.name.clone(), table);
    }
}

/// The collection `class` is kept in, when it is a document [`fold_tables`] read.
pub(super) fn collection(class: &ClassNode<'_>, name: &str, schema: &Schema) -> Option<String> {
    if !is_document(class) {
        return None;
    }
    let collection = collection_name(class, name);
    schema.tables.get(&Symbol::from(collection.as_str())).is_some_and(Table::is_collection).then_some(collection)
}

/// `store_in collection:`, else Mongoid's own name for it: the plural snake case of the whole path
/// (`Admin::Report` is `admin_reports`, where Rails would say `reports`).
fn collection_name(class: &ClassNode<'_>, name: &str) -> String {
    let declared = statements(class).iter().filter_map(own_call).filter_map(|call| stored_collection(&call)?.ok()).last();
    declared.unwrap_or_else(|| {
        let mut words: Vec<String> = name.split("::").map(crate::naming::snake_case).collect();
        if let Some(last) = words.last_mut() {
            *last = crate::naming::pluralize_snake(last);
        }
        words.join("_")
    })
}

fn own_call<'pr>(stmt: &Node<'pr>) -> Option<CallNode<'pr>> {
    stmt.as_call_node().filter(|call| call.receiver().is_none())
}

fn arguments<'pr>(call: &CallNode<'pr>) -> Vec<Node<'pr>> {
    call.arguments().map(|a| a.arguments().iter().collect()).unwrap_or_default()
}

/// The modules an `include` names, when each is a constant.
fn mixins(stmt: &Node<'_>) -> Option<Vec<String>> {
    let call = own_call(stmt).filter(|call| call.name().as_slice() == b"include")?;
    arguments(&call).iter().map(|arg| Some(constant_path_of(arg)?.join("::").trim_start_matches("::").to_string())).collect()
}

/// `store_in`'s collection, or why it can't be read; `None` for any other call.
fn stored_collection(call: &CallNode<'_>) -> Option<Result<String, String>> {
    if call.name().as_slice() != b"store_in" {
        return None;
    }
    let args = arguments(call);
    let collection = match args.as_slice() {
        [only] => options(only).ok().and_then(|options| match options.as_slice() {
            [(key, value)] if key == "collection" => symbol_or_string_value(value),
            _ => None,
        }),
        _ => None,
    };
    Some(collection.ok_or_else(|| "only `store_in collection:` with a literal name is modeled".to_string()))
}

/// The pairs of a keyword argument list, by key.
fn options<'pr>(node: &Node<'pr>) -> Result<Vec<(String, Node<'pr>)>, String> {
    let unreadable = || "its options are not written out".to_string();
    let hash = node.as_keyword_hash_node().ok_or_else(unreadable)?;
    hash.elements()
        .iter()
        .map(|element| {
            let pair = element.as_assoc_node().ok_or_else(unreadable)?;
            Ok((symbol_value(&pair.key()).ok_or_else(unreadable)?, pair.value()))
        })
        .collect()
}

/// `_id`, the declared fields in their order, then the timestamps in the order Mongoid writes them.
fn table_of(class: &ClassNode<'_>, name: Symbol) -> Table {
    let mut key = column("id", ColumnType::ObjectId);
    key.stored_name = Some(Symbol::from("_id"));
    key.nullable = false;
    key.primary_key = true;
    let mut columns = vec![key];
    let (created, updated) = timestamps(class);
    for stmt in statements(class) {
        let Some((column, _)) = own_call(&stmt).and_then(|call| declared_column(&call)) else { continue };
        // A field declared again replaces the first, in its place, as in the Hash Mongoid keeps them in.
        match columns.iter_mut().find(|c| c.name == column.name) {
            Some(earlier) => *earlier = column,
            None => columns.push(column),
        }
    }
    for (name, _) in [("updated_at", updated), ("created_at", created)].into_iter().filter(|(_, included)| *included) {
        if !columns.iter().any(|c| c.name.as_str() == name) {
            columns.push(column(name, ColumnType::DateTime));
        }
    }
    Table {
        name,
        columns,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        check_constraints: Vec::new(),
        known_keyless: false,
        primary_key_columns: Vec::new(),
        virtual_module: None,
        view: None,
    }
}

/// Whether the class includes what sets `created_at`, and what sets `updated_at`.
fn timestamps(class: &ClassNode<'_>) -> (bool, bool) {
    let mixins: Vec<String> = statements(class).iter().flat_map(|stmt| mixins(stmt).unwrap_or_default()).collect();
    let includes = |own: &str| mixins.iter().any(|mixin| mixin == "Mongoid::Timestamps" || mixin == own);
    (includes("Mongoid::Timestamps::Created"), includes("Mongoid::Timestamps::Updated"))
}

/// A field, which holds nil until it is set.
fn column(name: &str, col_type: ColumnType) -> Column {
    Column {
        name: Symbol::from(name),
        col_type,
        nullable: true,
        default: None,
        default_expression: None,
        legacy_default_persistence: false,
        nil_until_saved: false,
        enum_input_kept: false,
        in_database: None,
        integer_limit: None,
        stored_name: None,
        primary_key: false,
        generated: None,
        generated_text_compatible: None,
        generated_int4_compatible: None,
        array: false,
        array_stored: false,
        unset_until_assigned: false,
        collated: false,
    }
}

struct Field<'pr> {
    column: Column,
    declared: FieldType,
    /// `default: -> { … }`, which Mongoid runs on each new document. A literal one is the column's own.
    default: Option<Node<'pr>>,
}

/// The column a `field` or a `belongs_to` declares, and the type it was given.
fn declared_column(call: &CallNode<'_>) -> Option<(Column, FieldType)> {
    if let Some(field) = field(call) {
        return field.ok().map(|f| (f.column, f.declared));
    }
    let key = relation(call)?.ok()??;
    Some((column(&key, ColumnType::ObjectId), FieldType::ObjectId))
}

/// What a relation macro declares here: the key of a `belongs_to`, `None` for a relation whose key is in the other
/// document, or why it can't be read. `None` for any other call.
fn relation(call: &CallNode<'_>) -> Option<Result<Option<String>, String>> {
    let allowed: &[&str] = match call.name().as_slice() {
        b"belongs_to" => &["class_name", "foreign_key", "inverse_of", "optional", "required"],
        b"has_many" | b"has_one" => &["class_name", "foreign_key", "inverse_of", "dependent"],
        b"has_and_belongs_to_many" => return Some(Err("keys kept in an array are not modeled".to_string())),
        b"embeds_many" | b"embeds_one" => &["class_name", "store_as", "inverse_of", "cascade_callbacks"],
        b"embedded_in" => &["class_name", "inverse_of", "touch"],
        b"recursively_embeds_many" | b"recursively_embeds_one" => {
            return Some(Err("documents embedded in their own kind are not modeled".to_string()));
        }
        _ => return None,
    };
    Some(read_relation(call, allowed))
}

/// The relation an `embeds_many`, an `embeds_one` or an `embedded_in` declares, where it can be read.
pub(super) fn embedded(stmt: &Node<'_>) -> Option<Association> {
    let call = own_call(stmt)?;
    let how = match call.name().as_slice() {
        b"embeds_many" => Embedding::Many,
        b"embeds_one" => Embedding::One,
        b"embedded_in" => Embedding::In,
        _ => return None,
    };
    relation(&call)?.ok()?;
    let args = arguments(&call);
    let name = symbol_or_string_value(args.first()?)?;
    let options = args.get(1).map_or_else(|| Some(Vec::new()), |rest| options(rest).ok())?;
    let given = |key: &str| options.iter().find(|(name, _)| name == key).and_then(|(_, value)| symbol_or_string_value(value));
    let says = |key: &str, what: bool| options.iter().any(|(name, value)| name == key && bool_value(value) == Some(what));
    let class = given("class_name").unwrap_or_else(|| {
        crate::naming::camelize(&if how == Embedding::Many { crate::naming::singularize(&name) } else { name.clone() })
    });
    Some(Association::Embedded {
        name: Symbol::from(name.as_str()),
        target: ClassId(Symbol::from(class.trim_start_matches("::"))),
        how,
        store_as: given("store_as").filter(|stored| stored != &name).map(|stored| Symbol::from(stored.as_str())),
        inverse_of: given("inverse_of").map(|name| Symbol::from(name.as_str())),
        cascades: says("cascade_callbacks", true),
        untouched: says("touch", false),
    })
}

fn read_relation(call: &CallNode<'_>, allowed: &[&str]) -> Result<Option<String>, String> {
    let args = arguments(call);
    let (name, options) = match args.as_slice() {
        [name] => (name, Vec::new()),
        [name, rest] => (name, options(rest)?),
        _ => return Err("it is not a name and its options".to_string()),
    };
    let name = symbol_or_string_value(name).ok_or("its name is not a literal")?;
    if call.block().is_some() {
        return Err(format!("the block of `{name}` is not modeled"));
    }
    if !super::is_ident(&name) {
        return Err(format!("`{name}` can't be a relation's name"));
    }
    let mut key = None;
    for (option, value) in options {
        if !allowed.contains(&option.as_str()) {
            return Err(format!("`{option}:` of `{name}` is not modeled"));
        }
        let literal = match option.as_str() {
            "optional" | "required" | "cascade_callbacks" | "touch" => bool_value(&value).is_some(),
            // The ones Mongoid has: Rails' `delete` and `destroy_async` are not among them.
            "dependent" => symbol_value(&value).is_some_and(|how| {
                matches!(how.as_str(), "destroy" | "delete_all" | "nullify" | "restrict_with_error" | "restrict_with_exception")
            }),
            _ => symbol_or_string_value(&value).is_some(),
        };
        if !literal {
            return Err(format!("the `{option}:` of `{name}` is not one Mongoid takes, written out"));
        }
        if option == "foreign_key" {
            key = symbol_or_string_value(&value);
        }
    }
    if call.name().as_slice() != b"belongs_to" {
        return Ok(None);
    }
    let key = key.unwrap_or_else(|| format!("{name}_id"));
    if !super::is_ident(&key) || key == "id" {
        return Err(format!("`{key}` can't be an attribute's name"));
    }
    Ok(Some(key))
}

/// Gives each `has_many` and `has_one` of a document that writes no `foreign_key:` the key Mongoid looks by, which is
/// named for the other side's `belongs_to` and not for this class. One with no such key keeps the Rails one, and
/// `lower::documents` refuses it.
pub(super) fn resolve_relation_keys(app: &mut App) {
    let mut keys = Vec::new();
    for (m, model) in app.models.iter().enumerate().filter(|(_, model)| !model.storage.is_relational()) {
        for (i, item) in model.body.iter().enumerate() {
            if let ModelBodyItem::Association { assoc, .. } = item
                && let Some(Ok(key)) = inverse_key(app, model, assoc)
            {
                keys.push((m, i, key));
            }
        }
    }
    for (m, i, key) in keys {
        if let ModelBodyItem::Association { assoc: Association::HasMany { foreign_key, .. } | Association::HasOne { foreign_key, .. }, .. } =
            &mut app.models[m].body[i]
        {
            *foreign_key = key;
        }
    }
}

/// The key of a relation kept in the other document, or why Mongoid finds none; `None` for one written out, and for a
/// `belongs_to`.
pub(crate) fn inverse_key(app: &App, model: &Model, assoc: &Association) -> Option<Result<Symbol, String>> {
    let (Association::HasMany { target, foreign_key_explicit: false, inverse_of, .. }
    | Association::HasOne { target, foreign_key_explicit: false, inverse_of, .. }) = assoc
    else {
        return None;
    };
    if let Some(inverse) = inverse_of {
        return Some(Ok(Symbol::from(format!("{inverse}_id"))));
    }
    let owners = app.models.iter().filter(|m| &m.name == target).flat_map(Model::associations);
    let owners: Vec<&Symbol> = owners
        .filter_map(|a| match a {
            Association::BelongsTo { name, target, .. } if target == &model.name => Some(name),
            _ => None,
        })
        .collect();
    Some(match owners.as_slice() {
        [owner] => Ok(Symbol::from(format!("{owner}_id"))),
        [] => Err(format!("{} has no `belongs_to` of {}", target.0, model.name.0)),
        _ => Err(format!("{} has more than one `belongs_to` of {}, and no `inverse_of:` says which", target.0, model.name.0)),
    })
}

/// The indexes `class` declares, by the names the class gives its fields until [`resolve_index_keys`] has every document's.
pub(super) fn indexes(class: &ClassNode<'_>) -> Vec<DocumentIndex> {
    statements(class).iter().filter_map(own_call).filter_map(|call| index(&call)?.ok()).collect()
}

/// An `index` call's keys and options, or why they can't be read; `None` for any other call.
fn index(call: &CallNode<'_>) -> Option<Result<DocumentIndex, String>> {
    (call.name().as_slice() == b"index").then(|| read_index(call))
}

fn read_index(call: &CallNode<'_>) -> Result<DocumentIndex, String> {
    let args = arguments(call);
    let (keys, given) = match args.as_slice() {
        [keys] => (pairs(keys)?, Vec::new()),
        [keys, options] => (pairs(keys)?, pairs(options)?),
        _ => return Err("it is not the keys and their options".to_string()),
    };
    if keys.is_empty() {
        return Err("it has no keys".to_string());
    }
    let key = |(name, value): (String, Node<'_>)| {
        let key = match (integer_value(&value), symbol_or_string_value(&value).as_deref()) {
            (Some(1), _) => IndexKey::Ascending,
            (Some(-1), _) => IndexKey::Descending,
            (_, Some(kind @ ("2d" | "2dsphere" | "hashed"))) => IndexKey::Kind(kind.to_string()),
            _ => return Err(format!("the kind of `{name}` is not 1, -1, \"2d\", \"2dsphere\" or \"hashed\"")),
        };
        Ok((name, key))
    };
    let keys = keys.into_iter().map(key).collect::<Result<Vec<_>, _>>()?;
    // Mongoid's `background_indexing`, which is off, unless the index says so; it is sent first either way.
    let mut options = vec![(Symbol::from("background"), IndexOption::Flag(false))];
    for (name, value) in given {
        let (sent, read) = match name.as_str() {
            "background" | "unique" | "sparse" => (name.as_str(), bool_value(&value).map(IndexOption::Flag)),
            "expire_after_seconds" => ("expire_after", integer_value(&value).map(IndexOption::Number)),
            "name" => ("name", symbol_or_string_value(&value).map(IndexOption::Text)),
            other => return Err(format!("`{other}:` is not modeled")),
        };
        let read = read.ok_or_else(|| format!("its `{name}:` is not a literal Mongoid takes"))?;
        match options.iter_mut().find(|(option, _)| option.as_str() == sent) {
            Some((_, earlier)) => *earlier = read,
            None => options.push((Symbol::from(sent), read)),
        }
    }
    Ok(DocumentIndex { keys, options })
}

/// The pairs of a Hash, in braces or not, by key.
fn pairs<'pr>(node: &Node<'pr>) -> Result<Vec<(String, Node<'pr>)>, String> {
    let unreadable = || "its keys and options are not written out".to_string();
    let elements: Vec<Node<'pr>> = match (node.as_hash_node(), node.as_keyword_hash_node()) {
        (Some(hash), _) => hash.elements().iter().collect(),
        (_, Some(hash)) => hash.elements().iter().collect(),
        _ => return Err(unreadable()),
    };
    elements
        .iter()
        .map(|element| {
            let pair = element.as_assoc_node().ok_or_else(unreadable)?;
            Ok((symbol_or_string_value(&pair.key()).ok_or_else(unreadable)?, pair.value()))
        })
        .collect()
}

/// Gives the keys of each document's indexes the names the fields are stored under, as Mongoid does when one is declared.
/// Then an index of the same keys, in the same order, as an earlier one is none, and nor is one of a document that is
/// inside another: Mongoid's tasks leave it, and its class has no collection to build it in.
pub(super) fn resolve_index_keys(app: &mut App) {
    let resolved: Vec<Option<Vec<DocumentIndex>>> = app
        .models
        .iter()
        .map(|model| {
            let Storage::Document { indexes, .. } = &model.storage else { return None };
            let mut kept: Vec<DocumentIndex> = Vec::new();
            if crate::lower::document_embedded::is_embedded(model) {
                return Some(kept);
            }
            for index in indexes {
                let keys: Vec<_> = index.keys.iter().map(|(name, key)| (stored_path(app, model, name), key.clone())).collect();
                if !kept.iter().any(|earlier| earlier.keys == keys) {
                    kept.push(DocumentIndex { keys, options: index.options.clone() });
                }
            }
            Some(kept)
        })
        .collect();
    for (model, resolved) in app.models.iter_mut().zip(resolved) {
        if let (Storage::Document { indexes, .. }, Some(resolved)) = (&mut model.storage, resolved) {
            *indexes = resolved;
        }
    }
}

/// `path` as it is stored: `Mongoid::Fields.database_field_name`. A name that is no field's stays.
fn stored_path(app: &App, model: &Model, path: &str) -> String {
    let (name, rest) = path.split_once('.').map_or((path, None), |(name, rest)| (name, Some(rest)));
    let column = |name: &str| {
        let table = app.schema.tables.get(&model.table.0)?;
        table.columns.iter().find(|c| c.name.as_str() == name).map(|c| c.name_in_database().to_string())
    };
    let relation = model.associations().find(|assoc| match assoc {
        Association::Embedded { name: own, store_as, .. } => own.as_str() == name || store_as.as_ref().is_some_and(|stored| stored.as_str() == name),
        assoc => assoc.name().as_str() == name,
    });
    let (stored, inside) = match relation {
        Some(Association::BelongsTo { foreign_key, .. }) if rest.is_none() => (column(foreign_key.as_str()).unwrap_or_else(|| foreign_key.to_string()), None),
        Some(Association::Embedded { name: own, store_as, target, .. }) => (store_as.as_ref().unwrap_or(own).to_string(), Some(target)),
        _ => (column(name).unwrap_or_else(|| name.to_string()), None),
    };
    let Some(rest) = rest else { return stored };
    match inside.and_then(|target| app.models.iter().find(|m| &m.name == target)) {
        Some(inside) => format!("{stored}.{}", stored_path(app, inside, rest)),
        None => format!("{stored}.{rest}"),
    }
}

/// A `field` call's column, or why it can't be read; `None` for any other call.
fn field<'pr>(call: &CallNode<'pr>) -> Option<Result<Field<'pr>, String>> {
    (call.name().as_slice() == b"field").then(|| read_field(call))
}

fn read_field<'pr>(call: &CallNode<'pr>) -> Result<Field<'pr>, String> {
    let args = arguments(call);
    let (name, options) = match args.as_slice() {
        [name] => (name, Vec::new()),
        [name, rest] => (name, options(rest)?),
        _ => return Err("it is not a name and its options".to_string()),
    };
    let stored = symbol_or_string_value(name).ok_or("its name is not a literal")?;
    if call.block().is_some() {
        return Err(format!("the block of `{stored}` is not modeled"));
    }
    if matches!(stored.as_str(), "id" | "_id") {
        return Err("a declared key is not modeled: every document's is an ObjectId".to_string());
    }
    let (mut declared, mut default, mut alias) = (None, None, None);
    for (key, value) in options {
        match key.as_str() {
            "type" => declared = Some(field_type(&value).ok_or_else(|| format!("the type of `{stored}` is not modeled"))?),
            "default" => default = Some(value),
            "as" => alias = Some(symbol_or_string_value(&value).ok_or_else(|| format!("the alias of `{stored}` is not a literal"))?),
            other => return Err(format!("`{other}:` of `{stored}` is not modeled")),
        }
    }
    let declared = declared.ok_or_else(|| format!("`{stored}` has no `type:`, so what it holds is not known"))?;
    let name = alias.as_deref().unwrap_or(&stored);
    if !super::is_ident(name) || name == "id" {
        return Err(format!("`{name}` can't be an attribute's name"));
    }
    let mut column = column(name, column_type(declared));
    if alias.is_some() {
        column.stored_name = Some(Symbol::from(stored.as_str()));
    }
    let default = match default {
        None => None,
        Some(node) if node.as_nil_node().is_some() => None,
        Some(node) if node.as_lambda_node().is_some_and(|l| l.parameters().is_none()) => Some(node),
        Some(node) => {
            let text = literal_default(&node, &column.col_type);
            column.default = Some(text.ok_or_else(|| {
                format!("the default of `{stored}` is neither a literal of its type nor a lambda without arguments")
            })?);
            None
        }
    };
    Ok(Field { column, declared, default })
}

fn field_type(node: &Node<'_>) -> Option<FieldType> {
    let path = constant_path_of(node)?.join("::");
    Some(match path.trim_start_matches("::") {
        "String" => FieldType::String,
        "Integer" => FieldType::Integer,
        "Float" => FieldType::Float,
        "BigDecimal" => FieldType::BigDecimal,
        "Mongoid::Boolean" | "Boolean" => FieldType::Boolean,
        "Date" => FieldType::Date,
        "Time" => FieldType::Time,
        "DateTime" => FieldType::DateTime,
        "BSON::ObjectId" => FieldType::ObjectId,
        "Array" => FieldType::Array,
        "Hash" => FieldType::Hash,
        _ => return None,
    })
}

/// `Array` and `Hash` are both what Rails' `json` column is to the compiler: a value of no known shape.
fn column_type(declared: FieldType) -> ColumnType {
    match declared {
        FieldType::String => ColumnType::String { limit: None },
        // Mongoid stores an int64 where a value needs one.
        FieldType::Integer => ColumnType::BigInt,
        FieldType::Float => ColumnType::Float,
        FieldType::BigDecimal => ColumnType::Decimal { precision: None, scale: None },
        FieldType::Boolean => ColumnType::Boolean,
        FieldType::Date => ColumnType::Date,
        FieldType::Time | FieldType::DateTime => ColumnType::DateTime,
        FieldType::ObjectId => ColumnType::ObjectId,
        FieldType::Array | FieldType::Hash => ColumnType::Json,
    }
}

/// The type each declared field of `class` was given, by column. The key and the timestamps, which
/// no `field` declares, are not in it, nor is a timestamp that one declares again as the Time it is: Mongoid still sets it.
pub(super) fn declared_types(class: &ClassNode<'_>) -> IndexMap<Symbol, FieldType> {
    let (created, updated) = timestamps(class);
    let set = |name: &str| created && name == "created_at" || updated && name == "updated_at";
    let fields = statements(class).into_iter().filter_map(|stmt| own_call(&stmt).and_then(|call| declared_column(&call)).map(|(column, declared)| (column.name, declared)));
    fields.filter(|(name, ty)| !(*ty == FieldType::Time && set(name.as_str()))).collect()
}

/// A literal default as `Column::default` spells one, when it is of the field's own type.
fn literal_default(node: &Node<'_>, col_type: &ColumnType) -> Option<String> {
    match col_type {
        ColumnType::String { .. } => string_value(node),
        ColumnType::BigInt => integer_value(node).map(|n| n.to_string()),
        ColumnType::Float => node.as_float_node().map(|f| f.value()).or_else(|| integer_value(node).map(|n| n as f64)).map(|f| f.to_string()),
        ColumnType::Boolean => bool_value(node).map(|b| b.to_string()),
        ColumnType::Json if node.as_array_node().is_some() || node.as_hash_node().is_some() => {
            json_literal(node).map(|value| value.to_string())
        }
        _ => None,
    }
}

/// Not a Symbol, as a key or a value: a new document holds it, where JSON would give a String.
fn json_literal(node: &Node<'_>) -> Option<serde_json::Value> {
    if let Some(array) = node.as_array_node() {
        return array.elements().iter().map(|e| json_literal(&e)).collect::<Option<Vec<_>>>().map(Into::into);
    }
    if let Some(hash) = node.as_hash_node() {
        let pairs = hash.elements().iter().map(|e| {
            let pair = e.as_assoc_node()?;
            Some((string_value(&pair.key())?, json_literal(&pair.value())?))
        });
        return pairs.collect::<Option<serde_json::Map<_, _>>>().map(Into::into);
    }
    if node.as_nil_node().is_some() {
        return Some(serde_json::Value::Null);
    }
    string_value(node)
        .map(Into::into)
        .or_else(|| bool_value(node).map(Into::into))
        .or_else(|| integer_value(node).map(Into::into))
}

/// What the class-body walk of a document keeps of `stmt`, a statement its collection's table is made of:
/// `Some(None)` for nothing, `Some(Some(expr))` for the refusal of one that can't be read, or for the second name of a
/// field with `as:`. `None` for a statement that is the Rails walk's.
pub(super) fn declaration(stmt: &Node<'_>, file: &str) -> IngestResult<Option<Option<Expr>>> {
    if mixins(stmt).is_some_and(|names| !names.is_empty() && names.iter().all(|n| is_folded(n))) {
        return Ok(Some(None));
    }
    let Some(call) = own_call(stmt) else { return Ok(None) };
    let refusal = match (field(&call), stored_collection(&call)) {
        (Some(Err(reason)), _) | (_, Some(Err(reason))) => reason,
        // The Rails walk reads a relation nothing is wrong with.
        (None, None) => match (relation(&call), index(&call)) {
            (Some(Err(reason)), _) | (_, Some(Err(reason))) => reason,
            (_, Some(Ok(_))) => return Ok(Some(None)),
            _ => return Ok(None),
        },
        (Some(Ok(Field { column, .. })), _) => return Ok(Some(stored_alias(&column, super::util::node_span(stmt, file)))),
        _ => return Ok(Some(None)),
    };
    let mut expr = ingest_expr(stmt, file)?;
    expr.set_diagnostic(Some(DiagnosticKind::Unsupported {
        target: None,
        construct: Symbol::from(format!("Mongoid {}", constant_id_str(&call.name()))),
        detail: refusal,
    }));
    Ok(Some(Some(expr)))
}

/// `alias_attribute :n, :name` for `field :n, as: :name`, whose accessors Mongoid defines under both names.
fn stored_alias(column: &Column, span: crate::span::Span) -> Option<Expr> {
    let stored = column.stored_name.as_ref().filter(|stored| super::is_ident(stored.as_str()))?;
    let symbol = |name: &Symbol| Expr::new(span, ExprNode::Lit { value: Literal::Sym { value: name.clone() } });
    let args = vec![symbol(stored), symbol(&column.name)];
    Some(Expr::new(span, ExprNode::Send { recv: None, method: Symbol::from("alias_attribute"), args, block: None, parenthesized: false }))
}

/// Takes the mixins the table holds out of an `include` that names others too (`include Mongoid::Document, Auditable`).
pub(super) fn drop_folded_mixins(items: &mut [ModelBodyItem]) {
    for item in items {
        let ModelBodyItem::Unknown { expr, .. } = item else { continue };
        if let ExprNode::Send { recv: None, method, args, .. } = &mut *expr.node
            && method.as_str() == "include"
        {
            args.retain(|arg| !matches!(&*arg.node, ExprNode::Const { path } if is_folded(&joined(path))));
        }
    }
}

fn joined(path: &[Symbol]) -> String {
    path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::")
}

fn is_folded(mixin: &str) -> bool {
    FOLDED_MIXINS.contains(&mixin.trim_start_matches("::"))
}

/// Refuses each document [`claims`] did not take, which was read as a class like any other: one that is not its file's
/// first class, or that a concern makes one. Its mixins are not missing, so the error says which.
pub(super) fn refuse_beside(app: &mut App) {
    for class in &mut app.library_classes {
        if class.is_module || class.parent.is_some() {
            continue;
        }
        let Some(span) = class.include_entries().find(|i| i.module.0.as_str().trim_start_matches("::") == "Mongoid::Document").map(|i| i.span) else {
            continue;
        };
        let name = class.name.0.as_str();
        let own = (span.file.0 as usize).checked_sub(1).and_then(|i| app.sources.get(i)).is_some_and(|s| includes_document(&s.text, name));
        let detail = if own {
            format!("one document per file, its first class, which {name} is not")
        } else {
            format!("`Mongoid::Document` must be included in the class itself, and {name} has it from a concern")
        };
        class.retain_includes(|module| !is_folded(module.0.as_str()));
        let mut refusal = Expr::new(span, ExprNode::Lit { value: Literal::Nil });
        refusal.set_diagnostic(Some(DiagnosticKind::Unsupported {
            target: None,
            construct: Symbol::from("Mongoid model"),
            detail,
        }));
        class.add_call(refusal);
    }
}

/// Whether `text` has the class `name` including `Mongoid::Document` in its own body.
fn includes_document(text: &str, name: &str) -> bool {
    let result = super::prism::parse_silent(text.as_bytes());
    find_all_classes_with_nesting(&result.node()).into_iter().any(|(scope, _, class)| {
        is_document(&class)
            && class_name_path(&class).is_some_and(|path| scope.into_iter().chain(path).collect::<Vec<_>>().join("::") == name)
    })
}

/// The lambda defaults, by attribute. Not `ingest::column_attribute_defaults`' reading of `self` as the class:
/// Mongoid runs one on the document.
pub(super) fn lambda_defaults(class: &ClassNode<'_>, file: &str) -> IngestResult<IndexMap<Symbol, Expr>> {
    let mut defaults = IndexMap::new();
    for stmt in statements(class) {
        let Some(Ok(Field { column, default, .. })) = own_call(&stmt).and_then(|call| field(&call)) else { continue };
        defaults.shift_remove(&column.name);
        let Some(default) = default else { continue };
        let lambda = ingest_expr(&default, file)?;
        if let ExprNode::Lambda { body, .. } = &*lambda.node {
            defaults.insert(column.name, body.clone());
        }
    }
    Ok(defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(body: &str) -> Table {
        let source = format!("class Admin::Report\n  include Mongoid::Document\n{body}\nend\n");
        let mut schema = Schema::default();
        fold_tables(source.as_bytes(), &mut schema);
        schema.tables.into_iter().next().expect("a table").1
    }

    fn refusal(body: &str) -> String {
        let source = format!("{body}\n");
        let result = super::super::prism::parse_silent(source.as_bytes());
        let stmt = result.node().as_program_node().unwrap().statements().body().iter().next().unwrap();
        match declaration(&stmt, "").unwrap().expect("a Mongoid declaration") {
            Some(expr) => match expr.diagnostic() {
                Some(DiagnosticKind::Unsupported { detail, .. }) => detail.clone(),
                other => panic!("{other:?}"),
            },
            None => panic!("not refused"),
        }
    }

    #[test]
    fn a_collection_is_named_for_the_whole_path_unless_store_in_names_it() {
        assert_eq!(table("").name.as_str(), "admin_reports");
        assert_eq!(table("  store_in collection: \"filings\"").name.as_str(), "filings");
        // The last one, as Mongoid merges the options of each.
        assert_eq!(table("  store_in collection: \"a\"\n  store_in collection: \"b\"").name.as_str(), "b");
    }

    #[test]
    fn the_key_is_id_stored_as_underscore_id() {
        let table = table("");
        let [key] = table.columns.as_slice() else { panic!("{:?}", table.columns) };
        assert_eq!((key.name.as_str(), key.name_in_database().as_str()), ("id", "_id"));
        assert_eq!(key.col_type, ColumnType::ObjectId);
        assert!(key.primary_key && !key.nullable && table.is_collection());
    }

    #[test]
    fn an_alias_is_the_columns_name_and_the_fields_the_stored_one() {
        let table = table("  field :n, as: :name, type: String\n  include Mongoid::Timestamps");
        let names: Vec<_> = table.columns.iter().map(|c| (c.name.as_str(), c.name_in_database().as_str())).collect();
        assert_eq!(names, [("id", "_id"), ("name", "n"), ("updated_at", "updated_at"), ("created_at", "created_at")]);
    }

    #[test]
    fn a_field_declared_again_replaces_the_first_in_its_place() {
        let table = table("  field :a, type: String, default: \"x\"\n  field :b, type: String\n  field :a, type: Integer");
        let columns: Vec<_> = table.columns[1..].iter().map(|c| (c.name.as_str(), c.col_type.clone(), c.default.clone())).collect();
        assert_eq!(columns, [("a", ColumnType::BigInt, None), ("b", ColumnType::String { limit: None }, None)]);
    }

    #[test]
    fn literal_defaults_are_the_columns_own() {
        let table = table(
            "  field :a, type: String, default: \"x\"\n  field :b, type: Integer, default: 3\n  field :c, type: Boolean, default: false\n  \
             field :d, type: Float, default: 1\n  field :e, type: Array, default: [\"y\", 2]\n  field :f, type: Hash, default: {}\n  \
             field :g, type: Time, default: -> { Time.now }",
        );
        let defaults: Vec<_> = table.columns[1..].iter().map(|c| c.default.as_deref()).collect();
        assert_eq!(defaults, [Some("x"), Some("3"), Some("false"), Some("1"), Some("[\"y\",2]"), Some("{}"), None]);
    }

    #[test]
    fn a_field_that_cannot_be_read_says_why() {
        assert!(refusal("field :name").contains("has no `type:`"));
        assert!(refusal("field :name, type: Regexp").contains("the type of `name`"));
        assert!(refusal("field :name, type: String, localize: true").contains("`localize:`"));
        assert!(refusal("field :count, type: Integer, default: \"3\"").contains("the default of `count`"));
        assert!(refusal("field :at, type: Time, default: Time.now").contains("the default of `at`"));
        assert!(refusal("field :_id, type: String").contains("a declared key"));
        assert!(refusal("store_in collection: \"a\", client: \"b\"").contains("store_in collection:"));
        assert!(refusal("index({ name: 1 }, { weights: { name: 2 } })").contains("`weights:`"));
        assert!(refusal("index({ name: \"text\" })").contains("the kind of `name`"));
        assert!(refusal("index({ name: 1 }, { unique: nil })").contains("its `unique:`"));
        assert!(refusal("index(KEYS)").contains("not written out"));
    }

    #[test]
    fn a_subclass_is_not_claimed() {
        assert!(claims(b"class Shipment\n  include Mongoid::Document\nend\n"));
        assert!(!claims(b"class Truck < Shipment\n  include Mongoid::Document\nend\n"));
        assert!(!claims(b"class Shipment\n  include Mongoid::Timestamps\nend\n"));
    }
}

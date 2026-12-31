//! What a document model (`Storage::Document`, `ingest::mongoid_model`)
//! asks for that no target has yet.
//!
//! A document can be made and its fields read and written, on the ruby
//! family (`lower::document_accessors`), but nothing saves or loads one.
//! The analyzer types those calls as ActiveRecord's, so nothing else would
//! say so. One error per model does, until there is a runtime for them;
//! the rest name what stays unsupported after it.

use crate::app::App;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::dialect::{MethodDef, MethodReceiver, Model, ModelBodyItem, ValidationRule};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::{ClassId, Symbol};
use crate::lower::mongoid_codec;
use crate::span::Span;
use crate::ty::Ty;

/// Calls on a document or its class that Mongoid answers in no way this compiler models, by what they are.
const UNCOVERED: &[(&str, &[&str])] = &[
    ("signed_id", &["signed_id", "find_signed", "find_signed!"]),
    ("generates_token_for", &["generates_token_for", "generate_token_for", "find_by_token_for", "find_by_token_for!"]),
    ("friendly_id", &["friendly_id", "friendly"]),
    ("GlobalID", &["to_global_id", "to_gid", "to_gid_param", "to_signed_global_id", "to_sgid", "to_sgid_param"]),
    ("raw SQL", &["find_by_sql", "count_by_sql", "connection"]),
    ("insert_all", &["insert", "insert!", "insert_all", "insert_all!", "upsert", "upsert_all"]),
    ("lock!", &["lock", "lock!", "with_lock"]),
];

/// The query methods whose String argument is SQL.
const SQL_FRAGMENTS: &[&str] = &["where", "having", "joins", "from", "order", "reorder", "group"];

/// Whether the app keeps its data in MongoDB, and no table: it has a document, or Mongoid's configuration and no model
/// yet. An ActiveRecord model beside a document does not change it, as [`diagnostics`] refuses that model.
pub(crate) fn is_document_app(app: &App) -> bool {
    app.models.iter().any(|m| !m.storage.is_relational())
        || app.mongoid.is_some() && app.schema.tables.is_empty() && !app.models.iter().any(|m| is_record(app, m))
}

pub(crate) fn diagnostics(app: &App) -> Vec<Diagnostic> {
    if !is_document_app(app) {
        return Vec::new();
    }
    let documents: Vec<&Model> = app.models.iter().filter(|m| !m.storage.is_relational()).collect();
    let is_document = |id: &ClassId| documents.iter().any(|m| &m.name == id);
    let mut out = Vec::new();
    for (i, model) in documents.iter().enumerate() {
        let name = model.name.0.as_str();
        let columns = app.schema.tables.get(&model.table.0).into_iter().flat_map(|table| &table.columns);
        let taken = columns.flat_map(|c| [Some(&c.name), c.stored_name.as_ref()]).flatten().find(|f| mongoid_codec::is_generated(f.as_str()));
        // In place of the last: a class has one error, and the others stay once there is a runtime.
        out.push(match documents[..i].iter().find(|first| first.table == model.table) {
            _ if let Some(field) = taken => {
                Diagnostic::unsupported(model.span, None, "Mongoid field", format!("`{field}` of {name}: every document has a method of its own by that name"))
            }
            Some(first) => {
                let detail = format!("{name} and {} are both kept in `{}`: one collection has one model", first.name.0, model.table.0);
                Diagnostic::unsupported(model.span, None, "Mongoid collection", detail)
            }
            None => Diagnostic::unsupported(model.span, None, "Mongoid model", format!("{name} is not saved or loaded yet")),
        });
        // What `ingest::mongoid_model` could not read of the class body, which says why on the statement it kept.
        for item in &model.body {
            if let ModelBodyItem::Unknown { expr, .. } = item
                && let Some(DiagnosticKind::Unsupported { target, construct, detail }) = expr.diagnostic()
                && construct.as_str().starts_with("Mongoid ")
            {
                out.push(Diagnostic::unsupported(expr.span, target.clone(), construct.clone(), detail.clone()));
            }
        }
        for method in model.methods() {
            generated(method, name, &mut out);
            // A loaded document is made by `new` here, and by no constructor in Mongoid.
            if method.name.as_str() == "initialize" && method.receiver == MethodReceiver::Instance {
                let detail = format!("the `initialize` of {name}, which Mongoid does not run when it loads one");
                out.push(Diagnostic::unsupported(method.name_span, None, "Mongoid", detail));
            }
        }
        for (span, validation) in model.spanned_validations() {
            let attr = &validation.attribute;
            for rule in &validation.rules {
                let why = match rule {
                    ValidationRule::Uniqueness { .. } => "`uniqueness:` asks the database",
                    // Mongoid looks among the fields only, and finds no number there.
                    ValidationRule::Numericality { .. } if !has_field(app, model, attr) => "`numericality:` of what is no field",
                    _ => continue,
                };
                out.push(Diagnostic::unsupported(span, None, "Mongoid validation", format!("`{attr}` of {name}: {why}")));
            }
        }
        for (span, assoc) in model.spanned_associations() {
            out.push(Diagnostic::unsupported(span, None, "Mongoid relation", format!("`{}` of {name}", assoc.name())));
        }
    }
    for model in app.models.iter().filter(|m| is_record(app, m)) {
        let detail = format!("{} is an ActiveRecord model in an app whose models are Mongoid's: one app has one kind", model.name.0);
        out.push(Diagnostic::unsupported(model.span, None, "ActiveRecord beside Mongoid", detail));
    }
    for refusal in app.mongoid.iter().flat_map(|config| &config.refusals) {
        out.push(Diagnostic::unsupported(refusal.span, None, "Mongoid configuration", refusal.detail.clone()));
    }
    if app.cable_solid.is_some() {
        let detail = "config/cable.yml's `solid_cable` keeps its messages in a SQL database";
        out.push(Diagnostic::unsupported(Span::synthetic(), None, "solid_cable beside Mongoid", detail));
    }
    for class in app.library_classes.iter().filter(|c| c.parent.as_ref().is_some_and(is_document)) {
        let span = class.parent_span;
        out.push(Diagnostic::unsupported(span, None, "Mongoid inheritance", format!("{} is a subclass of a document", class.name.0)));
    }
    // A document's own class answers before a module it includes.
    for module in app.library_classes.iter().filter(|c| c.is_module) {
        for method in module.methods() {
            generated(method, module.name.0.as_str(), &mut out);
        }
    }
    for fixture in app.fixtures.iter().filter(|f| is_document(&f.class_id())) {
        let detail = format!("test/fixtures/{}.yml loads documents", fixture.path);
        out.push(Diagnostic::unsupported(Span::synthetic(), None, "Mongoid fixture file", detail));
    }
    super::for_each_sided_hook_body_ref(app, &mut |owner, side, body| {
        let own = owner.and_then(|id| documents.iter().find(|m| &m.name == id)).map(|m| (*m, side));
        uncovered(app, body, own, &documents, &mut out);
    });
    out
}

/// Refuses a method the app gives a name `mongoid_codec` or `document_accessors` gives one of theirs.
fn generated(method: &MethodDef, owner: &str, out: &mut Vec<Diagnostic>) {
    if mongoid_codec::is_generated(method.name.as_str()) {
        let detail = format!("`{}` of {owner}: every document has a method of its own by that name", method.name);
        out.push(Diagnostic::unsupported(method.name_span, None, "Mongoid", detail));
    }
}

/// The Ruby emit's own refusal of a document app. At no location, which keeps every route of a futamura tree on Rails
/// (`emit::futamura::routes`): the one at the model's class is on no route's path.
pub(crate) fn report_no_runtime(app: &App, target: &str) {
    if app.models.iter().any(|m| !m.storage.is_relational()) {
        crate::emit::diagnostics::report_unsupported(Span::synthetic(), target, "Mongoid", "documents are not saved or loaded yet");
    }
}

/// Whether `model` is a table-backed ActiveRecord one, which its line of superclasses says.
fn is_record(app: &App, model: &Model) -> bool {
    if !model.storage.is_relational() || super::model_to_library::markers::is_abstract_class(model) {
        return false;
    }
    let mut parent = model.parent.as_ref();
    // No longer than the models there are, should two name each other.
    for _ in 0..=app.models.len() {
        let Some(id) = parent else { return false };
        let name = id.0.as_str().trim_start_matches("::");
        if matches!(name, "ApplicationRecord" | "ActiveRecord::Base") {
            // Not `ApplicationRecord` itself, where the app does not mark it abstract.
            return model.name.0.as_str() != "ApplicationRecord";
        }
        parent = app.models.iter().find(|m| m.name.0.as_str() == name).and_then(|m| m.parent.as_ref());
    }
    false
}

/// A document model, and whether a call is on the class or an instance of it, where that is known.
type On<'a> = (&'a Model, Option<MethodReceiver>);

fn uncovered(app: &App, expr: &Expr, own: Option<On<'_>>, documents: &[&Model], out: &mut Vec<Diagnostic>) {
    if let ExprNode::Send { recv, method, args, block, .. } = &*expr.node {
        let on = match recv {
            Some(recv) if matches!(&*recv.node, ExprNode::SelfRef) => own,
            Some(recv) => document_named(recv, documents),
            None => own,
        };
        if let Some(on) = on
            && !declares(app, on, method)
        {
            if let Some(construct) = construct(method.as_str(), args) {
                out.push(Diagnostic::unsupported(expr.span, None, construct, format!("`{method}` of a Mongoid document")));
            }
            // Mongoid runs it before the lambda defaults, and `lower::create_block` after `new`.
            if method.as_str() == "new" && block.is_some() && on.1 != Some(MethodReceiver::Instance) {
                out.push(Diagnostic::unsupported(expr.span, None, "Mongoid", "a block given to `new` of a document"));
            }
        }
    }
    expr.node.for_each_child(&mut |child| uncovered(app, child, own, documents, out));
}

/// Whether the model itself says what `name` is: a method, a scope, an accessor or a field.
fn declares(app: &App, (model, side): On<'_>, name: &Symbol) -> bool {
    if model.methods().any(|m| &m.name == name && side.is_none_or(|side| m.receiver == side)) {
        return true;
    }
    if side != Some(MethodReceiver::Instance) && model.scopes().any(|s| &s.name == name) {
        return true;
    }
    side != Some(MethodReceiver::Class) && (has_field(app, model, name) || super::model_to_library::validations::own_ivar_accessor(model, name))
}

/// By its own name or the one it is stored under.
fn has_field(app: &App, model: &Model, name: &Symbol) -> bool {
    app.schema.tables.get(&model.table.0).is_some_and(|t| t.columns.iter().any(|c| &c.name == name || c.name_in_database() == name))
}

fn construct(method: &str, args: &[Expr]) -> Option<&'static str> {
    if let Some((construct, _)) = UNCOVERED.iter().find(|(_, methods)| methods.contains(&method)) {
        return Some(construct);
    }
    let first = &*args.first()?.node;
    if SQL_FRAGMENTS.contains(&method) && matches!(first, ExprNode::Lit { value: Literal::Str { .. } } | ExprNode::StringInterp { .. }) {
        return Some("raw SQL");
    }
    // An `include` of a module nothing defines (`GlobalID::Identification`) is reported as that.
    let extended = matches!(first, ExprNode::Const { path } if path.iter().find(|s| !s.as_str().is_empty()).is_some_and(|s| s.as_str() == "FriendlyId"));
    (method == "extend" && extended).then_some("friendly_id")
}

/// The document `recv` is: its class by name, or by type a document, a query of them or one that may be nil.
fn document_named<'a>(recv: &Expr, documents: &[&'a Model]) -> Option<On<'a>> {
    fn of<'a>(ty: &Ty, documents: &[&'a Model]) -> Option<On<'a>> {
        let named = |id: &ClassId| documents.iter().find(|m| &m.name == id).copied();
        match ty {
            Ty::Class { id, .. } => Some((named(id)?, Some(MethodReceiver::Instance))),
            Ty::Relation { of } => Some((named(of)?, Some(MethodReceiver::Class))),
            Ty::Union { variants } => variants.iter().find_map(|ty| of(ty, documents)),
            _ => None,
        }
    }
    if let ExprNode::Const { path } = &*recv.node {
        let name = path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::");
        let model = documents.iter().find(|m| m.name.0.as_str() == name)?;
        return Some((model, Some(MethodReceiver::Class)));
    }
    of(recv.ty.as_ref()?, documents)
}

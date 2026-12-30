//! What a document model (`Storage::Document`, `ingest::mongoid_model`)
//! asks for that no target has yet.
//!
//! The analyzer types a document model's calls as ActiveRecord's, so
//! nothing else would say that no runtime answers them. One error per
//! model does, until there is one; the rest name what stays unsupported
//! after it.

use crate::app::App;
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::dialect::{Model, ModelBodyItem};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::ClassId;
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

pub(crate) fn diagnostics(app: &App) -> Vec<Diagnostic> {
    let documents: Vec<&Model> = app.models.iter().filter(|m| !m.storage.is_relational()).collect();
    if documents.is_empty() {
        return Vec::new();
    }
    let is_document = |id: &ClassId| documents.iter().any(|m| &m.name == id);
    let mut out = Vec::new();
    for model in &documents {
        let name = model.name.0.as_str();
        out.push(Diagnostic::unsupported(model.span, None, "Mongoid model", format!("no document runtime yet for {name}")));
        // What `ingest::mongoid_model` could not read of the class body, which says why on the statement it kept.
        for item in &model.body {
            if let ModelBodyItem::Unknown { expr, .. } = item
                && let Some(DiagnosticKind::Unsupported { target, construct, detail }) = expr.diagnostic()
                && construct.as_str().starts_with("Mongoid ")
            {
                out.push(Diagnostic::unsupported(expr.span, target.clone(), construct.clone(), detail.clone()));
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
    for class in app.library_classes.iter().filter(|c| c.parent.as_ref().is_some_and(is_document)) {
        let span = class.parent_span;
        out.push(Diagnostic::unsupported(span, None, "Mongoid inheritance", format!("{} is a subclass of a document", class.name.0)));
    }
    for fixture in app.fixtures.iter().filter(|f| is_document(&f.class_id())) {
        let detail = format!("test/fixtures/{}.yml loads documents", fixture.path);
        out.push(Diagnostic::unsupported(Span::synthetic(), None, "Mongoid fixture file", detail));
    }
    super::for_each_owned_hook_body_ref(app, &mut |owner, body| {
        uncovered(body, owner.is_some_and(is_document), &is_document, &mut out);
    });
    out
}

/// The Ruby emit's own refusal of a document app. At no location, which keeps every route of a futamura tree on Rails
/// (`emit::futamura::routes`): the one at the model's class is on no route's path.
pub(crate) fn report_no_runtime(app: &App, target: &str) {
    if app.models.iter().any(|m| !m.storage.is_relational()) {
        crate::emit::diagnostics::report_unsupported(Span::synthetic(), target, "Mongoid", "no document runtime yet");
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

fn uncovered(expr: &Expr, in_document: bool, is_document: &dyn Fn(&ClassId) -> bool, out: &mut Vec<Diagnostic>) {
    if let ExprNode::Send { recv, method, args, .. } = &*expr.node {
        let on_document = match recv {
            Some(recv) => matches!(&*recv.node, ExprNode::SelfRef) && in_document || names_document(recv, is_document),
            None => in_document,
        };
        if on_document && let Some(construct) = construct(method.as_str(), args) {
            out.push(Diagnostic::unsupported(expr.span, None, construct, format!("`{method}` of a Mongoid document")));
        }
    }
    expr.node.for_each_child(&mut |child| uncovered(child, in_document, is_document, out));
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

/// A document's class by name, or a document, a query of them or one that may be nil by type.
fn names_document(recv: &Expr, is_document: &dyn Fn(&ClassId) -> bool) -> bool {
    fn of(ty: &Ty, is_document: &dyn Fn(&ClassId) -> bool) -> bool {
        match ty {
            Ty::Class { id, .. } | Ty::Relation { of: id } => is_document(id),
            Ty::Union { variants } => variants.iter().any(|ty| of(ty, is_document)),
            _ => false,
        }
    }
    if let ExprNode::Const { path } = &*recv.node {
        let name = path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::");
        return is_document(&ClassId(crate::ident::Symbol::from(name)));
    }
    recv.ty.as_ref().is_some_and(|ty| of(ty, is_document))
}

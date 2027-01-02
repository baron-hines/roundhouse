//! The queries of a Mongoid document: the ones that run, on the ruby and
//! spinel targets, and an error for each call of the others.
//!
//! `ingest::mongoid_criteria` has rewritten what it can read,
//! `lower::arel::document` builds a query from that, and
//! `lower::arel::document_visitor` the call that sends it, for a chain that
//! one expression writes out. What was a criteria is then an Array, loaded
//! at once, so that is only where what is done with it is what an Array does
//! too. [`at`] decides that. Every other query is
//! `lower::document_criteria`'s, and [`run`] puts both in place.
//!
//! Any other call Mongoid's criteria answers is refused by name. It leaves
//! this ledger with a test that runs it.
//!
//! Not `all`, `find` and `count` on the class itself: those are the
//! document runtime's, which `lower::documents` speaks for.

use crate::analyze::ClassInfo;
use crate::app::App;
use crate::diagnostic::Diagnostic;
use crate::dialect::{MethodReceiver, Model};
use crate::expr::{Expr, ExprNode};
use crate::ident::Symbol;
use crate::ingest::mongoid_criteria::canonical;
use crate::ty::Ty;

use super::arel::document::Documents;
use super::arel::document_visitor::{Call, DocumentVisitor};

use super::documents::{On, declares, document_named, has_construct};

/// What else Mongoid 9.1.1's criteria answers with a query of its own, then what ActiveRecord's relation does and Mongoid's
/// does not. The analyzer types these as a relation's, so nothing else would report them.
const UNMODELED: &[&str] = &[
    "aggregates", "all_in", "all_of", "and", "any_of", "asc", "ascending", "avg", "batch_size", "between", "collation", "comment",
    "create_with", "cursor_type", "desc", "descending", "eager_load", "elem_match", "eq", "estimated_count", "excludes", "exists", "explain", "extras",
    "fifth", "fifth!", "find_one_and_delete", "find_one_and_replace", "find_one_and_update", "find_or_create_by", "find_or_create_by!",
    "find_or_initialize_by", "first!", "first_or_create", "first_or_create!", "first_or_initialize", "for_js", "fourth", "fourth!", "geo_spatial",
    "group", "hint", "includes", "last!", "load_async", "map_reduce", "max", "max_distance", "max_scan", "max_time_ms", "merge", "min", "mod", "near",
    "near_sphere", "no_timeout", "none", "none_of", "nor", "not", "not_in", "one", "only", "or", "pick", "project", "raw", "read", "reorder", "scoped",
    "second", "second!", "second_to_last", "second_to_last!", "slice", "snapshot", "sum", "take", "take!", "tally", "text_search", "third", "third!",
    "third_to_last", "third_to_last!", "unscoped", "unwind", "with_size", "with_type", "without", "without_options",
    // ActiveRecord's.
    "average", "extending", "find_each", "find_in_batches", "having", "ids", "in_batches", "in_order_of", "invert_where", "joins", "left_joins",
    "left_outer_joins", "maximum", "touch_all", "delete_by", "destroy_by",
    // Writes to every document that matches.
    "delete_all", "destroy_all", "update_all",
    "minimum", "preload", "references", "reselect", "reverse_order", "rewhere", "select", "sole", "unscope",
];

/// Writes to every document a criteria matches, and not one on the class itself.
const WRITES: &[&str] = &["build", "create", "create!", "delete", "destroy", "new", "update"];

/// What a criteria answers of itself, which an Array has not. A document or its class may have one of its own.
const OF_A_CRITERIA: &[&str] = &[
    "cache_key", "cache_version", "klass", "load", "loaded?", "options", "records", "reload", "reset", "selector", "to_sql", "values",
];

/// Written by the rewrite as another method, so one still here was on something ingest did not know was a criteria.
const REWRITTEN: &[&str] = &["order_by", "skip", "find_by", "gt", "gte", "lt", "lte", "ne", "in", "any_in", "nin"];

/// Enumerable's when given a block: Ruby's own loop over the documents.
const ENUMERABLE: &[&str] = &["count", "find", "first", "group", "max", "min", "select", "sum", "tally"];

/// What an Array answers as a criteria does, without a block and with one.
const LISTED: &[&str] = &[
    "all?", "any?", "as_json", "blank?", "count", "detect", "each", "each_cons", "each_entry", "each_slice", "each_with_index", "each_with_object",
    "empty?", "entries", "filter_map", "find", "find_all", "find_index", "flat_map", "include?", "index_by", "index_with", "inject", "map", "collect",
    "max_by", "member?", "min_by", "none?", "one?", "partition", "presence", "present?", "reduce", "reject", "select", "sort_by", "sum", "to_a",
    "to_ary", "to_json", "to_set", "group_by", "zip",
];

/// Of those, the ones that are a query without a block, or Ruby's own where they have an argument.
const WITH_A_BLOCK: &[&str] = &["count", "find", "select", "sum"];

/// Whether `method` asks the server for what no query here does.
pub(super) fn unmodeled(method: &str, block: bool) -> bool {
    !(block && ENUMERABLE.contains(&method)) && (UNMODELED.contains(&method) || WRITES.contains(&method) || OF_A_CRITERIA.contains(&method))
}

/// Whether `method` of a criteria answers the same of the Array of its documents.
fn answers_as_a_list(method: &str, block: bool) -> bool {
    LISTED.contains(&method) && (block || !WITH_A_BLOCK.contains(&method))
}

/// The call that runs `expr`, where one does. `kept` says that what is done with its answer is known to take an Array.
pub(super) fn at(visitor: &DocumentVisitor<'_>, expr: &Expr, kept: bool) -> Option<Call> {
    visitor.visit(expr).filter(|call| kept || !call.criteria)
}

/// Whether the receiver of `expr`, which does not run itself, may be an Array.
pub(super) fn receiver_kept(expr: &Expr) -> bool {
    matches!(&*expr.node, ExprNode::Send { method, block, .. } if answers_as_a_list(method.as_str(), block.is_some()))
}

/// Put the calls that run the app's queries in their place, and say whether there is one.
pub(crate) fn run(app: &mut App) -> bool {
    let documents = Documents::of(app);
    !documents.is_empty() && super::document_criteria::run(app, &documents, false).unwrap_or(false)
}

/// What `MongoidQuery` answers, for the calls [`run`] leaves.
pub(crate) fn runtime() -> ClassInfo {
    let list = |elem: Ty| Ty::Array { elem: elem.into() };
    let mut info = ClassInfo::default();
    let methods = [
        ("count", Ty::Int),
        ("exists?", Ty::Bool),
        ("id_exists?", Ty::Bool),
        ("taken?", Ty::Bool),
        ("pluck", list(Ty::Untyped)),
        ("pluck_rows", list(list(Ty::Untyped))),
        ("distinct", list(Ty::Untyped)),
        ("list", list(Ty::Untyped)),
        ("listed", list(Ty::Untyped)),
    ];
    info.class_methods.extend(methods.map(|(name, ty)| (Symbol::from(name), ty)));
    info.class_methods.extend(["string", "number", "decimal", "boolean", "time", "date", "id", "plain", "held"].map(|name| (Symbol::from(name), Ty::Untyped)));
    info
}

/// What is left where the queries of `app` have run, in `ran`, and what kept them from it.
pub(super) fn diagnostics(ran: &App, documents: &[&Model], out: &mut Vec<Diagnostic>) {
    let mut ledger = Ledger { app: ran, documents, out };
    super::for_each_sided_hook_body_ref(ran, &mut |owner, side, body| {
        let own = owner.and_then(|id| documents.iter().find(|m| &m.name == id)).map(|m| (*m, side));
        ledger.queries(body, own);
    });
    super::for_each_view_and_test_body_ref(ran, &mut |body| ledger.queries(body, None));
}

/// A copy of `app` with its queries as the targets that run them have them, for what stays to be refused.
pub(super) fn ran(app: &App, out: &mut Vec<Diagnostic>) -> App {
    let mut copy = app.clone();
    let documents = Documents::of(app);
    if let Err(refused) = super::document_criteria::run(&mut copy, &documents, true) {
        out.extend(refused);
    }
    copy
}

struct Ledger<'a> {
    app: &'a App,
    documents: &'a [&'a Model],
    out: &'a mut Vec<Diagnostic>,
}

impl Ledger<'_> {
    fn queries(&mut self, expr: &Expr, own: Option<On<'_>>) {
        let (app, documents) = (self.app, self.documents);
        if let ExprNode::Send { recv, method, args, block, .. } = &*expr.node {
            let on = match recv {
                Some(recv) if !matches!(&*recv.node, ExprNode::SelfRef) => document_named(recv, documents),
                _ => own,
            };
            if let Some(on) = on.filter(|on| on.1 != Some(MethodReceiver::Instance))
                && !declares(app, on, method)
                && !has_construct(method.as_str(), args)
                && !(block.is_some() && ENUMERABLE.contains(&method.as_str()))
                && let Some(why) = refusal(recv.as_ref(), method.as_str(), args, block.is_some())
            {
                self.out.push(Diagnostic::unsupported(expr.span, None, "Mongoid query", format!("`{method}` of {}: {why}", on.0.name.0)));
            }
        }
        expr.node.for_each_child(&mut |child| self.queries(child, own));
    }
}

fn refusal(recv: Option<&Expr>, method: &str, args: &[Expr], block: bool) -> Option<String> {
    // On the class itself, or `self` of its own methods.
    let on_class = recv.is_none_or(|recv| matches!(&*recv.node, ExprNode::Const { .. } | ExprNode::SelfRef));
    if UNMODELED.contains(&method) || !on_class && (WRITES.contains(&method) || OF_A_CRITERIA.contains(&method)) {
        return Some("it is not modeled".to_string());
    }
    let call = match canonical(method, args) {
        Ok(call) => call?,
        Err(reason) => return Some(reason),
    };
    if block {
        return Some("its block is not modeled".to_string());
    }
    if REWRITTEN.contains(&method) || call.distinct {
        return Some("what it is called on is not known to be a query where the source is read".to_string());
    }
    if method == "all" || on_class && matches!(method, "find" | "count") {
        return None;
    }
    Some("no target runs this query yet".to_string())
}

//! The queries of a Mongoid document that no target runs yet, one error
//! for each call.
//!
//! `ingest::mongoid_criteria` has rewritten what it can read, and
//! `lower::arel::document` builds a query from that, but nothing sends one.
//! So a call it read is refused as a query with no runtime, and leaves this
//! ledger with a test that runs it. Any other call Mongoid's criteria
//! answers is refused by name.
//!
//! Not `all`, `find` and `count` on the class itself: those are the
//! document runtime's, which `lower::documents` speaks for.

use crate::app::App;
use crate::diagnostic::Diagnostic;
use crate::dialect::{MethodReceiver, Model};
use crate::expr::{Expr, ExprNode};
use crate::ingest::mongoid_criteria::canonical;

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
    "left_outer_joins", "maximum", "minimum", "preload", "references", "reselect", "reverse_order", "rewhere", "select", "sole", "unscope",
];

/// Writes to every document a criteria matches. On the class itself they are `lower::documents`' to speak for.
const WRITES: &[&str] = &["delete", "delete_all", "destroy", "destroy_all", "update", "update_all"];

/// Written by the rewrite as another method, so one still here was on something ingest did not know was a criteria.
const REWRITTEN: &[&str] = &["order_by", "skip", "find_by", "gt", "gte", "lt", "lte", "ne", "in", "any_in", "nin"];

/// Enumerable's when given a block: Ruby's own loop over the documents.
const ENUMERABLE: &[&str] = &["count", "find", "first", "group", "max", "min", "select", "sum", "tally"];

pub(super) fn diagnostics(app: &App, documents: &[&Model], out: &mut Vec<Diagnostic>) {
    super::for_each_sided_hook_body_ref(app, &mut |owner, side, body| {
        let own = owner.and_then(|id| documents.iter().find(|m| &m.name == id)).map(|m| (*m, side));
        queries(app, body, own, documents, out);
    });
    super::for_each_view_and_test_body_ref(app, &mut |body| queries(app, body, None, documents, out));
}

fn queries(app: &App, expr: &Expr, own: Option<On<'_>>, documents: &[&Model], out: &mut Vec<Diagnostic>) {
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
            out.push(Diagnostic::unsupported(expr.span, None, "Mongoid query", format!("`{method}` of {}: {why}", on.0.name.0)));
        }
    }
    expr.node.for_each_child(&mut |child| queries(app, child, own, documents, out));
}

fn refusal(recv: Option<&Expr>, method: &str, args: &[Expr], block: bool) -> Option<String> {
    // On the class itself, or `self` of its own methods.
    let on_class = recv.is_none_or(|recv| matches!(&*recv.node, ExprNode::Const { .. } | ExprNode::SelfRef));
    if UNMODELED.contains(&method) || !on_class && WRITES.contains(&method) {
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

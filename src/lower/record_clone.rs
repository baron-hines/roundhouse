//! `record.clone` on an Active Record model: Rails' `ActiveRecord::Core#clone`
//! is Ruby's shallow copy, so the copy holds the original's `@attributes`
//! object and a write through either is read through both. lobsters'
//! `SettingsController#update` relies on it: it rolls the session token on
//! `@edit_user = @user.clone` and stores `@user.session_token` in the session.
//!
//! This pass marks each model a `clone` is sent to (and its STI subclasses,
//! whose records the receiver may hold), so the model lowering can give it
//! the sharing (`model_to_library::clone_share`). A model never cloned gets
//! nothing.

use crate::app::App;
use crate::det::HashSet;
use crate::expr::{Expr, ExprNode};
use crate::ident::ClassId;
use crate::ty::Ty;

pub fn mark_cloned_models(app: &mut App) {
    let models: HashSet<ClassId> = app.models.iter().map(|m| m.name.clone()).collect();
    let mut cloned: HashSet<ClassId> = HashSet::default();
    let mut visit = |body: &mut Expr| collect(body, &models, &mut cloned);
    super::for_each_hook_body(app, &mut visit);
    super::for_each_test_body(app, &mut visit);
    if cloned.is_empty() {
        return;
    }
    loop {
        let before = cloned.len();
        for m in &app.models {
            if m.parent.as_ref().is_some_and(|p| cloned.contains(p)) {
                cloned.insert(m.name.clone());
            }
        }
        if cloned.len() == before {
            break;
        }
    }
    for m in &mut app.models {
        if cloned.contains(&m.name) {
            m.shares_attributes_with_clones = true;
        }
    }
}

fn collect(expr: &Expr, models: &HashSet<ClassId>, out: &mut HashSet<ClassId>) {
    expr.node.for_each_child(&mut |child| collect(child, models, out));
    let ExprNode::Send { recv: Some(recv), method, args, block, .. } = &*expr.node else { return };
    if method.as_str() != "clone" || !args.is_empty() || block.is_some() {
        return;
    }
    if let Some(Ty::Class { id, .. }) = &recv.ty
        && models.contains(id)
    {
        out.insert(id.clone());
    }
}

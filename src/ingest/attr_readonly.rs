//! `attr_readonly :pages, :reader_id`: the model's own `self.readonly_attributes`, which the runtime's `update_column` and
//! kin ask and `lower::readonly_attributes` reads to guard the columns' writers.
//!
//! Left as written, and reported: a name that is no column of the model's table, one in a subclass of another model (whose
//! writers are the parent's), a model with a `readonly_attributes` of its own, and any under a `config.load_defaults` before 7.1 or beside the setting that brings its
//! rule back, where Rails takes the assignment and leaves the column out of the UPDATE.

use crate::dialect::{AccessorKind, MethodDef, MethodReceiver, MethodVisibility, Model, ModelBodyItem};
use crate::effect::EffectSet;
use crate::expr::{ArrayStyle, Expr, ExprNode, Literal};
use crate::ident::Symbol;
use crate::span::Span;

const LIST: &str = "readonly_attributes";

pub(super) fn lower_attr_readonly(app: &mut crate::App, vfs: &dyn crate::vfs::Vfs, dir: &std::path::Path) {
    if !raises_on_assign(vfs, dir) {
        return;
    }
    let with_table: Vec<_> = app.models.iter().filter(|m| app.schema.tables.contains_key(&m.table.0)).map(|m| m.name.clone()).collect();
    // Mongoid's own does something else (`lower::documents`).
    for model in app.models.iter_mut().filter(|m| m.storage.is_relational()) {
        if model.parent.as_ref().is_some_and(|parent| with_table.contains(parent)) {
            continue;
        }
        let Some(table) = app.schema.tables.get(&model.table.0) else { continue };
        if model.methods().any(|m| m.name.as_str() == LIST) {
            continue;
        }
        let mut names: Vec<Symbol> = Vec::new();
        let mut at = None;
        model.body.retain(|item| {
            let ModelBodyItem::Unknown { expr, .. } = item else { return true };
            let Some(own) = declared(expr) else { return true };
            if !own.iter().all(|name| table.columns.iter().any(|column| column.name == *name)) {
                return true;
            }
            at.get_or_insert(expr.span);
            for name in own {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            false
        });
        let Some(span) = at else { continue };
        let elements = names.iter().map(|name| Expr::new(span, ExprNode::Lit { value: Literal::Str { value: name.as_str().to_string() } })).collect();
        let list = Expr::new(span, ExprNode::Array { elements, style: ArrayStyle::Brackets });
        model.body.push(method(LIST, MethodReceiver::Class, list));
        let yes = Expr::new(span, ExprNode::Lit { value: Literal::Bool { value: true } });
        model.body.push(method("_readonly_attributes?", MethodReceiver::Instance, yes));
    }
}

/// The columns a model lists, once lowered.
pub(crate) fn columns(model: &Model) -> Vec<Symbol> {
    // Not a list the app wrote itself: only the pair above says the columns are read-only.
    if !model.methods().any(|m| m.name.as_str() == "_readonly_attributes?") {
        return Vec::new();
    }
    let Some(list) = model.methods().find(|m| m.receiver == MethodReceiver::Class && m.name.as_str() == LIST) else { return Vec::new() };
    let ExprNode::Array { elements, .. } = &*list.body.node else { return Vec::new() };
    elements.iter().filter_map(|name| match &*name.node {
        ExprNode::Lit { value: Literal::Str { value } } => Some(Symbol::from(value.as_str())),
        _ => None,
    }).collect()
}

/// The guard is in the Ruby family's writers and its runtime, so elsewhere the column would be written.
pub(crate) fn refuse_non_ruby(app: &crate::App, target: &str) -> Vec<crate::diagnostic::Diagnostic> {
    app.models.iter().filter(|model| !columns(model).is_empty()).map(|model| {
        let list = model.methods().find(|m| m.name.as_str() == LIST).expect("listed above");
        crate::diagnostic::Diagnostic::unsupported(
            list.body.span,
            Some(Symbol::from(target)),
            "attr_readonly",
            format!("attr_readonly in the body of `{}` is kept only on the Ruby family and Spinel", model.name.0.as_str()),
        )
    }).collect()
}

fn declared(expr: &Expr) -> Option<Vec<Symbol>> {
    let ExprNode::Send { recv: None, method, args, block: None, .. } = &*expr.node else { return None };
    if method.as_str() != "attr_readonly" || args.is_empty() {
        return None;
    }
    args.iter().map(|arg| match &*arg.node {
        ExprNode::Lit { value: Literal::Sym { value } } => Some(value.clone()),
        ExprNode::Lit { value: Literal::Str { value } } => Some(Symbol::from(value.as_str())),
        _ => None,
    }).collect()
}

fn raises_on_assign(vfs: &dyn crate::vfs::Vfs, dir: &std::path::Path) -> bool {
    let mut files = vec![dir.join("config/application.rb")];
    for folder in ["config/initializers", "config/environments"] {
        files.extend(super::app::read_rb_files(vfs, &dir.join(folder)).unwrap_or_default());
    }
    // Rails' own default is false: `load_defaults` turns it on. An app with no `config/application.rb` runs as 8.1's.
    let mut raises = !vfs.exists(&files[0]);
    for (index, file) in files.iter().enumerate() {
        let Ok(source) = vfs.read(file) else { continue };
        let source = String::from_utf8_lossy(&source).into_owned();
        for line in source.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
            if line.contains("raise_on_assign_to_attr_readonly") {
                return false;
            }
            if index == 0 && let Some(version) = super::app::load_defaults_version(line) {
                raises = version >= 7.1;
            }
        }
    }
    raises
}

fn method(name: &str, receiver: MethodReceiver, body: Expr) -> ModelBodyItem {
    ModelBodyItem::Method {
        method: MethodDef {
            visibility: MethodVisibility::Public,
            unsupported_formals: None,
            has_anonymous_block: false,
            name_span: Span::synthetic(),
            name: Symbol::from(name),
            receiver,
            params: vec![],
            body,
            signature: None,
            effects: EffectSet::pure(),
            enclosing_class: None,
            kind: AccessorKind::Method,
            is_async: false,
            mutates_self: false,
            block_param: None,
        },
        leading_comments: vec![],
        leading_blank_line: true,
    }
}

//! What a document model (`Storage::Document`, `ingest::mongoid_model`)
//! asks for that no target has yet.
//!
//! A document can be made, inserted, updated, deleted, found by its id,
//! listed and counted, on the ruby and spinel targets
//! (`runtime/ruby/mongoid/document.rb`), and queried there by a chain that
//! one expression writes out (`lower::document_queries`) or one put together
//! as the program runs, scopes included (`lower::document_criteria`). One
//! error per model says that no other target does; the rest name what stays
//! unsupported on those two.

use crate::app::{App, IncludeGraph};
use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::dialect::{Association, Dependent, MethodDef, MethodReceiver, Model, ModelBodyItem, ValidationRule};
use crate::expr::{Expr, ExprNode, Literal};
use crate::ident::{ClassId, Symbol};
use crate::ingest::mongoid_model;
use crate::lower::document_accessors::{field_type, has_text_reader};
use crate::lower::mongoid_codec;
use crate::lower::secure_password::declared_attr;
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
    // Their accessors keep a column's variable, which a field has not.
    ("encrypts", &["encrypts"]),
    ("has_json", &["has_json"]),
    // Mongoid drops what a stored document's are assigned, where ActiveRecord raises.
    ("attr_readonly", &["attr_readonly"]),
    // One left where it was: a concern's, or one with parameters. Every read would return the documents it hides.
    ("default_scope", &["default_scope"]),
    // ActiveRecord's would run the block with no transaction about it.
    ("Mongoid transaction", &["transaction", "with_session"]),
    ("Mongoid storage options", &["with"]),
    ("Mongoid index", &["index", "create_indexes", "remove_indexes", "remove_undefined_indexes"]),
];

/// The query methods whose String argument is SQL.
const SQL_FRAGMENTS: &[&str] = &["where", "having", "joins", "from", "order", "reorder", "group"];

/// Whether the app keeps its data in MongoDB, and no table: it has a document, or Mongoid's configuration and no model
/// yet. An ActiveRecord model beside a document does not change it, as [`diagnostics`] refuses that model.
pub(crate) fn is_document_app(app: &App) -> bool {
    app.models.iter().any(|m| !m.storage.is_relational())
        || app.mongoid.is_some() && app.schema.tables.is_empty() && !app.models.iter().any(|m| is_record(app, m))
}

/// The methods the runtime gives every document, without a final `=`, `?` or `!`. A field of the same name would take
/// their place: `error_details` is where a validation puts what it finds. `tests/mongoid_codec_runtime.rs` compares them
/// with the emitted trees'.
const RUNTIME_METHODS: &[&str] = &[
    "__allows", "__apply_fixed_defaults", "__apply_late_defaults", "__asking", "__call_runtime_callback", "__database_name", "__forget_relations", "__inspected", "__keep", "__load_bson_document", "__note_gone", "__pull_all", "__release_dependents", "__run_runtime_callbacks",
    "__run_runtime_callbacks_once", "__runtime_callback_condition", "__save_given", "__stored", "__to_bson_document", "__track_saved_changes", "__written",
    "__add_changes", "__after_batch", "__after_save", "__all_inside", "__assigning", "__before_batch", "__before_create", "__before_destroy",
    "__before_save", "__before_update", "__cascading", "__change_within", "__collection_name", "__commit_inside", "__delete_within",
    "__destroy_as", "__destroyed_with_owner", "__destroys_inside", "__forget_stored", "__forget_touch", "__forget_whole", "__gather_cascading", "__insert",
    "__inside", "__inside_only", "__leave_owner", "__mark_stored", "__let_go", "__assigned_within", "__flag_out", "__flagged", "__let_flagged_go", "__pulled", "__move_to", "__no_documents", "__note_within", "__place", "__position", "__put",
    "__refuse_cascading_out", "__root", "__run_touched", "__seat_in", "__selector", "__send_none", "__send_whole", "__send_within", "__sends_whole",
    "__settle_own", "__settle_saved", "__stamp", "__touch_owner", "__touches", "__unseat", "__updates", "__whole", "_destroy",
    "_adapter_delete", "_adapter_delete_row", "_adapter_insert", "_adapter_reload", "_adapter_touch", "_adapter_update", "_adapter_update_row",
    "_add_in_list", "_adjust_loaded_parent_counter_caches", "_around_exits", "_as_json_include_pairs", "_as_json_only", "_as_json_only_without_dates",
    "_as_json_value", "_assign_attributes_hash", "_assign_mass_attribute", "_assign_undeclared_attribute", "_assign_unlisted_attribute",
    "_attribute_api_read", "_attributes_given", "_attributes_snapshot", "_autosave_belongs_to", "_before_commit", "_before_commits",
    "_before_last_save", "_before_that", "_cast_dirty_pairs", "_cast_dirty_temporal", "_clear_for_dup", "_clear_key_for_dup", "_clear_lazy_dirty",
    "_columns_to_write", "_create_document", "_delete_row_at_lock", "_destroy_committed", "_detach_for_dup", "_direct_write_landed", "_direct_write_value",
    "_dirty_baseline", "_each_attribute_given", "_each_attribute_in_turn", "_eager_row", "_enlist_direct_write", "_enlist_or_run", "_enlist_write",
    "_equality_key", "_forget_before_last_save", "_forget_forced_change", "_forget_rollback_state", "_halted_by_abort", "_has_dirty_baseline",
    "_held_lock", "_hold_lock", "_invalidate_auto_cached_parents", "_json_columns", "_json_methods", "_json_of", "_json_option", "_key_given", "_lock_row", "_merge_target",
    "_missing_attribute", "_move_lock", "_note_hydrated", "_note_hydrated_as_built", "_note_loaded", "_note_lock", "_note_read", "_note_reloaded", "_note_removed",
    "_note_touch_saved", "_note_touched", "_note_unloaded", "_note_written", "_own_serializable_json", "_perform_create_or_update", "_polymorphic_type",
    "_preload_as_group", "_primary_key_value", "_raise_readonly_record_error", "_raise_unsaved", "_read_attribute", "_reader_replaced", "_readonly_attributes", "_refuse_destroyed", "_refuse_unwritable",
    "_reread_held_columns", "_restore_after_rollback", "_restore_attribute_and_unloaded", "_restore_kinds", "_restrict_dependent_destroy_error",
    "_rh_batch_peers", "_rh_clear_destroyed_associations", "_rh_decode_scalar_cell", "_rh_peer_detached_copy", "_rh_set_batch_peers", "_rolled_back",
    "_run_commit", "_run_commit_callbacks", "_save_committed", "_save_in_list", "_save_updated", "_seat_inverse_has_many", "_serializable_columns", "_serialized_attributes",
    "_serialized_record", "_set_inverse_from_queries", "_settle_held_columns", "_shared_assign_attributes_hash", "_shared_attribute_previously_was",
    "_shared_attributes_snapshot", "_shared_initialize", "_shared_saved_change_to_attribute", "_take_unchanged_attributes", "_touch_unnoted",
    "_typed_store_stored", "_unknown_mass_attribute", "_update_document", "_verify_readonly_attribute", "_within_bounds", "after_commit", "after_create", "after_create_commit",
    "after_destroy", "after_destroy_commit", "after_initialize", "after_rollback", "after_save", "after_save_commit", "after_touch", "after_update",
    "after_update_commit", "after_validation", "as_json", "assign_attributes", "assign_from_row", "association", "attribute_before_last_save",
    "attribute_change", "attribute_change_to_be_saved", "attribute_changed", "attribute_in_database", "attribute_names", "attribute_previous_change",
    "attribute_previously_was", "attribute_was", "attribute_will_change", "attributes", "before_create", "before_destroy", "before_save",
    "before_update", "before_validation", "broadcast_action", "broadcast_action_later", "broadcast_action_later_to", "broadcast_action_to",
    "broadcast_after_to", "broadcast_append", "broadcast_append_later", "broadcast_append_later_to", "broadcast_append_to", "broadcast_before_to",
    "broadcast_options", "broadcast_prepend", "broadcast_prepend_later", "broadcast_prepend_later_to", "broadcast_prepend_to", "broadcast_refresh",
    "broadcast_refresh_later", "broadcast_refresh_later_to", "broadcast_refresh_to", "broadcast_remove", "broadcast_remove_to", "broadcast_render",
    "broadcast_render_later", "broadcast_render_later_to", "broadcast_render_to", "broadcast_replace", "broadcast_replace_later",
    "broadcast_replace_later_to", "broadcast_replace_to", "broadcast_target_default", "broadcast_update", "broadcast_update_later",
    "broadcast_update_later_to", "broadcast_update_to", "cache_key", "cache_key_with_version", "cache_version", "changed", "changed_attributes",
    "changes", "changes_applied", "changes_to_save", "clear_attribute_change", "clear_attribute_changes", "clone", "create_or_update", "decrement",
    "delete", "destroy", "destroyed", "destroyed_by_association", "dom_key_text", "dom_prefix", "dom_record_key", "dup", "eql", "error_details",
    "error_full_messages_for", "error_messages_for", "errors", "errors_json", "fill_timestamps", "global_id_options", "has_attribute",
    "has_changes_to_save", "hash", "id_previously_changed", "increment", "initialize", "initialize_dup", "inspect", "lock", "logger",
    "mark_persisted", "method_missing", "model_name", "new_record", "persisted", "previous_changes", "previously_new_record", "read_attribute",
    "flagged_for_destroy", "marked_for_destruction", "read_attribute_before_type_cast", "readonly", "reload", "remove_attribute", "respond_to", "respond_to_missing", "restore_attribute", "restore_attributes", "save",
    "save_after_validation", "saved_change_to_attribute", "saved_change_to_id", "saved_changes", "serializable_hash", "singleton_class",
    "singleton_method_added", "slice", "stamps_timestamps", "suppressed_turbo_broadcasts", "to_gid", "to_gid_param", "to_gid_uri", "to_global_id",
    "to_json", "to_key", "to_param", "to_partial_path", "to_sgid", "to_sgid_param", "to_signed_global_id", "toggle", "touch", "touch_later",
    "touch_written", "transaction", "turbo_broadcast", "update", "update_attribute", "update_column", "update_columns", "valid", "validate",
    "validation_context", "values_at", "will_save_change_to_attribute", "with_lock", "write_attribute",
];

/// What config/mongoid.yml asks for that the Spinel tree's driver would not do (`ingest::mongoid_yml::spinel_gaps`). The
/// Ruby tree's is the driver the file was written for.
pub(crate) fn configuration_gaps_for_target(app: &App, target: crate::build_target::BuildTarget) -> Vec<Diagnostic> {
    let config = app.mongoid.as_ref().filter(|_| target == crate::build_target::BuildTarget::Spinel && is_document_app(app));
    let gaps = config.map(crate::ingest::mongoid_yml::spinel_gaps).unwrap_or_default();
    gaps.into_iter()
        .map(|(span, warning, detail)| {
            let mut diagnostic = Diagnostic::unsupported(span, Some(crate::ident::Symbol::from(target.as_str())), "Mongoid configuration", detail);
            if warning {
                diagnostic.severity = crate::diagnostic::Severity::Warning;
            }
            diagnostic
        })
        .collect()
}

/// What the error every document model has says of it.
const NO_RUNTIME: &str = "stored and queried by the ruby and spinel targets alone";

pub(crate) fn diagnostics(app: &App) -> Vec<Diagnostic> {
    if !is_document_app(app) {
        return Vec::new();
    }
    let documents: Vec<&Model> = app.models.iter().filter(|m| !m.storage.is_relational()).collect();
    let is_document = |id: &ClassId| documents.iter().any(|m| &m.name == id);
    let mut out = Vec::new();
    let includes = IncludeGraph::new(&app.library_classes);
    for (i, model) in documents.iter().enumerate() {
        let name = model.name.0.as_str();
        let taken = taken_field(app, model);
        // In place of the last: a class has one error, and the others stay once there is a runtime.
        out.push(match documents[..i].iter().find(|first| first.table == model.table) {
            _ if let Some(field) = taken => {
                Diagnostic::unsupported(model.span, None, "Mongoid field", format!("`{field}` of {name}: every document has a method of its own by that name"))
            }
            Some(first) => {
                let detail = format!("{name} and {} are both kept in `{}`: one collection has one model", first.name.0, model.table.0);
                Diagnostic::unsupported(model.span, None, "Mongoid collection", detail)
            }
            None => Diagnostic::unsupported(model.span, None, "Mongoid model", format!("{name} is {NO_RUNTIME}")),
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
        let ancestors = includes.model_ancestors(model);
        for module in app.library_classes.iter().filter(|c| c.is_module && ancestors.contains(&c.name)) {
            for method in module.methods().filter(|m| m.name.as_str() == "initialize" && m.receiver == MethodReceiver::Instance) {
                let detail = format!("the `initialize` of {}, which {name} includes and Mongoid does not run when it loads one", module.name.0);
                out.push(Diagnostic::unsupported(method.name_span, None, "Mongoid", detail));
            }
        }
        for (span, validation) in model.spanned_validations() {
            let attr = &validation.attribute;
            for rule in &validation.rules {
                let why = match rule {
                    ValidationRule::Uniqueness { case_sensitive: false, .. } => "`uniqueness:` with `case_sensitive: false`, which asks for a pattern",
                    ValidationRule::Uniqueness { conditions: Some(_), .. } => "`uniqueness:` with `conditions:`",
                    ValidationRule::Uniqueness { scope, .. } if !scope.iter().chain([attr]).all(|name| has_field(app, model, name)) => {
                        "`uniqueness:` of what is no field"
                    }
                    // Mongoid looks among the fields only, and finds no number there.
                    ValidationRule::Numericality { .. } if !has_field(app, model, attr) => "`numericality:` of what is no field",
                    _ => continue,
                };
                out.push(Diagnostic::unsupported(span, None, "Mongoid validation", format!("`{attr}` of {name}: {why}")));
            }
        }
        let passwords = model.body.iter().filter_map(|item| match item {
            ModelBodyItem::Unknown { expr, .. } => match &*expr.node {
                ExprNode::Send { recv: None, method, args, .. } if method.as_str() == "has_secure_password" => Some((expr.span, declared_attr(args))),
                _ => None,
            },
            _ => None,
        });
        for (i, (span, attr)) in passwords.enumerate() {
            let mut refuse = |of: &str, why: &str| {
                out.push(Diagnostic::unsupported(span, None, "has_secure_password", format!("`{of}` of {name}: {why}")));
            };
            // The field's writer would store the password as it was given, and the macro's checks would not see it.
            let taken = ["", "_confirmation", "_challenge", "_salt"].map(|suffix| format!("{attr}{suffix}"));
            let mut taken = taken.iter().filter(|of| has_field(app, model, &Symbol::from(of.as_str()))).peekable();
            if taken.peek().is_none() && i > 0 {
                refuse(attr.as_str(), "a document has one");
            }
            for of in taken {
                refuse(of, "a field has that name");
            }
        }
        for (span, assoc) in model.spanned_associations() {
            let relation = assoc.name();
            if let Some(why) = relation_gap(app, model, assoc) {
                out.push(Diagnostic::unsupported(span, None, "Mongoid relation", format!("`{relation}` of {name}: {why}")));
            }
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
    super::document_criteria::taken(app, &documents, &mut out);
    let ran = super::document_queries::ran(app, &mut out);
    let documents: Vec<&Model> = ran.models.iter().filter(|m| !m.storage.is_relational()).collect();
    super::for_each_sided_hook_body_ref(&ran, &mut |owner, side, body| {
        let own = owner.and_then(|id| documents.iter().find(|m| &m.name == id)).map(|m| (*m, side));
        uncovered(&ran, body, own, &documents, &mut out);
    });
    super::document_queries::diagnostics(&ran, &documents, &mut out);
    out
}

/// Why a relation the ingest read can't be one: its class is no document here, its key is in neither, its name is taken, or
/// it has an option no target has yet. `lower::document_relations` writes the others.
pub(super) fn relation_gap(app: &App, model: &Model, assoc: &Association) -> Option<String> {
    let name = assoc.name().as_str();
    if mongoid_codec::is_generated(name) || RUNTIME_METHODS.contains(&name) {
        return Some("every document has a method of its own by that name".to_string());
    }
    if has_field(app, model, assoc.name()) {
        return Some("a field has that name".to_string());
    }
    // `ingest::mongoid_model` reads the options of the class's own, and not those a concern or `with_options` brings.
    if beyond_mongoid(assoc) {
        return Some("it has an option that is not modeled for a document".to_string());
    }
    if let Association::Embedded { .. } = assoc {
        return super::document_embedded::gap(app, model, assoc);
    }
    if let Association::BelongsTo { foreign_key, .. } = assoc
        && !has_field(app, model, foreign_key)
    {
        return Some(format!("its key `{foreign_key}` is a field only when the class itself declares the relation"));
    }
    let (target, key) = match assoc {
        Association::BelongsTo { target, .. } => (target, None),
        Association::HasMany { target, foreign_key, .. } | Association::HasOne { target, foreign_key, .. } => (target, Some(foreign_key)),
        Association::Embedded { .. } | Association::HasAndBelongsToMany { .. } => return Some("keys kept in an array are not modeled".to_string()),
    };
    let Some(other) = app.models.iter().find(|m| &m.name == target && !m.storage.is_relational()) else {
        return Some(format!("{} is no document of this app", target.0));
    };
    // One inside another document has no collection to look in.
    if super::document_embedded::is_embedded(other) {
        return Some(format!("{} is embedded in another document", target.0));
    }
    if super::document_embedded::is_embedded(model) && !matches!(assoc, Association::BelongsTo { .. }) {
        return Some(format!("{} is embedded in another document, which can have only a `belongs_to`", model.name.0));
    }
    if let Some(Err(why)) = mongoid_model::inverse_key(app, model, assoc) {
        return Some(why);
    }
    if let Some(key) = key.filter(|key| !has_field(app, other, key)) {
        return Some(format!("it looks by `{key}`, which is no field of {}", target.0));
    }
    super::document_relations::taken(app, model, assoc)
}

/// Whether the relation holds what only ActiveRecord's has here, or what Mongoid's does by other rules.
fn beyond_mongoid(assoc: &Association) -> bool {
    let rails_only = |how: &Dependent| matches!(how, Dependent::Delete | Dependent::DestroyAsync);
    match assoc {
        Association::BelongsTo { polymorphic, default, touch, counter_cache, foreign_type, primary_key, scope, .. } => {
            *polymorphic || default.is_some() || touch.is_some() || counter_cache.is_some() || foreign_type.is_some() || primary_key.is_some() || scope.is_some()
        }
        Association::HasMany { through, source, dependent, as_interface, scope, extension, callbacks, primary_key, .. } => {
            let named = [through, source, as_interface, primary_key].into_iter().any(Option::is_some);
            named || scope.is_some() || !extension.is_empty() || !callbacks.is_empty() || rails_only(dependent)
        }
        Association::HasOne { through, source, dependent, as_interface, scope, autosave, validate, unvalidated, primary_key, .. } => {
            let named = [through, source, as_interface, primary_key].into_iter().any(Option::is_some);
            named || scope.is_some() || *autosave || *validate || *unvalidated || rails_only(dependent)
        }
        Association::HasAndBelongsToMany { .. } => true,
        Association::Embedded { .. } => false,
    }
}

/// A field of the model by the name of a method every document has, or of the text one of its times is read as.
fn taken_field<'a>(app: &'a App, model: &Model) -> Option<&'a Symbol> {
    let columns = &app.schema.tables.get(&model.table.0)?.columns;
    let raw = |name: &str| {
        let time = name.strip_suffix("_raw")?;
        columns.iter().find(|c| c.name.as_str() == time && has_text_reader(field_type(model, c)))
    };
    let fields = columns.iter().filter(|c| !c.primary_key);
    fields.flat_map(|c| [Some(&c.name), c.stored_name.as_ref()]).flatten().find(|field| {
        let name = field.as_str();
        mongoid_codec::is_generated(name) || RUNTIME_METHODS.contains(&name) || raw(name).is_some()
    })
}

/// Refuses a method the app gives a name `mongoid_codec` or `document_accessors` gives one of theirs.
fn generated(method: &MethodDef, owner: &str, out: &mut Vec<Diagnostic>) {
    // Those `document_embedded` has put there by now are at no place in the app.
    let ours = method.name_span.is_synthetic() && super::document_embedded::HOOKS.contains(&method.name.as_str());
    if mongoid_codec::is_generated(method.name.as_str()) && !ours {
        let detail = format!("`{}` of {owner}: every document has a method of its own by that name", method.name);
        out.push(Diagnostic::unsupported(method.name_span, None, "Mongoid", detail));
    }
}

/// The Ruby emit's own refusal of a document app. At no location, which keeps every route of a futamura tree on Rails
/// (`emit::futamura::routes`): the one at the model's class is on no route's path.
pub(crate) fn report_no_runtime(app: &App, target: &str) {
    if app.models.iter().any(|m| !m.storage.is_relational()) {
        crate::emit::diagnostics::report_unsupported(Span::synthetic(), target, "Mongoid", &format!("documents are {NO_RUNTIME}"));
    }
}

/// Drops the two errors above for the targets that keep documents. Any other, a futamura tree's among them, has both.
pub fn drop_answered_by_target(target: crate::build_target::BuildTarget, diagnostics: &mut Vec<Diagnostic>) {
    use crate::build_target::BuildTarget;
    if matches!(target, BuildTarget::Ruby | BuildTarget::Spinel) {
        diagnostics.retain(|d| !matches!(&d.kind, DiagnosticKind::Unsupported { construct, detail, .. } if construct.as_str().starts_with("Mongoid") && detail.ends_with(NO_RUNTIME)));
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
pub(super) type On<'a> = (&'a Model, Option<MethodReceiver>);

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
            if on.1 != Some(MethodReceiver::Instance) && matches!(method.as_str(), "new" | "create" | "create!") {
                // Mongoid runs it before the lambda defaults, and `lower::create_block` after `new`.
                if block.is_some() {
                    out.push(Diagnostic::unsupported(expr.span, None, "Mongoid", format!("a block given to `{method}` of a document")));
                }
                // One document each. ActiveRecord's lowering makes several, in a transaction.
                if args.first().is_some_and(|arg| matches!(&*arg.node, ExprNode::Array { .. }) || matches!(&arg.ty, Some(Ty::Array { .. }))) {
                    out.push(Diagnostic::unsupported(expr.span, None, "Mongoid", format!("a list given to `{method}` of a document")));
                }
            }
        }
    }
    of_mongoid(expr, out);
    expr.node.for_each_child(&mut |child| uncovered(app, child, own, documents, out));
}

/// What is asked of Mongoid itself: no tree has the gem, so what the runtime lacks would raise as it runs.
fn of_mongoid(expr: &Expr, out: &mut Vec<Diagnostic>) {
    let named = |expr: &Expr| match &*expr.node {
        ExprNode::Const { path } => Some(path.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("::")),
        _ => None,
    };
    let what = match &*expr.node {
        ExprNode::Send { recv: Some(recv), method, .. } if named(recv).as_deref() == Some("Mongoid") && !matches!(method.as_str(), "purge!" | "truncate!") => {
            format!("Mongoid.{method}")
        }
        _ => match named(expr) {
            Some(name) if name.starts_with("Mongoid::") && !crate::gems::mongoid_runtime_constants().contains(&name) => name,
            _ => return,
        },
    };
    out.push(Diagnostic::unsupported(expr.span, None, "Mongoid", format!("`{what}`")));
}

/// Whether the model itself says what `name` is: a method, a scope, an accessor or a field.
pub(super) fn declares(app: &App, (model, side): On<'_>, name: &Symbol) -> bool {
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

/// Whether [`diagnostics`] refuses the call by a name of its own.
pub(super) fn has_construct(method: &str, args: &[Expr]) -> bool {
    construct(method, args).is_some()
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
pub(super) fn document_named<'a>(recv: &Expr, documents: &[&'a Model]) -> Option<On<'a>> {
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

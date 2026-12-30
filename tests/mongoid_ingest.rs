//! A Mongoid document read into the same `Model` an ActiveRecord class
//! makes: its fields are its schema, its storage is `Document`, and
//! nothing lowered from it is SQL.

use std::path::Path;

use roundhouse::analyze::{diagnose, Analyzer};
use roundhouse::diagnostic::{Diagnostic, DiagnosticKind, Severity};
use roundhouse::dialect::Storage;
use roundhouse::ingest::{ingest_app, ingest_app_from_tree};
use roundhouse::{App, Column, ColumnType, Symbol, Ty};

const SHIPMENT: &str = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\nend\n";

/// A document app holding `files` beside the gem and the config that make it one.
fn document_app(files: &[(&str, &str)]) -> App {
    let config = [("Gemfile", "gem \"rails\"\ngem \"mongoid\"\n"), ("config/mongoid.yml", "test:\n  clients:\n")];
    let tree = config.iter().chain(files).map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect();
    ingest_app_from_tree(tree).expect("ingest")
}

fn errors(mut app: App) -> Vec<Diagnostic> {
    Analyzer::for_source(&app).analyze(&mut app);
    diagnose(&app).into_iter().filter(|d| d.severity == Severity::Error).collect()
}

/// The constructs `files` is refused for, besides the one every document model is.
fn refused(files: &[(&str, &str)]) -> Vec<String> {
    let mut found: Vec<String> = errors(document_app(files))
        .into_iter()
        .map(|d| match d.kind {
            DiagnosticKind::Unsupported { construct, .. } => construct.to_string(),
            _ => d.message,
        })
        .filter(|construct| construct != "Mongoid model")
        .collect();
    found.dedup();
    found
}

fn fixture() -> App {
    ingest_app(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid")).expect("ingest fixtures/tiny-mongoid")
}

#[test]
fn shipments_fields_are_its_schema_in_the_order_it_declares_them() {
    let app = fixture();
    let model = app.models.iter().find(|m| m.name.0.as_str() == "Shipment").expect("Shipment is a model");
    assert_eq!(model.storage, Storage::Document);
    assert_eq!(model.table.0.as_str(), "shipments");
    assert_eq!(model.validations().count(), 2);

    let table = &app.schema.tables[&model.table.0];
    let read = |c: &Column| (c.name.to_string(), c.name_in_database().to_string(), c.col_type.clone());
    let string = ColumnType::String { limit: None };
    let expected = [
        ("id", "_id", ColumnType::ObjectId),
        ("name", "name", string.clone()),
        ("cargo", "cargo", string),
        ("weight_tons", "weight_tons", ColumnType::BigInt),
        ("hazardous", "hazardous", ColumnType::Boolean),
        ("rate", "rate", ColumnType::Float),
        ("updated_at", "updated_at", ColumnType::DateTime),
        ("created_at", "created_at", ColumnType::DateTime),
    ];
    let expected: Vec<_> = expected.into_iter().map(|(name, stored, ty)| (name.to_string(), stored.to_string(), ty)).collect();
    assert_eq!(table.columns.iter().map(read).collect::<Vec<_>>(), expected);

    let attributes: Vec<&str> = model.attributes.fields.keys().map(|name| name.as_str()).collect();
    assert_eq!(attributes, expected.iter().map(|(name, ..)| name.as_str()).collect::<Vec<_>>());
    let id = &model.attributes.fields[&Symbol::from("id")];
    assert!(matches!(id, Ty::Class { id, .. } if id.0.as_str() == "BSON::ObjectId"), "{id:?}");
}

#[test]
fn a_document_model_gets_its_accessors_and_no_sql() {
    let app = fixture();
    let lowered = roundhouse::lower::lower_models_to_library_classes(&app.models, &app.schema, Vec::new());
    let names: Vec<&str> = lowered.iter().map(|class| class.name.0.as_str()).collect();
    assert_eq!(names, ["Shipment"], "no Row class");
    let methods: Vec<&str> = lowered[0].methods().map(|m| m.name.as_str()).collect();
    for wanted in ["name", "name=", "weight_tons", "id", "validate"] {
        assert!(methods.contains(&wanted), "{wanted} in {methods:?}");
    }
    let sql: Vec<_> = methods.iter().filter(|m| m.starts_with("_adapter") || ["instantiate", "from_row", "from_stmt"].contains(m)).collect();
    assert!(sql.is_empty(), "{sql:?}");
    assert!(roundhouse::emit::shared::schema_sql::render_schema_statements(&app.schema).is_empty());
}

#[test]
fn storage_and_stored_names_are_serialized_only_where_they_say_something() {
    let documents = serde_json::to_string(&fixture()).expect("serialize");
    assert!(documents.contains("\"storage\":\"Document\"") && documents.contains("\"stored_name\":\"_id\""));
    let rows = ingest_app(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-blog")).expect("ingest fixtures/tiny-blog");
    let rows = serde_json::to_string(&rows).expect("serialize");
    assert!(!rows.contains("\"storage\"") && !rows.contains("\"stored_name\""));
}

/// The gem and `config/mongoid.yml` make a document app; without both, the class is read as it was.
#[test]
fn a_document_is_read_as_one_only_in_a_document_app() {
    let without = |missing: &str| {
        let files = [("Gemfile", "gem \"mongoid\"\n"), ("config/mongoid.yml", "test:\n"), ("app/models/shipment.rb", SHIPMENT)];
        let tree = files.iter().filter(|(path, _)| *path != missing);
        ingest_app_from_tree(tree.map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect()).expect("ingest")
    };
    assert_eq!(without("").models.len(), 1);
    assert!(without("Gemfile").models.is_empty());
    assert!(without("config/mongoid.yml").models.is_empty());
}

#[test]
fn every_document_model_is_refused_until_a_runtime_keeps_documents() {
    let found: Vec<String> = errors(document_app(&[("app/models/shipment.rb", SHIPMENT)])).into_iter().map(|d| d.message).collect();
    assert_eq!(found, ["Mongoid model not supported (all targets): no document runtime yet for Shipment"]);
}

#[test]
fn both_kinds_of_model_in_one_app_are_refused() {
    let base = "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n";
    let files = [
        ("app/models/application_record.rb", base),
        ("app/models/shipment.rb", SHIPMENT),
    ];
    assert_eq!(refused(&files), [""; 0], "an unused ApplicationRecord is no model");
    let user = ("app/models/user.rb", "class User < ApplicationRecord\nend\n");
    assert_eq!(refused(&[files[0], files[1], user]), ["ActiveRecord beside Mongoid"]);
}

#[test]
fn a_lambda_default_is_kept_for_each_new_document_to_run() {
    let source = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\n  field :code, type: String, default: -> { name }\nend\n";
    let app = document_app(&[("app/models/shipment.rb", source)]);
    let defaults: Vec<&str> = app.models[0].attribute_defaults.keys().map(|name| name.as_str()).collect();
    assert_eq!(defaults, ["code"]);
}

#[test]
fn a_field_without_a_type_is_refused_where_it_is_declared() {
    let source = "class Shipment\n  include Mongoid::Document\n  field :name\nend\n";
    let app = document_app(&[("app/models/shipment.rb", source)]);
    assert!(app.schema.tables[&app.models[0].table.0].columns.iter().all(|c| c.name.as_str() != "name"));
    let found = errors(app);
    let field: Vec<_> = found.iter().filter(|d| d.message.contains("no `type:`")).collect();
    let [field] = field.as_slice() else { panic!("{found:?}") };
    assert_eq!(&source[field.span.start as usize..field.span.end as usize], "field :name");
}

#[test]
fn what_no_document_runtime_will_answer_is_refused_by_name() {
    let in_model = |line: &str| {
        let source = format!("class Shipment\n  include Mongoid::Document\n  field :name, type: String\n{line}\nend\n");
        refused(&[("app/models/shipment.rb", &source)])
    };
    for (line, construct) in [
        ("  generates_token_for :login", "generates_token_for"),
        ("  extend FriendlyId", "friendly_id"),
        ("  include GlobalID::Identification", "include"),
        ("  def link = signed_id", "signed_id"),
        ("  def hold = lock!", "lock!"),
        ("  def gid = self.to_gid", "GlobalID"),
        ("  belongs_to :port", "Mongoid relation"),
    ] {
        let found = in_model(line);
        assert!(found.iter().any(|f| f == construct), "{line}: {found:?}");
    }
    let service = "class Loader\n  def run\n    Shipment.insert_all([])\n    Shipment.where(\"name = 'x'\")\n    Shipment.new.lock!\n  end\nend\n";
    let found = refused(&[("app/models/shipment.rb", SHIPMENT), ("app/services/loader.rb", service)]);
    for construct in ["insert_all", "raw SQL", "lock!"] {
        assert!(found.iter().any(|f| f == construct), "{construct}: {found:?}");
    }
    let files = [("app/models/shipment.rb", SHIPMENT), ("test/fixtures/shipments.yml", "one:\n  name: x\n")];
    assert_eq!(refused(&files), ["Mongoid fixture file"]);
    let truck = ("app/models/truck.rb", "class Truck < Shipment\nend\n");
    assert!(refused(&[files[0], truck]).iter().any(|f| f == "Mongoid inheritance"));
}

/// Futamura serves a route from the lowered app when no error is on the route's path. No route's path holds the
/// error at the model's class, and none of them can run without documents.
#[test]
fn futamura_leaves_every_route_of_a_document_app_to_rails() {
    let out = std::env::temp_dir().join(format!("mongoid-futamura-{}", std::process::id()));
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_roundhouse"))
        .args(["--target", "futamura", "-o"])
        .arg(&out)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid"))
        .output()
        .expect("run roundhouse");
    let _ = std::fs::remove_dir_all(&out);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert!(stderr.contains("whole-route: 0 GET action(s) served by the lowered app; 4 left to Rails"), "{stderr}");
}

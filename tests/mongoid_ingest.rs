//! A Mongoid document read into the same `Model` an ActiveRecord class
//! makes: its fields are its schema, its storage is `Document`, and
//! nothing lowered from it is SQL.

use std::collections::BTreeMap;
use std::path::Path;

use roundhouse::analyze::{diagnose, Analyzer};
use roundhouse::diagnostic::{Diagnostic, DiagnosticKind, Severity};
use roundhouse::dialect::{FieldType, Storage};
use roundhouse::emit::shared::schema_sql::Dialect;
use roundhouse::ingest::{ingest_app, ingest_app_from_tree};
use roundhouse::{App, Column, ColumnType, Symbol, Ty};

const SHIPMENT: &str = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\nend\n";

const MONGOID_YML: &str = "test:\n  clients:\n    default:\n      uri: mongodb://127.0.0.1:27017/test\n";

/// A document app holding `files` beside the gem and the config that make it one.
fn document_app(files: &[(&str, &str)]) -> App {
    let config = [("Gemfile", "gem \"rails\"\ngem \"mongoid\"\n"), ("config/mongoid.yml", MONGOID_YML)];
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

/// The tree `--target target` writes for an app of `files`, by path.
fn emitted(name: &str, target: &str, files: &[(&str, &str)]) -> BTreeMap<String, String> {
    transpiled(name, target, files).0
}

/// [`emitted`], and what the run printed.
fn transpiled(name: &str, target: &str, files: &[(&str, &str)]) -> (BTreeMap<String, String>, String) {
    fn read(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(dir).expect("an emitted directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                read(root, &path, out);
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                out.insert(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), text);
            }
        }
    }
    let dir = std::env::temp_dir().join(format!("mongoid-ingest-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join("app").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).expect("a source directory");
        std::fs::write(path, text).expect("a source file");
    }
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_roundhouse"))
        .args(["--target", target, "--allow-unsupported", "-o"])
        .arg(dir.join("out"))
        .arg(dir.join("app"))
        .output()
        .expect("run roundhouse");
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let mut out = BTreeMap::new();
    read(&dir.join("out"), &dir.join("out"), &mut out);
    let _ = std::fs::remove_dir_all(&dir);
    (out, String::from_utf8_lossy(&run.stderr).into_owned())
}

/// The files that make an app a document one, and routes for a controller of shipments.
const APP: [(&str, &str); 4] = [
    ("Gemfile", "gem \"rails\"\ngem \"mongoid\"\n"),
    ("config/mongoid.yml", MONGOID_YML),
    ("config/routes.rb", "Rails.application.routes.draw do\n  resources :shipments, only: [:index]\nend\n"),
    ("app/controllers/application_controller.rb", "class ApplicationController < ActionController::Base\nend\n"),
];

fn fixture() -> App {
    ingest_app(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid")).expect("ingest fixtures/tiny-mongoid")
}

#[test]
fn shipments_fields_are_its_schema_in_the_order_it_declares_them() {
    let app = fixture();
    let model = app.models.iter().find(|m| m.name.0.as_str() == "Shipment").expect("Shipment is a model");
    let types = [
        ("name", FieldType::String),
        ("cargo", FieldType::String),
        ("weight_tons", FieldType::Integer),
        ("hazardous", FieldType::Boolean),
        ("rate", FieldType::Float),
    ];
    assert_eq!(model.storage, Storage::Document { types: types.map(|(name, ty)| (Symbol::from(name), ty)).into_iter().collect(), indexes: Vec::new() });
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
    let ddl = roundhouse::emit::shared::schema_sql::render_schema_statements_for(&app.schema, Dialect::Sqlite);
    assert_eq!(ddl, Ok(Vec::new()));
}

#[test]
fn storage_and_stored_names_are_serialized_only_where_they_say_something() {
    let documents = serde_json::to_string(&fixture()).expect("serialize");
    assert!(documents.contains("\"storage\":{\"Document\":{\"types\":{\"name\":\"String\"") && documents.contains("\"stored_name\":\"_id\""));
    let rows = ingest_app(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-blog")).expect("ingest fixtures/tiny-blog");
    let rows = serde_json::to_string(&rows).expect("serialize");
    assert!(!rows.contains("\"storage\"") && !rows.contains("\"stored_name\""));
}

/// The gem and `config/mongoid.yml` make a document app; without both, the class is read as it was.
#[test]
fn a_document_is_read_as_one_only_in_a_document_app() {
    let without = |missing: &str| {
        let files = [("Gemfile", "gem \"mongoid\"\n"), ("config/mongoid.yml", MONGOID_YML), ("app/models/shipment.rb", SHIPMENT)];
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
    assert_eq!(found, ["Mongoid model not supported (all targets): Shipment is stored and queried by the ruby, jruby and spinel targets alone"]);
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
    // The model's own name for something is no call on Mongoid.
    for own in [
        "  field :lock, type: String\n  def held = lock",
        "  field :lock, type: String\n  def held = self.lock",
        "  def connection = name\n  def held = connection",
        "  attr_accessor :connection\n  def held = connection",
        "  scope :insert, -> { where(name: \"x\") }\n  def self.add = insert",
        "  def self.insert(name) = new(name: name)\n  def self.add = insert(\"x\")",
    ] {
        let found = in_model(own);
        assert!(!found.iter().any(|f| ["lock!", "raw SQL", "insert_all"].contains(&f.as_str())), "{own}: {found:?}");
    }
    // One of the class's is not one of an instance's.
    let found = in_model("  field :lock, type: String\n  def self.held = lock");
    assert!(found.iter().any(|f| f == "lock!"), "{found:?}");
    for (line, construct) in [
        ("  generates_token_for :login", "generates_token_for"),
        ("  extend FriendlyId", "friendly_id"),
        ("  include GlobalID::Identification", "include"),
        ("  def link = signed_id", "signed_id"),
        ("  def hold = lock!", "lock!"),
        ("  def gid = self.to_gid", "GlobalID"),
        ("  belongs_to :port", "Mongoid relation"),
        ("  index({ name: 1 }, { weights: { name: 2 } })", "Mongoid index"),
        ("  def self.both = transaction { create(name: \"a\") }", "Mongoid transaction"),
        ("  def both = with_session { |_| save }", "Mongoid transaction"),
        ("  def self.elsewhere = with(collection: \"old\") { |old| old.count }", "Mongoid storage options"),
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

/// A SQL table's key may be called `_id` too: what makes a collection is the document it was read from.
#[test]
fn a_sql_table_keyed_by_underscore_id_is_still_a_sql_table() {
    let files = [
        ("Gemfile", "gem \"rails\"\n"),
        ("config/routes.rb", APP[2].1),
        ("db/schema.rb", "ActiveRecord::Schema[8.0].define(version: 1) do\n  create_table \"legacies\", primary_key: \"_id\" do |t|\n    t.string \"name\"\n  end\nend\n"),
        ("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n"),
        ("app/models/legacy.rb", "class Legacy < ApplicationRecord\n  self.primary_key = \"_id\"\nend\n"),
    ];
    let app = ingest_app_from_tree(files.iter().map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect()).expect("ingest");
    let table = &app.schema.tables[&Symbol::from("legacies")];
    assert!(table.columns.iter().any(|c| c.primary_key && c.name.as_str() == "_id"), "{:?}", table.columns);
    assert!(!table.is_collection());
    assert!(roundhouse::emit::shared::schema_sql::render_schema_statements(&app.schema).iter().any(|s| s.contains("legacies")));
    let roda = emitted("legacy", "roda", &files);
    assert!(roda.keys().any(|path| path.ends_with("_create_legacies.rb")), "{:?}", roda.keys());
}

/// A whole app, without `--allow-unsupported`.
#[test]
fn the_targets_that_keep_documents_build_the_fixture() {
    let dir = std::env::temp_dir().join(format!("mongoid-targets-{}", std::process::id()));
    for (target, builds) in [("ruby", true), ("spinel", true), ("jruby", true), ("typescript", false)] {
        let run = std::process::Command::new(env!("CARGO_BIN_EXE_roundhouse"))
            .args(["--target", target, "-o"])
            .arg(dir.join(target))
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid"))
            .output()
            .expect("run roundhouse");
        let said = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.success(), builds, "{target}: {said}");
        assert_eq!(said.contains("stored and queried by the ruby, jruby and spinel targets alone"), !builds, "{target}: {said}");
    }
    std::fs::remove_dir_all(&dir).expect("remove the trees");
}

#[test]
fn two_documents_in_one_collection_are_refused() {
    let parcel = "class Parcel\n  include Mongoid::Document\n  store_in collection: \"shipments\"\n  field :weight, type: Integer\nend\n";
    let app = document_app(&[("app/models/parcel.rb", parcel), ("app/models/shipment.rb", SHIPMENT)]);
    let columns: Vec<_> = app.schema.tables[&Symbol::from("shipments")].columns.iter().map(|c| c.name.to_string()).collect();
    assert_eq!(columns, ["id", "weight"], "the first one's");
    let found: Vec<String> = errors(app).into_iter().map(|d| d.message).collect();
    assert_eq!(
        found,
        [
            "Mongoid model not supported (all targets): Parcel is stored and queried by the ruby, jruby and spinel targets alone",
            "Mongoid collection not supported (all targets): Shipment and Parcel are both kept in `shipments`: one collection has one model",
        ]
    );
}

#[test]
fn a_second_document_in_a_file_is_refused_as_that() {
    for source in [format!("{SHIPMENT}class Crate\n  include Mongoid::Document\n  include Mongoid::Timestamps\nend\n"),
        "class Shipment\n  include Mongoid::Document\n  class Crate\n    include Mongoid::Document\n  end\nend\n".to_string()]
    {
        let found: Vec<String> = errors(document_app(&[("app/models/shipment.rb", &source)])).into_iter().map(|d| d.message).collect();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().any(|m| m.contains("one document per file")), "{found:?}");
        assert!(!found.iter().any(|m| m.contains("unresolved")), "{found:?}");
    }
}

#[test]
fn a_document_declared_through_a_concern_is_refused_as_that() {
    let concern = "module BaseDocument\n  extend ActiveSupport::Concern\n\n  included do\n    include Mongoid::Document\n  end\nend\n";
    let files = [("app/models/concerns/base_document.rb", concern), ("app/models/shipment.rb", "class Shipment\n  include BaseDocument\nend\n")];
    let found: Vec<String> = errors(document_app(&files)).into_iter().map(|d| d.message).collect();
    assert!(found.iter().any(|m| m.contains("`Mongoid::Document` must be included in the class itself, and Shipment")), "{found:?}");
    assert!(!found.iter().any(|m| m.contains("one document per file")), "{found:?}");
}

#[test]
fn a_missing_mixin_is_named_without_mongoids() {
    let source = "class Shipment\n  include Mongoid::Document, Auditable\nend\n";
    let found: Vec<String> = errors(document_app(&[("app/models/shipment.rb", source)])).into_iter().map(|d| d.message).collect();
    assert!(found.iter().any(|m| m.ends_with("Shipment includes unresolved Auditable")), "{found:?}");
}

#[test]
fn a_document_is_read_wherever_the_app_keeps_it() {
    let app = document_app(&[("app/services/shipment.rb", SHIPMENT)]);
    assert!(matches!(app.models[0].storage, Storage::Document { .. }));
    assert!(app.schema.tables.contains_key(&Symbol::from("shipments")));
}

/// What is locked is what the app loads, whatever the Gemfile says.
#[test]
fn the_lockfile_decides_before_the_gemfile() {
    let models = |gemfile: &str, lock: &str| {
        let files = [("Gemfile", gemfile), ("Gemfile.lock", lock), ("config/mongoid.yml", MONGOID_YML), ("app/models/shipment.rb", SHIPMENT)];
        let tree = files.iter().map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect();
        ingest_app_from_tree(tree).expect("ingest").models.len()
    };
    let lock = |gem: &str| format!("GEM\n  remote: https://rubygems.org/\n  specs:\n    {gem} (9.0.0)\n\nDEPENDENCIES\n  {gem}\n");
    assert_eq!(models("gem \"mongoid\"\n", &lock("rake")), 0);
    assert_eq!(models("gem \"rake\"\n", &lock("mongoid")), 1);
}

#[test]
fn an_application_record_not_marked_abstract_is_no_second_kind_of_model() {
    let files = [("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\nend\n"), ("app/models/shipment.rb", SHIPMENT)];
    assert_eq!(refused(&files), [""; 0]);
}

#[test]
fn a_field_declared_again_takes_its_last_default() {
    let defaults = |fields: &str| {
        let source = format!("class Shipment\n  include Mongoid::Document\n{fields}end\n");
        let app = document_app(&[("app/models/shipment.rb", &source)]);
        let literal = app.schema.tables[&Symbol::from("shipments")].columns[1].default.clone();
        (literal, app.models[0].attribute_defaults.len())
    };
    let (lambda, literal) = ("  field :code, type: String, default: -> { \"a\" }\n", "  field :code, type: String, default: \"b\"\n");
    assert_eq!(defaults(&format!("{lambda}{literal}")), (Some("b".to_string()), 0));
    assert_eq!(defaults(&format!("{literal}{lambda}")), (None, 1));
}

#[test]
fn a_field_with_an_alias_answers_both_names() {
    let source = "class Shipment\n  include Mongoid::Document\n  field :n, as: :name, type: String\n  def shout = \"#{n}#{name}\"\nend\n";
    let app = document_app(&[("app/models/shipment.rb", source)]);
    let methods: Vec<&str> = app.models[0].methods().map(|m| m.name.as_str()).collect();
    for wanted in ["n", "n=", "n?"] {
        assert!(methods.contains(&wanted), "{wanted} in {methods:?}");
    }
    assert_eq!(errors(app).len(), 1);
}

/// Each query and each write that ActiveRecord's lowering would make SQL of, or cast to text.
#[test]
fn nothing_emitted_for_a_document_is_sql_or_makes_text_of_an_object_id() {
    let model = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\n  field :port_id, type: BSON::ObjectId\nend\n";
    let controller = "class ShipmentsController < ApplicationController\n  def index\n    @port = params[:port]\n    \
                      @shipments = Shipment.where(name: \"x\")\n    @other = Shipment.where(port_id: @port)\n    @all = Shipment.all\n    @two = Shipment.limit(2)\n    \
                      @one = Shipment.new(port_id: @port)\n    head :ok\n  end\nend\n";
    let [gemfile, config, routes, base] = APP;
    let files = [gemfile, config, routes, base, ("app/models/shipment.rb", model), ("app/controllers/shipments_controller.rb", controller)];
    let tree = emitted("sql", "ruby", &files);
    let shipment = &tree["app/models/shipment.rb"];
    let controller = &tree["app/controllers/shipments_controller.rb"];
    for (path, text) in [("the model", shipment), ("the controller", controller)] {
        assert!(!text.contains("SELECT") && !text.contains("Db."), "{path}:\n{text}");
    }
    let writes: Vec<&str> = shipment.lines().filter(|line| line.contains("port_id")).collect();
    assert!(!writes.is_empty() && !writes.iter().any(|line| line.contains("cast_string")), "{writes:?}");

    let roda = emitted("roda", "roda", &files);
    assert!(!roda.keys().any(|path| path.starts_with("db/migrate/")), "{:?}", roda.keys());
}

/// Mongoid installed beside the app, whose source doesn't parse. `shelf` needs Mongoid, which needs `tray`: a gem no
/// row names is compiled when the app names it, and so would what it needs and what needs it be.
fn with_installed_gems<'a>(files: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let [_, config, routes, _] = APP;
    let mut out = vec![
        config,
        routes,
        ("Gemfile", "gem \"mongoid\"\ngem \"shelf\"\ngem \"tray\"\n"),
        (
            "Gemfile.lock",
            "GEM\n  remote: https://rubygems.org/\n  specs:\n    mongoid (9.0.6)\n      tray (~> 1.0)\n    shelf (1.0.0)\n      mongoid (~> 9.0)\n    \
             tray (1.0.0)\n\nPLATFORMS\n  ruby\n\nDEPENDENCIES\n  mongoid\n  shelf\n  tray\n",
        ),
        (".bundle/config", "---\nBUNDLE_PATH: \"vendor/bundle\"\n"),
        ("vendor/bundle/ruby/4.0.0/gems/mongoid-9.0.6/lib/mongoid.rb", "module Mongoid\n  def self.configure(\nend\n"),
        (
            "vendor/bundle/ruby/4.0.0/gems/shelf-1.0.0/lib/shelf.rb",
            "require \"mongoid\"\nmodule Shelf\n  def self.missing\n    Mongoid::Errors::DocumentNotFound\n  end\nend\n",
        ),
        ("vendor/bundle/ruby/4.0.0/gems/tray-1.0.0/lib/tray.rb", "module Tray\n  def self.size\n    1\n  end\nend\n"),
        ("app/models/shipment.rb", SHIPMENT),
    ];
    out.extend(files);
    out
}

const PLAIN_CONTROLLER: (&str, &str) = APP[3];

#[test]
fn mongoids_own_source_is_never_compiled() {
    let rescue = "class ApplicationController < ActionController::Base\n  rescue_from Mongoid::Errors::DocumentNotFound, with: :missing\n\n  \
                  def missing\n    head :not_found\n  end\nend\n";
    let configure = "Mongoid.configure do |config|\n  config.raise_not_found_error = false\nend\n";
    let service = "class Setup\n  def run\n    Mongoid.configure { |config| config.raise_not_found_error = false }\n  end\nend\n";
    let unported = rescue.replace("DocumentNotFound", "NoSessionsConfig");
    for (name, files, says) in [
        ("rescue", vec![("app/controllers/application_controller.rb", rescue)], None),
        ("unported", vec![("app/controllers/application_controller.rb", &*unported)], Some("`Mongoid::Errors::NoSessionsConfig`")),
        ("initializer", vec![PLAIN_CONTROLLER, ("config/initializers/mongoid.rb", configure)], Some("config/initializers/mongoid.rb:")),
        ("service", vec![PLAIN_CONTROLLER, ("app/services/setup.rb", service)], Some("Mongoid not supported (all targets): `Mongoid.configure`")),
    ] {
        let (tree, printed) = transpiled(name, "spinel", &with_installed_gems(&files));
        assert!(says.map_or(!printed.contains("belongs to the mongoid gem"), |says| printed.contains(says)), "{name}: {printed}");
        assert!(!printed.contains("source_gems/mongoid") && !printed.contains("[parse]"), "{name}: {printed}");
        assert!(!tree.keys().any(|path| path.starts_with("app/models/mongoid")), "{name}: {:?}", tree.keys());
    }
}

#[test]
fn a_gem_beside_mongoid_is_compiled_without_it() {
    let sourced = |constant: &str| {
        let service = format!("class Loader\n  def run\n    {constant}\n  end\nend\n");
        let dir = std::env::temp_dir().join(format!("mongoid-gems-{}-{}", constant.replace('.', "-"), std::process::id()));
        for (path, text) in with_installed_gems(&[PLAIN_CONTROLLER, ("app/services/loader.rb", &service)]) {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).expect("a source directory");
            std::fs::write(path, text).expect("a source file");
        }
        let app = ingest_app(&dir).expect("ingest");
        let _ = std::fs::remove_dir_all(&dir);
        app.auto_source_gems
    };
    assert_eq!(sourced("Shelf.missing"), ["shelf"], "Mongoid is what it needs");
    assert_eq!(sourced("Tray.size"), ["tray"], "Mongoid is what needs it");
}

/// In a model of its own: a default scope alone keeps a model's queries from being folded into SQL.
#[test]
fn a_documents_default_scope_is_not_written_as_sql() {
    let model = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\n  default_scope -> { where(name: \"x\") }\nend\n";
    let app = document_app(&[("app/models/shipment.rb", model)]);
    let lowered = roundhouse::lower::lower_models_to_library_classes(&app.models, &app.schema, Vec::new());
    let scopes: Vec<&str> = lowered[0].methods().map(|m| m.name.as_str()).filter(|name| name.contains("default_scope")).collect();
    assert!(scopes.is_empty(), "{scopes:?}");
}

/// One that runs as a scope is no error, and one that stays a declaration is: every read would return what it hides.
#[test]
fn a_documents_default_scope_is_refused_where_it_cannot_run() {
    let model = |line: &str| format!("class Shipment\n  include Mongoid::Document\n  field :gone, type: Mongoid::Boolean\n{line}\nend\n");
    let scoped = |line: &str| refused(&[("app/models/shipment.rb", &model(line))]);
    assert_eq!(scoped(""), [""; 0]);
    for line in [
        "  default_scope -> { where(gone: false) }",
        "  default_scope lambda { where(gone: false) }",
        "  default_scope { where(gone: false) }",
        "  default_scope do\n    where(gone: false)\n  end",
        "  self.default_scope -> { where(gone: false) }",
        "  default_scope -> { order(gone: 1) }",
    ] {
        assert_eq!(scoped(line), [""; 0], "{line}");
    }
    // Mongoid raises for a Symbol.
    for line in ["  default_scope { order(:gone) }", "  default_scope ->(all) { all }"] {
        assert!(!scoped(line).is_empty(), "{line}");
    }
    for concern in [
        "module Hidden\n  extend ActiveSupport::Concern\n  included do\n    default_scope -> { where(gone: false) }\n  end\nend\n",
        "module Hidden\n  def self.included(base)\n    base.default_scope -> { where(gone: false) }\n  end\nend\n",
    ] {
        let found = refused(&[("app/models/shipment.rb", &model("  include Hidden")), ("app/models/concerns/hidden.rb", concern)]);
        assert!(found.iter().any(|f| f == "default_scope"), "{concern}: {found:?}");
    }
    let truck = ("app/models/truck.rb", "class Truck < Shipment\nend\n");
    let found = refused(&[("app/models/shipment.rb", &model("  default_scope -> { where(gone: false) }")), truck]);
    assert!(found.iter().any(|f| f == "Mongoid inheritance"), "{found:?}");
}

/// No target's Relation runs a document's scope.
#[test]
fn a_documents_scope_is_not_said_to_run() {
    let model = "class Shipment\n  include Mongoid::Document\n  field :name, type: String\n  default_scope -> { where(name: \"x\") }\nend\n";
    let [gemfile, config, routes, base] = APP;
    let printed = transpiled("scope_said", "ruby", &[gemfile, config, routes, base, ("app/models/shipment.rb", model)]).1;
    assert!(!printed.contains("executes on the runtime Relation"), "{printed}");
}

/// An app that only ever takes an engine away doesn't make its setter one that is always given nil.
#[test]
fn a_relation_that_is_only_given_nil_still_takes_a_document() {
    let [gemfile, config, routes, base] = APP;
    let train = "class Train\n  include Mongoid::Document\n  has_one :engine\n  has_many :cars\nend\n";
    let engine = "class Engine\n  include Mongoid::Document\n  belongs_to :train, optional: true\nend\n";
    let car = "class Car\n  include Mongoid::Document\n  belongs_to :train, optional: true\nend\n";
    let yard = "class Yard\n  def self.part\n    train = Train.new\n    train.engine = nil\n    train.cars = nil\n    Car.new.train = nil\n  end\nend\n";
    let models = [("app/models/train.rb", train), ("app/models/engine.rb", engine), ("app/models/car.rb", car), ("app/models/yard.rb", yard)];
    let files: Vec<(&str, &str)> = [gemfile, config, routes, base].into_iter().chain(models).collect();
    let printed = transpiled("given_nil", "ruby", &files).1;
    assert!(!printed.contains("on nil"), "{printed}");
}

/// The batch that preloads ActiveRecord's association lists the owners' keys for SQL, and would read an ObjectId as a number.
#[test]
fn a_documents_keys_are_not_listed_for_sql() {
    let [gemfile, config, routes, base] = APP;
    let files = [
        gemfile,
        config,
        routes,
        base,
        ("app/models/port.rb", "class Port\n  include Mongoid::Document\n  has_many :shipments\nend\n"),
        ("app/models/shipment.rb", "class Shipment\n  include Mongoid::Document\n  belongs_to :port\n  has_many :lines\nend\n"),
        ("app/models/line.rb", "class Line\n  include Mongoid::Document\n  belongs_to :shipment\nend\n"),
        (
            "app/controllers/shipments_controller.rb",
            "class ShipmentsController < ApplicationController\n  def index\n    @shipments = Shipment.includes(:lines, :port).to_a\n    head :ok\n  end\nend\n",
        ),
    ];
    let line = &emitted("keys", "ruby", &files)["app/models/line.rb"];
    assert!(!line.contains("escape_string_list") && !line.contains("escape_int_list"), "{line}");
}

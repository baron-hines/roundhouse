//! A Mongoid model and an ActiveRecord twin of it are the same model once
//! they are read, but for what a document store has and a table doesn't.
//!
//! The lowering after ingest is shared, so what the two differ in here is
//! all it has to know about documents. Each difference is named below: a
//! new one is either such a difference too, or a mistake of
//! `src/ingest/mongoid_model.rs`.

use std::collections::BTreeMap;

use roundhouse::analyze::Analyzer;
use roundhouse::ingest::ingest_app_from_tree;
use roundhouse::App;
use serde_json::Value;

const SHIPMENT: &str = include_str!("../fixtures/tiny-mongoid/app/models/shipment.rb");

/// The twin of tiny-mongoid's.
const SHIPMENT_ROW: &str = r#"class Shipment < ApplicationRecord
  validates :name, :cargo, presence: true
end
"#;

/// The timestamps are last, as Mongoid adds them to a document when it is saved.
const SHIPMENTS: &str = r#"  create_table "shipments", force: :cascade do |t|
    t.string "name"
    t.string "cargo"
    t.integer "weight_tons"
    t.boolean "hazardous"
    t.float "rate"
    t.datetime "updated_at"
    t.datetime "created_at"
  end
"#;

/// What tiny-mongoid's model has none of: defaults, an alias, the rest of the types, scopes, callbacks, methods, queries.
const VOYAGE: &str = r#"class Voyage
  include Mongoid::Document
  field :title, type: String, default: "unnamed"
  field :legs, type: Integer, default: 1
  field :cost, type: BigDecimal
  field :sails_on, type: Date
  field :docked_at, type: Time
  field :done, type: Mongoid::Boolean, default: false
BODY
end
"#;

const VOYAGE_ROW: &str = r#"class Voyage < ApplicationRecord
BODY
end
"#;

const VOYAGES: &str = r#"  create_table "voyages", force: :cascade do |t|
    t.string "title", default: "unnamed"
    t.integer "legs", default: 1
    t.decimal "cost"
    t.date "sails_on"
    t.datetime "docked_at"
    t.boolean "done", default: false
  end
"#;

const BODY: &str = r#"  validates :title, presence: true, length: { maximum: 40 }
  validates :legs, numericality: { greater_than: 0 }
  validates :title, uniqueness: true
  validate :sails_before_it_docks

  before_validation :tidy
  after_create :announce
  after_commit :announce, on: :destroy

  scope :open, -> { where(done: false) }
  scope :of, ->(legs) { where(legs: legs).order(title: :asc) }

  def self.longest = order(legs: :desc).first
  def self.titled(title) = find_by(title: title)

  def late?
    done == false && docked_at.nil?
  end

  private

  def tidy
    self.title = title.strip if title
  end

  def announce
    Rails.logger.info(title)
  end

  def sails_before_it_docks
    errors.add(:sails_on, "is missing") if docked_at && sails_on.nil?
  end"#;

fn read(files: &[(&str, &str)], tables: &str) -> App {
    let schema = format!("ActiveRecord::Schema[8.1].define(version: 1) do\n{tables}end\n");
    let mut tree: Vec<(std::path::PathBuf, Vec<u8>)> = files.iter().map(|(path, text)| ((*path).into(), text.as_bytes().to_vec())).collect();
    if tables.is_empty() {
        tree.push(("Gemfile".into(), b"gem \"rails\"\ngem \"mongoid\"\n".to_vec()));
        tree.push(("config/mongoid.yml".into(), include_bytes!("../fixtures/tiny-mongoid/config/mongoid.yml").to_vec()));
    } else {
        tree.push(("Gemfile".into(), b"gem \"rails\"\n".to_vec()));
        tree.push(("app/models/application_record.rb".into(), b"class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n".to_vec()));
        tree.push(("db/schema.rb".into(), schema.into_bytes()));
    }
    let mut app = ingest_app_from_tree(tree.into_iter().collect()).expect("ingest");
    Analyzer::for_source(&app).analyze(&mut app);
    app
}

/// A model and its table, without the places they have in the source.
fn shape(app: &App, name: &str) -> Value {
    fn placeless(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|name, _| !name.ends_with("span") && name != "leading_blank_line");
                fields.values_mut().for_each(placeless);
            }
            Value::Array(items) => items.iter_mut().for_each(placeless),
            _ => {}
        }
    }
    let model = app.models.iter().find(|model| model.name.0.as_str() == name).expect("the model");
    let mut shape = serde_json::json!({ "model": model, "table": app.schema.tables[&model.table.0] });
    placeless(&mut shape);
    shape
}

/// Where the two differ, and what each has there.
fn differences(document: &Value, row: &Value) -> BTreeMap<String, (String, String)> {
    fn walk(at: String, a: &Value, b: &Value, out: &mut BTreeMap<String, (String, String)>) {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for name in x.keys().chain(y.keys().filter(|name| !x.contains_key(*name))) {
                    walk(format!("{at}.{name}"), x.get(name).unwrap_or(&Value::Null), y.get(name).unwrap_or(&Value::Null), out);
                }
            }
            (Value::Array(x), Value::Array(y)) => {
                for i in 0..x.len().max(y.len()) {
                    walk(format!("{at}[{i}]"), x.get(i).unwrap_or(&Value::Null), y.get(i).unwrap_or(&Value::Null), out);
                }
            }
            _ if a == b => {}
            _ => {
                out.insert(at, (a.to_string(), b.to_string()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(String::new(), document, row, &mut out);
    out
}

/// A place in the model or its table, what the document has there and what the row has.
type Difference = (&'static str, &'static str, &'static str);

/// What any document differs in.
const OF_EVERY_DOCUMENT: &[Difference] = &[
    // A document's key is an ObjectId the app makes, kept under `_id`. A row's is the database's next number.
    (".model.attributes.fields.id.args", "[]", "null"),
    (".model.attributes.fields.id.id", r#""BSON::ObjectId""#, "null"),
    (".model.attributes.fields.id.kind", r#""class""#, r#""int""#),
    (".table.columns[0].col_type.kind", r#""object_id""#, r#""big_int""#),
    (".table.columns[0].stored_name", r#""_id""#, "null"),
    // Mongoid runs them last declared first, whatever Rails is set to.
    (".model.commit_callbacks_reversed", "true", "null"),
    // A document includes a module. It is given the class the runtime has under ApplicationRecord, which is the app's.
    (".model.parent", r#""ActiveRecord::Base""#, r#""ApplicationRecord""#),
];

fn check(document: &App, row: &App, model: &str, own: &[Difference]) {
    let found = differences(&shape(document, model), &shape(row, model));
    let named: BTreeMap<String, (String, String)> =
        OF_EVERY_DOCUMENT.iter().chain(own).map(|(at, document, row)| (at.to_string(), (document.to_string(), row.to_string()))).collect();
    let unnamed: Vec<_> = found.iter().filter(|(at, values)| named.get(*at) != Some(values)).collect();
    assert!(unnamed.is_empty(), "{model} differs from its twin in what is not named here: {unnamed:#?}");
    let gone: Vec<_> = named.keys().filter(|at| !found.contains_key(*at)).collect();
    assert!(gone.is_empty(), "{model} no longer differs from its twin in {gone:#?}");
}

#[test]
fn tiny_mongoids_model_is_its_twins() {
    let document = read(&[("app/models/shipment.rb", SHIPMENT)], "");
    let row = read(&[("app/models/shipment.rb", SHIPMENT_ROW)], SHIPMENTS);
    check(
        &document,
        &row,
        "Shipment",
        &[
            // Mongoid casts by the type the field is declared with, where a table's column is all there is to go by.
            (
                ".model.storage",
                r#"{"Document":{"types":{"cargo":"String","hazardous":"Boolean","name":"String","rate":"Float","weight_tons":"Integer"}}}"#,
                "null",
            ),
            // BSON has 64 bits for an Integer.
            (".table.columns[3].col_type.kind", r#""big_int""#, r#""integer""#),
        ],
    );
}

#[test]
fn a_model_with_more_to_it_is_its_twins() {
    let document = read(&[("app/models/voyage.rb", &VOYAGE.replace("BODY", BODY))], "");
    let row = read(&[("app/models/voyage.rb", &VOYAGE_ROW.replace("BODY", BODY))], VOYAGES);
    // Everything the body declares was read, or there would be nothing to compare.
    let model = document.models.iter().find(|model| model.name.0.as_str() == "Voyage").expect("the model");
    assert!(!model.body.iter().any(|item| matches!(item, roundhouse::dialect::ModelBodyItem::Unknown { .. })), "{:#?}", model.body);
    check(
        &document,
        &row,
        "Voyage",
        &[
            (
                ".model.storage",
                r#"{"Document":{"types":{"cost":"BigDecimal","docked_at":"Time","done":"Boolean","legs":"Integer","sails_on":"Date","title":"String"}}}"#,
                "null",
            ),
            (".table.columns[2].col_type.kind", r#""big_int""#, r#""integer""#),
            // Mongoid's `find_by` raises where there is none, as ActiveRecord's `find_by!` does, and never answers nil.
            (".model.body[10].method.body.node.method", r#""find_by!""#, r#""find_by""#),
            (".model.body[10].method.body.ty.args", "[]", "null"),
            (".model.body[10].method.body.ty.id", r#""Voyage""#, "null"),
            (".model.body[10].method.body.ty.kind", r#""class""#, r#""union""#),
            (".model.body[10].method.body.ty.variants", "null", r#"[{"args":[],"id":"Voyage","kind":"class"},{"kind":"nil"}]"#),
        ],
    );
}

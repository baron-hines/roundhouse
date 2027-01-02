//! A document's `belongs_to`, `has_many` and `has_one` read into the same
//! associations an ActiveRecord class's make, with the keys Mongoid uses
//! (`tests/mongoid_oracle/referenced.expected`, "keys not given").

use roundhouse::analyze::{diagnose, Analyzer};
use roundhouse::diagnostic::{DiagnosticKind, Severity};
use roundhouse::dialect::{Association, FieldType, Storage};
use roundhouse::ingest::ingest_app_from_tree;
use roundhouse::{App, ColumnType};

fn app(files: &[(String, String)]) -> App {
    ingest_app_from_tree(files.iter().map(|(path, text)| (path.into(), text.as_bytes().to_vec())).collect()).expect("ingest")
}

/// A document app with a model of each name and body.
fn documents(models: &[(&str, &str)]) -> App {
    let mut files = vec![
        ("Gemfile".to_string(), "gem \"rails\"\ngem \"mongoid\"\n".to_string()),
        ("config/mongoid.yml".to_string(), "test:\n  clients:\n    default:\n      uri: mongodb://127.0.0.1:27017/test\n".to_string()),
    ];
    files.extend(models.iter().map(|(name, body)| {
        (format!("app/models/{}.rb", name.to_lowercase()), format!("class {name}\n  include Mongoid::Document\n{body}\nend\n"))
    }));
    app(&files)
}

/// The same models in ActiveRecord, over `schema`.
fn records(schema: &str, models: &[(&str, &str)]) -> App {
    let mut files = vec![
        ("Gemfile".to_string(), "gem \"rails\"\n".to_string()),
        ("db/schema.rb".to_string(), format!("ActiveRecord::Schema[8.1].define(version: 1) do\n{schema}\nend\n")),
        ("app/models/application_record.rb".to_string(), "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n".to_string()),
    ];
    files.extend(models.iter().map(|(name, body)| {
        (format!("app/models/{}.rb", name.to_lowercase()), format!("class {name} < ApplicationRecord\n{body}\nend\n"))
    }));
    app(&files)
}

fn associations(app: &App, model: &str) -> Vec<Association> {
    let model = app.models.iter().find(|m| m.name.0.as_str() == model).expect("the model");
    model.associations().cloned().collect()
}

fn key(app: &App, model: &str, relation: &str) -> String {
    let found = associations(app, model).into_iter().find(|a| a.name().as_str() == relation).expect("the relation");
    let (Association::BelongsTo { foreign_key, .. } | Association::HasMany { foreign_key, .. } | Association::HasOne { foreign_key, .. }) = found else {
        panic!("{relation} has no key");
    };
    foreign_key.to_string()
}

/// What each relation is refused for.
fn refusals(mut app: App) -> Vec<String> {
    Analyzer::for_source(&app).analyze(&mut app);
    let errors = diagnose(&app).into_iter().filter(|d| d.severity == Severity::Error);
    errors
        .filter_map(|d| match d.kind {
            DiagnosticKind::Unsupported { construct, detail, .. } if construct.as_str() != "Mongoid model" => Some(format!("{construct}: {detail}")),
            _ => None,
        })
        .collect()
}

const TRAIN: &str = "  has_many :cars, dependent: :destroy\n  has_one :engine, dependent: :nullify";
const CAR: &str = "  belongs_to :train";
const ENGINE: &str = "  belongs_to :train, optional: true";

#[test]
fn relations_read_as_their_active_record_twins() {
    let schema = "  create_table :trains do |t|\n    t.string :number\n  end\n  create_table :cars do |t|\n    t.string :name\n    t.bigint :train_id\n  end\n  create_table :engines do |t|\n    t.bigint :train_id\n  end";
    let models = [("Train", TRAIN), ("Car", CAR), ("Engine", ENGINE)];
    let (ours, twin) = (documents(&models), records(schema, &models));
    for (model, _) in models {
        assert_eq!(associations(&ours, model), associations(&twin, model), "{model}");
        assert!(!associations(&ours, model).is_empty(), "{model}");
    }
}

#[test]
fn a_belongs_to_adds_its_key_where_it_is_declared() {
    let app = documents(&[
        ("Train", "  field :number, type: String"),
        ("Car", "  include Mongoid::Timestamps\n  field :name, type: String\n  belongs_to :train\n  belongs_to :home, class_name: \"Train\", foreign_key: :base_id, optional: true\n  field :tons, type: Integer"),
    ]);
    let table = app.schema.tables.values().find(|t| t.name.as_str() == "cars").expect("the collection");
    let columns: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(columns, ["id", "name", "train_id", "base_id", "tons", "updated_at", "created_at"]);
    let keys = table.columns.iter().filter(|c| c.name.as_str().ends_with("_id"));
    assert!(keys.clone().count() == 2 && keys.clone().all(|c| c.col_type == ColumnType::ObjectId && c.nullable));
    let car = app.models.iter().find(|m| m.name.0.as_str() == "Car").unwrap();
    let Storage::Document { types, .. } = &car.storage else { panic!("no document") };
    assert_eq!(types.iter().find(|(name, _)| name.as_str() == "train_id").map(|(_, ty)| *ty), Some(FieldType::ObjectId));
}

#[test]
fn a_key_not_given_is_named_for_the_other_sides_belongs_to() {
    let app = documents(&[
        ("Depot", "  has_many :found, class_name: \"Crate\"\n  has_many :named, class_name: \"Crate\", inverse_of: :keeper\n  has_one :one, class_name: \"Crate\"\n  has_many :written, class_name: \"Crate\", foreign_key: :home_id"),
        ("Crate", "  belongs_to :home, class_name: \"Depot\", optional: true"),
    ]);
    let keys = ["found", "named", "one", "written"].map(|relation| key(&app, "Depot", relation));
    assert_eq!(keys, ["home_id", "keeper_id", "home_id", "home_id"]);
}

/// `config.active_record` says nothing to Mongoid.
#[test]
fn an_owner_is_required_whatever_active_record_is_told() {
    let source = "module App\n  class Application < Rails::Application\n    config.load_defaults 8.1\n    config.active_record.belongs_to_required_by_default = false\n  end\nend\n";
    let text = |t: &str| t.to_string();
    let app = app(&[
        (text("Gemfile"), text("gem \"rails\"\ngem \"mongoid\"\n")),
        (text("config/mongoid.yml"), text("test:\n  clients:\n    default:\n      uri: mongodb://127.0.0.1:27017/test\n")),
        (text("config/application.rb"), text(source)),
        (text("app/models/train.rb"), text("class Train\n  include Mongoid::Document\nend\n")),
        (text("app/models/car.rb"), text("class Car\n  include Mongoid::Document\n  belongs_to :train\nend\n")),
    ]);
    assert!(matches!(associations(&app, "Car").as_slice(), [Association::BelongsTo { optional: false, .. }]));
}

#[test]
fn what_is_not_read_says_why() {
    let other = ("Port", "  belongs_to :shipment, optional: true\n  belongs_to :next, class_name: \"Shipment\", optional: true");
    let refused = |line: &str| refusals(documents(&[("Shipment", line), other]));
    for (line, construct, why) in [
        ("  has_many :ports, through: :lines", "has_many", "`through:` of `ports`"),
        ("  has_many :ports, dependent: :delete", "has_many", "`dependent:` of `ports`"),
        ("  has_many :ports, -> { where(name: \"a\") }", "has_many", "its options are not written out"),
        ("  has_many :ports, order: :name.asc", "has_many", "`order:` of `ports`"),
        ("  has_many(:ports) { def big = where(big: true) }", "has_many", "block of `ports`"),
        ("  has_one :port, autobuild: true", "has_one", "`autobuild:` of `port`"),
        ("  belongs_to :port, touch: true", "belongs_to", "`touch:` of `port`"),
        ("  belongs_to :port, polymorphic: true", "belongs_to", "`polymorphic:` of `port`"),
        ("  has_and_belongs_to_many :ports", "has_and_belongs_to_many", "kept in an array"),
        ("  embeds_many :ports", "relation", "Port has no `embedded_in` of Shipment"),
        ("  embeds_one :dock", "relation", "Dock is no document of this app"),
        ("  embedded_in :port", "relation", "Port embeds no Shipment"),
        ("  embeds_many :ports, cascade_callbacks: CASCADES", "embeds_many", "`cascade_callbacks:` of `ports`"),
        ("  embeds_many :ports, order: :name.asc", "embeds_many", "`order:` of `ports`"),
        ("  embedded_in :port, polymorphic: true", "embedded_in", "`polymorphic:` of `port`"),
        ("  recursively_embeds_many", "recursively_embeds_many", "embedded in their own kind"),
        ("  has_many :ports", "relation", "more than one `belongs_to` of Shipment"),
        ("  has_many :ports, inverse_of: :owner", "relation", "looks by `owner_id`, which is no field of Port"),
        ("  has_many :docks", "relation", "Dock is no document of this app"),
        ("  has_many :attributes, class_name: \"Port\"", "relation", "a method of its own by that name"),
        ("  field :port, type: String\n  belongs_to :port", "relation", "a field has that name"),
    ] {
        let found = refused(line);
        assert!(found.iter().any(|f| f.starts_with(&format!("Mongoid {construct}: ")) && f.contains(why)), "{line}: {found:?}");
    }
    let found = refusals(documents(&[("Train", "  has_many :cars"), ("Car", "")]));
    assert!(found.iter().any(|f| f.contains("Car has no `belongs_to` of Train")), "{found:?}");
}

/// What a relation's document would be asked that isn't modeled.
#[test]
fn a_call_that_is_not_modeled_is_refused() {
    for (call, why) in [
        ("cars(true)", "`cars` is read with an argument"),
        ("cars.build([{}, {}])", "the attributes of one document"),
        ("cars.build { |car| car }", "the block of `build`"),
        ("cars.update_all(name: \"a\")", "`update_all`"),
        ("Train.includes(:wheels).to_a", "`includes` names `wheels`, which is no relation of Train"),
        ("Train.includes(cars: :wheels).to_a", "`includes` names `wheels`, which is no relation of Car"),
        ("Train.includes(number).to_a", "`includes` names relations that are not written out"),
        ("cars.includes(:wheels).to_a", "`includes` names `wheels`, which is no relation of Car"),
        ("cars + []", "`+` of its documents"),
        ("list = cars\n    list << Car.new", "`<<` is modeled on the relation itself"),
        ("list = cars\n    list.each { |car| car }\n    list.delete(Car.new)", "`delete` is modeled on the relation itself"),
        ("@list = cars\n    @list.push(Car.new)", "`push` is modeled on the relation itself"),
        ("held.clear\n  end\n\n  def held\n    cars", "`clear` is modeled on the relation itself"),
        ("taken(cars)\n  end\n\n  def taken(list)\n    list << Car.new", "`<<` is modeled on the relation itself"),
    ] {
        let train = format!("  has_many :cars\n  def asked\n    {call}\n  end");
        let found = refusals(documents(&[("Train", &train), ("Car", "  field :name, type: String\n  belongs_to :train")]));
        assert!(found.iter().any(|f| f.starts_with("Mongoid ") && f.contains(why)), "{call}: {found:?}");
    }
}

/// What is embedded can be read and stored. What would look for it, or is stored in a way that is not modeled, says so.
#[test]
fn what_is_not_modeled_of_an_embedded_document_is_refused() {
    for (call, why) in [
        ("wheels.build([{}, {}])", "the attributes of one document"),
        ("wheels.delete_if { |wheel| wheel.size == 1 }", "`delete_if`"),
        ("wheels.find_or_create_by(size: 1)", "`find_or_create_by` of embedded documents is not modeled yet"),
        ("wheels.only(:size).to_a", "`only` of embedded documents is not modeled"),
        ("wheels.where(size: 1).update_all(size: 2)", "`update_all`"),
        ("wheels.where(size: 1).find_each { |wheel| wheel.size }", "`find_each`"),
        ("wheels.where(size: 1).first_or_create", "`first_or_create`"),
        ("wheels.where(size: 1).only(:size).to_a", "`only`"),
        ("wheels.where(size: 1).includes(:train).to_a", "`includes`"),
        ("wheels.where(size: 1).build(size: 2)", "`build`"),
        ("wheels.where(\"size\" => { \"$size\" => 2 }).to_a", "$size"),
        ("wheels.delete_all(\"size\" => { \"$size\" => 2 })", "$size"),
        ("wheels.find([\"a\"])", "modeled for one id"),
        ("wheels.first.reload", "`reload` of Wheel, which is embedded in another document, is not modeled yet"),
        ("wheels.first.build_train(name: \"a\")", "`build_train` is not modeled"),
        ("Wheel.where(size: 1).to_a", "`where` of Wheel, which is embedded in another document and has no collection"),
        ("Wheel.create(size: 1)", "`create` of Wheel"),
        ("Wheel.count", "`count` of Wheel"),
        ("Wheel.find(\"a\")", "`find` of Wheel"),
        ("Train.includes(:wheels).to_a", "`includes` names `wheels`, which is no relation of Train"),
    ] {
        let train = format!("  embeds_many :wheels\n  embeds_one :horn\n  def asked\n    {call}\n  end");
        let others = [("Wheel", "  field :size, type: Integer\n  embedded_in :train"), ("Horn", "  field :tone, type: String\n  embedded_in :train")];
        let found = refusals(documents(&[("Train", &train), others[0], others[1]]));
        assert!(found.iter().any(|f| f.starts_with("Mongoid ") && f.contains(why)), "{call}: {found:?}");
    }
}

/// What a query of a has_many is asked that is not modeled, which an Array has no method for.
#[test]
fn what_is_not_modeled_of_a_query_of_a_relation_is_refused() {
    for (call, why) in [
        ("cars.where(tons: 1).update_all(tons: 2)", "`update_all` of Car: it is not modeled"),
        ("cars.where(tons: 1).order(tons: 1).first_or_create", "`first_or_create` of Car: it is not modeled"),
        ("cars.where(tons: 1).only(:tons).to_a", "`only` of Car: it is not modeled"),
    ] {
        let train = format!("  has_many :cars\n  def asked\n    {call}\n  end");
        let found = refusals(documents(&[("Train", &train), ("Car", "  field :tons, type: Integer\n  belongs_to :train")]));
        assert!(found.iter().any(|f| f.contains(why)), "{call}: {found:?}");
    }
}

/// Nor can one inside another document have what is kept elsewhere, but for a `belongs_to`.
#[test]
fn a_relation_of_an_embedded_document_is_a_belongs_to() {
    let wheel = |line: &str| {
        let wheel = format!("  embedded_in :train\n{line}");
        refusals(documents(&[("Train", "  embeds_many :wheels"), ("Wheel", &wheel), ("Maker", "  belongs_to :wheel, optional: true")]))
    };
    assert_eq!(wheel("  belongs_to :maker, optional: true"), ["Mongoid relation: `wheel` of Maker: Wheel is embedded in another document"]);
    assert!(wheel("  has_many :makers").iter().any(|f| f.contains("`makers` of Wheel: Wheel is embedded in another document, which can have only a `belongs_to`")));
}

#[test]
fn a_method_by_a_relations_name_is_refused() {
    for method in ["cars", "car_ids", "has_cars?"] {
        let train = format!("  has_many :cars\n  def {method}\n    1\n  end");
        let found = refusals(documents(&[("Train", &train), ("Car", "  belongs_to :train")]));
        assert!(found.iter().any(|f| f.contains(&format!("the class has a method `{method}` of its own"))), "{method}: {found:?}");
    }
}

/// A relation that a concern or `with_options` declares is read as Rails', whose key and options are not checked there.
#[test]
fn a_relation_not_written_in_the_class_itself_is_refused() {
    let found = refusals(documents(&[("Train", "  field :number, type: String"), ("Car", "  with_options(optional: true) { belongs_to :train }")]));
    assert!(found.iter().any(|f| f.contains("its key `train_id` is a field only when the class itself declares")), "{found:?}");
}

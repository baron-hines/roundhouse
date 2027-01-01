//! The first documents of an emitted app, and the tests it ships, against a
//! MongoDB server.
//!
//! - `tests/mongoid_oracle/saves.rb` was run with Mongoid 9.1.1, which wrote
//!   `saves.expected`: what `create`, `save`, `find`, `all` and `count` do and
//!   say, and the documents they leave. An app with its models prints the
//!   same.
//! - Each step of `writes.expected` leaves the document Mongoid inserted.
//! - What no runtime does yet says so, and leaves the collection as it was.
//! - `fixtures/tiny-mongoid`'s own tests pass, each file in a database of its
//!   own that is gone afterwards, two files at once and the suite twice at
//!   once, and the app's database is as it was.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_create_find_mongo_runtime
//!
//! Each on CRuby with the `mongo` gem, and compiled by Spinel. Without a
//! server or one of those a test says so and passes; with
//! ROUNDHOUSE_MONGO_TEST_REQUIRED set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use mongo_probe::{mongo_test_db, MongoTestDb};
use mongoid_documents::{on_cruby_in, on_spin, recorded_steps, tiny_mongoid, unsaved_only, HELPERS, STEPS, WAGON};
use roundhouse::project::BuildTarget;

const SAVES: &str = include_str!("mongoid_oracle/saves.rb");
const SAVED: &str = include_str!("mongoid_oracle/saves.expected");

/// A whole app is compiled at a time: each takes gigabytes.
static SPINEL: Mutex<()> = Mutex::new(());

/// tiny-mongoid with the models of the two recordings.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid().write("app/models/wagon.rb", WAGON);
    for section in SAVES.split("\n# == ").skip(1) {
        let (path, source) = section.split_once('\n').expect("a section's name");
        if path != "program" {
            app = app.write(path, source);
        }
    }
    app
}

/// The three programs in one, as Spinel takes minutes for each.
fn program(main: &str) -> String {
    let (_, saves) = SAVES.split_once("\n# == program\n").expect("the program");
    let mut steps = String::new();
    for (name, step) in STEPS {
        steps.push_str(&format!("puts \"{name}: \" + attempt {{ inserted(({step})) }}\n"));
    }
    format!(
        r##"require_relative "{main}"
ActiveRecord.adapter = MongoAdapter

def raw(collection)
  found = []
  Mongoid::Store.each(collection, {{}}, {{}}, 0, 0) {{ |doc| found.push(doc) }}
  found
end
{saves}
puts "==== steps"
{HELPERS}
def inserted(wagon)
  raise "not saved" unless wagon.save
  doc = Mongoid::Store.find_one("wagons", {{ "_id" => wagon.id }})
  Mongoid::Store.delete("wagons", wagon.id)
  text = stored(doc)
  doc.each {{ |_, value| text = text.gsub(stored(value), "date <now>") if value.is_a?(Time) && Time.now - value < 60 }}
  text
end
{steps}
puts "==== refused"
def refused(what)
  yield
  puts what + ": not refused"
rescue StandardError => e
  puts what + ": " + e.message.to_s unless e.message.to_s.include?("not supported yet") || e.message.to_s.include?("has no SQL database")
end

def everything
  raw("shipments").map {{ |doc| stored(doc) }}.join("\n")
end

kept = Shipment.create!(name: "Coal", cargo: "anthracite", rate: 1.5)
Shipment.create!(name: "Steel", cargo: "beams")
before = everything
{REFUSED}
puts "left as they were: " + (everything == before).to_s + " " + Shipment.count.to_s

puts "==== json"
{JSON}
puts "==== databases"
{DATABASES}
"##
    )
}

/// Phases to come take these one by one.
const REFUSED: &str = r#"
refused("save") { kept.save }
refused("save!") { kept.save! }
refused("update") { kept.update(name: "Tea") }
refused("update!") { kept.update!(name: "Tea") }
refused("update_attribute") { kept.update_attribute(:name, "Tea") }
refused("update_columns") { kept.update_columns(name: "Tea") }
refused("touch") { kept.touch }
refused("delete") { kept.delete }
refused("destroy") { kept.destroy }
refused("destroy!") { kept.destroy! }
refused("reload") { kept.reload }
refused("first") { Shipment.first }
refused("last") { Shipment.last }
refused("exists?") { Shipment.exists?(kept.id) }
refused("where") { Shipment.where(name: "Coal").to_a }
refused("where and count") { Shipment.where(name: "Coal").count }
refused("order") { Shipment.order(:name).to_a }
refused("limit") { Shipment.limit(1).to_a }
refused("offset") { Shipment.offset(1).to_a }
refused("find_by") { Shipment.find_by(name: "Coal") }
refused("delete_all") { Shipment.delete_all }
refused("destroy_all") { Shipment.destroy_all }
refused("find with a Hash") { Shipment.find({ "$gt" => "" }) }
refused("find with a list") { Shipment.find([kept.id]) }
refused("find under a scope") { Shipment.all.scoping { Shipment.find(kept.id) } }
refused("in_batches") { Shipment.in_batches { |batch| batch.to_a } }
refused("in_batches without a block") { Shipment.in_batches }
refused("find_each") { Shipment.find_each { |one| one.name } }
refused("find_in_batches") { Shipment.find_in_batches { |batch| batch.length } }
refused("in_batches of all") { Shipment.all.in_batches { |batch| batch.to_a } }
refused("in_batches of all without a block") { Shipment.all.in_batches }
refused("find_each of all") { Shipment.all.find_each { |one| one.name } }
refused("find_each of all without a block") { Shipment.all.find_each }
refused("find_in_batches of all") { Shipment.all.find_in_batches { |batch| batch.length } }
"#;

/// An id that is no attribute's own, as text: in a list, in a Hash and in both.
const JSON: &str = r#"
ship = Shipment.new(name: "s", rate: 1.5)
puts ship.to_json.sub(ship.id.to_s, "ID")
puts Shipment.find(kept.id).to_json.include?("\"id\":\"" + kept.id.to_s + "\"")
puts [ship].to_json.sub(ship.id.to_s, "ID")
puts ActiveSupport::JSON.encode({ "id" => ship.id, "in" => [ship.id, { "deep" => [ship.id] }], "price" => BSON::Decimal128.new("1.50") }).gsub(ship.id.to_s, "ID")
crate = Crate.new(name: "n", tags: [ship.id, { "of" => ship.id, "all" => [ship.id] }])
puts crate.to_json.gsub(ship.id.to_s, "ID").sub(crate.id.to_s, "OWN")
"#;

/// Under the names a row has. Mongoid's are the stored ones, `_id` and `wt`.
const JSON_PRINTED: &str = r#"{"id":"ID","name":"s","cargo":null,"weight_tons":null,"hazardous":null,"rate":1.5,"updated_at":null,"created_at":null}
true
[{"id":"ID","name":"s","cargo":null,"weight_tons":null,"hazardous":null,"rate":1.5,"updated_at":null,"created_at":null}]
{"id":"ID","in":["ID",{"deep":["ID"]}],"price":"1.50"}
{"id":"OWN","name":"n","weight":null,"tags":["ID",{"of":"ID","all":["ID"]}],"seen":[],"updated_at":null,"created_at":null}"#;

/// The app's own database is not cleared or dropped, and what a test file gets is.
const DATABASES: &str = r#"
begin
  Mongoid::Store.clear
rescue StandardError => e
  puts e.message
end
Mongoid::Store.drop_own
puts Shipment.count
own = Mongoid::Store.isolate("a_test_file_with_a_name_much_longer_than_a_database_may_have")
puts own.sub(/[0-9a-f]{24}\z/, "ID")
puts own.length <= 63
puts Shipment.count
MongoidConfig.configure("test")
puts Shipment.count
Shipment.create!(name: "Hay", cargo: "bales")
puts Shipment.count
Mark.create!(text: "in another collection")
Mongoid::Store.clear
puts Shipment.count.to_s + " " + Mark.count.to_s
puts Mongoid::Store.name_part("a b/c.d$e\\f\"g", 21)
Shipment.create!(name: "Hay", cargo: "bales")
Mongoid::Store.drop_own
puts Shipment.count
"#;

fn databases_printed(database: &str) -> String {
    let app: String = database.chars().take(16).collect();
    format!(
        "Mongoid::Store: only a test's own database is cleared\n2\n{app}_a_test_file_with_a_na_ID\ntrue\n0\n0\n1\n0 0\na_b_c_d_e_f_g\n0"
    )
}

fn compare(db: &MongoTestDb, printed: &str) {
    let mut parts = printed.split("==== ");
    let saves = parts.next().expect("the saves");
    let (_, expected) = SAVED.split_once("Don't edit.\n").expect("the recording");
    lines(saves, expected);

    let mut part = |name: &str| parts.next().and_then(|p| p.strip_prefix(name)).unwrap_or_else(|| panic!("no {name}: {printed}")).trim();
    let steps = part("steps");
    let recorded: Vec<String> = recorded_steps()
        .into_iter()
        .map(|(name, document)| format!("{name}: {document}"))
        .collect();
    let steps: Vec<&str> = steps.lines().collect();
    assert_eq!(steps.len(), STEPS.len());
    for (name, _) in STEPS {
        let of = |line: &&str| line.starts_with(&format!("{name}: "));
        let recorded = recorded.iter().map(String::as_str).find(|l| of(l)).unwrap_or_else(|| panic!("{name} is not recorded"));
        assert_eq!(*steps.iter().find(|l| of(l)).unwrap(), recorded);
    }

    assert_eq!(part("refused"), "left as they were: true 2");
    assert_eq!(part("json"), JSON_PRINTED);
    assert_eq!(part("databases"), databases_printed(&db.database));
}

/// The lines agree, and the first that doesn't is named.
fn lines(printed: &str, expected: &str) {
    let (mut printed, mut expected) = (printed.trim().lines(), expected.trim().lines());
    for number in 1.. {
        match (printed.next(), expected.next()) {
            (None, None) => return,
            (found, recorded) => assert_eq!(found, recorded, "line {number}"),
        }
    }
}

/// The databases of the server, by name.
fn databases(db: &MongoTestDb) -> Vec<String> {
    ruby(db, "puts client.database_names").lines().map(str::to_string).collect()
}

fn ruby(db: &MongoTestDb, script: &str) -> String {
    let script = format!("require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL; client = Mongo::Client.new(ARGV[0], database: ARGV[1])\n{script}");
    let out = Command::new("ruby").args(["-e", &script, &db.url, &db.database]).output().expect("ruby");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// The app's own database, with a document in it. Dropped whether the test passed or not.
struct Kept<'a>(&'a MongoTestDb);

impl<'a> Kept<'a> {
    fn new(db: &'a MongoTestDb) -> Self {
        ruby(db, "client[:shipments].insert_one(name: 'kept')");
        Self(db)
    }

    /// It is as it was, and no test file's database is left beside it.
    fn is_all_there_is(&self) {
        assert_eq!(ruby(self.0, "puts client[:shipments].find.map { |doc| doc['name'] }"), "kept\n");
        // A test file's is named for it.
        let app: String = self.0.database.chars().take(16).collect();
        let left: Vec<String> = databases(self.0).into_iter().filter(|name| name.starts_with(&app) && *name != self.0.database).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        let _ = Command::new("ruby")
            .args(["-e", "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL; Mongo::Client.new(ARGV[0], database: ARGV[1]).database.drop"])
            .args([&self.0.url, &self.0.database])
            .output();
    }
}

fn uri(db: &MongoTestDb) -> String {
    format!("{}/{}", db.url, db.database)
}

/// A server's database whose first 16 characters, which a test file's has too, are this call's alone: the process and
/// a number.
fn own_db(test: &str) -> Option<MongoTestDb> {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let mut db = mongo_test_db(test)?;
    let prefix = format!("cf{}_{}_", CALLS.fetch_add(1, Ordering::Relaxed), std::process::id());
    assert!(prefix.len() <= 16, "{prefix}");
    db.database = format!("{prefix}{}", db.database);
    db.database.truncate(63);
    Some(db)
}

type Run = fn(&str, emit_and_run::Overlay, &str, &[(&str, &str)]) -> Option<String>;

fn documents(test: &str, run: Run, main: &str) {
    let Some(db) = own_db(test) else { return };
    let _dropped = Kept(&db);
    if let Some(printed) = run(test, app(), &program(main), &[("MONGODB_URI", &uri(&db)), ("RAILS_ENV", "test")]) {
        compare(&db, &printed);
    }
}

#[test]
fn documents_are_created_and_found_on_cruby() {
    documents("documents_are_created_and_found_on_cruby", on_cruby_in, "boot");
}

#[test]
fn documents_are_created_and_found_on_spinel() {
    let _one = SPINEL.lock().unwrap_or_else(|held| held.into_inner());
    documents("documents_are_created_and_found_on_spinel", on_spin, "../boot");
}

/// The fixture, with a test that fails when it is told to.
fn tested_app() -> emit_and_run::Overlay {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid/test/models/shipment_test.rb");
    let source = std::fs::read_to_string(path).unwrap();
    let source = source.trim_end().strip_suffix("end").expect("the class's end");
    let failing = "\n  test \"fails when told to\" do\n    Shipment.create!(name: \"Coal\", cargo: \"anthracite\")\n    assert_nil ENV[\"FAIL\"]\n  end\nend\n";
    tiny_mongoid().write("test/models/shipment_test.rb", &format!("{source}{failing}"))
}

const PASSED: [&str; 2] = ["ShipmentTest: 8 tests passed", "ShipmentsControllerTest: 7 tests passed"];

/// The emitted test files, alone, all at once and twice, and one that fails.
fn files_in_databases_of_their_own(db: &MongoTestDb, tree: &Path, command: &dyn Fn(usize) -> Command) {
    let kept = Kept::new(db);
    let start = |file: usize, fail: bool| -> Child {
        let mut command = command(file);
        command.current_dir(tree).env("MONGODB_URI", uri(db)).env("RAILS_ENV", "test").env("TZ", "UTC");
        if fail {
            command.env("FAIL", "1");
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("start a test file")
    };
    let finish = |file: usize, child: Child| {
        let out = child.wait_with_output().expect("a test file");
        let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && printed.contains(PASSED[file]), "{}: {}\n{printed}", PASSED[file], out.status);
    };
    for file in 0..2 {
        finish(file, start(file, false));
        kept.is_all_there_is();
    }
    // The two files at once, and the suite three times at once.
    for _ in 0..3 {
        let running: Vec<(usize, Child)> = [0, 1, 0, 1, 0, 1].map(|file| (file, start(file, false))).into();
        for (file, child) in running {
            finish(file, child);
        }
        kept.is_all_there_is();
    }
    let failed = start(0, true).wait_with_output().unwrap();
    assert!(!failed.status.success(), "a failing test passes");
    assert!(String::from_utf8_lossy(&failed.stdout).contains("FAIL ShipmentTest#test_fails_when_told_to"), "{failed:?}");
    kept.is_all_there_is();
}

#[test]
fn the_fixtures_tests_pass_on_cruby() {
    let Some(db) = own_db("the_fixtures_tests_pass_on_cruby") else { return };
    let (tree, errors) = tested_app().emit(BuildTarget::Ruby);
    unsaved_only(&errors);
    files_in_databases_of_their_own(&db, &tree, &|file| {
        let mut ruby = Command::new("ruby");
        ruby.arg(["test/models/shipment_test.rb", "test/controllers/shipments_controller_test.rb"][file]);
        ruby
    });
}

/// A process a test forks ends with the parent's at_exit too.
#[cfg(unix)]
#[test]
fn a_fork_leaves_the_tests_database() {
    let Some(db) = own_db("a_fork_leaves_the_tests_database") else { return };
    let kept = Kept::new(&db);
    let program = "require_relative \"test/test_helper\"\nShipment.create!(name: \"Coal\", cargo: \"anthracite\")\nProcess.wait(fork {})\nputs Shipment.count\n";
    let printed = on_cruby_in("a_fork_leaves_the_tests_database", tiny_mongoid(), program, &[("MONGODB_URI", &uri(&db)), ("RAILS_ENV", "test")]);
    assert_eq!(printed.as_deref(), Some("1\n"));
    kept.is_all_there_is();
}

/// Its database was never made, so there is nothing to drop.
#[test]
fn a_test_file_without_a_document_needs_no_server() {
    let test = "a_test_file_without_a_document_needs_no_server";
    if mongo_test_db(test).is_none() {
        return;
    }
    let nowhere = "mongodb://127.0.0.1:1/nowhere?serverSelectionTimeoutMS=500";
    let printed = on_cruby_in(test, tiny_mongoid(), "require_relative \"test/test_helper\"\nputs \"ran\"\n", &[("MONGODB_URI", nowhere), ("RAILS_ENV", "test")]);
    assert_eq!(printed.as_deref(), Some("ran\n"));
}

/// By the Makefile's own rules.
#[test]
fn the_fixtures_tests_pass_on_spinel() {
    let test = "the_fixtures_tests_pass_on_spinel";
    let Some(db) = own_db(test) else { return };
    if !mongoid_documents::spin(test) {
        return;
    }
    let _one = SPINEL.lock().unwrap_or_else(|held| held.into_inner());
    let (tree, errors) = tested_app().emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    let built = Command::new("make").arg("spinel-test-build").current_dir(&*tree).output().expect("make");
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let binaries = ["shipment_test", "shipments_controller_test"].map(|name| tree.join("build/test").join(name));
    files_in_databases_of_their_own(&db, &tree, &|file| Command::new(&binaries[file]));
}

/// Mongoid gives the block to `new`, before the lambda defaults, and saves each of a list.
#[test]
fn a_block_or_a_list_given_to_create_is_refused() {
    let task = "class Setup\n  def run\n    Shipment.create(name: \"a\") { |s| s.cargo = \"b\" }\n    Shipment.create!([{ name: \"a\" }])\n    Shipment.create!(name: \"a\")\n  end\nend\n";
    let errors = tiny_mongoid().write("app/services/setup.rb", task).check_errors();
    for refused in ["a block given to `create` of a document", "a list given to `create!` of a document"] {
        assert_eq!(errors.iter().filter(|e| e.contains(refused)).count(), 1, "{refused}: {errors:#?}");
    }
}

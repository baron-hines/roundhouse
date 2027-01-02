//! What an emitted app sends when a form's attributes add, change and remove documents
//! embedded in another (`accepts_nested_attributes_for`), against a MongoDB server.
//!
//! `tests/mongoid_oracle/nested_attributes.rb` was run with Mongoid 9.1.1, which wrote
//! `nested_attributes.expected`. An app with its models prints the same, one test for
//! each part of it: what it answers, every command it sends, and what is stored.
//!
//! `tests/mongoid_oracle/nested_form.rb` holds a form with their fields and its
//! controller test, which passes with Rails 8.1.4 and Mongoid 9.1.1, and here.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_nested_mongo_runtime
//!
//! Each on CRuby with the `mongo` gem, and compiled by Spinel: the app runs
//! once on either, and each test reads its part. Without a server or one of
//! those a test says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED set
//! it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use std::collections::BTreeSet;
use std::process::Command;
use std::sync::OnceLock;

use mongo_probe::{mongo_test_db, MongoTestDb};
use mongoid_documents::{on_cruby_in, on_spin, tiny_mongoid, unsaved_only};
use roundhouse::project::BuildTarget;

const WRITES: &str = include_str!("mongoid_oracle/nested_attributes.rb");
const FORM: &str = include_str!("mongoid_oracle/nested_form.rb");
const RECORDED: &str = include_str!("mongoid_oracle/nested_attributes.expected");

/// tiny-mongoid with the models of the recording. What the program calls is named in the app too: a method nothing in it
/// names isn't emitted.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for section in WRITES.split("\n# == ").skip(1) {
        let (path, source) = section.split_once('\n').expect("a section's name");
        if path != "program" {
            app = app.write(path, source);
            continue;
        }
        let names: BTreeSet<&str> = source.split(|c: char| !(c.is_ascii_alphanumeric() || "_?!".contains(c))).collect();
        let names = names.into_iter().collect::<Vec<_>>().join(" ");
        app = app.write("app/models/named.rb", &format!("class Named\n  NAMES = \"{names}\"\nend\n"));
    }
    app
}

/// The recording's program, where every command is printed as the driver gets it. What stops one part is
/// printed there, and the next goes on.
fn program(main: &str) -> String {
    let (_, steps) = WRITES.split_once("\n# == program\n").expect("the program");
    const PART: &str = "puts \"\", \"== ";
    let (helpers, parts) = steps.split_once(PART).expect("a part");
    let parts = parts.split(PART).map(|part| {
        format!("begin\n{PART}{part}\nrescue StandardError => e\n  puts \"  stopped by \" + e.class.name.to_s + \": \" + e.message.to_s\nend\n")
    });
    let steps = format!("{helpers}{}", parts.collect::<String>());
    format!(
        r##"require_relative "{main}"
ActiveRecord.adapter = MongoAdapter

module MongoDriver
  def self.told(collection, filter, sort, limit, fields)
    more = ""
    more += " sort " + shown(sort) if sort.length > 0
    more += " limit " + limit.to_s if limit > 0
    more += " fields " + fields.join(" ") if fields.length > 0
    puts "  sends find " + collection.name.to_s + " " + shown(filter) + more
  end

  def self.insert(collection, doc)
    puts "  sends insert " + collection.name.to_s + " " + shown(doc)
    collection.insert_one(doc)
    nil
  end

  def self.first(collection, filter)
    told(collection, filter, {{}}, 0, [])
    collection.find(filter).first
  end

  def self.each(collection, filter, sort, skip, limit)
    told(collection, filter, sort, limit, [])
    page(collection.find(filter), sort, skip, limit).each {{ |doc| yield doc }}
    nil
  end

  def self.first_of(collection, filter, sort, skip, limit)
    told(collection, filter, sort, limit, [])
    page(collection.find(filter), sort, skip, limit).first
  end

  def self.read(collection, filter, sort, skip, limit, fields)
    told(collection, filter, sort, limit, fields)
    read = {{}}
    fields.each {{ |field| read[field] = 1 }}
    page(collection.find(filter, {{ projection: read }}), sort, skip, limit).each {{ |doc| yield doc }}
    nil
  end

  def self.update(collection, filter, change)
    puts "  sends update " + collection.name.to_s + " " + shown(filter) + " " + shown(change)
    collection.update_one(filter, change)
    nil
  end

  def self.update_all(collection, filter, change)
    puts "  sends update all " + collection.name.to_s + " " + shown(filter) + " " + shown(change)
    collection.update_many(filter, change)
    nil
  end

  def self.delete(collection, filter)
    puts "  sends delete " + collection.name.to_s + " " + shown(filter)
    collection.delete_one(filter)
    nil
  end

  def self.delete_all(collection, filter)
    puts "  sends delete all " + collection.name.to_s + " " + shown(filter)
    collection.delete_many(filter).deleted_count.to_i
  end

  def self.count(collection, filter)
    puts "  sends count " + collection.name.to_s + " " + shown(filter)
    collection.count_documents(filter)
  end
end

module Raw
  def self.stored(name, title)
    Mongoid::Store.collection(name).find({{ "name" => title }}).first
  end
end

{steps}
"##
    )
}

struct Dropped(MongoTestDb);

impl Drop for Dropped {
    fn drop(&mut self) {
        let _ = Command::new("ruby")
            .args(["-e", "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL; Mongo::Client.new(ARGV[0], database: ARGV[1]).database.drop"])
            .args([&self.0.url, &self.0.database])
            .output();
    }
}

type Run = fn(&str, emit_and_run::Overlay, &str, &[(&str, &str)]) -> Option<String>;

fn run(test: &str, run: Run, main: &str) -> Option<String> {
    let db = Dropped(mongo_test_db(test)?);
    let uri = format!("{}/{}", db.0.url, db.0.database);
    run(test, app(), &program(main), &[("MONGODB_URI", &uri), ("RAILS_ENV", "test")])
}

/// What one run of the app printed, for each test that reads it. A run that failed fails them all, and isn't made again.
type Printed = OnceLock<Result<Option<String>, ()>>;

fn once(printed: &'static Printed, run: impl FnOnce() -> Option<String> + std::panic::UnwindSafe) -> Option<&'static str> {
    let printed = printed.get_or_init(|| std::panic::catch_unwind(run).map_err(drop));
    printed.as_ref().unwrap_or_else(|_| panic!("the app didn't run: see the first failure")).as_deref()
}

fn on_ruby() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("nested_attributes_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("nested_attributes_on_spinel", on_spin, "../boot"))
}

/// The parts of a recording or of what the app printed, by name.
fn parts(text: &str) -> Vec<(&str, Vec<&str>)> {
    let parts = text.split("\n== ").skip(1);
    parts.map(|part| part.split_once('\n').expect("a part's name")).map(|(name, rest)| (name, rest.trim_end().lines().collect())).collect()
}

fn part<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let found = parts(text).into_iter().find(|(part, _)| *part == name);
    found.unwrap_or_else(|| panic!("no part `{name}`:\n{text}")).1
}

fn compare(printed: Option<&str>, name: &str) {
    let Some(printed) = printed else { return };
    let (printed, recorded) = (part(printed, name), part(RECORDED, name));
    // The recording has no spaces at the end of a line.
    let printed: Vec<&str> = printed.into_iter().map(str::trim_end).collect();
    for (i, line) in recorded.iter().enumerate() {
        assert_eq!(printed.get(i), Some(line), "line {} of `{name}`, after:\n{}", i + 1, recorded[i.saturating_sub(4)..i].join("\n"));
    }
    assert_eq!(printed.len(), recorded.len(), "`{name}` goes on: {:?}", &printed[recorded.len()..]);
}

macro_rules! constructs {
    ($($test:ident: $part:literal,)*) => {
        const PARTS: &[&str] = &[$($part),*];

        mod cruby {
            $(#[test]
            fn $test() {
                super::compare(super::on_ruby(), $part);
            })*
        }

        mod spinel {
            $(#[test]
            fn $test() {
                super::compare(super::on_spinel(), $part);
            })*
        }
    };
}

constructs! {
    a_new_one: "a new one",
    changed: "changed",
    added: "added",
    removed: "removed",
    mixed: "mixed",
    not_valid: "not valid",
    not_found: "not found",
    a_single_one: "a single one",
    rejected: "rejected",
    further_in: "further in",
    before_it_is_saved: "before it is saved",
    callbacks: "callbacks",
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

const FORM_TEST: &str = "crates_controller_test";

/// tiny-mongoid with the form's files.
fn form_app() -> emit_and_run::Overlay {
    let (_, files) = FORM.split_once("\n__END__\n# == ").expect("the app's files");
    files.split("\n# == ").fold(tiny_mongoid(), |app, section| {
        let (path, source) = section.split_once('\n').expect("a section's name");
        app.write(path, &format!("{source}\n"))
    })
}

fn form_passes(db: &MongoTestDb, mut command: Command) {
    let uri = format!("{}/{}", db.url, db.database);
    let out = command.env("MONGODB_URI", uri).env("RAILS_ENV", "test").env("TZ", "UTC").output().expect("the test file");
    let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let all = format!("CratesControllerTest: {} tests passed", FORM.matches("\n  test \"").count());
    assert!(out.status.success() && printed.contains(&all), "{}\n{printed}", out.status);
}

#[test]
fn a_nested_form_on_cruby() {
    let test = "a_nested_form_on_cruby";
    let Some(db) = mongo_test_db(test) else { return };
    if !mongoid_documents::mongo_gem(test) {
        return;
    }
    let (tree, errors) = form_app().emit(BuildTarget::Ruby);
    unsaved_only(&errors);
    let mut ruby = Command::new("ruby");
    ruby.arg(format!("test/controllers/{FORM_TEST}.rb")).current_dir(&*tree);
    form_passes(&db, ruby);
}

/// By the Makefile's own rule for this one test. The app's others are `mongoid_create_find_mongo_runtime`'s.
#[test]
fn a_nested_form_on_spinel() {
    let test = "a_nested_form_on_spinel";
    let Some(db) = mongo_test_db(test) else { return };
    if !mongoid_documents::spin(test) {
        return;
    }
    let (tree, errors) = form_app().emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    let program = format!("build/test/{FORM_TEST}");
    let built = Command::new("make").arg(&program).current_dir(&*tree).output().expect("make");
    assert!(built.status.success(), "{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
    let mut binary = Command::new(tree.join(&program));
    binary.current_dir(&*tree);
    form_passes(&db, binary);
}

/// Mongoid saves those one by one as the attributes are read, which is not modeled.
#[test]
fn those_of_documents_stored_on_their_own_are_refused() {
    let app = || tiny_mongoid()
        .write("app/models/train.rb", "class Train\n  include Mongoid::Document\n  has_many :cars\n  accepts_nested_attributes_for :cars\nend\n")
        .write("app/models/car.rb", "class Car\n  include Mongoid::Document\n  field :name, type: String\n  belongs_to :train\nend\n");
    for target in [BuildTarget::Ruby, BuildTarget::Spinel] {
        let (_, errors) = app().emit(target);
        assert!(errors.iter().any(|e| e.contains("`accepts_nested_attributes_for` in the body of `Train` is not modelled")), "{errors:#?}");
    }
}

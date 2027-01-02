//! What an emitted app reads of documents with others embedded in them, against a
//! MongoDB server, and the BSON it has for them after.
//!
//! `tests/mongoid_oracle/embedded_read.rb` was run with Mongoid 9.1.1, which wrote
//! `embedded_read.expected`. An app with its models prints the same, one test for
//! each part of it: what it answers, and every command it sends.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_embedded_read_mongo_runtime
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
use mongoid_documents::{on_cruby_in, on_spin, tiny_mongoid};

const EMBEDDED: &str = include_str!("mongoid_oracle/embedded_read.rb");
const RECORDED: &str = include_str!("mongoid_oracle/embedded_read.expected");

/// Changes what is embedded, which Mongoid stores and nothing here does yet.
const UNSTORED: &str = r#"class Unstored
  def self.changed
    parcel = Parcel.where(name: "full").first
    parcel.inspections.first.inspector = "zed"
    parcel
  end

  def self.told(title, parcel)
    puts "  " + title + ": " + yield(parcel).to_s
  rescue StandardError => e
    puts "  " + title + ": " + e.message.to_s
  end

  def self.each_way
    told("save", changed) { |parcel| parcel.save }
    told("save!", changed) { |parcel| parcel.save! }
    told("unvalidated", changed) { |parcel| parcel.save(validate: false) }
    told("update", changed) { |parcel| parcel.update(note: "new") }
    within = Parcel.where(name: "full").first
    within.inspections.first.remarks.first.text = "new"
    told("further in", within) { |parcel| parcel.save }
    single = Parcel.where(name: "full").first
    single.label.code = "new"
    told("a single one", single) { |parcel| parcel.save }
    told("unchanged", Parcel.where(name: "full").first) { |parcel| parcel.save }
  end
end
"#;

const REFUSED: &str = "Mongoid: saving what was changed in an embedded document is not supported yet";

/// tiny-mongoid with the models of the recording. What the program calls is named in the app too: a method nothing in it
/// names isn't emitted.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for section in EMBEDDED.split("\n# == ").skip(1) {
        let (path, source) = section.split_once('\n').expect("a section's name");
        if path != "program" {
            app = app.write(path, source);
            continue;
        }
        app = app.write("app/models/unstored.rb", UNSTORED);
        let names: BTreeSet<&str> = source.split(|c: char| !(c.is_ascii_alphanumeric() || "_?!".contains(c))).collect();
        let names = names.into_iter().collect::<Vec<_>>().join(" ");
        app = app.write("app/models/named.rb", &format!("class Named\n  NAMES = \"{names}\"\nend\n"));
    }
    app
}

/// The recording's program, where every command is printed as the driver gets it. What stops one part is
/// printed there, and the next goes on.
fn program(main: &str) -> String {
    let (_, steps) = EMBEDDED.split_once("\n# == program\n").expect("the program");
    const PART: &str = "puts \"\", \"== ";
    let (helpers, parts) = steps.split_once(PART).expect("a part");
    let parts = parts.split(PART).map(|part| {
        format!("begin\n{PART}{part}\nrescue StandardError => e\n  puts \"  stopped by \" + e.class.name.to_s + \": \" + e.message.to_s\nend\n")
    });
    let steps = format!("{helpers}{}", parts.collect::<String>());
    // By the gem, and by the driver for Spinel.
    let bytes = if main == "boot" { "doc.to_bson.to_s" } else { "BSON.encode(doc)" };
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
  def self.put(name, doc)
    Mongoid::Store.collection(name).insert_one(doc)
    nil
  end

  def self.stored(name, id)
    Mongoid::Store.collection(name).find({{ "_id" => id }}).first
  end

  def self.document(record)
    record.__to_bson_document
  end

  def self.bytes(doc)
    {bytes}
  end
end

{steps}
puts "", "== unstored"
Unstored.each_way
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
    once(&PRINTED, || run("embedded_read_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("embedded_read_on_spinel", on_spin, "../boot"))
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
    a_list: "a list",
    finding_one: "finding one",
    a_single_one: "a single one",
    their_owners: "their owners",
    as_read: "as read",
    stored_by_another_name: "stored by another name",
    an_empty_list: "an empty list",
    no_list: "no list",
    a_null_list: "a null list",
    json_and_attributes: "JSON and attributes",
    reloaded: "reloaded",
    several: "several",
    the_bytes: "the bytes",
    the_bytes_without_them: "the bytes without them",
    the_bytes_of_an_empty_list: "the bytes of an empty list",
    the_bytes_of_a_null_list: "the bytes of a null list",
    the_bytes_of_what_is_missing: "the bytes of what is missing",
    the_bytes_of_what_has_no_field: "the bytes of what has no field",
}

/// A save that would lose what was changed in an embedded document says so, by whichever way it was asked for, and sends
/// no update.
fn what_is_not_stored_is_refused(printed: Option<&str>) {
    let Some(printed) = printed else { return };
    let told: Vec<&str> = part(printed, "unstored").into_iter().filter(|line| !line.starts_with("  sends find ")).collect();
    let mut expected: Vec<String> =
        ["save", "save!", "unvalidated", "update", "further in", "a single one"].iter().map(|way| format!("  {way}: {REFUSED}")).collect();
    expected.push("  unchanged: true".to_string());
    assert_eq!(told, expected);
}

#[test]
fn a_changed_one_is_not_lost_on_cruby() {
    what_is_not_stored_is_refused(on_ruby());
}

#[test]
fn a_changed_one_is_not_lost_on_spinel() {
    what_is_not_stored_is_refused(on_spinel());
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

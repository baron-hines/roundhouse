//! What an emitted app sends when documents embedded in others are added, changed and
//! removed, against a MongoDB server.
//!
//! `tests/mongoid_oracle/embedded_write.rb` was run with Mongoid 9.1.1, which wrote
//! `embedded_write.expected`. An app with its models prints the same, one test for
//! each part of it: what it answers, every command it sends, and what is stored.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_embedded_write_mongo_runtime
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

const WRITES: &str = include_str!("mongoid_oracle/embedded_write.rb");
const RECORDED: &str = include_str!("mongoid_oracle/embedded_write.expected");

/// What Mongoid stores in ways that are not modeled, or loses.
const REFUSED: &str = r#"class Refused
  def self.made
    parcel = Parcel.create(name: "refused")
    parcel.inspections.create(inspector: "ann")
    parcel
  end

  def self.told(title)
    puts "  " + title + ": " + yield.to_s
  rescue StandardError => e
    puts "  " + title + ": " + e.message.to_s
  end

  def self.each_way
    told("moved") { Parcel.new(name: "other").inspections << made.inspections.first }
    told("no owner") { made.inspections.first.parcel = nil }
    crate = Crate.create(name: "refused", lid: Lid.new(hue: "red"), slats: [Slat.new(wood: "oak")])
    told("a list emptied") { crate.update(slats: []) }
    told("one taken out") { crate.update(lid: nil) }
  end
end
"#;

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
        app = app.write("app/models/refused.rb", REFUSED);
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
puts "", "== refused"
Refused.each_way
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
    once(&PRINTED, || run("embedded_write_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("embedded_write_on_spinel", on_spin, "../boot"))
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
    a_new_parent: "a new parent",
    adding_to_a_stored_one: "adding to a stored one",
    create: "create",
    built_then_the_parent_saved: "built, then the parent saved",
    built_then_saved_itself: "built, then saved itself",
    changing_one: "changing one",
    saving_one: "saving one",
    a_single_one: "a single one",
    a_single_one_built_and_created: "a single one, built and created",
    removing_one: "removing one",
    removed_then_another_changed: "removed, then another changed",
    removing_all: "removing all",
    several_changes_in_one_save: "several changes in one save",
    further_in: "further in",
    replacing_the_list: "replacing the list",
    among_other_attributes: "among other attributes",
    given_an_owner: "given an owner",
    copied: "copied",
    emptied_again: "emptied again",
    the_parent_destroyed: "the parent destroyed",
    callbacks_of_what_is_added: "callbacks of what is added",
    callbacks_of_a_new_parent: "callbacks of a new parent",
    callbacks_of_a_single_one: "callbacks of a single one",
    callbacks_of_what_is_changed: "callbacks of what is changed",
    callbacks_of_what_is_removed: "callbacks of what is removed",
    one_that_does_not_touch_its_parent: "one that does not touch its parent",
    one_that_is_not_valid: "one that is not valid",
}

fn the_rest_is_refused(printed: Option<&str>) {
    let Some(printed) = printed else { return };
    let told: Vec<&str> = part(printed, "refused").into_iter().filter(|line| line.contains(": Mongoid: ")).collect();
    let refused = |way: &str, what: &str| format!("  {way}: Mongoid: {what} is not supported yet");
    let expected = [
        refused("moved", "moving a stored document from one document into another"),
        refused("no owner", "`parcel = nil`, which Mongoid does not store,"),
        refused("a list emptied", "taking documents out of `slats`, which has `cascade_callbacks`, among other attributes"),
        refused("one taken out", "taking documents out of `lid`, which has `cascade_callbacks`, among other attributes"),
    ];
    assert_eq!(told, expected);
}

#[test]
fn what_is_not_stored_as_mongoid_does_is_refused_on_cruby() {
    the_rest_is_refused(on_ruby());
}

#[test]
fn what_is_not_stored_as_mongoid_does_is_refused_on_spinel() {
    the_rest_is_refused(on_spinel());
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

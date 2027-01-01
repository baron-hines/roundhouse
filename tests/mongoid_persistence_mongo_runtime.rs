//! A stored document changed, destroyed, deleted and loaded again by an
//! emitted app, against a MongoDB server.
//!
//! `tests/mongoid_oracle/updates.rb` was run with Mongoid 9.1.1, which wrote
//! `updates.expected`: what each call answers and raises, the callbacks it
//! runs, the updates and deletes it sends and the documents it leaves. An app
//! with its models prints the same, one test for each part of it.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_persistence_mongo_runtime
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

const UPDATES: &str = include_str!("mongoid_oracle/updates.rb");
const RECORDED: &str = include_str!("mongoid_oracle/updates.expected");

/// tiny-mongoid with the models of the recording. What the program calls is named in the app too: a method nothing in it
/// names isn't emitted.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for section in UPDATES.split("\n# == ").skip(1) {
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

/// The recording's program, where every update and delete is printed as the driver gets it. What stops one part is
/// printed there, and the next goes on.
fn program(main: &str) -> String {
    let (_, updates) = UPDATES.split_once("\n# == program\n").expect("the program");
    const PART: &str = "puts \"\", \"== ";
    let (helpers, parts) = updates.split_once(PART).expect("a part");
    let parts = parts.split(PART).map(|part| {
        format!("begin\n{PART}{part}\nrescue StandardError => e\n  puts \"  stopped by \" + e.class.name.to_s + \": \" + e.message.to_s\nend\n")
    });
    let updates = format!("{helpers}{}", parts.collect::<String>());
    format!(
        r##"require_relative "{main}"
ActiveRecord.adapter = MongoAdapter

def collection(name)
  Mongoid::Store.collection(name)
end
module MongoDriver
  def self.update(collection, filter, change)
    puts "  sends update " + shown(filter) + " " + shown(change)
    collection.update_one(filter, change)
    nil
  end

  def self.delete(collection, filter)
    puts "  sends delete " + shown(filter)
    collection.delete_one(filter)
    nil
  end
end

{updates}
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
    once(&PRINTED, || run("persistence_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("persistence_on_spinel", on_spin, "../boot"))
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
    update: "update",
    update_bang: "update!",
    update_attribute: "update_attribute",
    save_on_a_stored_document: "save on a stored document",
    the_document_just_created: "the document just created",
    what_the_last_save_changed: "what the last save changed",
    lists_and_hashes_changed_in_place: "lists and hashes",
    values_of_other_types: "other types",
    remove_attribute: "remove_attribute",
    defaults_a_stored_document_lacks: "defaults a stored document lacks",
    callbacks: "callbacks",
    a_change_made_in_before_update: "only before_update changes something",
    commit_callbacks: "commit callbacks",
    destroy: "destroy",
    delete: "delete",
    reload: "reload",
    a_document_that_is_gone: "a document that is no longer there",
    another_id: "another id",
    read_only: "read-only",
    timestamps: "the timestamps",
    inspect: "inspect",
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

/// Mongoid drops what an `attr_readonly` field of a stored document is assigned, and ActiveRecord raises.
#[test]
fn attr_readonly_is_refused() {
    let model = "class Label\n  include Mongoid::Document\n  field :text, type: String\n  attr_readonly :text\nend\n";
    let errors = tiny_mongoid().write("app/models/label.rb", model).check_errors();
    assert!(errors.iter().any(|e| e.contains("attr_readonly")), "{errors:#?}");
}

/// Mongoid's `destroy`, `delete`, `save!` and `update!` answer true or false, and `remove_attribute` what the field held.
#[test]
fn the_calls_are_known_to_the_check() {
    let task = "class Task\n  def run(id)\n    shipment = Shipment.find(id)\n    shipment.remove_attribute(:rate)\n    done = shipment.save! && shipment.update!(name: \"b\") && shipment.reload.destroy\n    done ? shipment.delete : shipment.destroy!\n  end\nend\n";
    let errors = tiny_mongoid().write("app/services/task.rb", task).check_errors();
    mongoid_documents::unsaved_only(&errors);
}

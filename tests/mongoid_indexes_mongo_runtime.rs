//! The indexes an emitted app's documents declare: what building and dropping them sends, and what the server then has,
//! against a MongoDB server.
//!
//! `tests/mongoid_oracle/indexes.rb` was run with Mongoid 9.1.1, which wrote `indexes.expected`. An app with its
//! models prints the same, one test for each part of it.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_indexes_mongo_runtime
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
use roundhouse::project::BuildTarget;

const WRITES: &str = include_str!("mongoid_oracle/indexes.rb");
const RECORDED: &str = include_str!("mongoid_oracle/indexes.expected");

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
  def self.create_index(collection, keys, options)
    sent = {{}}
    sent["key"] = keys
    options.each {{ |option, value| sent[option == :expire_after ? "expireAfterSeconds" : option.to_s] = value }}
    sent["name"] = keys.map {{ |key, kind| key.to_s + "_" + kind.to_s }}.join("_") if sent["name"].nil?
    puts "  sends create " + collection.name.to_s + " " + shown(sent)
    collection.indexes.create_one(keys, options)
    nil
  end

  def self.remove_indexes(collection)
    puts "  sends list " + collection.name.to_s
    begin
      collection.indexes.each do |index|
        drop_index(collection, index["key"]) unless index["name"] == "_id_"
      end
    rescue Mongo::Error::OperationFailure
      nil
    end
    nil
  end

  def self.drop_index(collection, keys)
    puts "  sends drop " + collection.name.to_s + " " + shown(keys)
    collection.indexes.drop_one(keys)
    nil
  end
end

module Raw
  def self.indexes(name)
    found = []
    Mongoid::Store.collection(name).indexes.each {{ |one| found.push(one) }}
    found
  end

  def self.drop(name)
    Mongoid::Store.collection(name).drop
  end
end

module Tasks
  def self.create = MongoidIndexes.create
  def self.remove = MongoidIndexes.remove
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
    once(&PRINTED, || run("indexes_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("indexes_on_spinel", on_spin, "../boot"))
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
    created: "created",
    created_again: "created again",
    none_declared: "none declared",
    unique: "unique",
    over_duplicates: "over duplicates",
    removed: "removed",
    removed_without_a_collection: "removed, no collection",
    task_create: "task create",
    task_remove: "task remove",
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

/// One inside another document has no collection, and what Mongoid takes that no target has is not built without it.
#[test]
fn what_builds_no_index_is_refused() {
    let app = |index: &str, body: &str| tiny_mongoid()
        .write("app/models/parcel.rb", &format!("class Parcel\n  include Mongoid::Document\n  field :code, type: String\n  embeds_many :inspections\n  {index}\nend\n"))
        .write("app/models/inspection.rb", "class Inspection\n  include Mongoid::Document\n  field :score, type: Integer\n  embedded_in :parcel\nend\n")
        .write("app/models/asks.rb", &format!("class Asks\n  def self.run\n    {body}\n  end\nend\n"));
    for (index, body, why) in [
        ("", "Inspection.create_indexes", "`create_indexes` of Inspection, which is embedded in another document and has no collection"),
        ("index({ code: 1 }, { partial_filter_expression: { code: 1 } })", "1", "`partial_filter_expression:` is not modeled"),
        ("index({ code: \"text\" })", "1", "the kind of `code`"),
    ] {
        for target in [BuildTarget::Ruby, BuildTarget::Spinel] {
            let (_, errors) = app(index, body).emit(target);
            assert!(errors.iter().any(|e| e.contains(why)), "{index} {body}: {errors:#?}");
        }
    }
}

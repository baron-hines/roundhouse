//! The queries an emitted app builds as it runs, against a MongoDB server:
//! its scopes, and the criteria it keeps in a variable.
//!
//! `tests/mongoid_oracle/chains.rb` was run with Mongoid 9.1.1, which wrote
//! `chains.expected`: what each query sends, finds and raises. An app with
//! its files prints the same, one test for each part of it.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.3 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_criteria_mongo_runtime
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

use std::process::Command;
use std::sync::OnceLock;

use mongo_probe::{mongo_test_db, MongoTestDb};
use mongoid_documents::{on_cruby_in, on_spin, tiny_mongoid};

const CHAINS: &str = include_str!("mongoid_oracle/chains.rb");
const RECORDED: &str = include_str!("mongoid_oracle/chains.expected");

/// tiny-mongoid with the files of the recording.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for section in CHAINS.split("\n# == ").skip(1) {
        let (path, source) = section.split_once('\n').expect("a section's name");
        if path != "program" {
            app = app.write(path, source);
        }
    }
    app
}

/// The recording's program, where every query is printed as the driver gets it.
fn program(main: &str) -> String {
    let (_, chains) = CHAINS.split_once("\n# == program\n").expect("the program");
    format!(
        r##"require_relative "{main}"
ActiveRecord.adapter = MongoAdapter

def insert(name, document)
  Mongoid::Store.insert(name, BSON::Document.new(document))
end

# A request's Hash is one here.
def given(value)
  value
end

def paged(filter, sort, skip, limit)
  said = "  find " + shown(filter)
  said += " sort " + shown(sort) if sort.length > 0
  said += " skip " + skip.to_s if skip > 0
  said += " limit " + limit.to_s if limit > 0
  said
end

module MongoDriver
  def self.each(collection, filter, sort, skip, limit)
    puts paged(filter, sort, skip, limit)
    page(collection.find(filter), sort, skip, limit).each {{ |doc| yield doc }}
    nil
  end

  def self.first(collection, filter)
    puts paged(filter, {{}}, 0, 0)
    collection.find(filter).first
  end

  def self.first_of(collection, filter, sort, skip, limit)
    puts paged(filter, sort, skip, limit)
    page(collection.find(filter), sort, skip, limit).first
  end

  def self.read(collection, filter, sort, skip, limit, fields)
    puts paged(filter, sort, skip, limit) + " read " + fields.join(", ")
    read = {{}}
    fields.each {{ |field| read[field] = 1 }}
    page(collection.find(filter, {{ projection: read }}), sort, skip, limit).each {{ |doc| yield doc }}
    nil
  end

  def self.count(collection, filter)
    puts "  count " + shown(filter)
    collection.count_documents(filter)
  end

  def self.distinct(collection, field, filter)
    puts "  distinct " + field + " " + shown(filter)
    collection.distinct(field, filter)
  end
end

{chains}
"##
    )
}

/// The database is dropped whether the test passed or not.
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
    once(&PRINTED, || run("chains_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("chains_on_spinel", on_spin, "../boot"))
}

/// The parts of a recording or of what the app printed, by name.
fn parts(text: &str) -> Vec<(&str, Vec<&str>)> {
    let parts = text.split("\n== ").skip(1);
    parts.map(|part| part.split_once('\n').expect("a part's name")).map(|(name, rest)| (name, rest.trim_end().lines().collect())).collect()
}

fn compare(printed: Option<&str>, name: &str) {
    let Some(printed) = printed else { return };
    let find = |text: &str| -> Vec<String> {
        let found = parts(text).into_iter().find(|(part, _)| *part == name).unwrap_or_else(|| panic!("no part `{name}`:\n{text}"));
        // Mongoid sends a skip of none, which is none.
        found.1.into_iter().map(|line| line.replace(" skip 0", "")).collect()
    };
    let (printed, mut recorded) = (find(printed), find(RECORDED));
    if name == "conditions in a variable" {
        // Mongoid refuses a request's Hash as conditions. Here it can't be told from another, and no value in either is
        // read as an operator.
        let last = recorded.pop().expect("a line");
        assert!(last.starts_with("a request's: raises "), "{last}");
        let of_symbols: Vec<String> = recorded[..2].iter().map(|line| line.replace("of Symbols", "a request's")).collect();
        recorded.extend(of_symbols);
    }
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
    scopes: "scopes",
    what_a_scope_answers: "what a scope answers",
    kept_in_a_variable: "kept in a variable",
    a_search: "a search",
    a_pages_size: "a page's size",
    conditions_in_a_variable: "conditions in a variable",
    a_default_scope: "a default scope",
    built_other_ways: "built other ways",
}

#[test]
fn every_part_of_the_recording_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

//! An emitted app's queries of its documents, against a MongoDB server.
//!
//! `tests/mongoid_oracle/queries.rb` was run with Mongoid 9.1.1, which wrote
//! `queries.expected`: what each query sends, finds and raises. An app with
//! its files prints the same, one test for each part of it. `uniqueness.rb`
//! beside it does that for the validation that queries.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.3 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_queries_mongo_runtime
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

const QUERIES: &str = include_str!("mongoid_oracle/queries.rb");
const RECORDED: &str = include_str!("mongoid_oracle/queries.expected");
const UNIQUENESS: &str = include_str!("mongoid_oracle/uniqueness.rb");
const UNIQUENESS_RECORDED: &str = include_str!("mongoid_oracle/uniqueness.expected");

/// tiny-mongoid with the files of the recordings.
fn app() -> emit_and_run::Overlay {
    let mut app = tiny_mongoid();
    for section in [QUERIES, UNIQUENESS].iter().flat_map(|source| source.split("\n# == ").skip(1)) {
        let (path, source) = section.split_once('\n').expect("a section's name");
        if path != "program" {
            app = app.write(path, source);
        }
    }
    app
}

/// The recordings' programs, where every query is printed as the driver gets it.
fn program(main: &str) -> String {
    let (_, queries) = QUERIES.split_once("\n# == program\n").expect("the program");
    // What it defines, the first one has.
    let (_, uniqueness) = UNIQUENESS.split_once("\n# == program\n").and_then(|(_, rest)| rest.split_once("\ninsert(")).expect("the program");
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

{queries}
insert({uniqueness}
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
    once(&PRINTED, || run("queries_on_cruby", on_cruby_in, "boot"))
}

fn on_spinel() -> Option<&'static str> {
    static PRINTED: Printed = OnceLock::new();
    once(&PRINTED, || run("queries_on_spinel", on_spin, "../boot"))
}

/// The parts of a recording or of what the app printed, by name.
fn parts(text: &str) -> Vec<(&str, Vec<&str>)> {
    let parts = text.split("\n== ").skip(1);
    parts.map(|part| part.split_once('\n').expect("a part's name")).map(|(name, rest)| (name, rest.trim_end().lines().collect())).collect()
}

fn part<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let found = parts(text).into_iter().find(|(part, _)| *part == name);
    let mut found = found.unwrap_or_else(|| panic!("no part `{name}`:\n{text}")).1;
    // Mongoid asks `empty?` and `present?` of the server, and here they are the Array's.
    if name == "what a list answers" {
        found.retain(|line| !line.starts_with("  "));
    }
    found
}

/// Of a query `uniqueness:` makes, the recording has the filter alone.
fn asked(line: &str) -> String {
    match line.strip_prefix("  find ") {
        Some(query) => format!("  asked {}", query.rsplit_once('}').map_or(query, |(filter, _)| &query[..filter.len() + 1])),
        None => line.to_string(),
    }
}

fn compare(printed: Option<&str>, name: &str) {
    let Some(printed) = printed else { return };
    let (printed, recorded) = match name.starts_with("uniqueness") {
        true => (part(printed, name).into_iter().map(asked).collect(), part(UNIQUENESS_RECORDED, name)),
        false => (part(printed, name).into_iter().map(String::from).collect::<Vec<_>>(), part(RECORDED, name)),
    };
    for (i, line) in recorded.iter().enumerate() {
        // JRuby's `Float("12.")` raises, so Mongoid there asks for the text.
        let text = mongoid_documents::on_jruby() && i > 0 && recorded[i - 1] == " \"12.\"" && *line == "  find {price: decimal 12}";
        let line = if text { &"  find {price: \"12.\"}" } else { line };
        assert_eq!(printed.get(i).map(String::as_str), Some(*line), "line {} of `{name}`, after:\n{}", i + 1, recorded[i.saturating_sub(4)..i].join("\n"));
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
    where_: "where",
    operators: "operators",
    in_and_nin: "in and nin",
    order: "order",
    skip_and_limit: "skip and limit",
    first: "first",
    last: "last",
    count: "count",
    exists: "exists?",
    find: "find",
    find_by: "find_by",
    pluck: "pluck",
    distinct: "distinct",
    what_a_list_answers: "what a list answers",
    casts_to_string: "casts to String",
    casts_to_integer: "casts to Integer",
    casts_to_float: "casts to Float",
    casts_to_decimal: "casts to BigDecimal",
    casts_to_boolean: "casts to Boolean",
    casts_to_time: "casts to Time",
    casts_to_datetime: "casts to DateTime",
    casts_to_date: "casts to Date",
    casts_to_object_id: "casts to ObjectId",
    casts_to_array: "casts to Array",
    casts_to_hash: "casts to Hash",
    values_of_a_request: "values of a request",
    uniqueness_of_a_new_document: "uniqueness of a new document",
    uniqueness_of_a_stored_document: "uniqueness of a stored document",
    uniqueness_in_a_scope: "uniqueness in a scope",
    uniqueness_with_nil_and_blank_allowed: "uniqueness with nil and blank allowed",
    uniqueness_of_each_type: "uniqueness of each type",
}

#[test]
fn every_part_of_the_recordings_has_a_test() {
    let recorded: Vec<&str> = parts(RECORDED).into_iter().chain(parts(UNIQUENESS_RECORDED)).map(|(name, _)| name).collect();
    assert_eq!(recorded, PARTS);
}

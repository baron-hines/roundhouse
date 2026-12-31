//! The trees of an app whose models are Mongoid's
//! (`project::apply_mongoid_tree`): MongoDB's driver and no SQL database, and
//! a store that `boot.rb` configures from config/mongoid.yml.
//!
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 cargo test --test mongoid_tree
//!
//! The runs need a server and the `mongo` gem, and one of them `spin`, which
//! fetches the driver. Without them a run says so and passes; with
//! ROUNDHOUSE_MONGO_TEST_REQUIRED set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use std::collections::BTreeSet;
use std::path::Path;

use mongoid_documents::{on_cruby_in, on_spin, tiny_mongoid};
use roundhouse::project::BuildTarget;

const TARGETS: [BuildTarget; 2] = [BuildTarget::Ruby, BuildTarget::Spinel];

/// Every file under `tree`, by its path there; the ones that are text with it.
fn files(tree: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("read the tree") {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.push((relative, String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()));
            }
        }
    }
    let mut out = Vec::new();
    walk(tree, tree, &mut out);
    out.sort();
    out
}

fn text<'a>(files: &'a [(String, String)], path: &str) -> &'a str {
    files.iter().find(|(p, _)| p == path).map(|(_, text)| text.as_str()).unwrap_or_else(|| panic!("{path} is not in the tree"))
}

fn is_ruby(path: &str) -> bool {
    path.ends_with(".rb") || path.ends_with(".ru") || path == "Rakefile"
}

/// The lines of the tree's Ruby that are code, each with its file.
fn code(files: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> {
    let ruby = files.iter().filter(|(path, _)| is_ruby(path));
    ruby.flat_map(|(path, text)| text.lines().filter(|line| !line.trim_start().starts_with('#')).map(move |line| (path.as_str(), line)))
}

#[test]
fn neither_tree_has_a_sql_database() {
    for target in TARGETS {
        // A SQL app's become db/seed.sql too.
        let (tree, _) = tiny_mongoid().write("db/seeds.rb", "Shipment.create!(name: \"boxcar\")\n").emit(target);
        let files = files(&tree);
        let sql = |path: &str| {
            let name = path.rsplit('/').next().unwrap();
            ["sqlite", "db_cruby", "db_jruby", "db_pg", "pg_driver", "pg_errors"].iter().any(|sql| name.starts_with(sql))
                || matches!(path, "db/seed.sql" | "Gemfile.lock")
                || path.starts_with("e2e/")
        };
        let found: Vec<_> = files.iter().map(|(path, _)| path).filter(|path| sql(path)).collect();
        assert!(found.is_empty(), "{target:?}: {found:?}");
        // What is in runtime/db.rb's place opens nothing.
        assert!(text(&files, "runtime/db.rb").contains("\"mongodb\""), "{target:?}");
        for (path, line) in code(&files) {
            // As it loads, that is: `SQLite3Adapter` and solid_cable require theirs when one is made.
            let required = line.starts_with("require") && ["sqlite", "\"pg\"", "db_pg", "db_cruby"].iter().any(|sql| line.contains(sql));
            assert!(!required, "{target:?}: {path}: {line}");
            assert!(!line.contains("ffi_lib \"sqlite3\""), "{target:?}: {path}: {line}");
            assert!(!line.contains("BLOG_DB"), "{target:?}: {path}: {line}");
        }
        for path in ["README.md", "Gemfile", "Makefile"] {
            assert!(!text(&files, path).to_lowercase().contains("sqlite"), "{target:?}: {path}");
        }
    }
}

#[test]
fn each_tree_names_its_driver() {
    let (tree, _) = tiny_mongoid().emit(BuildTarget::Ruby);
    let ruby = files(&tree);
    let gems: Vec<&str> = text(&ruby, "Gemfile").lines().filter(|line| line.trim_start().starts_with("gem ")).collect();
    assert!(gems.contains(&"gem \"mongo\", \"~> 2.26\""), "{gems:?}");
    // Its ActiveSupport would meet the tree's own.
    assert!(!gems.iter().any(|gem| gem.contains("mongoid")), "{gems:?}");

    let (tree, _) = tiny_mongoid().emit(BuildTarget::Spinel);
    let manifest = std::fs::read_to_string(tree.join("spin.toml")).expect("spin.toml");
    let (_, dependencies) = manifest.split_once("\n[dependencies]\n").expect("a table of dependencies");
    // The driver the runs below, and CI's, compile with.
    let ci = include_str!("../.github/workflows/mongoid.yml");
    let ci = |name: &str| ci.lines().find_map(|l| l.trim().strip_prefix(name)).expect(name).trim();
    let line = format!("mongo = {{ git = \"{}\", ref = \"{}\" }}", ci("SPINEL_MONGO_REPO:"), ci("SPINEL_MONGO_REF:"));
    assert_eq!(dependencies.lines().filter(|l| l.starts_with("mongo ")).collect::<Vec<_>>(), [line.as_str()]);
    assert!(!dependencies.lines().any(|l| l.starts_with("pg ")), "{dependencies}");
}

/// The servers, jobs, cable and tests call `Db` whatever the database is: each method they name is there, or asked for first.
#[test]
fn the_small_db_answers_what_the_tree_calls() {
    // The Ruby tree's own paths to rows of SQL, past `Db`'s contract; a document has no row.
    const ROWS: [&str; 3] = ["runtime/active_record_bang.rb", "runtime/active_record_relation_ext.rb", "runtime/active_record_migration_cruby.rb"];
    for target in TARGETS {
        let (tree, _) = tiny_mongoid().emit(target);
        let files = files(&tree);
        let db = text(&files, "runtime/db.rb");
        let defined: BTreeSet<&str> = db.lines().filter_map(|l| l.trim_start().strip_prefix("def self.")).map(|l| l.split(['(', ' ']).next().unwrap()).collect();
        let mut called = BTreeSet::new();
        for (path, line) in code(&files).filter(|(path, _)| !ROWS.contains(path)) {
            for (at, _) in line.match_indices("Db.") {
                // `FakeDb.`, `rh.Db.`
                if line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.') {
                    continue;
                }
                let name: String = line[at + 3..].chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '?' | '!')).collect();
                let asked = || text(&files, path).contains(&format!("Db.respond_to?(:{name})"));
                if name.is_empty() || name == "respond_to?" || asked() {
                    continue;
                }
                called.insert((name, path));
            }
        }
        assert!(called.len() > 20, "{target:?}: {called:?}");
        let missing: Vec<_> = called.iter().filter(|(name, _)| !defined.contains(name.as_str())).collect();
        assert!(missing.is_empty(), "{target:?}: {missing:#?}");
    }
}

/// `boot.rb` opens the client of the environment it boots in, before a model is loaded.
#[test]
fn boot_configures_the_store() {
    let uris = concat!(
        "    when \"development\" then ENV.fetch(\"MONGODB_URI\", \"mongodb://127.0.0.1:27017/tiny_mongoid_development\")\n",
        "    when \"test\" then ENV.fetch(\"MONGODB_URI\", \"mongodb://127.0.0.1:27017/tiny_mongoid_test\")\n",
        "    when \"production\" then ENV.fetch(\"MONGODB_URI\", \"mongodb://127.0.0.1:27017/tiny_mongoid_production\")\n",
    );
    for target in TARGETS {
        let (tree, _) = tiny_mongoid().emit(target);
        let files = files(&tree);
        let config = text(&files, "config/mongoid.rb");
        assert!(config.contains(uris), "{target:?}: {config}");
        // The gem logs to stdout; spinel-mongo has no logger.
        assert_eq!(config.contains("Mongo::Logger.logger = ::Logger.new($stderr, level: ::Logger::WARN)"), target == BuildTarget::Ruby, "{config}");
        let boot = text(&files, "boot.rb");
        let at = |line: &str| boot.lines().position(|l| l == line).unwrap_or_else(|| panic!("{target:?}: no {line}"));
        assert!(at("Rails.env_name = ENV[\"RAILS_ENV\"]") < at("MongoidConfig.configure(Rails.env.to_s)"), "{target:?}");
        assert!(at("MongoidConfig.configure(Rails.env.to_s)") < at("require_relative \"app/models\""), "{target:?}");
    }
}

/// A worker forked from a booted process has a client of its own.
#[test]
fn a_forked_worker_opens_its_own_client() {
    let hooks: [(BuildTarget, &str, &[&str]); 3] = [
        (
            BuildTarget::Ruby,
            "config/puma.rb",
            &["  before_fork { Mongoid::Store.close if defined?(Mongoid::Store) }", "  MongoidConfig.configure(Rails.env.to_s) if defined?(MongoidConfig)"],
        ),
        (BuildTarget::Ruby, "falcon.rb", &["        MongoidConfig.configure(Rails.env.to_s) if PRELOAD", "  Mongoid::Store.close"]),
        (BuildTarget::Spinel, "main.rb", &["    Mongoid::Store.close", "    MongoidConfig.configure(Rails.env.to_s)"]),
    ];
    for (target, path, lines) in hooks {
        let (tree, _) = tiny_mongoid().emit(target);
        let source = std::fs::read_to_string(tree.join(path)).expect(path);
        for line in lines {
            assert_eq!(source.lines().filter(|l| l == line).count(), 1, "{path}: {line}");
        }
    }
}

#[test]
fn hosts_and_a_database_become_a_uri() {
    let yml = concat!(
        "test:\n  clients:\n    default:\n      hosts:\n        - <%= ENV.fetch('MONGO_HOST') %>:27017\n        - db2\n",
        "      database: a%b_<%= ENV['SUFFIX'] %>\n      options:\n        max_pool_size: 3\n",
    );
    let (tree, errors) = tiny_mongoid().write("config/mongoid.yml", yml).emit(BuildTarget::Ruby);
    assert!(errors.iter().all(|e| e.contains("not saved or loaded yet")), "{errors:#?}");
    let config = std::fs::read_to_string(tree.join("config/mongoid.rb")).unwrap();
    let uri = r#"when "test" then "mongodb://" + ENV.fetch("MONGO_HOST") + ":27017" + "," + "db2" + "/" + "a%25b_" + escape(ENV["SUFFIX"].to_s) + "?maxPoolSize=3""#;
    assert!(config.contains(uri), "{config}");
    assert!(config.contains("  def self.escape(database)\n"), "{config}");
}

/// A setting that no tree honors is an error by its name, and the password beside it is in none of them.
#[test]
fn a_setting_that_is_not_read_is_an_error() {
    let yml = concat!(
        "production:\n  clients:\n    default:\n      uri: mongodb://admin:s3cret@db/app\n",
        "      options:\n        ssl: true\n    reports:\n      uri: mongodb://admin:s3cret@db/reports\n",
    );
    for target in TARGETS {
        let (tree, errors) = tiny_mongoid().write("config/mongoid.yml", yml).emit(target);
        for named in ["`clients.default.options.ssl`", "`clients.reports`"] {
            let found = errors.iter().filter(|e| e.contains("Mongoid configuration not supported") && e.contains(named)).count();
            assert_eq!(found, 1, "{target:?}: {named}: {errors:#?}");
        }
        assert!(!errors.iter().any(|e| e.contains("s3cret")), "{errors:#?}");
        let config = std::fs::read_to_string(tree.join("config/mongoid.rb")).unwrap();
        assert!(!config.contains("mongodb://"), "a client without its options: {config}");
    }
}

/// Plan D10: one app has one kind of model.
#[test]
fn an_activerecord_model_beside_a_document_is_an_error() {
    let app = || {
        tiny_mongoid()
            .write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n")
            .write("app/models/ledger.rb", "class Ledger < ApplicationRecord\nend\n")
            .write("db/schema.rb", "ActiveRecord::Schema[8.1].define(version: 1) do\n  create_table \"ledgers\" do |t|\n    t.string \"name\"\n  end\nend\n")
    };
    for target in TARGETS {
        let (_, errors) = app().emit(target);
        let named = |e: &&String| e.contains("ActiveRecord beside Mongoid not supported") && e.contains("Ledger is an ActiveRecord model");
        assert_eq!(errors.iter().filter(named).count(), 1, "{target:?}: {errors:#?}");
    }
}

/// `config/database.yml` left from before: which database it names changes nothing in the tree.
#[test]
fn a_postgresql_configuration_is_not_read() {
    for target in TARGETS {
        let [postgresql, sqlite] = ["postgresql", "sqlite3"].map(|adapter| {
            let yml = format!("test:\n  adapter: {adapter}\n  database: old\n");
            let mut files = files(&tiny_mongoid().write("config/database.yml", &yml).emit(target).0);
            // The file's SQLite path, which nothing here reads.
            let (_, boot) = files.iter_mut().find(|(path, _)| path == "boot.rb").expect("boot.rb");
            boot.truncate(boot.find("module AppDatabase").expect("AppDatabase"));
            files
        });
        assert!(text(&postgresql, "runtime/db.rb").contains("\"mongodb\""), "{target:?}");
        let differ: Vec<_> = postgresql.iter().zip(&sqlite).filter(|(a, b)| a != b).map(|(a, _)| &a.0).collect();
        assert!(differ.is_empty() && postgresql.len() == sqlite.len(), "{target:?}: {differ:?}");
    }
}

/// Requires the whole tree, its server too, and goes through what `boot.rb` set up.
const PROGRAM: &str = r##"
def refused
  yield
rescue StandardError => e
  # A log has the cause too.
  cause = e.cause
  cause.nil? ? e.message : e.message + " because of " + cause.message
end

Main.configure_default_adapter!
puts "configured: " + (MongoidConfig.uri(Rails.env.to_s) == ENV["MONGODB_URI"]).to_s
puts "another environment: " + MongoidConfig.uri("staging").inspect
Mongoid::Store.insert("wagons", BSON::Document.new({ "_id" => BSON::ObjectId.new, "name" => "boxcar" }))
puts "count: " + Mongoid::Store.count("wagons", {}).to_s
# What a server does around its workers.
Mongoid::Store.close
puts refused { Mongoid::Store.count("wagons", {}) }
MongoidConfig.configure(Rails.env.to_s)
puts "count: " + Mongoid::Store.count("wagons", {}).to_s
puts "leased: " + Db.with_connection { "yes" }
puts "adapter: " + Db.adapter_name + ", file " + Db.database_path.inspect
puts refused { Db.exec("SELECT 1") }
puts refused { ActiveRecord.adapter.select_rows("SELECT 1") }
["mongod://admin:s3cret@db/app", "mongodb://admin:s3cret/x@db/app", "mongodb://admin:s3cret@db:99999/app", "", "db:27017"].each do |uri|
  puts refused { Mongoid::Store.configure(uri) }.lines.first.to_s.strip
end
Rails.application.load_seed
"##;

const EXPECTED: &str = r##"configured: true
another environment: nil
count: 1
Mongoid::Store: not configured (config/mongoid.yml has no client for this environment, or Mongoid::Store.configure was not called)
count: 1
leased: yes
adapter: mongodb, file ""
Db.exec: this app keeps its data in MongoDB, through Mongoid, and has no SQL database
MongoAdapter.select_rows: this app keeps its data in MongoDB, through Mongoid, and has no SQL database
The MongoDB URI is not valid. It is not shown, as it may hold a password: check its scheme (mongodb://), and that the user, the password and the database are percent-encoded
The MongoDB URI is not valid. It is not shown, as it may hold a password: check its scheme (mongodb://), and that the user, the password and the database are percent-encoded
The MongoDB URI is not valid. It is not shown, as it may hold a password: check its scheme (mongodb://), and that the user, the password and the database are percent-encoded
Bad URI:
Bad URI: db:27017
seeded
"##;

/// The database a run wrote to, dropped whether it passed or not.
struct Database(String);

impl Drop for Database {
    fn drop(&mut self) {
        let script = "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL; Mongo::Client.new(ARGV[0]).database.drop";
        let out = std::process::Command::new("ruby").args(["-e", script, &self.0]).output().expect("ruby");
        if !std::thread::panicking() {
            assert!(out.status.success(), "drop: {}", String::from_utf8_lossy(&out.stderr));
        }
    }
}

fn runs(test: &str, run: fn(&str, emit_and_run::Overlay, &str, &[(&str, &str)]) -> Option<String>, main: &str) {
    let Some(db) = mongo_probe::mongo_test_db(test) else { return };
    let uri = format!("{}/{}", db.url, db.database);
    let _dropped = Database(uri.clone());
    let app = tiny_mongoid().write("db/seeds.rb", "puts \"seeded\"\n");
    if let Some(printed) = run(test, app, &format!("require_relative \"{main}\"\n{PROGRAM}"), &[("MONGODB_URI", &uri), ("RAILS_ENV", "production"), ("SECRET_KEY_BASE", "tree")]) {
        assert_eq!(printed, EXPECTED, "{test}");
    }
}

#[test]
fn the_ruby_tree_boots_and_connects() {
    runs("the_ruby_tree_boots_and_connects", on_cruby_in, "main");
}

#[test]
fn the_spinel_tree_builds_and_connects() {
    runs("the_spinel_tree_builds_and_connects", on_spin, "../main");
}
